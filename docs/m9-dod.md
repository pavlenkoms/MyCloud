# M9 Media — Definition of Done

P2 after M8 worker limits. Require M6 rollback before metadata changes.

[Roadmap](roadmap.md) · [Companion document](m9-spec.md)

## M9.1 HEIC, HEIF and RAW

- [x] Test rotated, unsupported, corrupt and oversized fixtures. Verify original hashes and bounded failures with optional codecs missing.

Release `20270101T174740Z.Soa9568C` matched candidate.vUFM888U byte for byte. The live startup probe reported HEVC available, embedded RAW enabled, one worker, 32 million pixels and five seconds. See [limits and format coverage](ops.md#camera-previews).

[Isolated checks](../tests/camera.py) passed locally and on the [deployed Linux binary](../tests/media-linux.sh). A 640×360 HEIC produced a 480×270 JPEG and its rotated HEIF variant produced 270×480. A six-tile HEIC retained red and blue opposite corners. TIFF orientation 6 rotated an embedded JPEG and an RAF header located a second JPEG. Tests verified original SHA-256 values across 11 synthetic fixtures. A sparse 256 MiB plus one byte file returned 413. Corrupt, unsupported and excessive pixel dimensions returned 415. The batch also reported both failures correctly. Grant revocation and preview-only download denial passed. With FFmpeg missing, the normal scan rediscovered a previously unindexed HEIC, the original remained available and a fresh RAW preview succeeded. A stalled worker returned after 5.01 seconds. A concurrent decode received 503 and the next RAW request succeeded.

The first Linux candidate exhausted address space creating tile threads. Limiting the child to one glibc arena and 2 MiB HEIF thread stacks fixed the fixture under the same memory cap. [Chrome](../tests/camera.mjs) checked the desktop viewer, mobile gallery and unsupported download. One navigation timeout prompted an explicit wait for dialog closure and a longer action timeout. The rerun passed. Tests used synthetic containers. Vendor-specific RAW files without supported embedded previews remain download-only.

Formatting, locked fast-jpeg build, Clippy, 24 local and Linux release Rust tests, acceptance, admin, authentication, providers, password, backup UI, quotas, operations, sharing UI, smoke UI and restore, archive, consistency, media, preview order, resource limits and 100k folder checks passed. Deployment and verify.sh passed. The /proc executable matched current. Served JS and CSS matched local files. LAN, REST and DAV succeeded. Archive writes returned 403. The bindfs source /mnt/storage/disk1/archive retained ro,nosuid,nodev,noexec. Health timer active. Backup and recovery timers disabled. SMART unknown. No migration. Restart cleared web sessions. Rollback `20270101T173053Z.vOWS334O` verified present.

## M9.2 Metadata

- [x] Compare fixtures with missing offset, malformed EXIF and revoked access. Browser shows correct capture date. No GPS exposure beyond policy.

Release `20270101T190515Z.46BSwTVl` passed [synthetic EXIF checks](../tests/metadata.py) locally and on the [deployed Linux binary](../tests/media-linux.sh). The [photo details API](api.md#photo-details) reads the original on demand. No new persistent fields, forced archive scan or schema migration. Existing gallery records were left in place. The first MiB limit can exclude embedded metadata.

Tests covered leap day, +05:45 and −03:30, absent and invalid offsets, an unrelated edit offset, invalid dates, truncated EXIF, west and south coordinates, invalid references, 60 minutes, zero denominators and replacement without EXIF. The local city table matched Barreiras. Public preview and shared thumbnail JPEGs lacked EXIF. Direct and delegated access disappeared after parent revocation, including gallery, capture, metadata, thumbnail, batch and transcode requests. Removing group membership denied folder metadata. [Chrome](../tests/metadata.mjs) in America/Los_Angeles displayed 29 February 2024 at 00:01 for the +05:45 photo. Desktop and mobile checks covered missing offsets, camera, lens, GPS, delayed responses during navigation and clearing details on close.

Formatting, locked fast-jpeg build, Clippy, 26 local and Linux release Rust tests, acceptance, metadata, admin, authentication, providers, password, backup UI, quotas, operations, sharing UI, smoke UI and restore, archive, consistency, camera, media, preview order and Linux resource tests passed. Deployment and verify.sh passed. The /proc executable matched current. Served HTML, JS and CSS matched local files. Anonymous metadata returned 401. LAN, REST and DAV succeeded. Archive writes returned 403. The bindfs source /mnt/storage/disk1/archive retained ro,nosuid,nodev,noexec. Health timer active. Backup and recovery timers disabled. SMART unknown. Restart cleared web sessions. Rollback `20270101T174740Z.Soa9568C` verified present.

## M9.3 Duplicates

- [x] Test identical bytes, same-size differences, concurrent replace, revoked grant and archive. No cross-user disclosure or mutation.

Release `20270101T193313Z.wMiZr6Ov` matched candidate.Ds5TaIis byte for byte. [Duplicate checks](../tests/duplicates.py) passed locally, on the Linux candidate and on the deployed binary with isolated accounts. The first fixture charged three KiB for three small nonempty candidates. A unique 32 KiB file was skipped. Equal-size different bytes did not match. Empty files matched. Trash and another user's unshared copy stayed out. Overlapping group and direct grants counted once. Responses omitted private parent paths. Removing membership or revoking a file grant removed inaccessible results. Revocation during a 3 MiB shared read stopped hashing before EOF.

Tests changed bytes in place while preserving mtime and inode, replaced a file during streaming, checked cancellation and paged through 74 items including 52 equal copies. The simulated archive used the read-only marker in temporary storage. Original hashes, inodes and modification times matched after review. [Chrome](../tests/duplicates.mjs) checked desktop and mobile preview, rescan, clearing the report and reopening during background work. The Rust test checked capacity refusal and release of reservations. [Operating limits](ops.md#duplicate-search-limits) apply. No production duplicate scan was started.

Formatting, locked fast-jpeg build, Clippy, 27 local and Linux release Rust tests, acceptance, admin, authentication, providers, password, backup UI, quotas, operations, sharing UI, smoke UI and restore, archive, consistency, media, preview order, 100k folder, metadata and deployed Linux camera and resource tests passed. Deployment and verify.sh passed. The /proc executable matched current. Served HTML, JS and CSS matched local files. Anonymous duplicate search returned 401. LAN, REST and DAV succeeded. Archive writes returned 403. The bindfs source /mnt/storage/disk1/archive retained ro,nosuid,nodev,noexec. Health timer active. Backup and recovery timers disabled. SMART unknown. No migration. Restart cleared web sessions. Rollback `20270101T190515Z.46BSwTVl` verified present.

## M9.4 Playback

- [x] Test seek, cancellation, unsupported codec, device loss and software-only host. Measure CPU and first frame. Record hardware path as untested when absent.

Release `20270101T194316Z.30HWGzvB` was verified through /proc, current and the cached Linux release binary. The original deployment SSH client stalled after remote activation. It was closed locally after the remote lock cleared and independent verify.sh and media-linux.sh runs passed. The local SSH exit was 255. No second activation. Rollback `20270101T193313Z.wMiZr6Ov` remains present. The restart cleared web sessions. No schema migration.

The Intel Gemini Lake UHD 600 has a render node restricted to root and the render group. The service user lacks access. FFmpeg 8.0.1 lists VAAPI, QSV, VDPAU, CUDA, DRM, OpenCL and Vulkan, with H.264, HEVC and VP9 decoders and libx264/AAC encoders. VAAPI initialization failed. The live H.264 probe reported false, two video slots and no active jobs. Hardware success remains untested. No driver, group or permission changes.

[Playback fixtures](../tests/playback.py) tested a three-second 320×180 H.264 clip at 24 fps, an unknown MP4 codec, original and converted byte ranges, failed probing, simulated device loss, software retry, read-only archive access and revocation during conversion. On Linux a cold poster took 155 ms. The full compatibility MP4 took 2276 ms with child CPU at 106.3% of one core. Eight interrupted poster and conversion jobs returned their slot and exited. Server RSS ranged from 53900 to 53936 KiB. This short run cannot exclude long-term leaks. Local additional checks covered group removal and public preview-only download denial. [Chrome](../tests/playback.mjs) measured 118 ms desktop and 71 ms mobile emulation from click to original first frame in the last local run. These are individual samples, not production latency guarantees. Native seeking, converted playback, navigation, close, Russian error messages, hover and virtual gallery cleanup passed. See [limitations](ops.md#video-workers).

Formatting, locked fast-jpeg build, Clippy, 27 Rust tests locally and in Linux release, acceptance, quota, operations, admin, auth, providers, password, backup UI, sharing UI, smoke UI, archive, consistency, media, camera, metadata, duplicates and 100k folders passed. Served HTML, CSS and JS matched local bytes. REST, WebDAV and LAN passed before and after deployment. Archive writes returned 403. The mount check and bindfs source /mnt/storage/disk1/archive retained ro,nosuid,nodev,noexec. Health active, backup and recovery timers disabled, SMART unknown.

Apply the [shared release gates](roadmap.md#release-gates).
