use super::*;
use cloud_storage::OptionalExtension;
use jsonwebtoken::{
    decode, decode_header, encode, Algorithm, DecodingKey, EncodingKey, Header, Validation,
};
use totp_rs::{Secret, TOTP};

#[derive(Clone)]
pub struct Identity {
    pub uid: i64,
    pub name: String,
    pub admin: bool,
    pub totp: bool,
}
#[derive(Clone)]
pub struct Session {
    // Separate from the bearer cookie and CSRF secret. Safe to display to admins.
    pub public_id: String,
    pub created: u64,
    pub who: Identity,
    pub csrf: String,
    pub expires: u64,
    pending: Option<(String, u64)>,
}
#[derive(serde::Serialize, Deserialize)]
struct Claims {
    sub: String,
    exp: u64,
    iat: u64,
}
#[derive(Deserialize)]
struct NewToken {
    label: String,
    days: Option<u64>,
}
#[derive(Deserialize)]
struct CreateUser {
    name: String,
    password: String,
}
#[derive(Deserialize)]
struct Member {
    group: String,
    user: String,
}
#[derive(Deserialize)]
struct Confirm {
    code: String,
}

fn otp(name: &str, secret: &str) -> Result<TOTP> {
    Ok(TOTP::new(
        totp_rs::Algorithm::SHA1,
        6,
        1,
        30,
        Secret::Encoded(secret.into()).to_bytes()?,
        Some("MyCloud".into()),
        name.into(),
    )?)
}
pub(super) fn otp_step(name: &str, secret: &str, code: &str) -> Option<u64> {
    if code.len() != 6 {
        return None;
    }
    let mut t = otp(name, secret).ok()?;
    t.skew = 0;
    let step = now() / 30;
    (step - 1..=step + 1).find(|n| t.check(code, n * 30))
}
async fn verify_token(s: &Store, uid: i64, token: &str) -> Result<bool> {
    let Some(id) = decode_header(token)
        .ok()
        .and_then(|h| h.kid)
        .and_then(|v| v.parse::<i64>().ok())
    else {
        return Ok(false);
    };
    let key = s
        .read(move |db| {
            Ok(db
                .query_row(
                    "SELECT key FROM app_tokens WHERE id=? AND uid=? AND expires>unixepoch()",
                    params![id, uid],
                    |r| r.get::<_, Vec<u8>>(0),
                )
                .optional()?)
        })
        .await?;
    let Some(key) = key else { return Ok(false) };
    let mut validation = Validation::new(Algorithm::HS256);
    validation.leeway = 0;
    validation.sub = Some(uid.to_string());
    Ok(decode::<Claims>(token, &DecodingKey::from_secret(&key), &validation).is_ok())
}
pub async fn authenticate(
    app: &App,
    authorization: String,
    code: String,
    dav: bool,
    device: Option<Vec<u8>>,
) -> Result<Option<Identity>> {
    let Some(decoded) = authorization
        .strip_prefix("Basic ")
        .and_then(|s| STANDARD.decode(s).ok())
        .and_then(|s| String::from_utf8(s).ok())
    else {
        return Ok(None);
    };
    let Some((name, password)) = decoded.split_once(':') else {
        return Ok(None);
    };
    if !cloud_core::user(name) {
        return Ok(None);
    }
    let login = name.to_owned();
    let row = app
        .store
        .read(move |db| {
            Ok(db
                .query_row(
                    "SELECT id,hash,role,totp FROM users WHERE name=?",
                    [login],
                    |r| {
                        Ok((
                            r.get::<_, i64>(0)?,
                            r.get::<_, String>(1)?,
                            r.get::<_, String>(2)?,
                            r.get::<_, Option<String>>(3)?,
                        ))
                    },
                )
                .optional()?)
        })
        .await?;
    let Some((uid, hash, role, secret)) = row else {
        return Ok(None);
    };
    let who = Identity {
        uid,
        name: name.into(),
        admin: role == "admin",
        totp: secret.is_some(),
    };
    if dav && password.starts_with("eyJ") && password.matches('.').count() == 2 {
        return Ok(verify_token(&app.store, uid, password)
            .await?
            .then_some(who));
    }
    let permit = app
        .cpu
        .clone()
        .try_acquire_owned()
        .map_err(|_| anyhow::anyhow!("queue full"))?;
    let password = password.to_owned();
    let ok = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        PasswordHash::new(&hash).is_ok_and(|hash| {
            Argon2::default()
                .verify_password(password.as_bytes(), &hash)
                .is_ok()
        })
    })
    .await?;
    if !ok {
        return Ok(None);
    }
    if let Some(secret) = secret {
        if !security::factor(app, uid, name.to_owned(), secret, code, device).await? {
            return Ok(None);
        }
    }
    Ok(Some(who))
}
pub fn session(app: &App, key: &str) -> Option<Session> {
    app.sessions
        .lock()
        .unwrap()
        .get(key)
        .filter(|s| s.expires > now())
        .cloned()
}
pub fn login(app: &App, who: Identity) -> Result<Response> {
    let key = Uuid::new_v4().simple().to_string();
    let mut sessions = app.sessions.lock().unwrap();
    sessions.retain(|_, s| s.expires > now());
    if sessions.len() >= 1024 {
        return Ok(busy());
    }
    let ttl = app.cfg.session_seconds;
    let created = now();
    let sess = Session {
        public_id: Uuid::new_v4().simple().to_string(),
        created,
        who,
        expires: created + ttl,
        csrf: Uuid::new_v4().simple().to_string(),
        pending: None,
    };
    let mut r = details(&sess);
    r.headers_mut().insert(
        header::SET_COOKIE,
        format!("session={key}; HttpOnly; SameSite=Strict; Path=/; Max-Age={ttl}").parse()?,
    );
    sessions.insert(key, sess);
    Ok(r)
}
fn details(s: &Session) -> Response {
    Json(json!({"camera_uid":s.who.uid.to_string(),"user":s.who.name,"admin":s.who.admin,"backup_settings":s.who.admin && std::env::var_os("CLOUD_BACKUP_HELPER").is_some(),"totp":s.who.totp,"csrf":s.csrf,"expires":s.expires})).into_response()
}
pub(super) async fn input<T: serde::de::DeserializeOwned>(req: Request) -> Result<T> {
    Ok(serde_json::from_slice(
        &axum::body::to_bytes(req.into_body(), 8192).await?,
    )?)
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PasswordChange {
    current_password: String,
    new_password: String,
    #[serde(default)]
    code: String,
}

fn signed_out() -> Response {
    (
        [(
            header::SET_COOKIE,
            "session=; HttpOnly; SameSite=Strict; Path=/; Max-Age=0",
        )],
        StatusCode::NO_CONTENT,
    )
        .into_response()
}

async fn change_password(
    app: &App,
    session_key: String,
    who: Identity,
    req: Request,
) -> Result<Response> {
    let Ok(PasswordChange {
        current_password,
        new_password,
        code,
    }) = input(req).await
    else {
        return Ok(error(400, "Проверьте поля формы"));
    };
    if new_password.chars().count() < 12 || new_password.len() > 1024 {
        return Ok(error(
            400,
            "Новый пароль должен содержать минимум 12 символов и занимать до 1024 байт",
        ));
    }
    if new_password == current_password {
        return Ok(error(400, "Новый пароль должен отличаться от текущего"));
    }
    let uid = who.uid;
    let actor = who.name;
    let (old, secret) = app
        .store
        .read(move |db| {
            Ok(
                db.query_row("SELECT hash,totp FROM users WHERE id=?", [uid], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?))
                })?,
            )
        })
        .await?;
    if secret
        .as_ref()
        .is_some_and(|s| otp_step(&actor, s, &code).is_none())
    {
        return Ok(error(403, "Проверьте текущий пароль и код 2FA"));
    }
    let Ok(permit) = app.cpu.clone().try_acquire_owned() else {
        return Ok(busy());
    };
    let result = tokio::task::spawn_blocking(move || -> Result<_> {
        let _permit = permit;
        let argon = Argon2::default();
        if argon
            .verify_password(current_password.as_bytes(), &PasswordHash::new(&old)?)
            .is_err()
        {
            return Ok(None);
        }
        let salt = SaltString::encode_b64(Uuid::new_v4().as_bytes())?;
        let hash = argon
            .hash_password(new_password.as_bytes(), &salt)?
            .to_string();
        Ok(Some((old, hash, current_password)))
    })
    .await??;
    let Some((old, hash, current)) = result else {
        return Ok(error(403, "Проверьте текущий пароль"));
    };
    let root = app.store.root.clone();
    let sessions = app.sessions.clone();
    // A login that verified the old hash must finish before session revocation.
    let guard = app.password_gate.clone().write_owned().await;
    let changed = app
        .store
        .enqueue(move |db| {
            let _guard = guard;
            if !sessions
                .lock()
                .unwrap()
                .get(&session_key)
                .is_some_and(|s| s.expires > now() && s.who.uid == uid)
            {
                return Ok(false);
            }
            let tx = db.transaction()?;
            if let Some(ref secret) = secret {
                if !security::consume(&tx, uid, &actor, secret, &code)? {
                    return Ok(false);
                }
            }
            if tx.execute(
                "UPDATE users SET hash=? WHERE id=? AND hash=? AND totp IS ?",
                params![hash, uid, old, secret],
            )? != 1
            {
                return Ok(false);
            }
            security::invalidate(&tx, uid)?;
            cloud_storage::audit(&tx, &root, &actor, "account:password_changed", "")?;
            tx.commit()?;
            sessions.lock().unwrap().retain(|_, s| s.who.uid != uid);
            if uid == 1 {
                let file = root.join("initial-password");
                if std::fs::read_to_string(&file).is_ok_and(|v| v.trim_end() == current)
                    && std::fs::remove_file(file).is_err()
                {
                    tracing::warn!("could not remove expired bootstrap password");
                }
            }
            Ok(true)
        })
        .await?;
    Ok(if changed {
        signed_out()
    } else {
        error(409, "Данные учётной записи изменились. Войдите заново")
    })
}

pub async fn account(
    app: &App,
    session_key: String,
    s: Session,
    req: Request,
    id: i64,
) -> Result<Response> {
    let uid = s.who.uid;
    let store = &app.store;
    let root = store.root.clone();
    let route = req.uri().path().to_owned();
    let method = req.method().to_string();
    let actor = s.who.name.clone();
    match (method.as_str(), route.as_str()) {
        ("GET", "/api/session") => Ok(details(&s)),
        ("POST", "/api/logout") => {
            app.sessions.lock().unwrap().remove(&session_key);
            security::forget(app, uid, security::cookie(&req), signed_out()).await
        }
        ("POST", "/api/password") => change_password(app, session_key, s.who, req).await,
        ("GET", "/api/tokens") => {
            let rows=store.read(move|db|{
 let mut q=db.prepare("SELECT id,label,expires FROM app_tokens WHERE uid=? AND expires>unixepoch() ORDER BY id DESC")?;
 let rows=q.query_map([uid],|r|Ok(json!({"id":r.get::<_,i64>(0)?,"label":r.get::<_,String>(1)?,"expires":r.get::<_,u64>(2)?})))?.collect::<rusqlite::Result<Vec<_>>>()?;
 Ok(rows)
 }).await?;
            Ok(Json(rows).into_response())
        }
        ("POST", "/api/tokens") => {
            let spec: NewToken = input(req).await?;
            let days = spec.days.unwrap_or(90);
            ensure!(
                (1..=365).contains(&days)
                    && !spec.label.trim().is_empty()
                    && spec.label.len() <= 128
            );
            let guard = app.password_gate.clone().read_owned().await;
            let sessions = app.sessions.clone();
            let exp = now() + days * 86400;
            let result = store
                .enqueue(move |c| {
                    let tx = c.transaction()?;
                    let _guard = guard;
                    ensure!(
                        sessions
                            .lock()
                            .unwrap()
                            .get(&session_key)
                            .is_some_and(|v| v.expires > now() && v.who.uid == uid),
                        "forbidden"
                    );
                    let (id, key) = tx.query_row(
                        "INSERT INTO app_tokens(uid,label,expires) VALUES(?,?,?) RETURNING id,key",
                        params![uid, spec.label, exp],
                        |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Vec<u8>>(1)?)),
                    )?;
                    let mut header = Header::new(Algorithm::HS256);
                    header.kid = Some(id.to_string());
                    let token = encode(
                        &header,
                        &Claims {
                            sub: uid.to_string(),
                            iat: now(),
                            exp,
                        },
                        &EncodingKey::from_secret(&key),
                    )?;
                    cloud_storage::audit(&tx, &root, &actor, "token:created", &id.to_string())?;
                    tx.commit()?;
                    Ok(json!({"token":token,"id":id,"expires":exp}))
                })
                .await?;
            Ok(Json(result).into_response())
        }
        ("DELETE", "/api/tokens") => {
            store
                .enqueue(move |c| {
                    let tx = c.transaction()?;
                    ensure!(
                        tx.execute(
                            "DELETE FROM app_tokens WHERE uid=? AND id=?",
                            params![uid, id]
                        )? == 1,
                        "Query returned no rows"
                    );
                    cloud_storage::audit(&tx, &root, &actor, "token:revoked", &id.to_string())?;
                    tx.commit()?;
                    Ok(())
                })
                .await?;
            Ok(StatusCode::NO_CONTENT.into_response())
        }
        ("POST", "/api/totp/setup") if !s.who.totp => {
            let bytes = store
                .read(|db| {
                    Ok(db.query_row("SELECT randomblob(20)", [], |r| r.get::<_, Vec<u8>>(0))?)
                })
                .await?;
            let secret = Secret::Raw(bytes).to_encoded().to_string();
            let url = otp(&actor, &secret)?.get_url();
            if let Some(session) = app.sessions.lock().unwrap().get_mut(&session_key) {
                session.pending = Some((secret.clone(), now() + 300));
            }
            Ok(Json(json!({"secret":secret,"uri":url})).into_response())
        }
        ("POST", "/api/totp/confirm") | ("DELETE", "/api/totp") => {
            let Confirm { code } = input(req).await?;
            let enable = method == "POST";
            let secret = if enable {
                let Some((secret, expires)) = s.pending else {
                    return Ok(error(403, "Повторите привязку"));
                };
                ensure!(expires > now());
                secret
            } else {
                store
                    .read(move |c| {
                        Ok(
                            c.query_row("SELECT totp FROM users WHERE id=?", [uid], |r| {
                                r.get::<_, String>(0)
                            })?,
                        )
                    })
                    .await?
            };
            let guard = app.password_gate.clone().write_owned().await;
            let sessions = app.sessions.clone();
            let changed = store
                .enqueue(move |c| {
                    let tx = c.transaction()?;
                    let _guard = guard;
                    if !sessions
                        .lock()
                        .unwrap()
                        .get(&session_key)
                        .is_some_and(|v| v.expires > now() && v.who.uid == uid)
                    {
                        return Ok(false);
                    }
                    if (enable && code.len() != 6)
                        || !security::consume(&tx, uid, &actor, &secret, &code)?
                    {
                        return Ok(false);
                    }
                    if !enable {
                        tx.execute("DELETE FROM otp_steps WHERE uid=?", [uid])?;
                    }
                    security::invalidate(&tx, uid)?;
                    let rows = if enable {
                        tx.execute(
                            "UPDATE users SET totp=? WHERE id=? AND totp IS NULL",
                            params![secret, uid],
                        )?
                    } else {
                        tx.execute(
                            "UPDATE users SET totp=NULL WHERE id=? AND totp=?",
                            params![uid, secret],
                        )?
                    };
                    ensure!(rows == 1);
                    tx.execute("DELETE FROM app_tokens WHERE uid=?", [uid])?;
                    cloud_storage::audit(
                        &tx,
                        &root,
                        &actor,
                        if enable {
                            "totp:enabled"
                        } else {
                            "totp:disabled"
                        },
                        "",
                    )?;
                    tx.commit()?;
                    sessions.lock().unwrap().retain(|_, s| s.who.uid != uid);
                    Ok(true)
                })
                .await?;
            if !changed {
                return Ok(error(403, "Неверный или использованный код"));
            }
            Ok(StatusCode::NO_CONTENT.into_response())
        }
        _ => Ok(error(403, "Недостаточно прав")),
    }
}

pub async fn mutate_admin(app: &App, session: Session, req: Request) -> Result<Response> {
    let store = &app.store;
    let root = store.root.clone();
    let actor = session.who.name.clone();
    let uid = session.who.uid;
    let sessions = app.sessions.clone();
    let route = req.uri().path().to_owned();
    let method = req.method().to_string();
    match (method.as_str(), route.as_str()) {
        ("POST", "/api/users") => {
            let CreateUser { name, password } = input(req).await?;
            ensure!(cloud_core::user(&name) && (12..=1024).contains(&password.len()));
            let permit = app
                .cpu
                .clone()
                .try_acquire_owned()
                .map_err(|_| anyhow::anyhow!("queue full"))?;
            let hash = tokio::task::spawn_blocking(move || -> Result<String> {
                let _permit = permit;
                let salt = SaltString::encode_b64(Uuid::new_v4().as_bytes())?;
                Ok(Argon2::default()
                    .hash_password(password.as_bytes(), &salt)?
                    .to_string())
            })
            .await??;
            let id = store
                .enqueue(move |c| {
                    let tx = c.transaction()?;
                    ensure!(
                        admin::authorized(&tx, uid, &actor)?
                            && admin::live(&sessions.lock().unwrap(), &session),
                        "forbidden"
                    );
                    let id = tx.add_user(&name, &hash)?;
                    let dir = root.join("files").join(id.to_string());
                    std::fs::create_dir(&dir)?;
                    let result = cloud_storage::audit(&tx, &root, &actor, "user:created", &name)
                        .and_then(|_| Ok(tx.commit()?));
                    if result.is_err() {
                        let _ = std::fs::remove_dir(&dir);
                    }
                    result?;
                    Ok(id)
                })
                .await?;
            Ok((StatusCode::CREATED, Json(json!({"id":id}))).into_response())
        }
        ("POST" | "DELETE", "/api/groups") => {
            let Member { group, user } = input(req).await?;
            ensure!(cloud_core::user(&group) && cloud_core::user(&user));
            store.enqueue(move |c| {
                let tx = c.transaction()?;
                ensure!(admin::authorized(&tx, uid, &actor)? && admin::live(&sessions.lock().unwrap(), &session), "forbidden");
                let member: i64 = tx.query_row("SELECT id FROM users WHERE name=?", [&user], |r| r.get(0))?;
                let event = if method == "POST" {
                    tx.execute("INSERT OR IGNORE INTO groups(name) VALUES(?)", [&group])?;
                    tx.execute(
                        "INSERT OR IGNORE INTO members(uid,gid) SELECT ?,id FROM groups WHERE name=?",
                        params![member, group],
                    )?;
                    "group:added"
                } else {
                    tx.execute(
                        "DELETE FROM members WHERE uid=? AND gid=(SELECT id FROM groups WHERE name=?)",
                        params![member, group],
                    )?;
                    "group:removed"
                };
                cloud_storage::audit(&tx, &root, &actor, event, &format!("{group}/{user}"))?;
                tx.commit()?;
                Ok(())
            }).await?;
            Ok(StatusCode::NO_CONTENT.into_response())
        }
        _ => Ok(error(403, "Недостаточно прав")),
    }
}

pub type Attempts = Arc<Mutex<HashMap<std::net::IpAddr, (Instant, u32)>>>;
pub async fn throttle(
    State(attempts): State<Attempts>,
    axum::extract::ConnectInfo(peer): axum::extract::ConnectInfo<std::net::SocketAddr>,
    req: Request,
    next: axum::middleware::Next,
) -> Response {
    let auth = req.headers().contains_key(header::AUTHORIZATION)
        || req.uri().path().starts_with("/api/totp")
        || matches!(
            req.uri().path(),
            "/api/password" | "/api/reset" | "/api/recovery" | "/api/devices"
        );
    if !auth {
        return next.run(req).await;
    }
    {
        let mut counts = attempts.lock().unwrap();
        counts.retain(|_, (start, _)| start.elapsed().as_secs() < 60);
        if counts.len() >= 4096 && !counts.contains_key(&peer.ip()) {
            return busy();
        }
        let entry = counts.entry(peer.ip()).or_insert((Instant::now(), 0));
        if entry.1 >= 10 {
            let mut r = error(429, "Слишком много попыток");
            r.headers_mut().insert(
                header::RETRY_AFTER,
                (60 - entry.0.elapsed().as_secs().min(59)).into(),
            );
            return r;
        }
        entry.1 += 1;
    }
    let response = next.run(req).await;
    if !matches!(response.status().as_u16(), 400 | 401 | 403) {
        if let Some((_, n)) = attempts.lock().unwrap().get_mut(&peer.ip()) {
            *n = n.saturating_sub(1);
        }
    }
    response
}
