-- A committed index mutation and its journal record share the same transaction.
-- Retain a previous path only for scope checks on moves and deletions.
CREATE TABLE IF NOT EXISTS sync_log (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    owner INTEGER NOT NULL,
    file INTEGER NOT NULL,
    old_path TEXT
);
CREATE INDEX IF NOT EXISTS sync_owner ON sync_log(owner,seq);
CREATE TABLE IF NOT EXISTS sync_identity (
    singleton INTEGER PRIMARY KEY CHECK(singleton=1),
    grant_epoch INTEGER NOT NULL,
    secret BLOB NOT NULL CHECK(length(secret)=32)
);
INSERT OR REPLACE INTO sync_identity VALUES(1,0,randomblob(32));
-- Invalidate delegated cursors too, even if an ID or membership is reused.
CREATE TRIGGER IF NOT EXISTS sync_members_delete AFTER DELETE ON members
BEGIN
    UPDATE sync_identity SET grant_epoch=grant_epoch+1;
END;
CREATE TRIGGER IF NOT EXISTS sync_members_update AFTER UPDATE ON members
BEGIN
    UPDATE sync_identity SET grant_epoch=grant_epoch+1;
END;
CREATE TRIGGER IF NOT EXISTS sync_shares_delete AFTER DELETE ON shares
WHEN OLD.token IS NULL
BEGIN
    UPDATE sync_identity SET grant_epoch=grant_epoch+1;
END;
CREATE TRIGGER IF NOT EXISTS sync_shares_update AFTER UPDATE ON shares
WHEN OLD.token IS NULL
BEGIN
    UPDATE sync_identity SET grant_epoch=grant_epoch+1;
END;
CREATE TRIGGER IF NOT EXISTS sync_created AFTER INSERT ON files
WHEN NEW.path NOT GLOB '/*'
BEGIN
    INSERT INTO sync_log(owner,file) VALUES(NEW.owner,NEW.id);
END;
CREATE TRIGGER IF NOT EXISTS sync_updated AFTER UPDATE OF path,dir,size,mtime,inode ON files
WHEN (OLD.path NOT GLOB '/*' OR NEW.path NOT GLOB '/*')
 AND (OLD.path,OLD.dir,OLD.size,OLD.mtime,OLD.inode)
     IS NOT (NEW.path,NEW.dir,NEW.size,NEW.mtime,NEW.inode)
BEGIN
    INSERT INTO sync_log(owner,file,old_path)
    VALUES(NEW.owner,NEW.id,CASE WHEN OLD.path<>NEW.path AND OLD.path NOT GLOB '/*' THEN OLD.path END);
END;
CREATE TRIGGER IF NOT EXISTS sync_removed AFTER DELETE ON files
WHEN OLD.path NOT GLOB '/*'
BEGIN
    INSERT INTO sync_log(owner,file,old_path) VALUES(OLD.owner,OLD.id,OLD.path);
END;
CREATE TRIGGER IF NOT EXISTS sync_trim AFTER INSERT ON sync_log
WHEN NEW.seq%256=0
BEGIN
    DELETE FROM sync_log WHERE seq<=NEW.seq-131072;
END;
PRAGMA user_version=7;
