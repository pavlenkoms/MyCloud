# M6.8 recovery drill and rollback

## Scope

The [runner](../deploy/recovery.py) streams the installed binary and [fixture script](../deploy/recovery-guest.sh) into a fresh Ubuntu 24.04 container. The drill uses the locally available image with pulling disabled. It has loopback only, a read-only root filesystem, a 160 MiB temporary workspace, no host mounts, one CPU and 512 MiB of memory. A shared deployment lock keeps the release stable. The guest has 180 seconds and the service has five minutes.

The guest creates synthetic data and a sealed incremental generation. It restores a separately checksummed sample configuration and a copy of the verified tree. Login uses the stored account after removal of the bootstrap environment variable. The drill checks the current file, tag, favorite and deletion audit event. It restores a previous version and a trashed file and checks their contents. It then restarts the original fixture, confirms its version and trash remain unchanged and verifies the sealed generation again.

Restore timing in whole seconds starts before verification and ends after the restored service stops. It excludes fixture setup, container startup and rollback. This measures a tiny fixture. Production recovery time and the recoverability of any particular real backup remain unmeasured. Use the [archive VM](archive-recovery.md#isolated-rehearsal) for marked snapshots and share approval tests.

## Operation

Deployment installs the weekly unit and preserves timer activation choices. The recovery timer is independent of the offline backup timer. A manual run requires no production downtime. Run these commands on mini-server as the service owner.

```sh
systemctl --user start mycloud-gen2-recovery.service
cat ~/.local/state/mycloud-gen2/health/recovery.json
systemctl --user list-timers --all mycloud-gen2-recovery.timer
journalctl --user -u mycloud-gen2-recovery.service -u mycloud-gen2-health.service -n 40 --no-pager
```

To opt into weekly synthetic checks use `systemctl --user enable --now mycloud-gen2-recovery.timer`. It runs Sundays at 04:00 UTC with up to 15 minutes of jitter and catches up missed runs. Disable future runs with `systemctl --user disable --now mycloud-gen2-recovery.timer`.

The private state records the last attempt and preserves the latest successful Unix timestamp after failures. Successful runs include the release and elapsed restore seconds. The five-minute health monitor reports an interrupted run after six minutes, a failed run, or a stale success after nine days with the timer enabled. Journal messages appear on changes. Inspect the service result, image availability, Docker access, capacity and release files before retrying. Never substitute live mounts to debug the drill.

## Real recovery checklist

1. Preserve the current binary, units, configuration and data including SQLite sidecars. Keep the prior instance stopped during any approved cutover. Identify the selected generation, timestamps, compatible binary and independent configuration records. The data snapshot omits host configuration.
2. On an isolated host, verify the seal and SQLite checks, make a private independent copy and verify that copy again. Restore reviewed config.toml and unit settings separately. Check data path, ownership, bind address, proxy, TLS, log targets and resource limits. Keep listeners on loopback and automation disabled. Never run on the sealed generation itself.
3. For a marked tree follow [archive recovery](archive-recovery.md) before startup. Check source identity and read-only flags. Review every proposed grant. Keep originals outside the backup. Never bypass the pending recovery guard.
4. Review privileged accounts, initial-password files, MFA, application tokens, public links and credentials revoked since the recovery point. Treat restored secrets as sensitive. Revoke stale access and rotate exposed credentials before connecting clients. Check login, versions, trash, metadata, audit, access denials and archive permissions.
5. Record elapsed time and recovery point. On failure stop the replacement, preserve its working copy and logs, return to the compatible prior release, settings and untouched data, verify the original read-only mount and repeat health checks. Avoid database merges. Reopen traffic and resume approved jobs only after checks pass.
