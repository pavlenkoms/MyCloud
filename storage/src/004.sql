ALTER TABLE shares ADD COLUMN issuer INTEGER REFERENCES users(id) ON DELETE CASCADE;
ALTER TABLE shares ADD COLUMN parent_grant INTEGER REFERENCES shares(id) ON DELETE CASCADE;
ALTER TABLE shares ADD COLUMN max_bytes INTEGER;
ALTER TABLE shares ADD COLUMN types TEXT;
CREATE INDEX child_grants ON shares(parent_grant);
CREATE INDEX recipient ON shares(uid,gid);
PRAGMA user_version=4;
