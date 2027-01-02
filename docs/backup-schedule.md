# Offline backup scheduling and retention

## Activation boundary

Deployment installs [the scheduler](../deploy/backup.py), [user service](../deploy/mycloud-gen2-backup.service) and [timer](../deploy/mycloud-gen2-backup.timer). It does not create a backup configuration, select a volume, enable the timer or start a backup. Existing timer choices survive deployment. Both a valid enabled configuration and timer activation are required for automatic operation.

Before activation obtain owner approval for the destination volume and folder, daily UTC maintenance window, permitted outage and recovery point targets. Offline backup ends active web sessions. Coordinate external writers separately. Never schedule a copy of the archive originals. No pruning, remounting or disk preparation is part of this job.

## Admin screen

Sign in as an administrator. Open **Учётная запись → Резервное копирование**. This option appears when the service has the backup helper installed and configured. The GUI and CLI use the same private configuration.

- Leave **Автоматическое копирование** off to save a draft with no disk or start time. Use **Сохранить** to apply edits. Closing the dialog discards unsaved changes.
- Enter the absolute server path of an existing private directory directly under a separately mounted filesystem. The scheduler records the volume UUID. Reopening the dialog preserves this identity. Clearing the path while disabled forgets the target and leaves files untouched.
- Turn on **Инкрементные копии** to reuse matching read-only files from the last verified generation. This option starts off. Read the [storage requirements](#incremental-generations) before enabling it.
- Set UTC time, start window in minutes, outage budget in seconds, free-space reserve in GiB, maximum attempts and retry interval. Review these limits before activation.
- Enabling the switch and confirming the save also enables and starts the user timer. A due job can begin within a minute. Disabling and saving blocks new jobs and stops the timer. Existing jobs can finish.
- When another editor changes the settings or a backup holds the lock, reopen the screen before retrying. If a timer operation fails, recheck both the saved setting and systemd state.

## Edit settings

Use the CLI from your workstation. These examples show current settings, display available options and save a disabled draft. The times are examples only.

```sh
ssh mini-server 'python3 ~/.local/lib/mycloud-gen2/backup.py show'
ssh mini-server 'python3 ~/.local/lib/mycloud-gen2/backup.py configure --help'
ssh mini-server 'python3 ~/.local/lib/mycloud-gen2/backup.py configure --disable --utc 03:30 --window-minutes 30 --outage-seconds 300'
```

The draft needs no disk. Defaults for new settings are a 30-minute start window, two attempts, five minutes between attempts and a 1 GiB reserve. There is no default destination, start time or outage budget. Each update keeps unspecified settings, including the enabled flag. The CLI writes a private file atomically and refuses concurrent scheduler work.

Once a volume is approved, use `configure --destination /mountpoint/private-folder` with its actual path. The command checks the existing directory and records the mounted filesystem UUID. It never mounts a disk or creates a backup directory. Use `configure --disable --clear-destination` to forget the location while preserving the files.

Use `configure --enable` only after review. It checks completeness, destination and minimum reserve. It does not start the timer. If the timer is already running, the next tick can start a due backup. Use `configure --disable` to block new jobs. These operations do not stop a running copy.

## Configuration

Use a regular JSON file owned by the service user, mode 0600, at ~/.config/mycloud-gen2/backup.json. Missing configuration and the following minimal file disable new jobs.

```json
{"enabled": false}
```

| Field | Meaning when enabled |
|---|---|
| enabled | Boolean true only after approval |
| mount | Absolute canonical mount point of the approved filesystem. Must differ from root and the data filesystem. |
| volume_uuid | Canonical lowercase filesystem UUID matched against findmnt at the exact mount point. Filesystem root must be / on that volume. |
| folder | One existing private directory directly below the mount, owned by the service user, mode 0700. Use letters, digits, dot, underscore or hyphen. No leading dot. |
| utc | Daily start time HH:MM in UTC |
| window_minutes | 1–720. Last permissible start is strictly before the end of this window. |
| max_attempts | 1–5 including first attempt. Only preflight failures qualify for retries. |
| retry_minutes | 1–120 minimum delay between preflight attempts |
| reserve_bytes | Positive free space floor in bytes, in addition to estimated snapshot size |
| outage_seconds | 1–3600. The scheduler stops copying when the shutdown and copy budget expires. Service stop, blocked I/O and restart can exceed the target. |

The timer evaluates the most recent UTC slot each minute, including after downtime. It catches up only inside the start window, including windows crossing midnight. It skips older slots. A successful or interrupted offline attempt consumes that slot. It never schedules a second shutdown to retry that slot.

## Safety and verification

One nonblocking job lock prevents overlap. The deployment lock excludes release switches. The job checks the application, source disk, marker, read-only archive mount, destination identity, permissions, bytes and inodes before shutdown. The estimate walks local metadata, excludes the marked archive, charges hard links separately and allows SQLite workspace. New writes and concurrent space use can invalidate estimates. The job checks reserve during copying. This is a sampled guard, not a filesystem quota.

An open directory descriptor anchors the destination in Linux. The child uses /proc/self/fd with the inherited descriptor. No destination directory is created on a missing mount. Snapshot creation uses the existing store lock and [offline backup](ops.md) path. The unit attempts a restart even on copy failure. An atomic state file records restart intent before shutdown. The systemd post-stop handler and next invocation check this intent after interruptions. Power loss, blocked devices or a failed restart still require operator inspection.

The service must return HTTP 401 to an anonymous file listing before verification starts. Only a verified copy advances last_verified, measured from the time the source stopped. The health monitor reports that recovery point's age once scheduled results exist. A failed or over-budget run raises a local warning. Preserve any incomplete staging directory or unverified generation for inspection. No automatic deletion occurs.

## Operator checks

```sh
python3 ~/.local/lib/mycloud-gen2/backup.py status
systemctl --user is-enabled mycloud-gen2-backup.timer
systemctl --user list-timers --all mycloud-gen2-backup.timer
journalctl --user -u mycloud-gen2-backup.service -n 30 --no-pager
```

The status command reads configuration and the last result without starting work. It does not validate the live target. The private file ~/.local/state/mycloud-gen2/backup/last.json stores the slot, attempt, outcome, timestamps, verified generation and measured outage when available. Preflight stage names isolate configuration, source, destination and reserve failures. Investigate stale state and restart_pending before further scheduling. Check application availability and the original read-only mount first.

After approval and a successful supervised rehearsal on the approved volume, activate with `systemctl --user enable --now mycloud-gen2-backup.timer`. To prevent new scheduled starts use `systemctl --user disable --now mycloud-gen2-backup.timer`. Let any running backup finish. Keep prior snapshots and verify an isolated restore using the [archive metadata procedure](archive-recovery.md).

## Incremental generations

Use the admin switch or pass `--incremental` to the scheduler's configure command. Use `--full` to resume ordinary full copies. A new target or a first run without a recorded target starts a complete seed. On the same volume UUID and folder, a missing recorded base fails preflight. An invalid seal or broken database fails during the offline copy. Investigate before explicitly choosing a new full copy.

Use a private filesystem with hard links and Unix permissions. Keep enough free space for a full copy. The outage includes base verification, digest lookups and a new seal. Test timing on representative data. Each generation contains the complete directory tree and an independent metadata database. Matching read-only files in files, trash and versions can share an inode by SHA-256 even after a rename. Writable base files get fresh copies. Shared bytes can propagate corruption across generations. Keep separate offline copies.

For manual use with the service stopped and external writers paused, run `cloud-server backup-incremental DEST [BASE]` with the usual CLOUD_DATA. Omit BASE only to seed. Supply a verified sibling directory for subsequent generations. Use `cloud-server verify-backup DEST` after publication. Never run the server on a snapshot, edit shared files, change their permissions or hard-link a restore to the backup. Copy the chosen tree into a fresh private directory and verify the copy before starting recovery. No older generation is needed to read the copy. The marked archive stays excluded.

## Retention preview

Run `cloud-server retention-preview DIR KEEP` on a quiet private backup directory. KEEP is a positive number of newest generations by seal modification time, with descending directory name breaking ties. Inspect the proposed names and confirm the last verified scheduler base is protected. Hidden entries, non-directories and unsealed directories count as skipped. Verification failure stops the report.

JSON lists keep and candidates. unique_bytes counts regular file lengths once per device and inode. shared_with_kept_bytes counts candidate bytes still referenced by kept generations. external_only_dependencies_bytes counts candidate bytes protected solely by links outside the scanned generations. releasable_bytes counts only files whose links all belong to candidates. Actual free space depends on filesystem allocation, compression and shared extents. Preview runs from the CLI only. No pruning command or automatic deletion exists. Any future deletion requires separate approval.

### Dashboard summary

For a configured, validated volume, run `python3 -B ~/.local/lib/mycloud-gen2/backup.py preview --keep 3` manually during a quiet period. Replace 3 with the desired count. This takes the scheduler lock, verifies generations using the existing CLI and records a timestamped aggregate in the private scheduler state. It can occupy the lock for up to 24 hours and cause scheduled ticks to skip. The report never deletes anything. The dashboard displays counts and byte totals from that run. Changing the configuration invalidates the displayed summary. Regenerate it after changes to the backup set. HTTP requests never scan backup media.
