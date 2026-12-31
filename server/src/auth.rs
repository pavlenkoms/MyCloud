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
pub(super) fn valid_otp(name: &str, secret: &str, code: &str) -> bool {
    code.len() == 6
        && otp(name, secret)
            .and_then(|t| Ok(t.check_current(code)?))
            .unwrap_or(false)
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
    if !ok || secret.as_ref().is_some_and(|s| !valid_otp(name, s, &code)) {
        return Ok(None);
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
    let sess = Session {
        who,
        expires: now() + ttl,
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
    Json(json!({"user":s.who.name,"admin":s.who.admin,"totp":s.who.totp,"csrf":s.csrf,"expires":s.expires})).into_response()
}
async fn input<T: serde::de::DeserializeOwned>(req: Request) -> Result<T> {
    Ok(serde_json::from_slice(
        &axum::body::to_bytes(req.into_body(), 8192).await?,
    )?)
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
            Ok((
                [(
                    header::SET_COOKIE,
                    "session=; HttpOnly; SameSite=Strict; Path=/; Max-Age=0",
                )],
                StatusCode::NO_CONTENT,
            )
                .into_response())
        }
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
            let exp = now() + days * 86400;
            let result = store
                .enqueue(move |c| {
                    let tx = c.transaction()?;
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
            if !valid_otp(&actor, &secret, &code) {
                return Ok(error(403, "Неверный код"));
            }
            store
                .enqueue(move |c| {
                    let tx = c.transaction()?;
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
                    Ok(())
                })
                .await?;
            app.sessions
                .lock()
                .unwrap()
                .retain(|_, session| session.who.uid != uid);
            Ok(StatusCode::NO_CONTENT.into_response())
        }
        ("POST", "/api/users") if s.who.admin => {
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
        ("POST" | "DELETE", "/api/groups") if s.who.admin => {
            let Member { group, user } = input(req).await?;
            ensure!(cloud_core::user(&group) && cloud_core::user(&user));
            store.enqueue(move|c|{
 let tx=c.transaction()?;
 let member:i64=tx.query_row("SELECT id FROM users WHERE name=?",[&user],|r|r.get(0))?;
 if method=="POST"{
 tx.execute("INSERT OR IGNORE INTO groups(name) VALUES(?)",[&group])?;
 tx.execute("INSERT OR IGNORE INTO members(uid,gid) SELECT ?,id FROM groups WHERE name=?",params![member,group])?;
 }else{tx.execute("DELETE FROM members WHERE uid=? AND gid=(SELECT id FROM groups WHERE name=?)",params![member,group])?;}
 cloud_storage::audit(&tx,&root,&actor,if method=="POST"{"group:added"}else{"group:removed"},&format!("{group}/{user}"))?;
 tx.commit()?;Ok(())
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
        || req.uri().path().starts_with("/api/totp");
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
