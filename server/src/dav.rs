use super::*;
use percent_encoding::{percent_decode_str, utf8_percent_encode, NON_ALPHANUMERIC};

pub fn encode(s: &str) -> String {
    const ESC: percent_encoding::AsciiSet = NON_ALPHANUMERIC
        .remove(b'.')
        .remove(b'-')
        .remove(b'_')
        .remove(b'~');
    utf8_percent_encode(s, &ESC).to_string()
}
pub fn path(route: &str, root: &str) -> Result<String> {
    clean(
        &percent_decode_str(
            route
                .strip_prefix(root)
                .ok_or_else(|| anyhow::anyhow!("destination"))?,
        )
        .decode_utf8()?,
    )
}
pub(super) fn xml(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}
pub async fn props(
    s: &Store,
    a: &Args,
    method: &str,
    depth: &str,
    uid: i64,
    root: &str,
) -> Result<Response> {
    if method == "OPTIONS" {
        return Ok((
            [
                ("dav", "1"),
                (
                    "allow",
                    "OPTIONS, PROPFIND, REPORT, GET, HEAD, PUT, MKCOL, COPY, MOVE, DELETE",
                ),
            ],
            "",
        )
            .into_response());
    }
    let report = method == "REPORT";
    let dir = a.path.clone();
    let base = s.root.join("files").join(uid.to_string());
    let p = resolve(&base, &dir)?;
    if !p.exists() {
        return Ok(error(404, "Не найдено"));
    }
    let mut items = vec![];
    if !report {
        let m = p.metadata()?;
        items.push(json!({"path":dir,"dir":m.is_dir(),"size":m.len(),"modified":m.modified()?.duration_since(std::time::UNIX_EPOCH)?.as_millis()}))
    }
    if report || p.is_dir() && depth != "0" {
        items.extend(
            s.read(move |db| {
                let mut q = Args {
                    path: dir,
                    view: if report {
                        "favorites".into()
                    } else {
                        "".into()
                    },
                    limit: 500,
                    ..Default::default()
                };
                let mut out = vec![];
                loop {
                    let page = listing(db, &q, uid)?;
                    out.extend(page["items"].as_array().unwrap().iter().cloned());
                    if page["more"] != true {
                        break;
                    }
                    q.offset += 500;
                }
                Ok(out)
            })
            .await?,
        );
    }
    let mut body = String::from(
        r#"<?xml version="1.0" encoding="utf-8"?><d:multistatus xmlns:d="DAV:" xmlns:oc="http://owncloud.org/ns">"#,
    );
    for item in items {
        let path = item["path"].as_str().unwrap();
        let folder = item["dir"] == true;
        let permissions = if fs::external(&s.root, uid, path) {
            "R"
        } else {
            "RDNVWCK"
        };
        let href = format!(
            "{root}{}{}",
            path.split('/').map(encode).collect::<Vec<_>>().join("/"),
            if folder && !path.is_empty() { "/" } else { "" }
        );
        let kind = if folder { "<d:collection/>" } else { "" };
        let content = if folder {
            "httpd/unix-directory".into()
        } else {
            mime(path)
        };
        let name = xml(path.rsplit('/').next().unwrap());
        let size = &item["size"];
        let time = &item["modified"];
        let fav = i32::from(item["favorite"] == true);
        body.push_str(&format!(r#"<d:response><d:href>{href}</d:href><d:propstat><d:prop><d:displayname>{name}</d:displayname><d:resourcetype>{kind}</d:resourcetype><d:getcontentlength>{size}</d:getcontentlength><d:getcontenttype>{content}</d:getcontenttype><d:getetag>"{time}-{size}"</d:getetag><oc:permissions>{permissions}</oc:permissions><oc:favorite>{fav}</oc:favorite></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>"#));
    }
    body.push_str("</d:multistatus>");
    Ok((
        StatusCode::MULTI_STATUS,
        [(header::CONTENT_TYPE, "application/xml; charset=utf-8")],
        body,
    )
        .into_response())
}
