use super::*;
use std::os::unix::fs::MetadataExt;
use std::time::Duration;
use tokio::process::Command;

pub async fn list(app: &App, uid: i64, a: Args) -> Result<Response> {
    let root = app.store.root.clone();
    let result=app.store.read(move|db|{
 let tx=db.unchecked_transaction()?;
 let permissions=sharing::media_scopes(&tx,uid,&root)?.to_string();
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
 let rows=stmt.query_map(params![permissions,uid,a.q.to_lowercase(),a.date,a.gps,limit,a.offset],|r|{
 total=r.get(10)?;
 let full:String=r.get(11)?;
 Ok(json!({"id":r.get::<_,i64>(0)?,"name":full.rsplit('/').next(),"path":r.get::<_,String>(1)?,"size":r.get::<_,u64>(2)?,"modified":r.get::<_,i64>(3)?/1000000,"grant":r.get::<_,i64>(4)?,"mime":r.get::<_,String>(5)?,"date":r.get::<_,Option<String>>(6)?,"lat":r.get::<_,Option<f64>>(7)?,"lon":r.get::<_,Option<f64>>(8)?,"place":r.get::<_,Option<String>>(9)?,"dir":false}))
 })?.collect::<rusqlite::Result<Vec<_>>>()?;
 if rows.is_empty() && a.offset>0 {
    let mut first=stmt.query(params![permissions,uid,a.q.to_lowercase(),a.date,a.gps,1,0])?;
    if let Some(row)=first.next()? {total=row.get(10)?;}
 }
 let more=total>a.offset.saturating_add(limit);
 let pending:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM media_pending JOIN files ON file=id WHERE owner=?)",[uid],|r|r.get(0))?;
 Ok(json!({"items":rows,"more":more,"pending":pending,"total":total}))
 }).await?;
    Ok(Json(result).into_response())
}
struct Source {
    id: i64,
    version: (i64, i64, i64),
    kind: String,
    file: std::fs::File,
    cached: Option<Vec<u8>>,
}
async fn source(app: &App, uid: i64, a: Args) -> Result<Source> {
    let root = app.store.root.clone();
    app.store
        .read(move |db| {
            let c = db.unchecked_transaction()?;
            let (owner, path) = sharing::media_target(&c, uid, a.grant, &a.path)?;
            if a.grant != 0 {
                ensure!(!fs::external(&root, owner, &path), "forbidden");
            }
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
async fn video(app: &App, file: std::fs::File, mime: &str, poster: bool) -> Result<std::fs::File> {
    let _slot = app
        .video
        .clone()
        .try_acquire_owned()
        .map_err(|_| anyhow::anyhow!("queue full"))?;
    let format = match mime {
        "video/mp4" | "video/quicktime" => "mov",
        "video/webm" => "matroska",
        "video/ogg" => "ogg",
        _ => anyhow::bail!("unsupported video"),
    };
    let path = tempfile::NamedTempFile::new_in(app.store.root.join("tmp"))?;
    let program = std::env::var_os("CLOUD_FFMPEG").unwrap_or_else(|| "ffmpeg".into());
    let mut cmd = Command::new(program);
    cmd.kill_on_drop(true)
        .stdin(file)
        .stderr(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .args([
            "-nostdin",
            "-y",
            "-v",
            "error",
            "-max_alloc",
            "134217728",
            "-protocol_whitelist",
            "file",
            "-threads",
            "1",
            "-filter_threads",
            "1",
            "-f",
            format,
            "-i",
            "/dev/stdin",
            "-map",
            "0:v:0",
            "-map_metadata",
            "-1",
            "-threads",
            "1",
        ]);
    if poster {
        cmd.args([
            "-frames:v",
            "1",
            "-vf",
            "scale=480:480:force_original_aspect_ratio=decrease",
            "-f",
            "mjpeg",
        ]);
    } else {
        cmd.args([
            "-map",
            "0:a:0?",
            "-vf",
            "scale=1280:720:force_original_aspect_ratio=decrease:force_divisible_by=2",
            "-c:v",
            "libx264",
            "-preset",
            "veryfast",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "-movflags",
            "+faststart",
            "-fs",
            "2147483648",
            "-f",
            "mp4",
        ]);
    }
    let status = tokio::time::timeout(
        Duration::from_secs(if poster { 20 } else { 600 }),
        cmd.arg(path.path()).status(),
    )
    .await??;
    ensure!(
        status.success() && path.as_file().metadata()?.len() > 0,
        "transcode failed"
    );
    Ok(path.reopen()?)
}
pub async fn render(
    app: &App,
    uid: i64,
    a: Args,
    poster: bool,
    permit: tokio::sync::OwnedSemaphorePermit,
) -> Result<Response> {
    let Source {
        id,
        version,
        kind,
        file,
        cached,
    } = source(app, uid, a).await?;
    if !poster {
        let result = video(app, file, &kind, false).await?;
        let len = result.metadata()?.len();
        let mut r = Body::from_stream(tokio_util::io::ReaderStream::new(
            tokio::fs::File::from_std(result),
        ))
        .into_response();
        r.headers_mut()
            .insert(header::CONTENT_TYPE, "video/mp4".parse()?);
        r.headers_mut().insert(header::CONTENT_LENGTH, len.into());
        return Ok(hold(r, permit));
    }
    let cached = cached
        .map(axum::body::Bytes::from)
        .or_else(|| app.thumbs.get((id, version)));
    let hit = cached.is_some();
    let bytes = if let Some(data) = cached {
        data
    } else {
        let data = if kind.starts_with("video/") {
            let mut out = video(app, file, &kind, true).await?;
            let mut jpg = Vec::new();
            std::io::Read::read_to_end(&mut out, &mut jpg)?;
            jpg
        } else {
            // Reading a cold archive file must not monopolize a CPU slot.
            let handlers = app.handlers.clone();
            let input = if version.1 <= 16 * 1024 * 1024 && handlers.can_prefetch(&kind) {
                let buffer = app.prefetch.clone().acquire_owned().await?;
                let start = Instant::now();
                let loaded = tokio::task::spawn_blocking(move || -> std::io::Result<_> {
                    let mut data = vec![0; version.1 as usize];
                    let mut file = file;
                    std::io::Read::read_exact(&mut file, &mut data)?;
                    Ok((buffer, data))
                })
                .await??;
                app.metrics.thumb_read(start.elapsed());
                Ok(loaded)
            } else {
                Err(file)
            };
            let slot =
                tokio::time::timeout(Duration::from_secs(2), app.cpu.clone().acquire_owned())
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
                    let res = render(&app, uid, item, true, permit).await?;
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
