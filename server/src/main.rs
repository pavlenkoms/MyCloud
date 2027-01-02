use anyhow::{ensure, Result};
use argon2::{password_hash::SaltString, Argon2, PasswordHash, PasswordHasher, PasswordVerifier};
use axum::{
    body::Body,
    extract::{DefaultBodyLimit, FromRequest, Multipart, Query, Request, State},
    http::{header, StatusCode},
    response::{Html, IntoResponse, Response},
    routing::{any, get},
    Json, Router,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use cloud_core::{clean, join, mime, now, resolve, Config};
use cloud_storage::{
    fs::{self, Op},
    params, rusqlite, Store, UserRepo,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    io::Write,
    os::unix::fs::OpenOptionsExt,
    sync::{Arc, Mutex},
    time::Instant,
};
use tokio::{io::AsyncWriteExt, sync::Semaphore};
use uuid::Uuid;
mod admin;
mod auth;
mod backup_settings;
mod camera;
mod changes;
mod dav;
mod duplicates;
mod external;
mod metrics;
mod photos;
mod plugins;
mod preview;
mod resume;
mod security;
mod sharing;
mod thumb_cache;
mod tls;
mod uploads;
mod video;
#[derive(Clone)]
struct App {
    https: bool,
    uploads: uploads::Uploads,
    thumbs: thumb_cache::Cache,
    preview: Arc<preview::Control>,
    metrics: Arc<metrics::Metrics>,
    plugins: Arc<plugins::Registry>,
    index: cloud_indexer::Monitor,
    duplicates: Arc<duplicates::Scans>,
    camera: Arc<camera::Camera>,
    video: Arc<video::Playback>,
    handlers: Arc<cloud_media::Registry>,
    providers: Arc<external::Providers>,
    store: Store,
    cfg: Config,
    password_gate: Arc<tokio::sync::RwLock<()>>,
    sessions: Arc<Mutex<HashMap<String, auth::Session>>>,
    cpu: Arc<Semaphore>,
    io: Arc<Semaphore>,
}
fn initial(root: &std::path::Path) -> Result<String> {
    let pass = match std::env::var("CLOUD_PASSWORD") {
        Ok(p) => p,
        Err(_) => {
            let p = Uuid::new_v4().simple().to_string();
            let path = root.join("initial-password");
            let mut f = std::fs::OpenOptions::new()
                .create_new(true)
                .write(true)
                .mode(0o600)
                .open(&path)?;
            writeln!(f, "{p}")?;
            tracing::info!(?path, "admin password generated");
            p
        }
    };
    ensure!(pass.len() >= 12, "CLOUD_PASSWORD: minimum 12 bytes");
    let salt = SaltString::encode_b64(Uuid::new_v4().as_bytes())?;
    Ok(Argon2::default()
        .hash_password(pass.as_bytes(), &salt)?
        .to_string())
}
fn main() -> Result<()> {
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("camera-preview")) {
        return camera::worker();
    }
    run()
}
#[tokio::main]
async fn run() -> Result<()> {
    if std::env::args().nth(1).as_deref() == Some("retention-preview") {
        let args = std::env::args().collect::<Vec<_>>();
        ensure!(
            args.len() == 4,
            "usage: cloud-server retention-preview DIR KEEP"
        );
        println!(
            "{}",
            cloud_storage::incremental::preview(std::path::Path::new(&args[2]), args[3].parse()?)?
        );
        return Ok(());
    }
    if std::env::args().nth(1).as_deref() == Some("check-consistency") {
        let args = std::env::args_os()
            .skip(2)
            .map(std::path::PathBuf::from)
            .collect::<Vec<_>>();
        ensure!(
            (1..=2).contains(&args.len()),
            "usage: cloud-server check-consistency DATA [PRIOR.json]"
        );
        let report = cloud_storage::consistency::check(&args[0], args.get(1).map(|p| p.as_path()))
            .map_err(|error| error.context("audit incomplete: preserve originals, database and WAL. Verify a separate backup before recovery"))?;
        println!("{}", serde_json::to_string(&report)?);
        if report.findings != 0 {
            std::process::exit(2);
        }
        return Ok(());
    }
    let cfg = Config::load()?;
    #[cfg(feature = "profile-tokio")]
    console_subscriber::ConsoleLayer::builder()
        .server_addr(([127, 0, 0, 1], 6669))
        .init();
    #[cfg(not(feature = "profile-tokio"))]
    {
        let log = tracing_subscriber::fmt()
            .with_max_level(cfg.log_level.parse::<tracing::Level>()?)
            .with_ansi(false);
        if cfg.log_target == "stderr" {
            log.with_writer(std::io::stderr).init()
        } else {
            log.with_writer(std::sync::Mutex::new(
                std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(&cfg.log_target)?,
            ))
            .init()
        }
    }
    if let Some(target) = std::env::args().nth(1) {
        ensure!(
            std::env::args().len() == 3 || (target=="backup-incremental" && std::env::args().len()==4) || (target == "restore-archive" && std::env::args().len()>3),
            "usage: cloud-server backup DEST | backup-incremental DEST [BASE] | verify-backup SNAPSHOT | check-archive DATA | review-archive WORK | restore-archive WORK [SHARE_ID ...]"
        );
        let dest = std::env::args()
            .nth(2)
            .ok_or_else(|| anyhow::anyhow!("missing DEST"))?;
        let path = std::env::current_dir()?.join(dest);
        match target.as_str() {
            "backup-incremental" => {
                let cwd = std::env::current_dir()?;
                let base = std::env::args_os().nth(3).map(|p| cwd.join(p));
                fs::incremental_snapshot(&cfg.data, &path, base.as_deref())?;
            }
            "backup" => fs::snapshot(&cfg.data, &path)?,
            "check-archive" => cloud_storage::archive_recovery::check_mount(&path)?,
            "review-archive" => cloud_storage::archive_recovery::recover(&path, None)?,
            "restore-archive" => {
                let ids = std::env::args()
                    .skip(3)
                    .map(|id| id.parse::<i64>())
                    .collect::<Result<Vec<_>, _>>()?;
                cloud_storage::archive_recovery::recover(&path, Some(&ids))?;
            }
            "verify-backup" => {
                cloud_storage::backup::verify(&path)?;
                println!("Snapshot checksum, SQLite integrity and foreign keys OK");
            }
            _ => anyhow::bail!("unknown command"),
        }
        return Ok(());
    }
    let tls = tls::configured()?;
    let store = Store::open(&cfg.data)?;
    let root = store.root.clone();
    store
        .enqueue(move |c| {
            std::fs::create_dir_all(root.join("files/1"))?;
            if c.user_name(1)?.is_none() {
                let h = initial(&root)?;
                c.add_user("admin", &h)?;
                c.execute("UPDATE users SET role='admin' WHERE id=1", [])?;
            }
            ensure!(c.user_name(1)?.as_deref() == Some("admin"));
            Ok(())
        })
        .await?;
    resume::start(&store).await?;
    let preview = preview::Control::new(&cfg);
    let thumbs = thumb_cache::Cache::start(
        store.clone(),
        preview.batch(),
        cfg.thumbnail_cache_mb as u64 * 1024 * 1024,
    )
    .await?;
    let listener = tokio::net::TcpListener::bind(&cfg.listen).await?;
    tracing::info!(address=%listener.local_addr()?,"MyCloud");
    let budget = cloud_indexer::start_with_budget(store.clone(), cfg.clone());
    let camera = Arc::new(camera::Camera::default());
    let probe = camera.clone();
    tokio::spawn(async move {
        probe.probe().await;
    });
    let video = video::Playback::start(cfg.video_workers);
    let app = App {
        https: tls.is_some(),
        camera,
        plugins: Arc::new(plugins::Registry::start(&store)?),
        uploads: uploads::Uploads::start(store.clone()),
        thumbs,
        preview,
        index: budget.report.clone(),
        duplicates: duplicates::Scans::new(budget),
        metrics: Default::default(),
        video,
        handlers: Arc::new(cloud_media::Registry::default()),
        providers: Arc::new(external::providers()?),
        store,
        cfg: cfg.clone(),
        password_gate: Default::default(),
        sessions: Default::default(),
        io: Arc::new(Semaphore::new(cfg.io)),
        cpu: Arc::new(Semaphore::new(cfg.cpu)),
    };
    metrics::Metrics::start(app.clone());
    let router = Router::new()
        .route(
            "/",
            get(|| async { Html(include_str!("../../web/index.html")) }),
        )
        .route(
            "/camera-upload.js",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/javascript")],
                    include_str!("../../web/camera-upload.js"),
                )
            }),
        )
        .route(
            "/app.js",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/javascript")],
                    include_str!("../../web/app.js"),
                )
            }),
        )
        .route(
            "/plugins/selection-size.js",
            get(|| async {
                (
                    [
                        (header::CONTENT_TYPE, "text/javascript"),
                        (
                            header::CONTENT_SECURITY_POLICY,
                            "default-src 'none'; connect-src 'none'",
                        ),
                    ],
                    include_str!("../../web/selection-size.js"),
                )
            }),
        )
        .route(
            "/land.svg",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "image/svg+xml")],
                    include_str!("../../web/land.svg"),
                )
            }),
        )
        .route(
            "/style.css",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/css")],
                    include_str!("../../web/style.css"),
                )
            }),
        )
        .fallback(any(handle))
        .layer(DefaultBodyLimit::disable())
        .layer(axum::middleware::from_fn_with_state(
            auth::Attempts::default(),
            auth::throttle,
        ))
        .with_state(app);
    if let Some(tls) = tls {
        use axum::serve::ListenerExt;
        let listener = tls::Https::new(listener, tls).tap_io(|_| {});
        let router = router.layer(axum::middleware::from_fn(tls::secure_cookies));
        axum::serve(
            listener,
            router.into_make_service_with_connect_info::<std::net::SocketAddr>(),
        )
        .with_graceful_shutdown(shutdown())
        .await?;
    } else {
        axum::serve(
            listener,
            router.into_make_service_with_connect_info::<std::net::SocketAddr>(),
        )
        .with_graceful_shutdown(shutdown())
        .await?;
    }
    Ok(())
}
async fn shutdown() {
    let mut term =
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).expect("SIGTERM");
    tokio::select! { _=term.recv()=>{},_=tokio::signal::ctrl_c()=>{} }
}
#[derive(Default, Deserialize, Debug)]
#[serde(default)]
struct Args {
    date: String,
    gps: bool,
    code: String,
    state: String,
    grant: i64,
    path: String,
    to: String,
    view: String,
    q: String,
    tag: String,
    kind: String,
    sort: String,
    desc: bool,
    offset: usize,
    limit: usize,
    min: u64,
    max: Option<u64>,
    since: i64,
    cursor: String,
    id: i64,
    zip: bool,
    download: bool,
}
fn error(code: u16, msg: &str) -> Response {
    (
        StatusCode::from_u16(code).unwrap(),
        Json(json!({"error":msg})),
    )
        .into_response()
}
fn busy() -> Response {
    let mut r = error(503, "Сервер занят");
    r.headers_mut()
        .insert(header::RETRY_AFTER, "2".parse().unwrap());
    r
}
fn hdr<'a>(req: &'a Request, k: &str) -> &'a str {
    req.headers()
        .get(k)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
}
async fn handle(State(app): State<App>, Query(a): Query<Args>, req: Request) -> Response {
    let start = Instant::now();
    let route = req.uri().path().to_owned();
    let mut r = match serve(&app, a, req).await {
        Ok(r) => r,
        Err(e) => {
            tracing::warn!(%e,"request failed");
            match e.to_string().as_str() {
                "forbidden" => error(403, "Доступ запрещён"),
                "quota exceeded" => error(
                    507,
                    "Превышена квота владельца. Освободите место или увеличьте лимит",
                ),
                "too large" => error(413, "Превышен размер файла"),
                "invalid type" => error(415, "Недопустимый формат"),
                "queue full" => busy(),
                "read-only archive" => error(403, "Архив доступен только для чтения"),
                "staging full" => error(507, "Недостаточно места для загрузки"),
                "revision conflict" => error(412, "Файл изменился. Обновите список"),
                "upload conflict" => error(409, "Проверьте смещение и состояние файла"),
                "digest mismatch" => error(422, "Контрольная сумма не совпадает"),
                "exists" => error(409, "Имя занято"),
                "Query returned no rows" => error(404, "Не найдено"),
                _ => match e.downcast_ref::<std::io::Error>().map(|v| v.kind()) {
                    Some(std::io::ErrorKind::NotFound) => error(404, "Не найдено"),
                    Some(std::io::ErrorKind::AlreadyExists) => error(409, "Имя занято"),
                    _ => error(400, "Проверьте путь и параметры операции"),
                },
            }
        }
    };
    let elapsed = start.elapsed();
    let slow = elapsed.as_millis() >= app.cfg.slow_ms as u128;
    app.metrics.record(elapsed, r.status().as_u16(), slow);
    if slow {
        let route = if route.starts_with("/s/") || route.starts_with("/request/") {
            "/s/[redacted]"
        } else {
            &route
        };
        tracing::warn!(%route,elapsed_ms=start.elapsed().as_millis(),"slow request")
    }
    r.headers_mut()
        .insert("x-content-type-options", "nosniff".parse().unwrap());
    r.headers_mut()
        .insert("cache-control", "private, no-store".parse().unwrap());
    r
}
async fn serve(app: &App, mut a: Args, req: Request) -> Result<Response> {
    let route = req.uri().path().to_owned();
    let method = req.method().to_string();
    let dav = route.starts_with("/remote.php/dav/files/");
    if route.starts_with("/s/") || route.starts_with("/request/") {
        return sharing::public(app, a, req).await;
    }
    if !dav && !route.starts_with("/api/") {
        return Ok(error(404, "Не найдено"));
    }
    if let Some(origin) = req.headers().get("origin") {
        let o = origin.to_str()?;
        let host = hdr(&req, "host");
        if o != format!("https://{host}") && o != format!("http://{host}") {
            return Ok(error(403, "Origin"));
        }
    }
    if !matches!(
        method.as_str(),
        "GET" | "HEAD" | "OPTIONS" | "PROPFIND" | "REPORT"
    ) && hdr(&req, "x-cloud") != "1"
        && !(dav && hdr(&req, "origin").is_empty())
    {
        return Ok(error(403, "CSRF"));
    }
    match (method.as_str(), route.as_str()) {
        ("POST", "/api/reset") => return security::reset(app, req).await,
        ("GET", "/api/providers") => return Ok(external::options(app)),
        ("GET", "/api/oauth/start") => return external::start(app),
        ("GET", "/api/oauth/callback") => {
            return external::callback(app, a, hdr(&req, "cookie").into()).await
        }
        ("POST", "/api/ldap") => {
            return external::directory(
                app,
                hdr(&req, "authorization").into(),
                hdr(&req, "x-totp").into(),
            )
            .await
        }
        _ => {}
    }
    let token = hdr(&req, "cookie")
        .split(';')
        .find_map(|v| v.trim().strip_prefix("session="))
        .unwrap_or("");
    let login = route == "/api/login" && method == "POST";
    let _login_guard = if login {
        Some(app.password_gate.read().await)
    } else {
        None
    };
    let sess = if login || req.headers().contains_key(header::AUTHORIZATION) {
        None
    } else {
        auth::session(app, token)
    };
    let who = if let Some(ref session) = sess {
        if !matches!(
            method.as_str(),
            "GET" | "HEAD" | "PROPFIND" | "OPTIONS" | "REPORT"
        ) && hdr(&req, "x-csrf-token") != session.csrf
        {
            if admin::protected(&route) {
                admin::record(app, session.who.name.clone(), &route, &method, "denied").await?;
            }
            return Ok(error(403, "CSRF"));
        }
        session.who.clone()
    } else {
        let Some(user) = auth::authenticate(
            app,
            hdr(&req, "authorization").into(),
            hdr(&req, "x-totp").into(),
            dav,
            if login && app.https {
                security::cookie(&req)
            } else {
                None
            },
        )
        .await?
        else {
            let mut r = error(401, "Проверьте логин, пароль и код");
            if dav {
                r.headers_mut()
                    .insert(header::WWW_AUTHENTICATE, "Basic realm=\"MyCloud\"".parse()?);
            }
            return Ok(r);
        };
        user
    };
    // A cookie can change in another tab between a create conflict and a content read.
    if req.headers().contains_key("x-camera-uid")
        && !sess.as_ref().is_some_and(|s| {
            hdr(&req, "x-camera-uid") == s.who.uid.to_string()
                && hdr(&req, "x-csrf-token") == s.csrf
        })
    {
        return Ok(error(403, "Войдите заново"));
    }
    if login {
        return auth::login(app, who);
    }
    if route == "/api/quota" && method == "GET" && a.id == 0 {
        return admin::usage(app, who.uid).await;
    }
    if admin::protected(&route) {
        if let Some(session) = sess {
            return admin::handle(app, session, req, &a).await;
        }
        // Monitoring clients use freshly authenticated HTTP Basic credentials.
        if route == "/api/metrics" && method == "GET" && who.admin {
            return Ok(Json(app.metrics.snapshot(app)).into_response());
        }
        admin::record(app, who.name, &route, &method, "denied").await?;
        return Ok(error(403, "Недостаточно прав"));
    }
    if matches!(route.as_str(), "/api/recovery" | "/api/devices") {
        let Some(session) = sess else {
            return Ok(error(403, "Требуется сессия"));
        };
        return security::manage(app, token.to_owned(), session, req, a.id).await;
    }
    if matches!(
        route.as_str(),
        "/api/password" | "/api/session" | "/api/tokens" | "/api/logout"
    ) || route.starts_with("/api/totp")
    {
        let Some(mut session) = sess else {
            return Ok(error(403, "Требуется сессия"));
        };
        if route == "/api/session" {
            session.who.admin = admin::current(app, &session.who).await?;
        }
        return auth::account(app, token.to_owned(), session, req, a.id).await;
    }
    let uid = who.uid;
    let dav_root = format!("/remote.php/dav/files/{}/", who.name);
    if dav && !route.starts_with(&dav_root) {
        return Ok(error(403, "Недостаточно прав"));
    }
    if method == "POST" && route == "/api/thumbs" {
        return photos::batch(app, uid, req).await;
    }
    let Ok(permit) = app.io.clone().try_acquire_owned() else {
        return Ok(busy());
    };
    if dav {
        a.path = dav::path(&route, &dav_root)?
    }
    a.path = clean(&a.path)?;
    if route == "/api/uploads" || route == "/api/uploads/complete" {
        return resume::handle(app, uid, token.to_owned(), sess.is_some(), req, a).await;
    }
    if method == "GET" && route == "/api/changes" {
        return changes::page(app, uid, a).await;
    }
    if route == "/api/duplicates" {
        return duplicates::handle(app, uid, &method, a.offset).await;
    }
    if method == "GET" && matches!(route.as_str(), "/api/capture" | "/api/metadata") {
        return photos::metadata(app, uid, a, route == "/api/metadata").await;
    }
    if method == "GET" && route == "/api/photos" {
        return photos::list(app, uid, a).await;
    }
    if method == "GET" && matches!(route.as_str(), "/api/thumb" | "/api/transcode") {
        return photos::render(
            app,
            uid,
            a,
            (route == "/api/transcode").then_some(req),
            permit,
        )
        .await;
    }
    if route == "/api/grants" || route == "/api/received" && method == "GET" {
        return sharing::grants(app, &who, a, req).await;
    }
    if a.grant != 0 {
        return sharing::scoped(app, uid, a, req, permit).await;
    }
    if route == "/api/sync/file" {
        return changes::sync_file(app, uid, a.path, req).await;
    }
    if route == "/api/shares" {
        return sharing::manage(app, &who, a, &method).await;
    }
    if route == "/api/share" && matches!(method.as_str(), "GET" | "POST" | "DELETE") {
        return sharing::links(app, &who, a.path, req).await;
    }
    let base = app.store.root.join("files").join(uid.to_string());
    let readonly = fs::external(&app.store.root, uid, &a.path);
    if readonly
        && !matches!(
            method.as_str(),
            "GET" | "HEAD" | "PROPFIND" | "REPORT" | "OPTIONS"
        )
    {
        return Ok(error(403, "Архив доступен только для чтения"));
    }
    let p = resolve(&base, &a.path)?;
    let s = &app.store;
    if dav && matches!(method.as_str(), "OPTIONS" | "PROPFIND" | "REPORT") {
        return dav::props(s, &a, &method, hdr(&req, "depth"), uid, &dav_root).await;
    }
    if method == "GET" && route == "/api/files" {
        let mut page = s
            .read(move |db| {
                let tx = db.unchecked_transaction()?;
                let mut page = listing(&tx, &a, uid)?;
                if a.view != "trash" {
                    sharing::indicators(&tx, uid, page["items"].as_array_mut().unwrap())?;
                }
                Ok(page)
            })
            .await?;
        page["readonly"] = json!(readonly);
        if let Some(items) = page["items"].as_array_mut() {
            for item in items {
                item["readonly"] = json!(fs::external(
                    &s.root,
                    uid,
                    item["path"].as_str().unwrap_or_default()
                ));
            }
        }
        return Ok(Json(page).into_response());
    }
    if method == "GET" && route == "/api/versions" {
        return Ok(Json(
            s.read(move |db| {
                let mut q = db.prepare(
                    "SELECT id,created FROM file_versions WHERE file=? ORDER BY id DESC",
                )?;
                let rows = q
                    .query_map([fs::id(db, uid, &a.path)?], |r| {
                        Ok(json!({"id":r.get::<_,i64>(0)?,"created":r.get::<_,i64>(1)?}))
                    })?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                Ok(rows)
            })
            .await?,
        )
        .into_response());
    }
    if (dav || route == "/api/content") && matches!(method.as_str(), "GET" | "HEAD") && !a.zip {
        ensure!(p.is_file());
        let mut res = if app.cfg.x_accel && uid == 1 && !readonly {
            let dest = format!(
                "/_cloud/{}",
                a.path
                    .split('/')
                    .map(dav::encode)
                    .collect::<Vec<_>>()
                    .join("/")
            );
            ([("x-accel-redirect", dest)], Body::empty()).into_response()
        } else {
            tower_http::services::ServeFile::new(p)
                .try_call(req)
                .await?
                .map(Body::new)
        };
        res.headers_mut().insert(
            "content-security-policy",
            "sandbox; default-src 'none'; style-src 'unsafe-inline'".parse()?,
        );
        if a.download
            || !matches!(
                mime(&a.path).split('/').next(),
                Some("image" | "audio" | "video")
            ) && !matches!(mime(&a.path).as_str(), "application/pdf" | "text/plain")
        {
            res.headers_mut().insert(
                header::CONTENT_DISPOSITION,
                format!(
                    "attachment; filename*=UTF-8''{}",
                    dav::encode(a.path.rsplit('/').next().unwrap())
                )
                .parse()?,
            );
        }
        return Ok(hold(res, permit));
    }
    if (route == "/api/content" && a.zip && method == "GET")
        || (route == "/api/zip" && method == "POST")
    {
        let names: Vec<String> = if method == "GET" {
            vec![a.path]
        } else {
            serde_json::from_slice(&axum::body::to_bytes(req.into_body(), 1024 * 1024).await?)?
        };
        ensure!(!names.is_empty());
        // A whole external volume may be larger than the local staging disk.
        for name in &names {
            if fs::external(&s.root, uid, name) && resolve(&base, name)?.is_dir() {
                return Ok(error(403, "Для ZIP выберите отдельные файлы архива"));
            }
        }
        let Ok(cpu) = app.cpu.clone().try_acquire_owned() else {
            return Ok(busy());
        };
        let tmp = tempfile::tempfile_in(s.root.join("tmp"))?;
        let f = tokio::task::spawn_blocking(move || {
            let _cpu = cpu;
            fs::archive(&base, &names, tmp)
        })
        .await??;
        let len = f.metadata()?.len();
        let mut r = Body::from_stream(tokio_util::io::ReaderStream::new(
            tokio::fs::File::from_std(f),
        ))
        .into_response();
        r.headers_mut().insert(header::CONTENT_LENGTH, len.into());
        r.headers_mut()
            .insert(header::CONTENT_TYPE, "application/zip".parse()?);
        r.headers_mut().insert(
            header::CONTENT_DISPOSITION,
            "attachment; filename=MyCloud.zip".parse()?,
        );
        return Ok(hold(r, permit));
    }
    let existed = p.exists();
    let op = match (method.as_str(), if dav { "dav" } else { &route }) {
        ("POST", "/api/files") if hdr(&req, "content-type").starts_with("multipart/") => {
            let mut form = Multipart::from_request(req, &()).await?;
            let mut field = form
                .next_field()
                .await?
                .ok_or_else(|| anyhow::anyhow!("missing file"))?;
            let name = clean(field.file_name().unwrap_or(""))?;
            ensure!(!name.is_empty() && !name.contains('/'));
            a.path = join(&a.path, &name);
            let tmp = tempfile::NamedTempFile::new_in(s.root.join("tmp"))?;
            let mut out = tokio::fs::File::from_std(tmp.reopen()?);
            while let Some(bytes) = field.chunk().await? {
                out.write_all(&bytes).await?
            }
            out.flush().await?;
            drop(field);
            ensure!(form.next_field().await?.is_none());
            Op::Put(tmp)
        }
        ("POST", "/api/files") | ("MKCOL", "dav") => Op::Mkdir,
        ("PUT", "/api/files" | "dav") => {
            let tmp = tempfile::NamedTempFile::new_in(s.root.join("tmp"))?;
            let mut out = tokio::fs::File::from_std(tmp.reopen()?);
            let mut input = tokio_util::io::StreamReader::new(
                req.into_body()
                    .into_data_stream()
                    .map_err(std::io::Error::other),
            );
            tokio::io::copy(&mut input, &mut out).await?;
            out.flush().await?;
            if !dav && !existed {
                drop(out);
                app.uploads
                    .put(fs::Upload {
                        owner: uid,
                        path: a.path,
                        tmp,
                    })
                    .await?;
                return Ok(StatusCode::CREATED.into_response());
            }
            Op::Put(tmp)
        }
        ("DELETE", "/api/files" | "dav") => Op::Delete,
        ("POST", "/api/files/move") => Op::Move(a.to),
        ("POST", "/api/files/copy") => Op::Copy(a.to),
        ("COPY" | "MOVE", "dav") => {
            let dest = dav::path(
                hdr(&req, "destination").parse::<axum::http::Uri>()?.path(),
                &dav_root,
            )?;
            if method == "MOVE" {
                Op::Move(dest)
            } else {
                Op::Copy(dest)
            }
        }
        ("POST", "/api/restore") => Op::Restore(a.id),
        ("POST", "/api/versions") => Op::Version(a.id),
        ("PATCH", "/api/files") => {
            #[derive(Deserialize)]
            struct Mark {
                favorite: Option<bool>,
                tags: Option<Vec<String>>,
            }
            let m: Mark =
                serde_json::from_slice(&axum::body::to_bytes(req.into_body(), 65536).await?)?;
            Op::Mark(m.favorite, m.tags)
        }
        _ => return Ok(error(405, "Метод недоступен")),
    };
    let root = s.root.clone();
    s.enqueue(move |db| fs::mutate(db, &root, uid, &a.path, op))
        .await?;
    Ok(
        if method == "DELETE" || method == "PATCH" || method == "PUT" && existed {
            StatusCode::NO_CONTENT
        } else {
            StatusCode::CREATED
        }
        .into_response(),
    )
}
use futures_util::{StreamExt, TryStreamExt};
fn hold(r: Response, permit: tokio::sync::OwnedSemaphorePermit) -> Response {
    r.map(|body| {
        Body::from_stream(body.into_data_stream().map(move |v| {
            let _ = &permit;
            v
        }))
    })
}
fn listing(db: &cloud_storage::Connection, a: &Args, uid: i64) -> Result<Value> {
    let filter=match a.view.as_str(){
 "trash"=>"t.id IS NOT NULL","favorites"=>"v.file IS NOT NULL AND f.path NOT LIKE '/%'",
 "tags"=>"f.path NOT LIKE '/%' AND EXISTS(SELECT 1 FROM file_tags WHERE file=f.id)",
 "shared"=>"f.path NOT LIKE '/%' AND EXISTS(SELECT 1 FROM shares WHERE file=f.id AND (expires IS NULL OR expires>unixepoch()))",
 "all"=>"f.path NOT LIKE '/%'",
 ""=>"f.parent=?1 AND f.path NOT LIKE '/%'",
 _=>anyhow::bail!("unknown view")
 };
    // A grant exposes only the names in this directory. Filter before counting.
    let searchable = if a.grant == 0 {
        "coalesce(t.original,f.path)"
    } else {
        ensure!(a.tag.is_empty(), "forbidden");
        "substr(f.path,length(?1)+2)"
    };
    let order = match a.sort.as_str() {
        "size" => "size",
        "date" => "mtime",
        _ => "f.path COLLATE NOCASE",
    };
    let direction = if a.desc { "DESC" } else { "ASC" };
    let limit = if a.limit == 0 { 100 } else { a.limit.min(500) };
    // Count and page share the reader transaction. Keep joins out of the
    // folder sort and retain only the nearer end of the ordered result.
    let plain = a.view.is_empty()
        && a.q.is_empty()
        && a.min == 0
        && a.max.is_none()
        && a.since == 0
        && a.tag.is_empty()
        && a.kind.is_empty();
    let mut total = 0usize;
    let mut skip = a.offset;
    let mut take = limit;
    let mut reverse = false;
    let sql = if plain {
        let folder = include_str!("folder-filter.sql");
        total = db.query_row(
            &format!("SELECT count(*) FROM files f WHERE {folder}"),
            params![a.path, uid],
            |r| r.get(0),
        )?;
        take = limit.min(total.saturating_sub(skip));
        let tail = total.saturating_sub(skip.saturating_add(take));
        reverse = tail < skip;
        if reverse {
            skip = tail;
        }
        format!(
            include_str!("folder.sql"),
            folder = folder,
            total = total,
            directories = if reverse { "ASC" } else { "DESC" },
            order = order,
            direction = if a.desc != reverse { "DESC" } else { "ASC" },
            ties = if reverse { "DESC" } else { "ASC" }
        )
    } else {
        format!("SELECT coalesce(t.original,f.path),dir,size,mtime,v.file IS NOT NULL,t.id,
 (SELECT json_group_array(name) FROM file_tags JOIN tags ON tags.id=tag WHERE file=f.id),COUNT(*) OVER()
 FROM files f LEFT JOIN favorites v ON v.file=f.id AND v.uid=?10 LEFT JOIN trash t ON t.file=f.id
 WHERE f.owner=?10 AND {filter} AND instr(lower({searchable}),lower(?2))>0 AND size BETWEEN ?3 AND ?4 AND mtime/1000000000>=?5
 AND (?6='' OR EXISTS(SELECT 1 FROM file_tags JOIN tags ON tags.id=tag WHERE file=f.id AND name=?6))
 AND (?7='' OR (?7='folder' AND dir=1) OR (?7='file' AND dir=0) OR (dir=0 AND lower({searchable}) LIKE '%.'||lower(?7)))
 ORDER BY dir DESC,{order} {direction},f.id LIMIT ?8 OFFSET ?9")
    };
    let mut query = db.prepare(&sql)?;
    let max = a.max.unwrap_or(i64::MAX as u64);
    let bindings = if plain {
        params![a.path, uid, take, skip]
    } else {
        params![a.path, a.q, a.min, max, a.since, a.tag, a.kind, take, skip, uid]
    };
    let mut rows = query
        .query_map(bindings, |r| {
            total = r.get(7)?;
            let path: String = r.get(0)?;
            let tags: Value = serde_json::from_str(&r.get::<_, String>(6)?).unwrap_or_default();
            Ok(json!({
                "path":path, "name":path.rsplit('/').next(), "dir":r.get::<_,bool>(1)?,
                "size":r.get::<_,u64>(2)?, "modified":r.get::<_,i64>(3)?/1000000,
                "favorite":r.get::<_,bool>(4)?, "trash":r.get::<_,Option<i64>>(5)?,
                "tags":tags, "mime":mime(&path)
            }))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    if reverse {
        rows.reverse();
    }
    // A deletion can remove the last page between two requests.
    if !plain && rows.is_empty() && a.offset > 0 {
        let mut first = query.query(params![
            a.path,
            a.q,
            a.min,
            a.max.unwrap_or(i64::MAX as u64),
            a.since,
            a.tag,
            a.kind,
            1,
            0,
            uid
        ])?;
        if let Some(row) = first.next()? {
            total = row.get(7)?;
        }
    }
    Ok(json!({"items":rows,"more":total > a.offset.saturating_add(limit),"total":total}))
}
