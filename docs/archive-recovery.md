# Archive metadata recovery

New offline backups with the admin archive marker preserve shares, tags and favorites. Archive originals stay on the separate read-only volume. Earlier snapshots that already lost associations cannot reconstruct them. Keep the original database and an intact verified backup.

## Before recovery

1. Use a trusted private destination and the same or compatible binary. Stop writers. Restore to a new working copy. Never run recovery on the retained backup or live database.
2. Run `cloud-server verify-backup SNAPSHOT` and `cloud-server verify-backup WORK` **before** mounting anything inside WORK. Both must pass. Preserve hidden files including .archive-ro, .lock and .mycloud-snapshot-v1.
3. At an approved offline cutover, the working copy must have the original read-only bindfs at WORK/files/1/archive. The existing mini-server unit uses the fixed data path. Coordinate the cutover separately. Do not copy files into the mount point, redirect the unit, or substitute a plain directory.
4. Keep external archive writers stopped throughout review and commit. Run the following from the deployment directory with WORK set to the absolute working-copy path.

```sh
current/cloud-server check-archive "$WORK" || exit 1
current/cloud-server review-archive "$WORK" || exit 1
```

The check requires /mnt/storage/disk1/archive as source and fuse.bindfs with ro,nosuid,nodev,noexec. Recovery verifies the sealed working tree excluding this mount. Only linked archive entries undergo metadata checks. Identity uses owner 1, exact relative path, type, inode, size and nanosecond mtime. Symlinks and other devices fail matching. No archive content hash is calculated. Changes to a directory can invalidate its own match. Directory grants cover current descendants. Review their scope before approval.

## Review and apply

Review lists skipped paths and share IDs with eligibility, user or group, rights, expiration and password status. A public link has neither user nor group. Rights 1 allow reading, 16 preview and 32 public folder browsing. Tokens and password hashes stay private. Review output contains sensitive paths. Check later revocations, group membership and exposure against independent records. The snapshot cannot know what happened after capture.

Choose **one** command. The first restores matching tags and favorites with all archive shares inactive. The second additionally restores only the approved share IDs. Replace the illustrative numbers with reviewed IDs from this same working copy.

```sh
current/cloud-server restore-archive "$WORK"
```

```sh
current/cloud-server restore-archive "$WORK" 101 205
```

An invalid, expired, delegated, writable, upload-only, duplicate or unmatched approval aborts the transaction. Eligible public links retain their original token, password hash and expiry. Changes apply only to the working database. Successful recovery removes staging tables and invalidates the working seal. Unmatched associations and unapproved shares remain available in the retained backup only. For a different selection start again from a fresh verified copy. Never reseal a suspect copy.

## Cutover and rollback

Startup blocks while staging tables exist. After successful recovery validate the mount again, start the isolated replacement and verify expected recipients, tags, favorites, protected links and denied writes before reopening network access. Reindexing fills unassociated archive entries. If checks fail, stop the replacement, preserve it for inspection and return to the prior compatible binary and data with the original read-only mount. Do not merge databases or modify archive originals.

## Isolated rehearsal

Run `./tests/archive-vm.sh` from the development workspace. It uses SSH to mini-server and the existing QEMU, SeaBIOS, matching Ubuntu kernel, bindfs, BusyBox and Python 3 tools. No service restart is needed. The guest has loopback only, no host-mounted storage and no attached disks. All mount operations and simulated faults occur inside the guest.

Expected failures include a busy store, missing marker, no space, invalid paths, damaged copies, wrong mount and an invalid approval. Require exit status zero and `ARCHIVE_DRILL_OK` after rollback. The 300-second timeout bounds guest execution. The runner removes its own temporary build directory on exit. See [test evidence](m6-review.md#isolated-archive-drill).
