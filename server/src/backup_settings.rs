//! Admin-only bridge to the scheduler installed by the operator.
use super::*;
use std::process::Stdio;
use tokio::{io::AsyncWriteExt, process::Command, time::timeout};

static SLOT: Semaphore = Semaphore::const_new(1);

pub async fn handle(app: &App, req: Request, session: &auth::Session) -> Result<Response> {
    let Some(helper) = std::env::var_os("CLOUD_BACKUP_HELPER") else {
        return Ok(error(404, "Планировщик не установлен"));
    };
    let status = req.uri().path() == "/api/backup-status";
    let save = req.method() == "PUT";
    let body = if save {
        Some(axum::body::to_bytes(req.into_body(), 8192).await?)
    } else {
        None
    };
    if save
        && (!admin::current(app, &session.who).await?
            || !admin::live(&app.sessions.lock().unwrap(), session))
    {
        return Ok(error(403, "Недостаточно прав"));
    }
    let actor = session.who.name.clone();
    let Ok(_slot) = SLOT.try_acquire() else {
        return Ok(busy());
    };
    let run = async {
        let mut child = Command::new("/usr/bin/python3")
            .args(["-E", "-s", "-B"])
            .arg(helper)
            .arg(if status {
                "web-status"
            } else if save {
                "web-save"
            } else {
                "web-show"
            })
            .kill_on_drop(true)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        if let Some(mut stdin) = child.stdin.take() {
            if let Some(bytes) = body {
                stdin.write_all(&bytes).await?;
            }
        }
        child.wait_with_output().await
    };
    let Ok(Ok(output)) = timeout(std::time::Duration::from_secs(25), run).await else {
        return Ok(error(503, "Нет ответа от планировщика. Обновите настройки"));
    };
    match output.status.code() {
        Some(0) => {
            let response: Value = serde_json::from_slice(&output.stdout)?;
            if save {
                let root = app.store.root.clone();
                app.store
                    .enqueue(move |db| {
                        cloud_storage::audit(db, &root, &actor, "backup:settings_changed", "")
                    })
                    .await?;
            }
            Ok(Json(response).into_response())
        }
        Some(2) => Ok(error(
            400,
            "Проверьте параметры, путь к папке на отдельном диске и свободное место",
        )),
        Some(3) => Ok(error(
            409,
            "Настройки изменились или идёт копирование. Откройте настройки заново",
        )),
        Some(4) => Ok(error(
            503,
            "Не удалось настроить таймер. Проверьте состояние службы",
        )),
        _ => Ok(error(503, "Планировщик недоступен")),
    }
}
