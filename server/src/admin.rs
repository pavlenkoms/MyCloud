//! Privileged requests must never depend on the role cached at login.
use super::*;

pub fn authorized(db: &rusqlite::Connection, uid: i64, name: &str) -> Result<bool> {
    Ok(db.query_row(
        "SELECT EXISTS(SELECT 1 FROM users WHERE id=? AND name=? AND role='admin')",
        params![uid, name],
        |row| row.get(0),
    )?)
}

pub async fn current(app: &App, who: &auth::Identity) -> Result<bool> {
    // Never upgrade an existing standard session, including LDAP and OAuth.
    if !who.admin {
        return Ok(false);
    }
    let (uid, name) = (who.uid, who.name.clone());
    app.store.read(move |db| authorized(db, uid, &name)).await
}

pub fn live(sessions: &HashMap<String, auth::Session>, caller: &auth::Session) -> bool {
    let time = now();
    sessions.values().any(|s| {
        s.public_id == caller.public_id
            && s.who.uid == caller.who.uid
            && s.who.admin
            && s.expires > time
    })
}

pub fn protected(route: &str) -> bool {
    matches!(
        route,
        "/api/users"
            | "/api/groups"
            | "/api/members"
            | "/api/sessions"
            | "/api/backup-settings"
            | "/api/operations"
            | "/api/audit"
            | "/api/index-retry"
            | "/api/backup-status"
            | "/api/quota"
            | "/api/metrics"
    )
}

pub async fn record(
    app: &App,
    actor: String,
    route: &str,
    method: &str,
    outcome: &str,
) -> Result<()> {
    let action = match (route, method) {
        ("/api/users", "GET") => "users:list",
        ("/api/groups", "GET") => "groups:list",
        ("/api/users", "PATCH") => "users:role",
        ("/api/members", "GET") => "members:list",
        ("/api/sessions", "GET") => "sessions:list",
        ("/api/sessions", "DELETE") => "sessions:revoke",
        ("/api/users", "POST") => "users:create",
        ("/api/groups", "POST") => "groups:add",
        ("/api/groups", "DELETE") => "groups:remove",
        ("/api/backup-settings", "GET") => "backup:read",
        ("/api/backup-settings", "PUT") => "backup:write",
        ("/api/quota", "GET") => "quota:read",
        ("/api/quota", "PUT") => "quota:write",
        ("/api/operations", _) => "operations:read",
        ("/api/audit", _) => "audit:list",
        ("/api/index-retry", _) => "index:retry",
        ("/api/backup-status", _) => "backup:status",
        ("/api/metrics", _) => "metrics:read",
        _ => "unsupported",
    };
    let event = format!("admin:{action}:{outcome}");
    let root = app.store.root.clone();
    app.store
        .enqueue(move |db| cloud_storage::audit(db, &root, &actor, &event, ""))
        .await
}

async fn directory(app: &App, route: &str, args: &Args) -> Result<Response> {
    let groups = route == "/api/groups";
    let members = route == "/api/members";
    let group_id = args.id;
    ensure!(!members || group_id > 0, "missing group");
    let after = args.since;
    let limit = if args.limit == 0 { 25 } else { args.limit };
    ensure!(after >= 0 && limit <= 100, "invalid page");
    let mut items = app
        .store
        .read(move |db| {
            let sql = if members {
                "SELECT u.id,u.name,u.role='admin' FROM members m JOIN users u ON u.id=m.uid
                 WHERE m.gid=?3 AND m.uid>?1 ORDER BY m.uid LIMIT ?2"
            } else if groups {
                "SELECT id,name,NULL FROM groups WHERE id>? ORDER BY id LIMIT ?"
            } else {
                "SELECT id,name,role='admin' FROM users WHERE id>? ORDER BY id LIMIT ?"
            };
            let mut query = db.prepare(sql)?;
            let mut values = vec![after, (limit + 1) as i64];
            if members {
                values.push(group_id);
            }
            let rows = query.query_map(rusqlite::params_from_iter(values), |row| {
                let mut item = json!({"id":row.get::<_,i64>(0)?, "name":row.get::<_,String>(1)?});
                if !groups {
                    item["admin"] = json!(row.get::<_, Option<bool>>(2)?.unwrap_or(false));
                }
                Ok(item)
            })?;
            Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
        })
        .await?;
    let next = (items.len() > limit).then(|| items[limit - 1]["id"].clone());
    items.truncate(limit);
    Ok(Json(json!({"items":items, "next":next})).into_response())
}

pub async fn handle(
    app: &App,
    session: auth::Session,
    req: Request,
    args: &Args,
) -> Result<Response> {
    let route = req.uri().path().to_owned();
    let method = req.method().to_string();
    let actor = session.who.name.clone();
    let result = if !current(app, &session.who).await? {
        Ok(error(403, "Недостаточно прав"))
    } else {
        match (method.as_str(), route.as_str()) {
            ("GET", "/api/users" | "/api/groups" | "/api/members") => {
                directory(app, &route, args).await
            }
            ("GET", "/api/quota") => usage(app, args.id).await,
            ("PUT", "/api/quota") => set_quota(app, session, req).await,
            ("PATCH", "/api/users") => change_role(app, session, req).await,
            ("GET", "/api/sessions") => list_sessions(app, &session, args).await,
            ("DELETE", "/api/sessions") => revoke(app, session, req).await,
            ("GET", "/api/operations") => {
                return Ok(Json(app.metrics.dashboard(app)).into_response())
            }
            ("GET", "/api/audit") => audit_page(app, args).await,
            ("POST", "/api/index-retry") => retry(app, session, req).await,
            ("GET", "/api/backup-status") => backup_settings::handle(app, req, &session).await,
            ("GET", "/api/metrics") => return Ok(Json(app.metrics.snapshot(app)).into_response()),
            ("GET" | "PUT", "/api/backup-settings") => {
                backup_settings::handle(app, req, &session).await
            }
            ("POST", "/api/users") | ("POST" | "DELETE", "/api/groups") => {
                auth::mutate_admin(app, session, req).await
            }
            _ => Ok(error(405, "Метод не поддерживается")),
        }
    };
    // Successful mutations already record their target and outcome in the writer.
    let outcome = match &result {
        Ok(r) if r.status().is_success() && method != "GET" => return result,
        Ok(r) if r.status().is_success() => "ok",
        Ok(r) if r.status() == StatusCode::FORBIDDEN => "denied",
        Err(e) if e.to_string() == "forbidden" => "denied",
        _ => "failed",
    };
    record(app, actor, &route, &method, outcome).await?;
    result
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RoleChange {
    id: i64,
    admin: bool,
}

async fn change_role(app: &App, session: auth::Session, req: Request) -> Result<Response> {
    let RoleChange { id, admin } = auth::input(req).await?;
    ensure!(id > 0);
    let root = app.store.root.clone();
    let sessions = app.sessions.clone();
    let guard = app.password_gate.clone().write_owned().await;
    app.store
        .enqueue(move |db| {
            // Serialize the last-admin check, update and invalidation with local logins.
            let _guard = guard;
            let actor = &session.who;
            let tx = db.transaction()?;
            ensure!(
                authorized(&tx, actor.uid, &actor.name)?
                    && live(&sessions.lock().unwrap(), &session),
                "forbidden"
            );
            let (target, previous): (String, String) =
                tx.query_row("SELECT name,role FROM users WHERE id=?", [id], |r| {
                    Ok((r.get(0)?, r.get(1)?))
                })?;
            let role = if admin { "admin" } else { "user" };
            if previous == role {
                return Ok(error(409, "Роль уже изменена. Обновите список"));
            }
            if !admin
                && !tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM users WHERE role='admin' AND id<>?)",
                    [id],
                    |r| r.get::<_, bool>(0),
                )?
            {
                return Ok(error(409, "Нельзя снять права последнего администратора"));
            }
            tx.execute("UPDATE users SET role=? WHERE id=?", params![role, id])?;
            cloud_storage::audit(
                &tx,
                &root,
                &actor.name,
                if admin {
                    "user:promoted"
                } else {
                    "user:demoted"
                },
                &target,
            )?;
            tx.commit()?;
            for s in sessions
                .lock()
                .unwrap()
                .values_mut()
                .filter(|s| s.who.uid == id)
            {
                s.who.admin = false;
            }
            Ok(StatusCode::NO_CONTENT.into_response())
        })
        .await
}

async fn list_sessions(app: &App, caller: &auth::Session, args: &Args) -> Result<Response> {
    let uid = args.id;
    let limit = if args.limit == 0 { 25 } else { args.limit };
    ensure!(uid > 0 && limit <= 100 && args.offset <= 1024);
    let (name, admin, dav): (String, bool, i64) = app
        .store
        .read(move |db| {
            Ok(db.query_row(
                "SELECT name,role='admin',
             (SELECT count(*) FROM app_tokens WHERE uid=?1 AND expires>unixepoch())
             FROM users WHERE id=?1",
                [uid],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?)
        })
        .await?;
    let time = now();
    let mut sessions: Vec<_> = app
        .sessions
        .lock()
        .unwrap()
        .values()
        .filter(|s| s.who.uid == uid && s.expires > time)
        .map(|s| (s.created, s.public_id.clone(), s.expires))
        .collect();
    sessions.sort_unstable_by(|a, b| b.cmp(a));
    let total = sessions.len();
    let next = (args.offset + limit < total).then_some(args.offset + limit);
    let items: Vec<_> = sessions
        .into_iter()
        .skip(args.offset)
        .take(limit)
        .map(|(created, id, expires)| {
            json!({"id":id, "created":created, "expires":expires, "current":id==caller.public_id})
        })
        .collect();
    Ok(Json(
        json!({"name":name,"admin":admin,"dav_tokens":dav,"total":total,"items":items,"next":next}),
    )
    .into_response())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Revoke {
    uid: i64,
    session: String,
}

async fn revoke(app: &App, caller: auth::Session, req: Request) -> Result<Response> {
    let target: Revoke = auth::input(req).await?;
    ensure!(
        target.uid > 0
            && target.session.len() == 32
            && target.session.bytes().all(|b| b.is_ascii_hexdigit())
    );
    let sessions = app.sessions.clone();
    let root = app.store.root.clone();
    app.store
        .enqueue(move |db| {
            let actor = &caller.who;
            ensure!(authorized(db, actor.uid, &actor.name)?, "forbidden");
            let victim = {
                let mut active = sessions.lock().unwrap();
                let time = now();
                ensure!(live(&active, &caller), "forbidden");
                let Some(key) = active
                    .iter()
                    .find(|(_, s)| {
                        s.who.uid == target.uid && s.public_id == target.session && s.expires > time
                    })
                    .map(|(k, _)| k.clone())
                else {
                    return Ok(error(404, "Сеанс уже завершён"));
                };
                active.remove(&key).unwrap()
            };
            cloud_storage::audit(
                db,
                &root,
                &actor.name,
                "session:revoked",
                &format!("{}/{}", victim.who.name, victim.public_id),
            )?;
            Ok(StatusCode::NO_CONTENT.into_response())
        })
        .await
}

pub async fn usage(app: &App, uid: i64) -> Result<Response> {
    let root = app.store.root.clone();
    let data = app
        .store
        .enqueue(move |db| {
            db.query_row("SELECT 1 FROM users WHERE id=?", [uid], |_| Ok(()))?;
            cloud_storage::quota::usage(db, &root, uid)
        })
        .await?;
    Ok(Json(data).into_response())
}

async fn set_quota(app: &App, session: auth::Session, req: Request) -> Result<Response> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Change {
        id: i64,
        bytes: Value,
    }
    let Change { id, bytes } = auth::input(req).await?;
    ensure!(id > 0);
    let limit = if bytes.is_null() {
        None
    } else {
        let Some(n) = bytes.as_u64().filter(|n| *n <= 9_007_199_254_740_991) else {
            return Ok(error(
                400,
                "Укажите целое число байт от 0 до 9007199254740991",
            ));
        };
        Some(n)
    };
    let root = app.store.root.clone();
    let sessions = app.sessions.clone();
    app.store
        .enqueue(move |db| {
            let actor = &session.who;
            ensure!(
                authorized(db, actor.uid, &actor.name)?
                    && live(&sessions.lock().unwrap(), &session),
                "forbidden"
            );
            cloud_storage::quota::set(db, &root, id, &actor.name, limit)?;
            Ok(StatusCode::NO_CONTENT.into_response())
        })
        .await
}

async fn audit_page(app: &App, args: &Args) -> Result<Response> {
    let before = if args.since == 0 {
        i64::MAX
    } else {
        args.since
    };
    let limit = if args.limit == 0 { 20 } else { args.limit };
    ensure!(before > 0 && limit <= 100);
    let mut items=app.store.read(move|db|{
        let mut q=db.prepare("SELECT id,created,actor,event FROM audit_log WHERE id<? ORDER BY id DESC LIMIT ?")?;
        let rows=q.query_map(params![before,limit+1],|r|Ok(json!({"id":r.get::<_,i64>(0)?,"created":r.get::<_,i64>(1)?,"actor":r.get::<_,Option<String>>(2)?,"event":r.get::<_,Option<String>>(3)?})))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }).await?;
    let next = (items.len() > limit).then(|| items[limit - 1]["id"].clone());
    items.truncate(limit);
    Ok(Json(json!({"items":items,"next":next})).into_response())
}

async fn retry(app: &App, session: auth::Session, req: Request) -> Result<Response> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Retry {
        run: u64,
    }
    let Retry { run } = auth::input(req).await?;
    let root = app.store.root.clone();
    let sessions = app.sessions.clone();
    let index = app.index.clone();
    app.store
        .enqueue(move |db| {
            let actor = &session.who;
            ensure!(
                authorized(db, actor.uid, &actor.name)?
                    && live(&sessions.lock().unwrap(), &session),
                "forbidden"
            );
            if !index.retry(run) {
                return Ok(error(409, "Запуск уже выполнен или повтор не требуется"));
            }
            cloud_storage::audit(
                db,
                &root,
                &actor.name,
                "index:retry:queued",
                &run.to_string(),
            )?;
            Ok(StatusCode::ACCEPTED.into_response())
        })
        .await
}
