use super::*;
use cloud_storage::{audit, Connection, OptionalExtension};
const READ: i64 = 1;
const FOLDER: i64 = 32;
const EDIT: i64 = 2;
const RESHARE: i64 = 4;
const REQUEST: i64 = 8;
const PREVIEW: i64 = 16;

#[derive(Deserialize)]
struct GrantSpec {
    user: Option<String>,
    group: Option<String>,
    rights: i64,
}
#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct LinkSpec {
    password: String,
    seconds: Option<u64>,
    no_download: bool,
    request: bool,
    max_bytes: Option<u64>,
    types: Vec<String>,
}
struct Grant {
    depth: usize,
    file: i64,
    owner: i64,
    path: String,
    dir: bool,
    rights: i64,
}
fn allowed(ok: bool) -> Result<()> {
    ensure!(ok, "forbidden");
    Ok(())
}

// Follow every delegation back to the owner, including current group membership.
fn grant(db: &Connection, id: i64, uid: i64) -> Result<Grant> {
    let mut next = Some(id);
    let mut recipient = uid;
    let mut chain: Option<Grant> = None;
    for level in 1..=8 {
        let Some(key) = next else { break };
        let row=db.query_row("SELECT f.id,f.owner,f.path,f.dir,s.rights,s.issuer,s.parent_grant
       FROM shares s JOIN files f ON f.id=s.file
       WHERE s.id=?1 AND s.token IS NULL AND (s.uid=?2 OR s.gid IN(SELECT gid FROM members WHERE uid=?2))
       AND f.path NOT LIKE '/%' AND (s.expires IS NULL OR s.expires>unixepoch())",
       params![key,recipient],|r|Ok((Grant{depth:level,file:r.get(0)?,owner:r.get(1)?,path:r.get(2)?,dir:r.get(3)?,rights:r.get(4)?},r.get::<_,i64>(5)?,r.get::<_,Option<i64>>(6)?))).optional()?;
        let Some((g, issuer, parent)) = row else {
            anyhow::bail!("forbidden")
        };
        if let Some(ref mut child) = chain {
            child.depth = level;
            allowed(
                g.file == child.file && g.rights & RESHARE != 0 && child.rights & !g.rights == 0,
            )?;
        } else {
            chain = Some(g)
        }
        next = parent;
        recipient = issuer;
    }
    let g = chain.ok_or_else(|| anyhow::anyhow!("forbidden"))?;
    allowed(next.is_none() && recipient == g.owner && g.rights & READ != 0)?;
    Ok(g)
}
fn relative(g: &Grant, sub: &str) -> Result<String> {
    allowed(g.dir || sub.is_empty())?;
    clean(&join(&g.path, sub))
}
// Look up only the owner's current page. Never return tokens or recipient names.
pub(super) fn indicators(db: &Connection, uid: i64, items: &mut [Value]) -> Result<()> {
    let paths: Vec<_> = items
        .iter()
        .map(|item| {
            if item["grant"].as_i64().unwrap_or_default() != 0 || !item["trash"].is_null() {
                None
            } else {
                item["path"].as_str()
            }
        })
        .collect();
    let mut stmt = db.prepare(
        "SELECT p.key,s.token IS NOT NULL,s.gid IS NOT NULL,s.rights,s.expires-unixepoch(),s.parent_grant,s.issuer
         FROM json_each(?1) p CROSS JOIN files f CROSS JOIN shares s
         WHERE f.owner=?2 AND f.path=p.value AND s.file=f.id
         AND (s.expires IS NULL OR s.expires>unixepoch())")?;
    let mut rows = stmt.query(params![serde_json::to_string(&paths)?, uid])?;
    while let Some(row) = rows.next()? {
        if let Some(parent) = row.get::<_, Option<i64>>(5)? {
            if grant(db, parent, row.get(6)?).is_err() {
                continue;
            }
        }
        let status = &mut items[row.get::<_, usize>(0)?]["sharing"];
        if row.get::<_, bool>(1)? {
            status["link"] = json!(true);
            status["request"] = json!(row.get::<_, i64>(3)? == REQUEST);
            status["remaining"] = json!(row.get::<_, Option<i64>>(4)?);
        } else if row.get::<_, bool>(2)? {
            status["group"] = json!(true);
        } else {
            status["user"] = json!(true);
        }
    }
    Ok(())
}

// The owner sees the whole tree of grants. Other issuers see only their own grants.
fn outgoing(db: &Connection, root: &std::path::Path, uid: i64, a: &Args) -> Result<Value> {
    let tx = db.unchecked_transaction()?;
    let mut stmt = tx.prepare(
        "SELECT f.id,f.owner,f.path,f.dir,o.name,s.id,s.token IS NOT NULL,s.rights,s.expires,
         s.hash IS NOT NULL,u.name,g.name,s.parent_grant,s.issuer,i.name
         FROM shares s JOIN files f ON f.id=s.file JOIN users o ON o.id=f.owner
         LEFT JOIN users u ON u.id=s.uid LEFT JOIN groups g ON g.id=s.gid
         LEFT JOIN users i ON i.id=s.issuer
         WHERE (f.owner=?1 OR s.issuer=?1) AND f.path NOT LIKE '/%'
         AND (s.expires IS NULL OR s.expires>unixepoch())
         ORDER BY f.path COLLATE NOCASE,f.id,s.id",
    )?;
    let mut rows = stmt.query([uid])?;
    let mut items: Vec<Value> = Vec::new();
    let mut last = None;
    while let Some(r) = rows.next()? {
        let file: i64 = r.get(0)?;
        let own = r.get::<_, i64>(1)? == uid;
        let parent: Option<i64> = r.get(12)?;
        let issuer: Option<i64> = r.get(13)?;
        let inherited = if let Some(id) = parent {
            let Some(actor) = issuer else { continue };
            let Ok(source) = grant(&tx, id, actor) else {
                continue;
            };
            if source.file != file || source.rights & RESHARE == 0 {
                continue;
            }
            Some(source.rights)
        } else {
            None
        };
        if !own && inherited.is_none() {
            continue;
        }
        if last != Some(file) {
            let full: String = r.get(2)?;
            let name = full.rsplit('/').next().unwrap();
            let path = if own { full.as_str() } else { "" };
            items.push(
                json!({"id":file,"name":name,"dir":r.get::<_,bool>(3)?,"path":path,
             "mime":mime(&full),"owner":r.get::<_,String>(4)?,"grant":if own {None}else{parent},
             "rights":inherited,"readonly":fs::external(root,uid,path),"entries":[], "sharing":{}}),
            );
            last = Some(file);
        }
        let item = items.last_mut().unwrap();
        let rights: i64 = r.get(7)?;
        if r.get::<_, bool>(6)? {
            if !own {
                continue;
            }
            let expires: Option<u64> = r.get(8)?;
            item["link"] = json!({"expires":expires,"protected":r.get::<_,bool>(9)?,"preview":rights==PREVIEW,"request":rights==REQUEST});
            item["sharing"]["link"] = json!(true);
            item["sharing"]["request"] = json!(rights == REQUEST);
            item["sharing"]["remaining"] = json!(expires.map(|t| t.saturating_sub(now())));
        } else {
            let user: Option<String> = r.get(10)?;
            let group: Option<String> = r.get(11)?;
            item["sharing"][if user.is_some() { "user" } else { "group" }] = json!(true);
            item["entries"].as_array_mut().unwrap().push(json!({"id":r.get::<_,i64>(5)?,"user":user,
                "group":group,"rights":rights,"issuer":r.get::<_,Option<String>>(14)?,"mine":issuer==Some(uid),
                "parent":parent,"allowed":inherited}));
        }
    }
    let search = a.q.trim().to_lowercase();
    items.retain(|f| {
        let matches = |v: &Value| {
            v.as_str()
                .is_some_and(|s| s.to_lowercase().contains(&search))
        };
        (a.kind.is_empty() || f["sharing"][&a.kind] == true)
            && (search.is_empty()
                || matches(&f["path"])
                || matches(&f["name"])
                || matches(&f["owner"])
                || f["entries"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|e| matches(&e["user"]) || matches(&e["group"]) || matches(&e["issuer"])))
    });
    let total = items.len();
    let limit = if a.limit == 0 { 100 } else { a.limit.min(500) };
    let items = items
        .into_iter()
        .skip(a.offset)
        .take(limit)
        .collect::<Vec<_>>();
    Ok(json!({"items":items,"total":total,"more":total>a.offset.saturating_add(limit)}))
}

pub async fn manage(app: &App, who: &auth::Identity, a: Args, method: &str) -> Result<Response> {
    let uid = who.uid;
    let root = app.store.root.clone();
    let actor = who.name.clone();
    match method {
        "GET" => Ok(Json(
            app.store
                .read(move |db| outgoing(db, &root, uid, &a))
                .await?,
        )
        .into_response()),
        "DELETE" => {
            app.store
                .enqueue(move |c| {
                    let tx = c.transaction()?;
                    allowed(fs::id(&tx, uid, &a.path)? == a.id)?;
                    tx.execute("DELETE FROM shares WHERE file=?", [a.id])?;
                    audit(&tx, &root, &actor, "share:revoked_all", &a.path)?;
                    tx.commit()?;
                    Ok(())
                })
                .await?;
            Ok(StatusCode::NO_CONTENT.into_response())
        }
        _ => Ok(error(405, "Метод недоступен")),
    }
}

pub async fn grants(app: &App, who: &auth::Identity, a: Args, req: Request) -> Result<Response> {
    let uid = who.uid;
    let method = req.method().to_string();
    let store = &app.store;
    let root = store.root.clone();
    let actor = who.name.clone();
    if req.uri().path() == "/api/received" && method == "GET" {
        let result=store.read(move|db|{
 let mut q=db.prepare("SELECT s.id,u.name,f.size,f.mtime,s.gid IS NOT NULL FROM shares s JOIN files f ON f.id=s.file JOIN users u ON u.id=f.owner WHERE s.token IS NULL AND (s.uid=?1 OR s.gid IN (SELECT gid FROM members WHERE uid=?1)) ORDER BY f.path,s.id")?;
 let mut rows=q.query([uid])?;
 let mut out=Vec::new();
 while let Some(row)=rows.next()?{
 let id:i64=row.get(0)?;
 let Ok(g)=grant(db,id,uid) else{continue};
 let sharing=if row.get::<_,bool>(4)? {json!({"group":true})} else {json!({"user":true})};
 out.push(json!({"sharing":sharing,"grant":id,"rights":g.rights,"owner":row.get::<_,String>(1)?,"name":g.path.rsplit('/').next(),"path":"","dir":g.dir,"readonly":g.rights&EDIT==0,"size":row.get::<_,u64>(2)?,"modified":row.get::<_,i64>(3)?/1000000,"tags":[],"mime":mime(&g.path)}));
 }
 Ok(out)
 }).await?;
        return Ok(Json(result).into_response());
    }
    if method == "DELETE" {
        store.enqueue(move|c|{
 let tx=c.transaction()?;
 allowed(tx.execute("DELETE FROM shares WHERE id=?1 AND token IS NULL AND (issuer=?2 OR file IN (SELECT id FROM files WHERE owner=?2))",params![a.id,uid])?==1)?;
 audit(&tx,&root,&actor,"grant:revoked",&a.id.to_string())?;
 tx.commit()?;Ok(())
 }).await?;
        return Ok(StatusCode::NO_CONTENT.into_response());
    }
    let spec = if method == "POST" {
        Some(serde_json::from_slice::<GrantSpec>(
            &axum::body::to_bytes(req.into_body(), 8192).await?,
        )?)
    } else {
        ensure!(method == "GET");
        None
    };
    let result=store.enqueue(move|c|{
 let tx=c.transaction()?;
 let (file,parent,owner)=if a.grant>0{
 let g=grant(&tx,a.grant,uid)?;
 allowed(g.depth<8 && g.rights&RESHARE!=0 && a.path.is_empty() && spec.as_ref().is_none_or(|s|s.rights&!g.rights==0))?;
 (g.file,Some(a.grant),g.owner)
 }else{
 allowed(!fs::external(&root,uid,&a.path) || spec.as_ref().is_none_or(|s|s.rights==READ))?;
 (fs::id(&tx,uid,&a.path)?,None,uid)
 };
 if let Some(spec)=spec{
 ensure!(matches!(spec.rights,1|3|5|7));
 let (user,group)=match (spec.user,spec.group){
 (Some(name),None)=>{
 let target:i64=tx.query_row("SELECT id FROM users WHERE name=?",[name],|r|r.get(0))?;
 allowed(target!=uid && target!=owner)?;(Some(target),None)
 }
 (None,Some(name))=>(None,Some(tx.query_row("SELECT id FROM groups WHERE name=?",[name],|r|r.get::<_,i64>(0))?)),
 _=>anyhow::bail!("recipient")
 };
 // Changing a grant invalidates any delegated copies via ON DELETE CASCADE.
 tx.execute("DELETE FROM shares WHERE file=? AND uid IS ? AND gid IS ? AND issuer=? AND token IS NULL",params![file,user,group,uid])?;
 let id:i64=tx.query_row("INSERT INTO shares(id,file,uid,gid,rights,issuer,parent_grant) VALUES(1+(random() & 4503599627370495),?,?,?,?,?,?) RETURNING id",params![file,user,group,spec.rights,uid,parent],|r|r.get(0))?;
 audit(&tx,&root,&actor,"grant:created",&format!("{file}/{id}"))?;
 tx.commit()?;Ok(json!({"id":id}))
 }else{
 let mut q=tx.prepare("SELECT s.id,u.name,g.name,s.rights FROM shares s LEFT JOIN users u ON u.id=s.uid LEFT JOIN groups g ON g.id=s.gid WHERE file=? AND token IS NULL AND (issuer=? OR ?=?)")?;
 let rows=q.query_map(params![file,uid,uid,owner],|r|Ok(json!({"id":r.get::<_,i64>(0)?,"user":r.get::<_,Option<String>>(1)?,"group":r.get::<_,Option<String>>(2)?,"rights":r.get::<_,i64>(3)?})))?.collect::<rusqlite::Result<Vec<_>>>()?;
 Ok(json!(rows))
 }
 }).await?;
    Ok(Json(result).into_response())
}
fn send_file(file: std::fs::File, name: &str, download: bool) -> Result<Response> {
    let len = file.metadata()?.len();
    let stream = tokio_util::io::ReaderStream::new(tokio::fs::File::from_std(file));
    let mut r = Body::from_stream(stream).into_response();
    r.headers_mut()
        .insert(header::CONTENT_TYPE, mime(name).parse()?);
    r.headers_mut().insert(header::CONTENT_LENGTH, len.into());
    r.headers_mut().insert(
        "content-security-policy",
        "sandbox; default-src 'none'".parse()?,
    );
    if download
        || !matches!(
            mime(name).split('/').next(),
            Some("image" | "video" | "audio")
        ) && !matches!(mime(name).as_str(), "text/plain" | "application/pdf")
    {
        r.headers_mut().insert(
            header::CONTENT_DISPOSITION,
            format!(
                "attachment; filename*=UTF-8''{}",
                dav::encode(name.rsplit('/').next().unwrap())
            )
            .parse()?,
        );
    }
    Ok(r)
}
pub async fn scoped(
    app: &App,
    uid: i64,
    mut a: Args,
    req: Request,
    permit: tokio::sync::OwnedSemaphorePermit,
) -> Result<Response> {
    let method = req.method().to_string();
    let route = req.uri().path().to_owned();
    let s = &app.store;
    let root = s.root.clone();
    let key = a.grant;
    allowed(!a.zip && a.view.is_empty() && a.to.is_empty())?;
    if method == "GET" && route == "/api/files" {
        let result = s
            .read(move |c| {
                let tx = c.unchecked_transaction()?;
                let g = grant(&tx, key, uid)?;
                allowed(g.dir)?;
                a.path = relative(&g, &a.path)?;
                let mut page = listing(&tx, &a, g.owner)?;
                page["readonly"] = json!(g.rights & EDIT == 0);
                for f in page["items"].as_array_mut().unwrap() {
                    let path = f["path"]
                        .as_str()
                        .unwrap()
                        .strip_prefix(&format!("{}/", g.path))
                        .ok_or_else(|| anyhow::anyhow!("forbidden"))?
                        .to_owned();
                    f["path"] = json!(path);
                    f["grant"] = json!(key);
                    f["rights"] = json!(g.rights);
                    f["readonly"] = json!(g.rights & EDIT == 0);
                    f["favorite"] = json!(false);
                    f["tags"] = json!([]);
                }
                Ok(page)
            })
            .await?;
        return Ok(Json(result).into_response());
    }
    if method == "GET" && route == "/api/content" {
        let (file, path) = s
            .enqueue(move |c| {
                let g = grant(c, key, uid)?;
                let path = relative(&g, &a.path)?;
                let p = fs::file(&root.join("files").join(g.owner.to_string()), &path)?;
                ensure!(p.is_file());
                Ok((std::fs::File::open(p)?, path))
            })
            .await?;
        return Ok(hold(send_file(file, &path, a.download)?, permit));
    }
    allowed(route == "/api/files" && matches!(method.as_str(), "PUT" | "POST" | "DELETE"))?;
    let sub = a.path;
    let valid = move |db: &Connection| -> Result<(i64, String)> {
        let g = grant(db, key, uid)?;
        allowed(
            g.rights & EDIT != 0
                && (if g.dir {
                    !sub.is_empty()
                } else {
                    method == "PUT"
                }),
        )?;
        Ok((g.owner, relative(&g, &sub)?))
    };
    let check = valid.clone();
    s.read(check).await?;
    let op = match req.method().as_str() {
        "POST" => Op::Mkdir,
        "DELETE" => Op::Delete,
        _ => Op::Put(upload(&root, req, u64::MAX).await?),
    };
    s.enqueue(move |c| {
        let (owner, target) = valid(c)?;
        fs::mutate_as(c, &root, owner, &target, op, &uid.to_string())
    })
    .await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}
async fn upload(
    root: &std::path::Path,
    req: Request,
    limit: u64,
) -> Result<tempfile::NamedTempFile> {
    let tmp = tempfile::NamedTempFile::new_in(root.join("tmp"))?;
    let mut out = tokio::fs::File::from_std(tmp.reopen()?);
    let mut stream = req.into_body().into_data_stream();
    let mut n = 0u64;
    while let Some(chunk) = stream.next().await {
        let bytes = chunk?;
        n = n.saturating_add(bytes.len() as u64);
        ensure!(n <= limit, "too large");
        out.write_all(&bytes).await?;
    }
    out.flush().await?;
    Ok(tmp)
}
pub async fn links(
    app: &App,
    who: &auth::Identity,
    path: String,
    req: Request,
) -> Result<Response> {
    let uid = who.uid;
    if req.method() == "GET" {
        let link=app.store.read(move|db|{
            let (token,mode):(String,i64)=db.query_row("SELECT s.token,s.rights FROM shares s JOIN files f ON f.id=s.file WHERE f.owner=? AND f.path=? AND s.token IS NOT NULL AND (s.expires IS NULL OR s.expires>unixepoch())",params![uid,path],|r|Ok((r.get(0)?,r.get(1)?)))?;
            let prefix=if mode==REQUEST {"request"} else {"s"};
            Ok(json!({"url":format!("/{prefix}/{token}")}))
        }).await?;
        return Ok(Json(link).into_response());
    }
    let delete = req.method() == "DELETE";
    let raw = axum::body::to_bytes(req.into_body(), 8192).await?;
    let spec: LinkSpec = if raw.is_empty() {
        LinkSpec::default()
    } else {
        serde_json::from_slice(&raw)?
    };
    let ttl = spec.seconds.unwrap_or(86400);
    ensure!(ttl <= 31536000);
    let limit = spec.max_bytes.unwrap_or(10485760);
    let mut types = spec.types;
    if types.is_empty() {
        types = vec![
            "jpg".into(),
            "jpeg".into(),
            "png".into(),
            "pdf".into(),
            "txt".into(),
        ]
    }
    ensure!(
        types
            .iter()
            .all(|t| matches!(t.as_str(), "jpg" | "jpeg" | "png" | "webp" | "pdf" | "txt"))
            && (1..=1073741824).contains(&limit)
    );
    let hash = if spec.password.is_empty() {
        None
    } else {
        ensure!((8..=256).contains(&spec.password.len()));
        let permit = app
            .cpu
            .clone()
            .try_acquire_owned()
            .map_err(|_| anyhow::anyhow!("queue full"))?;
        Some(
            tokio::task::spawn_blocking(move || -> Result<String> {
                let _permit = permit;
                let salt = SaltString::encode_b64(Uuid::new_v4().as_bytes())?;
                Ok(Argon2::default()
                    .hash_password(spec.password.as_bytes(), &salt)?
                    .to_string())
            })
            .await??,
        )
    };
    let root = app.store.root.clone();
    let result=app.store.enqueue(move|c|{
 let tx=c.transaction()?;
 let f=fs::id(&tx,uid,&path)?;
 let p=fs::file(&root.join("files").join(uid.to_string()),&path)?;
 allowed(delete || !spec.request || !fs::external(&root,uid,&path))?;
 tx.execute("DELETE FROM shares WHERE file=? AND token IS NOT NULL",[f])?;
 let mut url=String::new();
 let expires=(!delete && ttl!=0).then(||now()+ttl);
 if !delete{
 ensure!(if spec.request{p.is_dir()}else{p.is_file() || (p.is_dir() && !spec.no_download)});
 let rights=if spec.request{REQUEST}else if p.is_dir(){FOLDER}else if spec.no_download{PREVIEW}else{READ};
 let token=Uuid::new_v4().simple().to_string();
 tx.execute("INSERT INTO shares(file,token,rights,expires,hash,issuer,max_bytes,types) VALUES(?,?,?,?,?,?,?,?)",params![f,token,rights,expires,hash,uid,limit,types.join(",")])?;
 url=if spec.request{format!("/request/{token}")}else{format!("/s/{token}")};
 }
 audit(&tx,&root,&uid.to_string(),"share:changed",&path)?;
 tx.commit()?;Ok(json!({"url":url,"expires":expires}))
 }).await?;
    Ok(Json(result).into_response())
}
struct Link {
    owner: i64,
    path: String,
    rights: i64,
    hash: Option<String>,
    limit: u64,
    types: String,
}
fn lookup(db: &Connection, token: &str) -> Result<Link> {
    Ok(db.query_row("SELECT f.owner,f.path,s.rights,s.hash,coalesce(s.max_bytes,0),coalesce(s.types,'') FROM shares s JOIN files f ON f.id=s.file WHERE s.token=? AND (s.expires IS NULL OR s.expires>unixepoch()) AND f.path NOT LIKE '/%'",[token],|r|Ok(Link{owner:r.get(0)?,path:r.get(1)?,rights:r.get(2)?,hash:r.get(3)?,limit:r.get(4)?,types:r.get(5)?}))?)
}
fn folder_page(
    db: &Connection,
    owner: i64,
    path: &str,
    sub: &str,
    offset: usize,
) -> Result<Response> {
    use std::fmt::Write;
    const PAGE: usize = 100;
    let args = Args {
        path: path.into(),
        offset,
        limit: PAGE,
        ..Default::default()
    };
    let page = listing(db, &args, owner)?;
    let items = page["items"].as_array().unwrap();
    let name = path.rsplit('/').next().unwrap();
    let mut html = format!("<h1>{}</h1>", dav::xml(name));
    if !sub.is_empty() {
        write!(
            html,
            "<nav><a href=\"?path={}\">← На уровень выше</a></nav>",
            dav::encode(cloud_core::parent(sub))
        )?;
    }
    html.push_str("<section>");
    if items.is_empty() {
        html.push_str("<p>Нет файлов на этой странице</p>");
    }
    for item in items {
        let name = item["name"].as_str().unwrap();
        let target = dav::encode(&join(sub, name));
        let (class, action) = if item["dir"] == true {
            ("folder", "Открыть")
        } else {
            ("file", "Скачать")
        };
        write!(
            html,
            r#"<a class="{class}" href="?path={target}"><i></i><span>{}</span><small>{action}</small></a>"#,
            dav::xml(name)
        )?;
    }
    html.push_str("</section><nav>");
    let current = dav::encode(sub);
    if offset > 0 {
        write!(
            html,
            r#"<a href="?path={current}&amp;offset={}">← Назад</a>"#,
            offset.saturating_sub(PAGE)
        )?;
    }
    write!(
        html,
        "Страница {} · Всего {}",
        offset / PAGE + 1,
        page["total"]
    )?;
    if page["more"] == true {
        write!(
            html,
            r#"<a href="?path={current}&amp;offset={}">Далее →</a>"#,
            offset + PAGE
        )?;
    }
    html.push_str("</nav>");
    Ok(([
        ("referrer-policy","no-referrer"),
        ("content-security-policy","default-src 'none'; style-src 'unsafe-inline'; frame-ancestors 'none'; base-uri 'none'"),
    ], Html(include_str!("../../web/shared.html").replace("<!--content-->",&html))).into_response())
}

pub async fn public(app: &App, a: Args, req: Request) -> Result<Response> {
    let route = req.uri().path();
    let form = route.starts_with("/request/");
    let token = route
        .strip_prefix(if form { "/request/" } else { "/s/" })
        .unwrap()
        .to_owned();
    ensure!(token.len() == 32 && token.bytes().all(|b| b.is_ascii_hexdigit()));
    let permit = app
        .io
        .clone()
        .try_acquire_owned()
        .map_err(|_| anyhow::anyhow!("queue full"))?;
    let key = token.clone();
    let info = app.store.read(move |c| lookup(c, &key)).await?;
    let root = app.store.root.clone();
    allowed(info.rights != REQUEST || !fs::external(&root, info.owner, &info.path))?;
    if form {
        allowed(info.rights == REQUEST && req.method() == "GET")?;
        let mut r = Html(include_str!("../../web/request.html")).into_response();
        r.headers_mut()
            .insert("referrer-policy", "no-referrer".parse()?);
        return Ok(r);
    }
    if let Some(hash) = info.hash {
        let pass = hdr(&req, "authorization")
            .strip_prefix("Basic ")
            .and_then(|b| STANDARD.decode(b).ok())
            .and_then(|b| String::from_utf8(b).ok())
            .and_then(|s| s.split_once(':').map(|(_, p)| p.to_string()));
        let valid = if let Some(password) = pass {
            let slot = app
                .cpu
                .clone()
                .try_acquire_owned()
                .map_err(|_| anyhow::anyhow!("queue full"))?;
            tokio::task::spawn_blocking(move || {
                let _slot = slot;
                PasswordHash::new(&hash).is_ok_and(|hash| {
                    Argon2::default()
                        .verify_password(password.as_bytes(), &hash)
                        .is_ok()
                })
            })
            .await?
        } else {
            false
        };
        if !valid {
            let mut r = error(401, "Нужен пароль ссылки");
            r.headers_mut().insert(
                header::WWW_AUTHENTICATE,
                "Basic realm=\"MyCloud link\", charset=\"UTF-8\"".parse()?,
            );
            return Ok(r);
        }
    }
    if info.rights == REQUEST {
        allowed(req.method() == "PUT" && hdr(&req, "x-cloud") == "1")?;
        let name = clean(&a.path)?;
        ensure!(!name.is_empty() && !name.contains('/') && name.len() <= 215);
        let ext = name
            .rsplit_once('.')
            .map(|(_, v)| v.to_ascii_lowercase())
            .unwrap_or_default();
        ensure!(info.types.split(',').any(|t| t == ext), "invalid type");
        if let Some(n) = req.headers().get(header::CONTENT_LENGTH) {
            ensure!(n.to_str()?.parse::<u64>()? <= info.limit, "too large")
        }
        let tmp = upload(&root, req, info.limit).await?;
        let check = tmp.reopen()?;
        tokio::task::spawn_blocking(move || validate_upload(check, &ext)).await??;
        app.store
            .enqueue(move |c| {
                let link = lookup(c, &token)?;
                allowed(link.rights == REQUEST)?;
                let dst = join(&link.path, &format!("{}-{name}", Uuid::new_v4().simple()));
                let path = fs::file(&root.join("files").join(link.owner.to_string()), &dst)?;
                ensure!(!path.try_exists()?, "exists");
                fs::mutate_as(c, &root, link.owner, &dst, Op::Put(tmp), "file-request")
            })
            .await?;
        return Ok(StatusCode::CREATED.into_response());
    }
    allowed(req.method() == "GET" && matches!(info.rights, READ | PREVIEW | FOLDER))?;
    let sub = clean(&a.path)?;
    allowed(sub.is_empty() || info.rights == FOLDER)?;
    enum Target {
        Page(Response),
        File(std::fs::File, String),
    }
    let target = app
        .store
        .read(move |c| {
            let tx = c.unchecked_transaction()?;
            let link = lookup(&tx, &token)?;
            let base = root.join("files").join(link.owner.to_string());
            let path = clean(&join(&link.path, &sub))?;
            let p = fs::file(&base, &path)?;
            if link.rights == FOLDER {
                ensure!(fs::file(&base, &link.path)?.is_dir());
                if p.is_dir() {
                    return Ok(Target::Page(folder_page(
                        &tx, link.owner, &path, &sub, a.offset,
                    )?));
                }
            }
            ensure!(p.is_file());
            Ok(Target::File(std::fs::File::open(p)?, path))
        })
        .await?;
    let (file, path) = match target {
        Target::Page(page) => return Ok(page),
        Target::File(file, path) => (file, path),
    };
    if info.rights == PREVIEW {
        allowed(!a.download)?;
        if let Some(kind) = cloud_core::camera_mime(&path) {
            let jpeg = app.camera.render(app, file, kind).await?;
            return Ok(([(header::CONTENT_TYPE, "image/jpeg")], jpeg).into_response());
        }
        let slot = app
            .cpu
            .clone()
            .try_acquire_owned()
            .map_err(|_| anyhow::anyhow!("queue full"))?;
        return tokio::task::spawn_blocking(move || -> Result<Response> {
            let _slot = slot;
            match mime(&path).as_str() {
                "image/jpeg" | "image/png" | "image/gif" | "image/webp" => Ok((
                    [(header::CONTENT_TYPE, "image/jpeg")],
                    cloud_media::thumbnail(file, 800)?,
                )
                    .into_response()),
                "text/plain" => {
                    use std::io::Read;
                    let mut data = Vec::new();
                    let excerpt = (file.metadata()?.len() / 2).min(2048);
                    file.take(excerpt).read_to_end(&mut data)?;
                    Ok(format!(
                        "Предпросмотр · {}\n\n{}",
                        path.rsplit('/').next().unwrap(),
                        String::from_utf8_lossy(&data)
                    )
                    .into_response())
                }
                _ => Ok(format!(
                    "Скачивание отключено. Размер файла {} байт.",
                    file.metadata()?.len()
                )
                .into_response()),
            }
        })
        .await?;
    }
    Ok(hold(send_file(file, &path, true)?, permit))
}
fn validate_upload(mut f: std::fs::File, ext: &str) -> Result<()> {
    use std::io::Read;
    let mut bytes = [0; 512];
    let n = f.read(&mut bytes)?;
    let b = &bytes[..n];
    let ok = match ext {
        "png" => b.starts_with(b"\x89PNG\r\n\x1a\n"),
        "jpg" | "jpeg" => b.starts_with(b"\xff\xd8\xff"),
        "pdf" => b.starts_with(b"%PDF-"),
        "webp" => b.starts_with(b"RIFF") && b.get(8..12) == Some(b"WEBP"),
        "txt" => {
            let mut valid = n > 0 && !b.contains(&0);
            while valid {
                let n = f.read(&mut bytes)?;
                if n == 0 {
                    break;
                }
                valid = !bytes[..n].contains(&0);
            }
            valid
        }
        _ => false,
    };
    ensure!(ok, "invalid type");
    Ok(())
}

pub(super) fn media_scopes(c: &Connection, uid: i64) -> Result<Value> {
    let mut q=c.prepare("SELECT id FROM shares WHERE token IS NULL AND (uid=?1 OR gid IN (SELECT gid FROM members WHERE uid=?1))")?;
    let ids = q.query_map([uid], |r| r.get::<_, i64>(0))?;
    let mut out = Vec::new();
    for id in ids {
        let id = id?;
        if let Ok(g) = grant(c, id, uid) {
            if g.owner != uid {
                out.push(json!([id, g.owner, g.path, g.dir]))
            }
        }
    }
    Ok(Value::Array(out))
}
pub(super) fn media_target(c: &Connection, uid: i64, key: i64, sub: &str) -> Result<(i64, String)> {
    if key == 0 {
        return Ok((uid, sub.to_owned()));
    }
    let g = grant(c, key, uid)?;
    Ok((g.owner, relative(&g, sub)?))
}

// Resolve a stored file ID against the *current* grant. A recipient must never
// see the owner's ancestors, even after a rename or a change of folder scope.
pub(super) fn duplicate_path(
    db: &Connection,
    uid: i64,
    key: i64,
    owner: i64,
    path: &str,
) -> Result<String> {
    if key == 0 {
        allowed(uid == owner)?;
        return Ok(path.to_owned());
    }
    let g = grant(db, key, uid)?;
    allowed(g.owner == owner)?;
    if g.dir {
        Ok(path
            .strip_prefix(&format!("{}/", g.path))
            .ok_or_else(|| anyhow::anyhow!("forbidden"))?
            .to_owned())
    } else {
        allowed(path == g.path)?;
        Ok(String::new())
    }
}

pub(super) fn upload_target(
    db: &Connection,
    uid: i64,
    key: i64,
    sub: &str,
) -> Result<(i64, String)> {
    if key == 0 {
        ensure!(!sub.is_empty());
        return Ok((uid, sub.to_owned()));
    }
    let g = grant(db, key, uid)?;
    allowed(g.rights & EDIT != 0 && (!g.dir || !sub.is_empty()))?;
    Ok((g.owner, relative(&g, sub)?))
}
