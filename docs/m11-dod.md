# M11 Synchronization — Definition of Done

P2 after M6 recovery, M7 quotas, M8 load checks and M10 transport and device controls.

[Roadmap](roadmap.md) · [Companion document](m11-spec.md)

## M11.1 Change feed

- [x] Replay after disconnect, restart, rename, revocation and cursor expiry. Compare resulting tree to authorized listing. No hidden paths leak.

Release `20270102T072505Z.TEn1QvMo` passed [replay checks](../tests/changes.py) locally and on Linux with isolated accounts. Compared scoped projections with recursive listings after restart, subtree moves, replacement, trash restore and external indexing. Tests covered interleaved snapshots, wrong scopes, member removal and re-addition, delegation, replaced grants, transaction rollback, forced journal pruning and snapshot restoration. A 512-event window with no visible items continued to a visible item. A request for 500 returned 200. History expiry was simulated by advancing the synthetic journal sequence. The tests did not wait 30 days for idle expiry.

Formatting, locked fast-jpeg build, Clippy, 27 Rust tests on both platforms and 17 integration suites passed. After the permission generation change, targeted security, sharing and sync checks passed again. The Linux candidate passed [migration rehearsal](../tests/schema6.py), sync replay and security checks before activation. Deployment, verify.sh and media-linux.sh succeeded. Synthetic Linux playback took 160 ms for a cold poster and 2,278 ms for MP4 readiness. Device loss was simulated.

Live executable matched current and the cached build. Served HTML, CSS and JavaScript matched the workspace. Chrome verified LAN TLS 1.3. Anonymous changes returned 401. REST and DAV passed, archive writes returned 403. Archive source `/mnt/storage/disk1/archive` retained ro,nosuid,nodev,noexec. Health timer active. SMART unknown. Backup and recovery timers disabled. Restart cleared web sessions.

The private schema 6 copy at `/mnt/storage/disk1/my_cloud_gen2/rollback/schema6-gfv2wi21/meta.db` measured 86,020,096 bytes. Permissions, checksum, integrity, foreign keys and account preservation verified. Live schema 7 and all eight sync triggers confirmed. Release `20270102T064837Z.lmp2tPeJ` remains available subject to [rollback limits](ops.md#schema-7-deployment-and-rollback). The [feed](api.md#incremental-file-listing) tracks indexed state. Permission changes may require unrelated grant rescans. Clients still need conflict handling and upload support.

## M11.2 Resumable upload

- [x] Interrupt each phase. Retry duplicate and out-of-order chunks. Test quota race, changed rights and archive denial. Publish exactly one complete version.

Release `20270102T113740Z.3coDyh8x` passed [isolated upload tests](../tests/resume.py) locally and on the Linux candidate. The fixtures killed the process between rename and SQLite commit, aborted the transaction with a trigger and simulated a lost post-commit receipt, partial create, unacknowledged tail and expiry. They covered HTTP disconnect, duplicate ranges, concurrent completion, wrong account, revoked grant, archive, quota race, stale destination, snapshot exclusion, previous bytes and feed convergence. Eight 1 MiB chunks including SHA-256 and publication took 508 ms locally (debug) and 75 ms on Linux (release). These are loopback samples. No power-loss test.

Formatting, locked fast-jpeg build, Clippy, 27 Rust tests on both platforms and 20 existing local integration suites passed. An initial quota test caught a leftover staging directory in tmp. Private staging now lives separately. Final targeted quota and replay checks passed. Linux migration, security, media and sync tests passed. Cold poster 160 ms, MP4 readiness 2,293 ms. VPN reconnection resolved initial SSH and TLS timeouts.

Deployment and verify.sh passed. Live /proc executable matched current and the cached build. Served HTML, CSS, JS and SVG matched the workspace. Chrome confirmed LAN TLS 1.3. Anonymous uploads and changes returned 401. Authenticated REST and DAV passed, archive writes returned 403. Source `/mnt/storage/disk1/archive` retained ro,nosuid,nodev,noexec. Health active, SMART unknown, backup and recovery timers disabled. Web sessions cleared. Schema stayed at 7. Prior release `20270102T072505Z.TEn1QvMo` retained subject to [staging recovery](ops.md#resumable-staging-and-recovery). No migration or rollback copy required. Browser uploads still use the existing endpoints.

## M11.3 Folder sync

- [x] Two offline clients edit, rename and delete the same path. Both edits recoverable. Repeated reconciliation converges without duplicate versions.

Release `20270102T114431Z.oas9XE69` passed [two-client reconciliation](../tests/folder-sync.py) locally and on the Linux candidate. Offline edits preserved both byte sequences. Divergent renames, deletions, edit versus delete, repeated passes, stale upload and delete, symlink exclusion, lost completion, restart and substituted folder identity passed. The first restart test correctly rejected a different port. The fixture now reuses the same address. Two isolated CLI runs verified login, logout and no duplicate versions. The [client](ops.md#folder-sync-client) is manual and owner-only. No production pair was created. Renames use additions and deletion policy. Local writers must be quiescent.

Formatting and Clippy passed locally. The locked build and 27 Rust tests passed locally and on Linux. One local archive recovery test returned OS error 35 once. A full rerun and ten isolated repeats passed. Affected local tests passed for acceptance, quota, account, archive, security, changes, resumable uploads and folder sync. Linux migration, replay, upload, sync, security and media checks passed. The 8 MiB upload took 74 ms on Linux. Cold poster 162 ms and MP4 readiness 2,324 ms.

Deployment and verify.sh passed. Live /proc executable matched current and the cached build. Served assets matched the workspace. Chrome confirmed LAN TLS 1.3. REST and DAV passed. Anonymous sync, changes and uploads returned 401. Archive writes returned 403. Source `/mnt/storage/disk1/archive` retained ro,nosuid,nodev,noexec. Health active, SMART unknown, backup and recovery timers disabled. Web sessions cleared. Schema 7 unchanged. Release `20270102T113740Z.3coDyh8x` remains available. Pause sync clients before binary rollback. The previous binary lacks conditional sync operations. Preserve database, WAL, private staging and baselines.

## M11.4 Camera upload

- [ ] On supported mobile client test offline capture, reconnect, reboot, token revoke and duplicate import. Compare hashes and dates. Never delete device originals.

Apply the [shared release gates](roadmap.md#release-gates).

Release `20270102T115736Z.D0PVBrYs` provides [opt-in foreground camera upload](../client/camera-upload.md) for Android Chrome. The mobile device gate above stays open. No attached test phone, Android SDK, Android emulator or full Xcode installation was available. Desktop Chrome used Playwright's Pixel 7 profile. Hardware camera permission, actual picker conversion, Wi-Fi and charging signals, OS eviction and physical reboot remain unverified. No production import was enabled. No personal photos were used.

[Browser tests](../tests/camera-upload.mjs) injected synthetic images into the capture and multi-file inputs. Offline selection, reconnect, simulated network and power policy, pause, real session logout, persistent-profile Chrome restart, account and destination switches, lost PATCH and completion responses, simulated expired ID and duplicate import passed. Two files named IMG.jpg retained both SHA-256 values, embedded capture times and +05:45 offsets, unchanged source bytes and zero previous versions. The initial retry timeout exposed policy waits increasing network backoff. Separate policy polling and backoff resets fixed it.

[Camera API tests](../tests/camera-upload.py) passed locally and in the isolated Linux candidate. They cover DAV token refusal before and after revocation, session and CSRF checks, owner mismatch, denied grants, archive, quota recovery and create-only conflicts. The first archive test returned 404 without the synthetic archive marker. With the marker it returned 403. [Resumable tests](../tests/resume.py) separately covered actual expiry, concurrent completion, revoked rights and crash recovery. The 8 MiB resumable fixture took 551 ms locally and 75 ms on Linux. These samples exclude mobile network and picker time.

Formatting, locked fast-jpeg build, Clippy, 27 Rust tests per platform, the 22 existing local integrations and new camera suite passed. Final local acceptance, auth, smoke UI, security and camera regressions passed. The Linux deployment also passed schema, replay, resumable, folder sync and security gates.

Live executable matched current and the cached build. Served HTML, CSS, JS including the camera module and SVG matched the workspace. Chrome verified LAN TLS 1.3. Anonymous session, sync, changes and upload requests returned 401. Authenticated REST and DAV passed. Archive writes returned 403 and source `/mnt/storage/disk1/archive` retained ro,nosuid,nodev,noexec. Health active, SMART unknown, backup and recovery timers disabled. Web sessions cleared. Schema 7 stayed unchanged. No migration or database rollback copy required. Prior binary `20270102T114431Z.oas9XE69` retained. See [rollback and client storage](ops.md#camera-upload).

Deployment, verify.sh and the isolated Linux media suite passed. Cold poster 164 ms, MP4 ready in 2,308 ms.

### Interrupted transfer follow-up

The [restart fixture](../tests/camera-restart.py) passed locally with [three separate Chrome launches](../tests/camera-restart.mjs) using one temporary Pixel 7 browser profile and a fixed loopback origin. The test account downloaded the synthetic fixture over REST. Admin revocation removed its session and subsequent access returned 401. Chrome discarded the first acknowledged PATCH response. The test killed the isolated server after closing Chrome. After sign-in the second launch queried status, resumed at byte 1,048,576 and lost the successful completion response. After another server kill and restart the third launch issued only a status GET for the upload. Both IndexedDB records cleared. One upload ID, one publication, zero versions, matching original bytes and EXIF 2024-02-29T00:01:02 +05:45.

The [USB phone procedure](../client/camera-device-test.md) uses the same isolated account setup, session revocation and result checks. No physical device or adb was available. The USB procedure and physical reboot remain unverified. This follow-up changed only tests and documentation. No production restart or deployment.
