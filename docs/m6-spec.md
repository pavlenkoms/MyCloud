# M6 Reliability and recovery — Technical specification

P0. Start from M5. Gate every schema migration on a verified rollback copy.

[Roadmap](roadmap.md) · [Companion document](m6-dod.md)

## M6.1 Offline snapshots

Hold the exclusive store lock. Stage on the destination filesystem. Preserve users, local originals, versions, trash, audit and auth. Drop derived JPEGs only in the copy. Never traverse the external archive.

## M6.2 Verification

Version the inventory. Cover directories, paths, lengths and SHA-256 contents. Check SQLite structure and references. Return failure on unsupported formats. Treat snapshots as secrets.

## M6.3 Archive recovery

Retain the read-only marker. Design separate metadata export keyed by owner, relative path and identity. Reconcile on remount. Require review before reactivating grants. Never copy originals.

## M6.4 Monitoring

Check exact mount, source, read-only flags, reachability, free bytes and inodes. Report SMART health or unknown without privilege escalation. Surface service failures, backup age and recovery state.

## M6.5 Consistency

Run low-priority bounded comparisons of files, versions and trash against SQLite. Distinguish index lag from persistent mismatch. Quarantine findings in a report only.

## M6.6 Scheduling

Default off. Require owner approval of destination and downtime. Pin volume identity and space reserve. Use one job lock, UTC schedule, bounded retries, missed-run policy and durable last result.

## M6.7 Incrementals and retention

Reference verified immutable content by digest. Keep a complete inventory per generation. Compute dependency-aware retention proposals only. Require separate deletion approval.

## M6.8 Recovery drill

Periodically restore a verified generation to isolated scratch with no external networking or live mounts. Include configuration recovery, credential review and rollback in the runbook.

Apply the [shared release gates](roadmap.md#release-gates).
