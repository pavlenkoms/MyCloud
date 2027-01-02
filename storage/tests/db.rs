use anyhow::Result;
use cloud_storage::*;
#[tokio::test]
async fn repositories() -> Result<()> {
    let d = tempfile::tempdir()?;
    let s = Store::open(d.path())?;
    let root = s.root.clone();
    s.enqueue(move |c| {
        integrity(c)?;
        assert_eq!(
            c.query_row("pragma journal_mode", [], |r| r.get::<_, String>(0))?,
            "wal"
        );
        assert_eq!(
            c.query_row("pragma foreign_keys", [], |r| r.get::<_, i64>(0))?,
            1
        );
        let u = c.add_user("u", "hash")?;
        let f = c.add_file("f", u, "")?;
        macro_rules! check {
            ($id:expr,$get:ident,$put:ident,$del:ident,$value:expr) => {{
                let id = $id;
                assert_eq!(c.$get(id)?.unwrap(), $value);
                assert!(c.$put(id, "new")?);
                assert_eq!(c.$get(id)?.unwrap(), "new");
                assert!(c.$del(id)?);
                assert!(c.$get(id)?.is_none());
            }};
        }
        check!(
            c.add_share("s", f)?,
            share_token,
            rotate_share,
            delete_share,
            "s"
        );
        check!(c.add_tag("tag")?, tag, rename_tag, delete_tag, "tag");
        check!(
            c.add_trash("o", f)?,
            original,
            change_original,
            delete_trash,
            "o"
        );
        check!(f, file_path, change_path, delete_file, "f");
        check!(u, user_name, rename_user, delete_user, "u");
        audit(c, &root, "test", "create", "a\nb")?;
        let lines = std::fs::read_to_string(root.join("audit.jsonl"))?;
        assert_eq!(lines.lines().count(), 1);
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&lines)?["event"],
            "create"
        );
        Ok(())
    })
    .await
}
#[tokio::test]
async fn parallel() -> Result<()> {
    let d = tempfile::tempdir()?;
    let s = Store::open(d.path())?;
    let mut tasks = tokio::task::JoinSet::new();
    for i in 0..100 {
        let s = s.clone();
        tasks.spawn(async move { s.enqueue(move |db| db.add_tag(&format!("t{i}"))).await });
    }
    while let Some(t) = tasks.join_next().await {
        t??;
    }
    let (start, ready) = tokio::sync::oneshot::channel();
    let (release, wait) = std::sync::mpsc::channel();
    let writer = s.clone();
    let job = tokio::spawn(async move {
        writer
            .enqueue(move |db| {
                let tx = db.transaction()?;
                tx.add_tag("pending")?;
                start.send(()).unwrap();
                wait.recv_timeout(std::time::Duration::from_secs(3))?;
                tx.commit()?;
                Ok(())
            })
            .await
    });
    ready.await?;
    assert_eq!(
        s.read(|c| Ok(c.query_row("SELECT count(*) FROM tags", [], |r| r.get::<_, usize>(0))?))
            .await?,
        100
    );
    release.send(())?;
    job.await??;
    Ok(())
}

#[tokio::test]
async fn batched_uploads_isolate_conflicts_and_undo_failed_commit() -> Result<()> {
    use std::io::Write;
    let dir = tempfile::tempdir()?;
    let store = Store::open(dir.path())?;
    let root = store.root.clone();
    store.enqueue(move|c|{
        let owner=c.add_user("alice","hash")?;
        let home=root.join("files").join(owner.to_string());
        std::fs::create_dir_all(&home)?;
        let make=|path:&str,bytes:&[u8]|->Result<fs::Upload>{
            let mut tmp=tempfile::NamedTempFile::new_in(root.join("tmp"))?;
            tmp.write_all(bytes)?;
            Ok(fs::Upload{owner,path:path.into(),tmp})
        };
        let outcomes=fs::create_batch(c,&root,vec![
            make("a",b"first")?,make("a",b"wrong")?,make("no-parent/b",b"failed")?,make("b",b"second")?
        ])?;
        assert_eq!(outcomes.iter().map(Result::is_ok).collect::<Vec<_>>(),[true,false,false,true]);
        assert_eq!(std::fs::read(home.join("a"))?,b"first");
        assert_eq!(std::fs::read(home.join("b"))?,b"second");
        c.execute_batch("CREATE TABLE fault(uid INTEGER REFERENCES users(id) DEFERRABLE INITIALLY DEFERRED);
            CREATE TRIGGER reject_batch AFTER INSERT ON files BEGIN INSERT INTO fault VALUES(-1); END;")?;
        assert!(fs::create_batch(c,&root,vec![make("c",b"C")?,make("d",b"D")?]).is_err());
        assert_eq!(quota::usage(c,&root,owner)?["live"],11);
        assert!(!home.join("c").exists()&&!home.join("d").exists());
        assert_eq!(c.query_row("SELECT count(*) FROM files",[],|r|r.get::<_,usize>(0))?,2);
        assert_eq!(c.query_row("SELECT count(*) FROM audit_log",[],|r|r.get::<_,usize>(0))?,2);
        assert_eq!(std::fs::read_to_string(root.join("audit.jsonl"))?.lines().count(),2);
        integrity(c)
    }).await
}

#[tokio::test]
async fn subscriptions_follow_commits_only() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let store = Store::open(dir.path())?;
    let mut a = store.subscribe();
    let mut b = store.subscribe();
    let root = store.root.clone();
    store.enqueue(move|c|{
        let owner=c.add_user("alice","unused")?;
        std::fs::create_dir(root.join("files/1"))?;
        let tx=c.transaction()?;
        tx.execute("INSERT INTO audit_log(created,actor,event,path) VALUES(1,'test','files:node:created','rollback')",[])?;
        tx.rollback()?;
        let tmp=||tempfile::NamedTempFile::new_in(root.join("tmp"));
        let uploads=vec![fs::Upload{owner,path:"x".into(),tmp:tmp()?},fs::Upload{owner,path:"x".into(),tmp:tmp()?}];
        let results=fs::create_batch(c,&root,uploads)?;
        assert!(results[0].is_ok() && results[1].is_err());
        fs::mutate(c,&root,owner,"x",fs::Op::Put(tmp()?))?;
        fs::mutate(c,&root,owner,"x",fs::Op::Move("y".into()))?;
        fs::mutate(c,&root,owner,"y",fs::Op::Delete)
    }).await?;
    let mut last = 0;
    for (event, path) in [
        ("created", "x"),
        ("updated", "x"),
        ("moved", "y"),
        ("deleted", "y"),
    ] {
        let received = tokio::time::timeout(std::time::Duration::from_secs(2), a.recv()).await??;
        assert_eq!(received.id, b.try_recv()?.id);
        assert!(received.id > last);
        last = received.id;
        assert_eq!(received.event, format!("files:node:{event}"));
        assert_eq!(received.path, path);
    }
    assert!(a.is_empty() && b.is_empty());
    Ok(())
}
