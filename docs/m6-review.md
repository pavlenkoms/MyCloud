# M6 baseline and recovery review

## Observed on mini-server, 2026-12-31

Initial process and current link matched M5 release `20261231T110542Z.EnLgi0Ey`. The user service uses four CPU slots and two video workers. The deployment build uses two cores and 3 GiB. LAN HTTP remains enabled. The original TZ's database-free heading is historical. The running project uses five SQLite migrations, WAL and a bounded writer. No new migration in this change.

| Location | Observed state | Consequence |
|---|---|---|
| / | sda3 ext4, 40 GiB, 4.3 GiB available, 89% used | Docker root is /var/lib/docker. Watch headroom. |
| /home | sda4 ext4, 62 GiB available | Shares the system disk |
| /mnt/storage/disk1 | sdc1 ext4, 3.6 TiB, 2.9 TiB available, 1% inodes used | Holds deployment, data, snapshots and original archive |
| /mnt/storage/disk2 | Directory on root | Unsafe fallback. sdb1 is an unmounted 3.6 TiB ext4 partition. Contents and free space unknown. |
| data/files/1/archive | /mnt/storage/disk1/archive via fuse.bindfs | ro,nosuid,nodev,noexec |

Device names are observations only. Four existing pre-upgrade directories in snapshots (136 KiB and three around 5.7 MiB) share the live disk. Their recoverability is unknown. No Gen2 backup timer appeared in the user timer list. No conclusion about other host backup systems. No backup target chosen. No archive scan, mount change or live snapshot. SMART utility present, device health unverified.

## Offline snapshots

Use the [operations procedure](ops.md). Stop all writers. Keep the staging parent private. The store lock excludes the application only. A copy includes the database and any WAL, local files, versions, trash, audit and credentials. It can include temporary files. Plan for the uncompressed copy plus SQLite compaction workspace. The staged database returns to rollback journal mode before sealing. Startup enables WAL on the restored working copy.

The reserved root file `.mycloud-snapshot-v1` contains a SHA-256 tree digest. It covers entry types, raw relative names, empty directories, file lengths and contents in sorted traversal order. Modes, timestamps and ownership are outside the digest. The reader uses a 128 KiB buffer plus sibling lists. See the 100,000-entry measurement below. Verification detects accidental changes after sealing. It cannot authenticate a maliciously replaced seal or prove source-to-copy equality. A failed check blocks use of the copy. Preserve the suspect generation and test another. Older snapshots require isolated restore drills. Never start the service on the only backup.

The existing marker excludes admin archive content. Unexpected device boundaries abort copying. Same-device bind mounts require separate mount validation. The first M6 release lost archive associations when deleting index rows. New snapshots stage them before deletion. Follow the [archive recovery procedure](archive-recovery.md). Older snapshots cannot reconstruct missing rows. Audit may contain archive paths. Never redirect a production restore to an empty archive directory.

## Recovery limits

Keep configuration, unit environment and secrets separately protected. Restore into fresh isolated storage, verify before startup, prohibit external client access, check credentials and revoke stale tokens. Validate local file bytes, versions, trash, metadata and audit. Before production cutover require an approved archive recovery procedure and verified original read-only mount. Retain the old data and compatible release for rollback. On failure stop the replacement, restore prior service paths and binary, and repeat mount and service checks. Never merge trees in place.

Remaining work follows the [M6 gates](m6-dod.md). Scheduling, incremental copies, retention previews, periodic recovery drills, device health alerts and live reconciliation remain open. Automatic deletion is disabled.

## First deployment evidence

Release `20261231T113053Z.v5dTZxSX` verified through the running process executable. The deployment checks confirmed authenticated REST and WebDAV, 401 without credentials, archive read-only access and 403 on write probes. The storage probe reported both filesystems and archive healthy at the default 1 GiB threshold. SMART remained unknown. All four historical snapshot directories remained present.

- Local formatting, locked fast-jpeg build, Clippy with warnings denied, 18 Rust tests and Linux deployment build/tests passed.
- [Smoke](../tests/smoke.py) with defaults, quickstart, documentation acceptance and [probe fixtures](../tests/health.py) passed. No UI change. Browser and M4 load suites were not rerun.
- [Ubuntu drill](../tests/restore-linux.sh) verified a synthetic Mac snapshot after transport and recovered login, bytes, tag, favorite, version, trash and audit. No production recovery claim.
- [Wide directory](../tests/snapshot-large.py) on macOS debug build, 100,000 empty unindexed files in one directory. Backup 18.87 s, verification 2.53 s, peak child RSS 39.6 MiB including fixture server. Single run only. The first test harness stopped the server before signal handling was ready. The passing run waited for HTTP readiness.
- Rust fixtures cover staged WAL recovery, removal of a 1 MiB thumbnail while retaining capture metadata and source bytes, repeat verification, rebackup, changed and missing file, added directory, symlink, lock conflict and broken foreign keys. Power-loss durability, full disk, read-only media and automatic recovery remain unproven.

## Archive metadata recovery evidence

Release `20261231T113859Z.nqpaFpXL` confirmed through /proc on mini-server. No live migration or production restore. All four prior snapshot directories remained present. The Rust mount check and deployment checks confirmed the configured source, fuse.bindfs, ro,nosuid,nodev,noexec and 403 write denials through REST and DAV.

Formatting, locked fast-jpeg build, Clippy with warnings denied and 21 Rust tests passed locally. The Linux release suite passed. Synthetic Rust fixtures used an injected mount check to exercise approval, rollback, disconnect, partial recovery, symlink rejection and exact share credentials. Separate checks tested the mount policy and indexer placeholder handling. [HTTP export](../tests/archive.py) passed locally and on the deployed binary in temporary storage. Local sharing and smoke tests passed. The isolated Ubuntu transfer verified ordinary restore, independently of archive recovery.

[Recovery procedure](archive-recovery.md) applies to new marked snapshots. No real archive files were copied or modified. The later isolated drill below covers HTTP cutover with a separate read-only bindfs fixture. Recheck post-snapshot revocations manually.

## Isolated archive drill

M6.1–M6.3 passed on release `20261231T113859Z.nqpaFpXL`. The [VM runner](../tests/archive-vm.sh) copied the installed binary into a disposable Linux guest. The [guest test](../tests/archive-guest.py) used real read-only bindfs with synthetic data. The expanded run finished in 44.6 guest seconds including setup, failure injection, recovery and rollback. This timing does not estimate production downtime.

- Busy store, nested or existing destination, symbolic link, missing marker on a mounted volume and exhausted 16 KiB tmpfs all failed safely. The existing snapshot still verified. Audit JSONL matched byte for byte before restored startup.
- Verification passed on a read-only mount. A truncated file and a damaged SQLite header failed verification. The corrupt database also failed backup before publication. Rust tests covered changed, extra and missing entries and broken foreign keys. A separate [cross-host restore](../tests/restore-linux.sh) passed in clean Ubuntu including version, trash and audit.
- Missing and wrong mounts failed recovery. A mixed valid and invalid approval list rolled back. Two matching objects recovered three approved shares. The original password-protected URL and the original direct and group grants worked for the intended clients. Wrong recipients and writes returned 403. The old web session returned 401. The DAV token, local bytes, archive bytes, tag and favorite survived. Rollback reopened the original synthetic instance and verified content and favorites.
- The [wide directory test](../tests/snapshot-large.py) repeated on macOS with 100,000 empty files. Debug backup took 18.42 s and verification took 2.58 s. Peak child RSS was 41,861,120 bytes (39.9 MiB), including the fixture server. Formatting, locked fast-jpeg build, Clippy and 21 Rust tests passed.
- After guest shutdown the temporary guest directory was gone. The running release and production bindfs source were unchanged. Deployment verification confirmed ro,nosuid,nodev,noexec and 403 write denials. No production recovery, archive copy, service restart or live mount change was performed.

Post-snapshot revocations still require review. The drill runs on demand. M6.4 adds local reporting. Periodic drills remain open under M6.8.

## Health monitor

Release `20261231T150549Z.hEndZus3` confirmed through the running executable. The [five-minute user timer](mini-server.md#m6-health-monitor) was enabled and active with a scheduled next run. Installation and deployment verification started checks explicitly. The local journal recorded initial unknown readings and exactly one RECOVERED archive_drill event after the diskless test passed. Unchanged SMART and backup readings produced no repeat notices.

The probe reported healthy system and storage capacity, service and archive. SMART readings for both devices were unavailable to the unprivileged probe. Backup age was unknown because the inventory contained no recognized seal. These are visibility gaps. Neither disk health nor a current production backup is certified. No backup target, external notifier or automated restore schedule was configured.

[Monitor tests](../tests/health.py) passed locally and on mini-server. Coverage includes inode and space limits, inaccessible SMART, wrong mount, stalled probe, service and HTTP failure, drill state, stale backup, repeated failures, redacted output and recovery. A separate temporary HOME on mini-server used extreme space thresholds to produce exactly one alert and one recovery per disk over five runs. Production thresholds and files were unchanged.

Systemd unit verification, formatting, locked fast-jpeg build, Clippy, 21 local Rust tests, Linux release tests and deployment checks passed. The isolated archive drill completed in 42.0 guest seconds including rollback. Production bindfs remained read-only with REST and DAV writes denied.

## Consistency audit

Release `20261231T152253Z.I0xKAPwQ` confirmed through the running process executable. The [on-demand audit](consistency.md) ran at nice 10 and idle I/O priority on mini-server. It traversed 11,254 SQLite rows and encountered three directory entries in 2.4 seconds. No discrepancies within scope. The row count includes excluded archive references. The marked archive subtree was skipped. No production repair or schema migration. The mount retained the expected source and read-only flags. REST and DAV write probes returned 403.

The [local fixture](../tests/consistency.py) and [Linux release fixture](../tests/consistency-linux.sh) checked a live WAL database and a stopped store. The first audit identified eight injected discrepancies. The normal startup indexer cleared three live-file findings. Five version and trash discrepancies persisted. The tests compared storage contents and modification times across offline audits. They also checked symlink refusal, a type mismatch, an unrelated prior report and a damaged main header even when a valid WAL page could mask it. The CLI returned no clean report for a damaged database.

The [wide fixture](../tests/snapshot-large.py) reported all 100,001 unindexed paths (one folder and 100,000 files) in 26.24 seconds on macOS debug, keeping 100 examples. Peak child RSS through the audit was 32.9 MiB including the fixture server. Backup took 19.24 seconds and verification 2.86 seconds. Rust formatting, locked fast-jpeg build, Clippy, 21 local tests, Linux release tests and deployment checks passed.

## Backup scheduling

Release `20261231T155705Z.IpP8heqA` verified through the running executable. Backup timer disabled, both backup units inactive, no production configuration or last result. All four prior snapshot directories remained present. The health timer stayed active. The archive retained its expected source and read-only flags. REST and DAV returned 403 on write probes.

The [Linux drill](../tests/scheduler-linux.sh) validated both systemd unit definitions and ran the installed server binary in an isolated temporary directory. An injected copy exception caused a real temporary service restart with no published generation. A subsequent independent successful run used the inherited directory descriptor and verified its synthetic snapshot. Repeating the same slot produced no duplicate. Measured outage was 0.421 seconds. Recovery point age was below the one-second timestamp resolution on that run. Timing covers a tiny fixture only.

The tests substitute temporary service controls and mount validation for the successful path. Failure tests simulate unavailable storage, wrong UUID, insufficient reserve, timeout, retry bounds, overlapping jobs and leftover restart intent. They do not reboot mini-server, detach a real disk or stop the production service for a backup. The approved destination and production recovery and outage targets remain open. No automatic pruning.

Local format, locked build, Clippy, 21 Rust tests, scheduler and health fixtures, Linux release tests, deployment verification and a separate isolated Ubuntu restore passed.

## Incremental generations

Release `20261231T162724Z.RcJV6ICQ` passed the 22 Linux release tests and deployment checks. The running process matched the release. The archive remained read-only. Backup scheduling remained disabled and unconfigured. Desktop and mobile tests saved and reopened the optional incremental setting in an isolated draft.

The [Linux scheduler drill](../tests/scheduler.py) created three synthetic generations with the installed binary. The second reused a renamed inode and stored an edit. The third moved the edited file to trash. The CLI proposed two candidates and preserved all generations. Each copied tree passed checksum and database checks, started separately and returned the expected content, tags, favorites and trash. A separate clean Ubuntu restore passed. A marked fixture required archive recovery before startup, so the local startup tests and marked recovery tests run separately.

[Storage tests](../storage/src/incremental.rs) cover missing and damaged bases, links outside the catalog, retained shared bytes and independent restoration after a base moves. Missing scheduler bases fail before shutdown. [Operator instructions](backup-schedule.md#incremental-generations) cover storage requirements and read-only proposals. No production backup, deletion or downtime benchmark was performed.

The [isolated archive guest](../tests/archive-guest.py) verified a full backup, seeded an incremental tree, confirmed hard-link reuse and recovered the next generation with a synthetic read-only bindfs archive. Three approved shares, both recipients, protected link, tags, favorites, DAV token, session reset and rollback passed. Guest reported ARCHIVE_DRILL_OK in 45.6 guest seconds.

## Synthetic recovery

Release `20261231T163231Z.CzbwXFbs` matched the active executable. The installed recovery service passed on first manual invocation. The [Ubuntu guest](../deploy/recovery-guest.sh) reported one second for verification, copy, startup, login, metadata and audit checks, version and trash recovery and shutdown. Rollback and post-run generation verification passed. This result applies only to synthetic data. The [runbook](recovery-drill.md) covers timing, schedule, configuration, credential review and rollback.

Local formatting, locked build, Clippy, 22 workspace tests, Python state and alert tests, scheduler regression tests, systemd verification and Linux release tests passed. The health report showed the successful recovery and latest success age. Failure, timeout, interruption, stale state and alert recovery used fixtures. Both recovery and backup timers remained disabled. The health timer remained active. Production backup status and SMART remained unknown. REST and WebDAV checks passed with archive writes denied. The archive source remained /mnt/storage/disk1/archive with ro,nosuid,nodev,noexec. Previous release `20261231T162724Z.RcJV6ICQ` retained.
