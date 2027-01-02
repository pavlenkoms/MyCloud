use super::*;
use cloud_storage::{Connection, OptionalExtension};
use sha2::{Digest, Sha256};

const DEVICE_COOKIE: &str = "__Host-mycloud-trust=";
const DEVICE_TTL: u64 = 30 * 86400;
const CODE_TTL: u64 = 90 * 86400;

fn digest(value: &str) -> Vec<u8> {
    Sha256::digest(value.as_bytes()).to_vec()
}

pub fn cookie(req: &Request) -> Option<Vec<u8>> {
    hdr(req, "cookie")
        .split(';')
        .find_map(|s| s.trim().strip_prefix(DEVICE_COOKIE))
        .filter(|s| s.len() == 32)
        .map(digest)
}

fn set_cookie(r: &mut Response, value: &str, ttl: u64) -> Result<()> {
    r.headers_mut().append(
        header::SET_COOKIE,
        format!("{DEVICE_COOKIE}{value}; Path=/; Max-Age={ttl}; Secure; HttpOnly; SameSite=Strict")
            .parse()?,
    );
    Ok(())
}

pub async fn forget(
    app: &App,
    uid: i64,
    device: Option<Vec<u8>>,
    mut response: Response,
) -> Result<Response> {
    if let Some(key) = device {
        app.store
            .enqueue(move |db| {
                db.execute(
                    "DELETE FROM trusted_devices WHERE uid=? AND digest=?",
                    params![uid, key],
                )?;
                Ok(())
            })
            .await?;
        set_cookie(&mut response, "", 0)?;
    }
    Ok(response)
}

pub fn invalidate(db: &Connection, uid: i64) -> Result<()> {
    db.execute("DELETE FROM recovery_codes WHERE uid=?", [uid])?;
    db.execute("DELETE FROM trusted_devices WHERE uid=?", [uid])?;
    Ok(())
}

// The writer serializes consumption across login, credential changes and recovery.
// Reject older steps too, including after a restart or backward clock adjustment.
pub fn consume(db: &Connection, uid: i64, name: &str, secret: &str, code: &str) -> Result<bool> {
    if code.len() == 32 {
        return Ok(db.execute(
            "DELETE FROM recovery_codes WHERE uid=? AND digest=? AND expires>unixepoch()",
            params![uid, digest(code)],
        )? == 1);
    }
    let Some(step) = auth::otp_step(name, secret, code) else {
        return Ok(false);
    };
    let changed = db.execute(
        "INSERT INTO otp_steps(uid,last_step) VALUES(?,?)
         ON CONFLICT(uid) DO UPDATE SET last_step=excluded.last_step
         WHERE last_step<excluded.last_step",
        params![uid, step],
    )?;
    Ok(changed == 1)
}

pub async fn factor(
    app: &App,
    uid: i64,
    name: String,
    secret: String,
    code: String,
    device: Option<Vec<u8>>,
) -> Result<bool> {
    let root = app.store.root.clone();
    app.store
        .enqueue(move |db| {
            let tx = db.transaction()?;
            let current: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM users WHERE id=? AND totp=?)",
                params![uid, secret],
                |r| r.get(0),
            )?;
            if !current {
                return Ok(false);
            }
            if code.is_empty() {
                let Some(key) = device else { return Ok(false) };
                let trusted = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM trusted_devices
                 WHERE uid=? AND digest=? AND expires>unixepoch())",
                    params![uid, key],
                    |r| r.get(0),
                )?;
                return Ok(trusted);
            }
            let ok = consume(&tx, uid, &name, &secret, &code)?;
            if ok && code.len() == 32 {
                cloud_storage::audit(&tx, &root, &name, "recovery:used", "")?;
            }
            tx.commit()?;
            Ok(ok)
        })
        .await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Reset {
    user: String,
    recovery: String,
    new_password: String,
    #[serde(default)]
    code: String,
}

pub async fn reset(app: &App, req: Request) -> Result<Response> {
    let denied = || error(403, "Проверьте данные восстановления и срок действия кода");
    let Ok(spec) = auth::input::<Reset>(req).await else {
        return Ok(denied());
    };
    if spec.recovery.len() != 32
        || spec.new_password.chars().count() < 12
        || spec.new_password.len() > 1024
    {
        return Ok(denied());
    }
    let key = digest(&spec.recovery);
    let name = spec.user.clone();
    let lookup = key.clone();
    let candidate = app
        .store
        .read(move |db| {
            let uid = db
                .query_row(
                    "SELECT uid FROM recovery_codes JOIN users ON id=uid
             WHERE name=? AND digest=? AND expires>unixepoch()",
                    params![name, lookup],
                    |r| r.get::<_, i64>(0),
                )
                .optional()?;
            Ok(uid)
        })
        .await?;
    let Some(uid) = candidate else {
        return Ok(denied());
    };
    let Ok(slot) = app.cpu.clone().try_acquire_owned() else {
        return Ok(busy());
    };
    let hash = tokio::task::spawn_blocking(move || -> Result<_> {
        let _slot = slot;
        let salt = SaltString::encode_b64(Uuid::new_v4().as_bytes())?;
        Ok(Argon2::default()
            .hash_password(spec.new_password.as_bytes(), &salt)?
            .to_string())
    })
    .await??;
    let guard = app.password_gate.clone().write_owned().await;
    let sessions = app.sessions.clone();
    let root = app.store.root.clone();
    let ok = app
        .store
        .enqueue(move |db| {
            let _guard = guard;
            let tx = db.transaction()?;
            if tx.execute(
                "DELETE FROM recovery_codes WHERE uid=? AND digest=? AND expires>unixepoch()",
                params![uid, key],
            )? != 1
            {
                return Ok(false);
            }
            let secret = tx.query_row(
                "SELECT totp FROM users WHERE id=? AND name=?",
                params![uid, spec.user],
                |r| r.get::<_, Option<String>>(0),
            )?;
            if let Some(secret) = secret {
                if spec.code.len() != 6 || !consume(&tx, uid, &spec.user, &secret, &spec.code)? {
                    return Ok(false);
                }
            }
            tx.execute("UPDATE users SET hash=? WHERE id=?", params![hash, uid])?;
            tx.execute("DELETE FROM app_tokens WHERE uid=?", [uid])?;
            invalidate(&tx, uid)?;
            cloud_storage::audit(&tx, &root, &spec.user, "account:password_reset", "")?;
            tx.commit()?;
            sessions.lock().unwrap().retain(|_, s| s.who.uid != uid);
            Ok(true)
        })
        .await?;
    Ok(if ok {
        StatusCode::NO_CONTENT.into_response()
    } else {
        denied()
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Proof {
    current_password: String,
    #[serde(default)]
    code: String,
    #[serde(default)]
    label: String,
}

pub async fn manage(
    app: &App,
    key: String,
    s: auth::Session,
    req: Request,
    id: i64,
) -> Result<Response> {
    let uid = s.who.uid;
    let devices = req.uri().path() == "/api/devices";
    let remove = req.method() == "DELETE";
    if req.method() == "GET" {
        let result=app.store.read(move |db| {
            if !devices {
                let (remaining,expires) = db.query_row(
                    "SELECT count(*),max(expires) FROM recovery_codes WHERE uid=? AND expires>unixepoch()",
                    [uid], |r| Ok((r.get::<_,u64>(0)?,r.get::<_,Option<u64>>(1)?)),
                )?;
                return Ok(json!({"remaining":remaining,"expires":expires}));
            }
            let mut query = db.prepare(
                "SELECT id,label,expires FROM trusted_devices
                 WHERE uid=? AND expires>unixepoch() ORDER BY id DESC"
            )?;
            let rows = query.query_map([uid], |r| {
                let id=r.get::<_,i64>(0)?;
                let label=r.get::<_,String>(1)?;
                let expires=r.get::<_,u64>(2)?;
                Ok(json!({"id":id,"label":label,"expires":expires}))
            })?.collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(json!(rows))
        }).await?;
        return Ok(Json(result).into_response());
    }
    ensure!(req.method() == "POST" || remove);
    let spec: Proof = auth::input(req)
        .await
        .map_err(|_| anyhow::anyhow!("invalid fields"))?;
    if devices && !remove {
        ensure!(app.https && s.who.totp, "forbidden");
        ensure!(!spec.label.trim().is_empty() && spec.label.len() <= 128);
    }
    let denied = || error(403, "Проверьте пароль и введите новый код 2FA");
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
    let Ok(slot) = app.cpu.clone().try_acquire_owned() else {
        return Ok(busy());
    };
    let Some(hash) = tokio::task::spawn_blocking(move || {
        let _slot = slot;
        PasswordHash::new(&old)
            .is_ok_and(|hash| {
                Argon2::default()
                    .verify_password(spec.current_password.as_bytes(), &hash)
                    .is_ok()
            })
            .then_some(old)
    })
    .await?
    else {
        return Ok(denied());
    };
    let guard = app.password_gate.clone().write_owned().await;
    let sessions = app.sessions.clone();
    let root = app.store.root.clone();
    let response = app
        .store
        .enqueue(move |db| {
            let _guard = guard;
            if !sessions
                .lock()
                .unwrap()
                .get(&key)
                .is_some_and(|s| s.who.uid == uid && s.expires > now())
            {
                return Ok(denied());
            }
            let tx = db.transaction()?;
            if !tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM users WHERE id=? AND hash=? AND totp IS ?)",
                params![uid, hash, secret],
                |r| r.get::<_, bool>(0),
            )? {
                return Ok(denied());
            }
            let actor = s.who.name;
            if let Some(secret) = secret {
                if spec.code.len() != 6 || !consume(&tx, uid, &actor, &secret, &spec.code)? {
                    return Ok(denied());
                }
            }
            let (event, response) = if devices {
                if remove {
                    ensure!(
                        tx.execute(
                            "DELETE FROM trusted_devices WHERE uid=? AND id=?",
                            params![uid, id]
                        )? == 1,
                        "Query returned no rows"
                    );
                    ("device:revoked", StatusCode::NO_CONTENT.into_response())
                } else {
                    tx.execute(
                        "DELETE FROM trusted_devices WHERE uid=? AND expires<=unixepoch()",
                        [uid],
                    )?;
                    ensure!(
                        tx.query_row(
                            "SELECT count(*) FROM trusted_devices WHERE uid=?",
                            [uid],
                            |r| r.get::<_, usize>(0)
                        )? < 16,
                        "too large"
                    );
                    let value = Uuid::new_v4().simple().to_string();
                    tx.execute(
                        "INSERT INTO trusted_devices(uid,label,digest,expires) VALUES(?,?,?,?)",
                        params![uid, spec.label, digest(&value), now() + DEVICE_TTL],
                    )?;
                    let mut r = StatusCode::NO_CONTENT.into_response();
                    set_cookie(&mut r, &value, DEVICE_TTL)?;
                    ("device:created", r)
                }
            } else {
                tx.execute("DELETE FROM recovery_codes WHERE uid=?", [uid])?;
                if remove {
                    ("recovery:revoked", StatusCode::NO_CONTENT.into_response())
                } else {
                    let expires = now() + CODE_TTL;
                    let mut codes = Vec::new();
                    for _ in 0..10 {
                        let value = Uuid::new_v4().simple().to_string();
                        tx.execute(
                            "INSERT INTO recovery_codes(uid,digest,expires) VALUES(?,?,?)",
                            params![uid, digest(&value), expires],
                        )?;
                        codes.push(value);
                    }
                    (
                        "recovery:issued",
                        Json(json!({"codes":codes,"expires":expires})).into_response(),
                    )
                }
            };
            cloud_storage::audit(&tx, &root, &actor, event, "")?;
            tx.commit()?;
            Ok(response)
        })
        .await?;
    Ok(response)
}
