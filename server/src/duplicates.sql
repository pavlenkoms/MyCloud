-- Restrict visibility before counting sizes. Overlapping grants must never
-- turn one file into a pair. The owner always uses grant zero.
WITH scopes AS (
  SELECT value->>0 AS grant_id,value->>1 AS owner,value->>2 AS base,value->>3 AS folder
  FROM json_each(?2)
), visible AS (
  SELECT id,size,0 AS grant_id FROM files
  WHERE owner=?1 AND dir=0 AND path NOT LIKE '/%'
  UNION ALL
  SELECT f.id,f.size,s.grant_id FROM scopes s JOIN files f ON f.owner=s.owner
  WHERE f.dir=0 AND f.path NOT LIKE '/%' AND
    ((s.folder AND instr(f.path,s.base||'/')=1) OR (NOT s.folder AND f.path=s.base))
), unique_files AS (
  SELECT id,size,min(grant_id) AS grant_id FROM visible GROUP BY id
), candidates AS (
  SELECT *,count(*) OVER(PARTITION BY size) AS copies FROM unique_files
)
SELECT id,size,grant_id FROM candidates WHERE copies>1 ORDER BY size DESC,id
