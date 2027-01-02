WITH page AS MATERIALIZED (
    SELECT f.id FROM files f
    WHERE {folder}
    ORDER BY f.dir {directories}, {order} {direction}, f.id {ties}
    LIMIT ?3 OFFSET ?4
)
SELECT f.path, f.dir, f.size, f.mtime, v.file IS NOT NULL, NULL,
       (SELECT json_group_array(name) FROM file_tags JOIN tags ON tags.id=tag WHERE file=f.id),
       {total}
FROM page JOIN files f ON f.id=page.id
LEFT JOIN favorites v ON v.file=f.id AND v.uid=?2
ORDER BY f.dir {directories}, {order} {direction}, f.id {ties}
