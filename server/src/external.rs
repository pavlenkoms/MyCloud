//! External identities are explicitly linked to existing non-administrative accounts.
use super::*;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use cloud_storage::OptionalExtension;
use reqwest::Url;
use sha2::{Digest, Sha256};
use std::time::Duration;

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Providers {
    oauth: Option<OAuth>,
    ldap: Option<Directory>,
    #[serde(skip)]
    pending: Mutex<HashMap<String, Flow>>,
}
#[derive(Deserialize)]
struct OAuth {
    authorize: String,
    token: String,
    userinfo: String,
    client_id: String,
    client_secret: String,
    callback: String,
    scope: String,
    subjects: HashMap<String, String>,
}
#[derive(Deserialize)]
struct Directory {
    url: String,
    identities: HashMap<String, String>,
}
struct Flow {
    cookie: String,
    verifier: String,
    expires: u64,
}

pub fn providers() -> Result<Providers> {
    let Some(path) = std::env::var_os("CLOUD_PROVIDERS") else {
        return Ok(Providers::default());
    };
    let settings: Providers = serde_json::from_slice(&std::fs::read(path)?)?;
    let validate = |s: &str, tls: &str, insecure: &str| -> Result<()> {
        let u = Url::parse(s)?;
        ensure!(
            u.host_str().is_some()
                && u.username().is_empty()
                && u.password().is_none()
                && u.fragment().is_none()
        );
        ensure!(
            u.scheme() == tls || (u.scheme() == insecure && u.host_str() == Some("127.0.0.1")),
            "TLS required outside loopback"
        );
        Ok(())
    };
    if let Some(o) = &settings.oauth {
        for u in [&o.authorize, &o.token, &o.userinfo, &o.callback] {
            validate(u, "https", "http")?;
        }
        let callback = Url::parse(&o.callback)?;
        ensure!(callback.path() == "/api/oauth/callback" && callback.query().is_none());
        ensure!(!o.client_id.is_empty() && !o.client_secret.is_empty());
    }
    if let Some(d) = &settings.ldap {
        validate(&d.url, "ldaps", "ldap")?;
        ensure!(d.identities.values().all(|v| !v.trim().is_empty()));
    }
    Ok(settings)
}
pub fn options(app: &App) -> Response {
    Json(json!({"oauth":app.providers.oauth.is_some(),"ldap":app.providers.ldap.is_some()}))
        .into_response()
}
async fn identity(app: &App, user: String, code: &str) -> Result<Option<auth::Identity>> {
    let name = user.clone();
    let data = app
        .store
        .read(move |db| {
            Ok(db
                .query_row(
                    "SELECT id,totp FROM users WHERE name=? AND role='user'",
                    [name],
                    |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Option<String>>(1)?)),
                )
                .optional()?)
        })
        .await?;
    let Some((uid, secret)) = data else {
        return Ok(None);
    };
    if let Some(ref secret) = secret {
        if !security::factor(app, uid, user.clone(), secret.clone(), code.into(), None).await? {
            return Ok(None);
        }
    }
    Ok(Some(auth::Identity {
        uid,
        name: user,
        admin: false,
        totp: secret.is_some(),
    }))
}
pub async fn directory(app: &App, authorization: String, code: String) -> Result<Response> {
    let denied = || error(401, "Ошибка входа LDAP");
    let Some(config) = &app.providers.ldap else {
        return Ok(error(404, "LDAP отключён"));
    };
    let Some(pair) = authorization
        .strip_prefix("Basic ")
        .and_then(|b| STANDARD.decode(b).ok())
        .and_then(|b| String::from_utf8(b).ok())
    else {
        return Ok(denied());
    };
    let Some((user, password)) = pair.split_once(':') else {
        return Ok(denied());
    };
    let Some(dn) = config.identities.get(user) else {
        return Ok(denied());
    };
    if password.is_empty() {
        return Ok(denied());
    }
    let _slot = app
        .io
        .try_acquire()
        .map_err(|_| anyhow::anyhow!("queue full"))?;
    let bind = async {
        let (conn, mut ldap) = ldap3::LdapConnAsync::new(&config.url).await?;
        ldap3::drive!(conn);
        let result = ldap.simple_bind(dn, password).await?;
        let _ = ldap.unbind().await;
        Ok::<_, ldap3::LdapError>(result.rc == 0)
    };
    if !matches!(
        tokio::time::timeout(Duration::from_secs(8), bind).await,
        Ok(Ok(true))
    ) {
        return Ok(denied());
    }
    let _guard = app.password_gate.read().await;
    match identity(app, user.into(), &code).await? {
        Some(w) => auth::login(app, w),
        None => Ok(denied()),
    }
}
pub fn start(app: &App) -> Result<Response> {
    let Some(cfg) = &app.providers.oauth else {
        return Ok(error(404, "OAuth отключён"));
    };
    let mut url = Url::parse(&cfg.authorize)?;
    let state = Uuid::new_v4().simple().to_string();
    let cookie = Uuid::new_v4().simple().to_string();
    let verifier = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    url.query_pairs_mut().extend_pairs([
        ("response_type", "code"),
        ("client_id", &cfg.client_id),
        ("redirect_uri", &cfg.callback),
        ("scope", &cfg.scope),
        ("state", &state),
        ("code_challenge", &challenge),
        ("code_challenge_method", "S256"),
    ]);
    let mut pending = app.providers.pending.lock().unwrap();
    pending.retain(|_, f| f.expires > now());
    if pending.len() >= 512 {
        return Ok(busy());
    }
    pending.insert(
        state,
        Flow {
            cookie: cookie.clone(),
            verifier,
            expires: now() + 300,
        },
    );
    let mut r = axum::response::Redirect::to(url.as_str()).into_response();
    let secure = if cfg.callback.starts_with("https://") {
        "; Secure"
    } else {
        ""
    };
    r.headers_mut().insert(header::SET_COOKIE,format!("cloud_oauth={cookie}; HttpOnly; SameSite=Lax; Path=/api/oauth/callback; Max-Age=300{secure}").parse()?);
    Ok(r)
}
async fn exchange(cfg: &OAuth, code: &str, verifier: &str) -> Result<String> {
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(8))
        .build()?;
    #[derive(Deserialize)]
    struct Access {
        access_token: String,
    }
    #[derive(Deserialize)]
    struct Profile {
        sub: String,
    }
    let token: Access = client
        .post(&cfg.token)
        .basic_auth(&cfg.client_id, Some(&cfg.client_secret))
        .form(&[
            ("grant_type", "authorization_code"),
            ("code", code),
            ("redirect_uri", &cfg.callback),
            ("code_verifier", verifier),
        ])
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let user: Profile = client
        .get(&cfg.userinfo)
        .bearer_auth(token.access_token)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    Ok(user.sub)
}
pub async fn callback(app: &App, args: Args, cookies: String) -> Result<Response> {
    let denied = || {
        error(
            401,
            "Вход отклонён. Проверьте привязку учётной записи или войдите локально с 2FA.",
        )
    };
    let Some(cfg) = &app.providers.oauth else {
        return Ok(error(404, "OAuth отключён"));
    };
    let flow = app.providers.pending.lock().unwrap().remove(&args.state);
    let Some(flow) = flow else {
        return Ok(denied());
    };
    if flow.expires <= now()
        || args.code.is_empty()
        || !cookies
            .split(';')
            .any(|p| p.trim().strip_prefix("cloud_oauth=") == Some(flow.cookie.as_str()))
    {
        return Ok(denied());
    }
    let _slot = app
        .io
        .try_acquire()
        .map_err(|_| anyhow::anyhow!("queue full"))?;
    let Ok(sub) = exchange(cfg, &args.code, &flow.verifier).await else {
        return Ok(denied());
    };
    let Some(name) = cfg.subjects.get(&sub) else {
        return Ok(denied());
    };
    let _guard = app.password_gate.read().await;
    let Some(user) = identity(app, name.clone(), "").await? else {
        return Ok(denied());
    };
    let mut r = auth::login(app, user)?;
    if r.status() == StatusCode::OK {
        *r.status_mut() = StatusCode::SEE_OTHER;
        r.headers_mut().insert(header::LOCATION, "/".parse()?);
        r.headers_mut()
            .insert("referrer-policy", "no-referrer".parse()?);
        *r.body_mut() = Body::empty();
    }
    Ok(r)
}
