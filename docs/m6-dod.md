# M6 Reliability and recovery — Definition of Done

P0. Start from M5. Gate every schema migration on a verified rollback copy.

[Roadmap](roadmap.md) · [Companion document](m6-spec.md)

[M6.1–M6.3 evidence](m6-review.md#isolated-archive-drill) · [Repeat the drill](archive-recovery.md#isolated-rehearsal)

## M6.1 Offline snapshots

- [x] Compare source and restored bytes, tags, favorites, sessions policy, tokens and audit. Prove busy, nested, existing, symlink, missing marker with external mount and out-of-space cases never publish partial output.

## M6.2 Verification

- [x] Reject changed, extra, missing and truncated files, corrupt DB and broken references. Verify on read-only media and after Linux transport. Measure peak memory on 100k entries.

## M6.3 Archive recovery

- [x] [Storage fixtures](../storage/src/archive_recovery.rs) reject wrong-source and unsafe mount descriptions, roll back on disconnect, recover matched associations, report mismatches and reject unsafe approvals.
- [x] [Indexer fixture](../indexer/src/lib.rs) preserves associations when the local placeholder replaces bindfs.
- [x] [HTTP export](../tests/archive.py) preserves password-protected links, user and group grants, tags and favorites. Offline commands refuse a missing mount.
- [x] Rehearse a full cutover on an independent read-only bindfs fixture with restored HTTP recipients. Keep post-snapshot revocation review manual. See [procedure](archive-recovery.md).

## M6.4 Monitoring

- [x] [Monitor tests](../tests/health.py) and [deployment evidence](m6-review.md#health-monitor) cover the following checks. Simulate low space, unavailable SMART, failed mount and stalled checks. Alerts deduplicate, redact secrets and send one recovery notice. No automatic remount or deletion.

## M6.5 Consistency

- [x] [Consistency tests](../tests/consistency.py) inject orphan, missing and resized objects and repeat after reindex. [Evidence](m6-review.md#consistency-audit) covers read-only operation, bounded output and corruption refusal with recovery instructions.

## M6.6 Scheduling

- [x] [Admin GUI](backup-schedule.md#admin-screen) supports draft editing, timer controls and stale-edit protection. [Browser coverage](../tests/backup-ui.mjs) checks desktop and mobile layouts.
- [x] [Settings CLI](backup-schedule.md#edit-settings) supports disabled drafts, validation and partial updates without choosing a destination.

- [x] [Scheduler fixtures](../tests/scheduler.py) simulate reboot, overlap, space exhaustion, missing or mismatched volumes and interruptions. [Linux evidence](m6-review.md#backup-scheduling) covers a real temporary service restart after copy failure and a verified synthetic generation.
- [x] Confirm timer disabled, job inactive and no production target configured on initial deployment.
- [ ] Obtain owner approval for the destination and maintenance limits. Validate the approved volume, absence of root fallback, outage and recovery point against those targets before enabling [scheduled production backups](backup-schedule.md).

## M6.7 Incrementals and retention

- [x] [Restore three generations independently](m6-review.md#incremental-generations) after rename, edit and deletion. Detect missing base. Preview retained dependencies and bytes. Confirm no automatic pruning.

## M6.8 Recovery drill

- [x] [On clean Ubuntu](m6-review.md#synthetic-recovery) recover login, original, version, trash, metadata and audit. Time recovery. Test rollback without touching production. Record latest successful drill and alert on failure.

Apply the [shared release gates](roadmap.md#release-gates).
