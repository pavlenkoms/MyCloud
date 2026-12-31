use super::*;
use cloud_core::mime;
struct Item {
    id: i64,
    owner: i64,
    path: String,
    version: (i64, i64, i64),
}
// One sequential worker, with a durable queue. Never parse image data on the DB thread.
async fn portion(s: &Store, limit: usize) -> Result<(usize, usize)> {
    let base = s.root.clone();
    let (batch,kib)=s.read(move|db|{
 let mut q=db.prepare("SELECT id,owner,path,mtime,size,inode FROM media_pending JOIN files ON id=file ORDER BY file LIMIT ?")?;
 let rows=q.query_map([limit],|r|Ok(Item{id:r.get(0)?,owner:r.get(1)?,path:r.get(2)?,version:(r.get(3)?,r.get(4)?,r.get(5)?)}))?;
 let mut batch=Vec::new();
 let mut kib=0;
 for row in rows{
 let item=row?;
 let kind=mime(&item.path);
 let is_media=!item.path.starts_with('/') && matches!(kind.as_str(),"image/jpeg"|"image/png"|"image/webp"|"image/gif"|"video/mp4"|"video/webm"|"video/ogg"|"video/quicktime");
 let metadata=if is_media && matches!(kind.as_str(),"image/jpeg"|"image/png"|"image/webp"){
 kib+=((item.version.1.max(0) as usize).min(262144)).div_ceil(1024);
 let dir=base.join("files").join(item.owner.to_string());
 resolve(&dir,&item.path).ok().and_then(|p|std::fs::File::open(p).ok()).map(cloud_media::inspect).unwrap_or_default()
 }else{Default::default()};
 batch.push((item,kind,is_media,metadata));
 }
 Ok((batch,kib))
 }).await?;
    let n = batch.len();
    if n == 0 {
        return Ok((0, 0));
    }
    s.enqueue(move|c|{
 let tx=c.transaction()?;
 {
 let mut remove=tx.prepare_cached("DELETE FROM media_pending WHERE file=?1 AND EXISTS(SELECT 1 FROM files WHERE id=?1 AND path=?2 AND mtime=?3 AND size=?4 AND inode=?5)")?;
 let mut insert=tx.prepare_cached("INSERT OR REPLACE INTO media(file,mime,captured,latitude,longitude,place,search) VALUES(?,?,?,?,?,?,?)")?;
 for (item,kind,keep,m) in batch{
 if remove.execute(params![item.id,item.path,item.version.0,item.version.1,item.version.2])?==1 && keep{
 let search=format!("{} {}",item.path.rsplit('/').next().unwrap_or_default(),m.place.as_deref().unwrap_or("")).to_lowercase();
 insert.execute(params![item.id,kind,m.date,m.coordinates.map(|p|p.0),m.coordinates.map(|p|p.1),m.place,search])?;
 }
 }}
 tx.commit()?;Ok(())
 }).await?;
    Ok((n, kib))
}
pub fn start(s: Store, b: Budget) {
    tokio::spawn(async move {
        let limit = (b.cfg.index_read_kib / 256).clamp(1, 32).min(b.batch);
        loop {
            let slot = b.gate.lock().await;
            let start = Instant::now();
            let delay = match portion(&s, limit).await {
                Ok((0, _)) => 500,
                Ok((n, kib)) => {
                    b.report.update(|p| p.media_checked += n);
                    b.pace(start, n, kib, s.queued() > 0).await;
                    0
                }
                Err(e) => {
                    warn!(%e,"media index retry");
                    b.report.update(|p| p.errors += 1);
                    1000
                }
            };
            drop(slot);
            if delay > 0 {
                sleep(Duration::from_millis(delay)).await
            }
        }
    });
}
