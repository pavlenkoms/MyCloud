CREATE INDEX children ON files(owner,parent,dir,path);
CREATE INDEX history ON file_versions(file,created);
CREATE INDEX deleted ON trash(created);
CREATE INDEX shared ON shares(file);
PRAGMA user_version=2;
