CREATE TABLE app_tokens (
 id INTEGER PRIMARY KEY AUTOINCREMENT,
 uid INTEGER NOT NULL REFERENCES users ON DELETE CASCADE,
 label TEXT NOT NULL,
 key BLOB NOT NULL DEFAULT (randomblob(32)),
 created INTEGER NOT NULL DEFAULT (unixepoch()),
 expires INTEGER NOT NULL
);
CREATE INDEX token_owner ON app_tokens(uid);
PRAGMA user_version=3;
