# M7 Administration — Definition of Done

P1 after M6 status formats and recovery safeguards. Reuse existing admin checks and metrics.

[Roadmap](roadmap.md) · [Companion document](m7-spec.md)

## M7.1 Admin boundary

- [x] Test anonymous, normal, demoted and admin users via [direct HTTP](../tests/admin.py) and [Chrome](../tests/admin.mjs). Denied actions leave users, files, configuration and memberships unchanged. Audit outcomes remain recorded.

Release `20261231T163819Z.Kt0HjQBK` passed formatting, locked build, Clippy, 22 local and Linux release tests, auth, backup editor, sharing, password, smoke and browser checks. A synthetic administrator lost directory access on the next page request after a fixture role change. The [directory](api.md#admin-directory) supports desktop and mobile. Role editing and session management remain M7.2 work.

Deployment and verification passed. The running process matched the release. Both directory endpoints returned 401 anonymously and the new UI was served. Authenticated REST and DAV worked. Archive writes returned 403. The mount retained /mnt/storage/disk1/archive with ro,nosuid,nodev,noexec. No schema migration. Prior release `20261231T163231Z.CzbwXFbs` retained for rollback. All role changes were isolated to temporary fixtures.

## M7.2 Accounts

- [x] [Concurrent demotion and single-session revoke](../tests/admin.py) and [group grant removal](../tests/sharing.py) passed. Other sessions and unrelated DAV credentials retain intended access.

Release `20270101T100106Z.bEP1nKDt` matched the active executable. Both the local and release suites passed 22 Rust tests. Formatting, locked build, Clippy, documentation checks, Chrome desktop and mobile, password, auth, sharing, backup GUI and restore smoke tests passed. Two concurrent self-demotions returned 204 and 409 and left one administrator. [Provider tests](../tests/providers.py) confirmed existing OAuth and LDAP sessions remain unprivileged after promotion. A fresh local login obtained the new role. [Account controls](api.md#account-administration) cover membership paging, self-revocation and ending one web session independently of WebDAV tokens.

Deployment and verification passed. The new UI was served and anonymous requests for sessions and members returned 401. Production roles and memberships were untouched. The restart cleared web sessions. Authenticated REST and DAV succeeded and denied archive writes. /mnt/storage/disk1/archive remained mounted via bindfs with ro,nosuid,nodev,noexec. Prior release `20261231T163819Z.Kt0HjQBK` remains available for rollback. No schema change. Rolling back the executable preserves any subsequent role edits.

## M7.3 Quotas

- [x] Race two uploads at limit, overwrite, copy and abort. Verify consistent accounting after restart and no partial file.

[Quota fixtures](../tests/quota.py) passed concurrent exact-boundary PUTs, interrupted body, larger and smaller replacements, file and directory copies, blocked version restore, trash restore, multipart, DAV, shared and public writes, archive exclusion, zero and unlimited limits, CSRF, audit, forced process termination after commit, verified snapshot and restart. [Writer tests](../storage/tests/db.rs) checked failed batch commit rollback. [Chrome](../tests/admin.mjs) saved and removed a limit on desktop and mobile. No production quota changed. See [accounting limits](ops.md#quotas-and-operations).

## M7.4 Operations

- [x] Browser tests cover stale metrics, missing disk counters, failed job retry and duplicate starts. Verify audit pagination and no path or secret leakage to non-admins.

[HTTP fixtures](../tests/operations.py) and [Chrome](../tests/operations.mjs) exercised a real cursor failure and retry, 409 duplicate rejection, simulated stale and missing counters, paging, CSRF and admin boundaries. [Scheduler fixtures](../tests/scheduler.py) checked a synthetic retention summary and invalidation. Production has no configured backup target. No production preview or retry ran.

### Shared M7.3 and M7.4 verification

Release `20270101T101819Z.qWZbB7SJ` passed local formatting, locked fast-jpeg build and Clippy with warnings denied. All 22 workspace tests passed locally and in the Linux release suite. Acceptance, admin, auth, providers, password, backup UI, sharing UI, smoke UI and restore, archive, health, scheduler and consistency checks passed. Deployment and deploy/verify.sh succeeded. The active executable under /proc matched the release. LAN HTTP, authenticated REST, DAV and unlimited admin quota passed. New endpoints returned 401 anonymously. The UI was served. Archive writes returned 403 and /mnt/storage/disk1/archive remained mounted through bindfs with ro,nosuid,nodev,noexec. Health timer active. Backup and recovery timers disabled. SMART unknown. Restart cleared web sessions.

Rollback release `20270101T100106Z.bEP1nKDt` remains present. Schema version 5 unchanged. No migration copy needed. The previous binary ignores quota policies.

Apply the [shared release gates](roadmap.md#release-gates).
