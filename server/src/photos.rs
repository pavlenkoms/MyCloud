use super::*;
use std::os::unix::fs::MetadataExt;
use std::time::Duration;

pub async fn list(app: &App, uid: i64, a: Args) -> Result<Response> {
    let result=app.store.read(move|db|{
 let tx=db.unchecked_transaction()?;
 let permissions=sharing::media_scopes(&tx,uid)?.to_string();
 let limit=if a.limit==0{100}else{a.limit.min(200)};
 // A recipient sees the relative path beneath the grant, never the owner's ancestors.
 let mut stmt=tx.prepare("WITH scopes AS (
 SELECT value->>0 AS grant_id,value->>1 AS owner,value->>2 AS base,value->>3 AS folder FROM json_each(?1)
 ), visible AS (
 SELECT f.id,f.path,f.size,f.mtime,0 AS grant_id FROM files f WHERE f.owner=?2 AND f.dir=0
 UNION ALL
 SELECT f.id,substr(f.path,length(s.base)+2),f.size,f.mtime,s.grant_id FROM scopes s
 JOIN files f ON f.owner=s.owner AND (f.path=s.base OR (s.folder AND instr(f.path,s.base||'/')=1))
 WHERE f.dir=0
 ), page AS (
 SELECT v.id,v.path,v.size,v.mtime,min(v.grant_id) AS grant_id,m.mime,coalesce(m.captured,date(v.mtime/1000000000,'unixepoch')) AS day,m.latitude,m.longitude,m.place,COUNT(*) OVER()
 FROM visible v JOIN media m ON m.file=v.id
 WHERE v.path NOT LIKE '/%' AND (?3='' OR instr(m.search,?3)>0)
 AND (?4='' OR coalesce(m.captured,date(v.mtime/1000000000,'unixepoch'))=?4)
 AND (?5=0 OR m.latitude IS NOT NULL)
 GROUP BY v.id ORDER BY day DESC,v.mtime DESC,v.id DESC LIMIT ?6 OFFSET ?7)
 SELECT page.*,f.path FROM page JOIN files f ON f.id=page.id ORDER BY day DESC,page.mtime DESC,page.id DESC")?;
 let mut total=0usize;
 let mut rows=stmt.query_map(params![permissions,uid,a.q.to_lowercase(),a.date,a.gps,limit,a.offset],|r|{
 total=r.get(10)?;
 let full:String=r.get(11)?;
 Ok(json!({"id":r.get::<_,i64>(0)?,"name":full.rsplit('/').next(),"path":r.get::<_,String>(1)?,"size":r.get::<_,u64>(2)?,"modified":r.get::<_,i64>(3)?/1000000,"grant":r.get::<_,i64>(4)?,"mime":r.get::<_,String>(5)?,"date":r.get::<_,Option<String>>(6)?,"lat":r.get::<_,Option<f64>>(7)?,"lon":r.get::<_,Option<f64>>(8)?,"place":r.get::<_,Option<String>>(9)?,"dir":false}))
 })?.collect::<rusqlite::Result<Vec<_>>>()?;
 if rows.is_empty() && a.offset>0 {
    let mut first=stmt.query(params![permissions,uid,a.q.to_lowercase(),a.date,a.gps,1,0])?;
    if let Some(row)=first.next()? {total=row.get(10)?;}
 }
 sharing::indicators(&tx,uid,&mut rows)?;
 let more=total>a.offset.saturating_add(limit);
 let pending:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM media_pending JOIN files ON file=id WHERE owner=?)",[uid],|r|r.get(0))?;
 Ok(json!({"items":rows,"more":more,"pending":pending,"total":total}))
 }).await?;
    Ok(Json(result).into_response())
}
pub async fn metadata(app: &App, uid: i64, a: Args, full: bool) -> Result<Response> {
    let root = app.store.root.clone();
    let (file, target, sub) = app
        .store
        .read(move |db| {
            let tx = db.unchecked_transaction()?;
            let (owner, path) = sharing::media_target(&tx, uid, a.grant, &a.path)?;
            ensure!(mime(&path).starts_with("image/"), "invalid type");
            let p = fs::file(&root.join("files").join(owner.to_string()), &path)?;
            ensure!(p.metadata()?.is_file(), "invalid type");
            Ok((std::fs::File::open(p)?, (owner, path), a.path))
        })
        .await?;
    let m = tokio::task::spawn_blocking(move || cloud_media::details(file)).await??;
    // A grant can be revoked while a cold archive read is in flight.
    if a.grant != 0 {
        app.store
            .read(move |db| {
                let tx = db.unchecked_transaction()?;
                ensure!(
                    sharing::media_target(&tx, uid, a.grant, &sub)? == target,
                    "forbidden"
                );
                Ok(())
            })
            .await?;
    }
    let body = if full {
        json!({"captured_at":m.captured_at,"offset":m.offset,"camera":m.camera,"lens":m.lens,
               "gps":m.coordinates.map(|(lat,lon)|json!({"lat":lat,"lon":lon,"place":m.place}))})
    } else {
        json!({"captured_at":m.captured_at})
    };
    Ok(Json(body).into_response())
}

struct Source {
    id: i64,
    version: (i64, i64, i64),
    kind: String,
    file: std::fs::File,
    cached: Option<Vec<u8>>,
}
async fn source(app: &App, uid: i64, a: &Args) -> Result<Source> {
    let root = app.store.root.clone();
    let (grant, sub) = (a.grant, a.path.clone());
    app.store
        .read(move |db| {
            let c = db.unchecked_transaction()?;
            let (owner, path) = sharing::media_target(&c, uid, grant, &sub)?;
            let p = fs::file(&root.join("files").join(owner.to_string()), &path)?;
            ensure!(p.is_file());
            let file = std::fs::File::open(p)?;
            let m = file.metadata()?;
            let version = (
                m.mtime() * 1000000000 + m.mtime_nsec(),
                m.len() as i64,
                m.ino() as i64,
            );
            let (id, kind, cached) = c.query_row(
                "SELECT id,mime,thumb FROM files JOIN media ON file=id
             WHERE owner=? AND path=? AND mtime=? AND size=? AND inode=?",
                params![owner, path, version.0, version.1, version.2],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?;
            Ok(Source {
                id,
                kind,
                file,
                cached,
                version,
            })
        })
        .await
}
pub async fn render(
    app: &App,
    uid: i64,
    a: Args,
    conversion: Option<Request>,
    permit: tokio::sync::OwnedSemaphorePermit,
) -> Result<Response> {
    let _admission = if conversion.is_none() {
        Some(
            app.preview
                .requests
                .try_acquire()
                .map_err(|_| anyhow::anyhow!("queue full"))?,
        )
    } else {
        None
    };
    let Source {
        id,
        version,
        kind,
        file,
        cached,
    } = source(app, uid, &a).await?;
    // Cold derivatives may outlive a grant or replacement of its target.
    let check = || async {
        if a.grant != 0 {
            let current = source(app, uid, &a).await?;
            ensure!(current.id == id && current.version == version, "forbidden");
        }
        Ok::<_, anyhow::Error>(())
    };
    let render_video = async |file, poster| {
        let work = app.video.run(app, file, &kind, poster);
        tokio::pin!(work);
        loop {
            tokio::select! {
                result = &mut work => {
                    let output = result?;
                    if !poster {check().await?;}
                    return Ok::<_,anyhow::Error>(output);
                }
                _ = tokio::time::sleep(Duration::from_secs(1)), if a.grant != 0 => check().await?,
            }
        }
    };
    if let Some(req) = conversion {
        let result = render_video(file, false).await?;
        let mut r = tower_http::services::ServeFile::new(result.path())
            .try_call(req)
            .await?
            .map(Body::new);
        r.headers_mut()
            .insert(header::CONTENT_TYPE, "video/mp4".parse()?);
        r.headers_mut()
            .insert(header::CACHE_CONTROL, "private, no-store".parse()?);
        return Ok(hold(r, permit));
    }
    let cached = cached
        .map(axum::body::Bytes::from)
        .or_else(|| app.thumbs.get((id, version)));
    let hit = cached.is_some();
    let bytes = if let Some(data) = cached {
        data
    } else {
        let data = if matches!(kind.as_str(), "image/heic" | "image/heif" | "image/x-raw") {
            app.camera.render(app, file, &kind).await?
        } else if kind.starts_with("video/") {
            let mut out = render_video(file, true).await?.reopen()?;
            let mut jpg = Vec::new();
            std::io::Read::read_to_end(&mut out, &mut jpg)?;
            jpg
        } else {
            // Reading a cold archive file must not monopolize a CPU slot.
            let handlers = app.handlers.clone();
            let input = if version.1 <= 16 * 1024 * 1024 && handlers.can_prefetch(&kind) {
                let buffer = tokio::time::timeout(
                    Duration::from_secs(2),
                    app.preview.acquire(preview::Slot::Buffer),
                )
                .await
                .map_err(|_| anyhow::anyhow!("queue full"))?;
                let start = Instant::now();
                let loaded = tokio::task::spawn_blocking(move || -> std::io::Result<_> {
                    let mut data = vec![0; version.1 as usize];
                    let mut file = file;
                    std::io::Read::read_exact(&mut file, &mut data)?;
                    Ok((buffer, data))
                })
                .await??;
                let elapsed = start.elapsed();
                app.preview.read(elapsed);
                app.metrics.thumb_read(elapsed);
                Ok(loaded)
            } else {
                Err(file)
            };
            let slot = tokio::time::timeout(Duration::from_secs(2), async {
                let worker = app.preview.acquire(preview::Slot::Decode).await;
                app.cpu
                    .clone()
                    .acquire_owned()
                    .await
                    .map(|cpu| (worker, cpu))
            })
            .await
            .map_err(|_| anyhow::anyhow!("queue full"))??;
            let metrics = app.metrics.clone();
            tokio::task::spawn_blocking(move || {
                let _slot = slot;
                let start = Instant::now();
                let result = match input {
                    Ok((_buffer, bytes)) => handlers.render_bytes(&bytes, 480),
                    Err(file) => handlers.render(&kind, file, 480),
                };
                metrics.thumb_decode(start.elapsed());
                result
            })
            .await??
        };
        check().await?;
        let data = axum::body::Bytes::from(data);
        app.thumbs.insert((id, version), data.clone());
        data
    };
    Ok((
        [
            ("content-type", "image/jpeg"),
            ("x-thumbnail-cache", if hit { "hit" } else { "miss" }),
        ],
        bytes,
    )
        .into_response())
}

// Small multiplexed streams keep the browser's connection pool available for navigation.
// Frames: request index (u8), status (u16 BE), byte length (u32 BE), optional JPEG.
pub async fn batch(app: &App, uid: i64, req: Request) -> Result<Response> {
    let body = axum::body::to_bytes(req.into_body(), 128 * 1024).await?;
    let mut items: Vec<Args> = serde_json::from_slice(&body)?;
    ensure!((1..=4).contains(&items.len()));
    for item in &mut items {
        item.path = clean(&item.path)?;
    }
    let app = app.clone();
    let stream = futures_util::stream::iter(items.into_iter().enumerate())
        .map(move |(n, item)| {
            let app = app.clone();
            async move {
                let result = async {
                    let permit = app
                        .io
                        .clone()
                        .try_acquire_owned()
                        .map_err(|_| anyhow::anyhow!("queue full"))?;
                    let res = render(&app, uid, item, None, permit).await?;
                    Ok::<_, anyhow::Error>(
                        axum::body::to_bytes(res.into_body(), 2 * 1024 * 1024).await?,
                    )
                }
                .await;
                let (code, data): (u16, _) = match result {
                    Ok(bytes) => (200, bytes),
                    Err(e) => {
                        let code = match e.to_string().as_str() {
                            "queue full" => 503,
                            "forbidden" => 403,
                            "invalid type" => 415,
                            "too large" => 413,
                            "Query returned no rows" => 404,
                            _ => 400,
                        };
                        (code, axum::body::Bytes::new())
                    }
                };
                let mut frame = Vec::with_capacity(data.len() + 7);
                frame.push(n as u8);
                frame.extend_from_slice(&code.to_be_bytes());
                frame.extend_from_slice(&(data.len() as u32).to_be_bytes());
                frame.extend_from_slice(&data);
                Ok::<_, std::convert::Infallible>(frame)
            }
        })
        .buffer_unordered(4);
    Ok((
        [
            (header::CONTENT_TYPE, "application/octet-stream"),
            (header::HeaderName::from_static("x-accel-buffering"), "no"),
        ],
        Body::from_stream(stream),
    )
        .into_response())
}
