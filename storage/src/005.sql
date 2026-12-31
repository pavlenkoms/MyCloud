CREATE TABLE media (
 file INTEGER PRIMARY KEY REFERENCES files(id) ON DELETE CASCADE,
 mime TEXT NOT NULL, captured TEXT, latitude REAL, longitude REAL, place TEXT,
 search TEXT, thumb BLOB
);
CREATE INDEX media_date ON media(captured,file);
CREATE TRIGGER invalidate_media AFTER UPDATE OF size,mtime,inode,path,dir ON files
WHEN OLD.size!=NEW.size OR OLD.mtime!=NEW.mtime OR OLD.inode!=NEW.inode OR OLD.path!=NEW.path OR OLD.dir!=NEW.dir
BEGIN DELETE FROM media WHERE file=NEW.id; END;
PRAGMA user_version=5;
CREATE TABLE media_pending(file INTEGER PRIMARY KEY REFERENCES files(id) ON DELETE CASCADE);
INSERT INTO media_pending SELECT id FROM files WHERE dir=0 AND path NOT LIKE '/%';
CREATE TRIGGER media_new AFTER INSERT ON files WHEN NEW.dir=0 AND NEW.path NOT LIKE '/%'
BEGIN INSERT INTO media_pending VALUES(NEW.id) ON CONFLICT(file) DO NOTHING; END;
CREATE TRIGGER media_changed AFTER UPDATE OF size,mtime,inode,path,dir ON files
WHEN NEW.dir=0 AND NEW.path NOT LIKE '/%'
BEGIN INSERT INTO media_pending VALUES(NEW.id) ON CONFLICT(file) DO NOTHING; END;
