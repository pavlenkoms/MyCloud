# M6.5 storage consistency audit

Run on demand from the deployment directory as the service account. The command reads the directory given on the command line. It does not load server configuration, start a listener, trigger indexing, mount anything or repair data. Treat reports as private because they contain relative paths. Keep them outside the store.

## First pass

```sh
umask 077
reports=$(mktemp -d "$HOME/mycloud-check.XXXXXXXX") || exit 1
nice -n 10 ionice -c 3 ./current/cloud-server check-consistency ./data > "$reports/first.json"
status=$?
printf 'Exit %s, reports in %s\n' "$status" "$reports"
```

Exit 0 means no findings within scope. Exit 2 means the JSON report contains findings. Exit 1 means incomplete audit. On failure discard the partial output, inspect stderr and preserve the original database, WAL, shared memory and files. If corruption is suspected, stop writers under the recovery plan, verify a separate snapshot and rehearse recovery on an isolated copy. Never remove sidecars or run a repair in place.

## Comparison

After the next normal index pass, confirm a completed run with no index errors in the administrator metrics. In the same shell run

```sh
nice -n 10 ionice -c 3 ./current/cloud-server check-consistency ./data "$reports/first.json" > "$reports/second.json"
```

Compare only reports from the same database device, inode and archive policy. The command checks those identifiers. It cannot certify that indexing ran between measurements. Concurrent edits can cause transient findings. Repeated findings deserve investigation. A cleared sample can reflect an index change, a user edit or a different issue at the same path. Reindexing missing files can cascade into loss of indexed associations. Preserve evidence before intervention.

| Field | Meaning |
|---|---|
| checked_at | Unix seconds at the start of comparison |
| rows, entries | SQLite rows traversed and directory entries encountered, including skipped archive references |
| archive_excluded | Admin archive marker present. The audit skips that subtree. Use the separate mount health check. |
| findings, counts | Total discrepancies and counts by category. One object can have several findings. |
| samples | First 100 findings with relative path or database row identifier |
| repeated | Prior sample keys observed anywhere in this pass, matched by path and issue |
| previous_samples_cleared | Prior sample keys absent from the complete current pass |

The audit checks the database header, SQLite integrity, foreign keys and schema version. It compares indexed file and trash paths, types and regular-file sizes with disk. It resolves version object references and verifies trash ownership and root mappings. The reverse pass detects unindexed entries in files, trash and versions. Symlinks and foreign devices are reported and skipped. A path that disappears during enumeration is reported as vanished. Directory byte counts, same-size content changes, versions without stored sizes, cache files and external archive contents are outside the comparison. No original file content is read.

SQLite pages of 128 records and streaming directory traversal bound work in memory. The audit pauses 25 ms per 128 rows or entries. Above 128 nested directory levels, invalid UTF-8, unreadable directories or unsupported schemas it fails incomplete. The live reader uses read-only WAL access and short transactions for paginated data. A live audit is not a single consistent snapshot. SQLite integrity checking can still consume disk bandwidth. Run outside peak traffic.

When the store is stopped, a shared lock prevents startup during the audit. A private temporary copy of meta.db and any WAL allows SQLite to reconstruct shared memory outside the store. Provide a trusted TMPDIR outside data with space for both files and 128 MiB reserve. Normal exit removes scratch. An abrupt process kill can leave sensitive temporary files. Use the [archive recovery procedure](archive-recovery.md) for a pending restore.
