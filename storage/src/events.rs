//! Committed node operations in SQLite audit order. No file data or credentials.
use super::*;
use tokio::sync::broadcast;

#[derive(Clone, Debug)]
pub struct NodeEvent {
    pub id: i64,
    pub time: u64,
    pub actor: String,
    pub event: String,
    pub path: String,
}
pub type Subscription = broadcast::Receiver<Arc<NodeEvent>>;
pub(super) type Bus = broadcast::Sender<Arc<NodeEvent>>;

pub(super) fn latest(db: &Connection) -> Result<i64> {
    Ok(db
        .prepare_cached("SELECT coalesce(max(id),0) FROM audit_log")?
        .query_row([], |r| r.get(0))?)
}

// Called between writer jobs, outside transactions. Rolled back savepoints are invisible.
pub(super) fn publish(db: &Connection, bus: &Bus, cursor: &mut i64) -> Result<()> {
    let end = latest(db)?;
    if end == *cursor {
        return Ok(());
    }
    if bus.receiver_count() > 0 {
        let mut stmt=db.prepare_cached("SELECT id,created,actor,event,path FROM audit_log WHERE id>? AND event GLOB 'files:node:*' ORDER BY id")?;
        let mut rows = stmt.query([*cursor])?;
        while let Some(row) = rows.next()? {
            let item = NodeEvent {
                id: row.get(0)?,
                time: row.get(1)?,
                actor: row.get(2)?,
                event: row.get(3)?,
                path: row.get(4)?,
            };
            *cursor = item.id;
            let _ = bus.send(Arc::new(item));
        }
    }
    *cursor = end;
    Ok(())
}
