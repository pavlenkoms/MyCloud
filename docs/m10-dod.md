# M10 Security — Definition of Done

P0 before any public access or remote sync. Can proceed after M6 independently of media work. Storage encryption step 4.5 stays excluded.

[Roadmap](roadmap.md) · [Companion document](m10-spec.md)

## M10.1 TLS rollout

- [x] Validate chain and hostname from browser and DAV client, secure cookies, renewal rehearsal and rollback. Reject expired or mismatched certificates.

Release `20270102T064837Z.lmp2tPeJ` serves [MyCloud](https://mycloud.home.arpa:8788/) over direct rustls. The Mac resolves the hostname through /etc/hosts. Keychain accepted hostname-scoped SSL trust for the private root. Chrome also required an SSL trust entry for the exact issued leaf. [Chrome](../tests/lan-browser.mjs) verified the live TLS 1.3 login page without exceptions. An isolated instance of the same release and certificate passed browser login, Secure HttpOnly SameSite=Strict cookie, DAV 207, 2FA enrollment, trusted sign-in and logout. [TLS rehearsal](../tests/lan-tls.py) passed private chain validation, replacement, rollback, expired and wrong-name rejection. The [health check](../deploy/health.py) reported 364 days remaining. Renewal alerts and recovery were tested with synthetic dates. See [renewal and client trust](ops.md#private-lan-tls-staging).

Linux release tests and the candidate security suite passed. The /proc executable matched current and the binary from previous release `20270102T063441Z.QLibDVWC`. The previous HTTP unit remains available for rollback. Restart cleared sessions. Schema stayed at 6. Served HTML, CSS and JS matched local assets. Plain HTTP was rejected. Authenticated REST and DAV succeeded before and after cutover, with archive writes denied (403). The bindfs source and ro,nosuid,nodev,noexec remained unchanged. Health timer active. Backup and recovery timers disabled. Other devices need their own DNS and trust setup.

## M10.2 Recovery

- [x] Test expiry, concurrent reuse, regeneration, throttling and session invalidation. Verify reset and ordinary password change follow documented DAV token policies.

[Synthetic tests](../tests/security.py) passed locally and before activation on the exact Linux release binary. Ten codes were issued once, checked against stored digests, replaced and expired. Concurrent password resets produced one success. Concurrent TOTP and recovery logins each produced one success. Tests covered restart replay, generic failures, throttling, rejected CSRF, lost authenticator recovery, session invalidation and DAV token revocation. [Password rotation](../tests/password.py) preserved DAV tokens. [Chrome](../tests/security.mjs) checked issuance and clearing on desktop, then mobile password recovery and sign-in. No production recovery credentials were generated.

## M10.3 Devices

- [x] Test expiry, logout, device loss, password change and 2FA changes across two clients. Revoked device cannot renew trust.

Isolated HTTPS tests checked two clients, password plus trusted cookie, cookie attributes, account separation, device loss, expiry, logout and invalidation on password or 2FA changes. A revoked device could not log in without a second factor or enroll again with only the password. Tests used temporary certificates and modeled later time windows in isolated SQLite. Trust is available only through direct rustls HTTPS. The M10.1 Chrome rehearsal also verified enrollment and logout with an isolated account. No production trust records were created during testing.

## M10.4 Access review

- [x] Automate allow and deny cases, cascade revocation and expiry. Record independent review, remediation and retest before external exposure.

The [access matrix](auth.md#access-review-matrix) links current regression coverage. The [extended permission checks](../tests/metadata.py) expired a group grant at the current second and verified denial for both the member and the delegated recipient across content, metadata, capture, thumbnail, transcode and gallery. Both were denied the owner DAV root while the grant was active. Owner access remained intact. Local and deployed Linux checks passed. A separate AI agent performed an independent source review and rechecked all three fixes. The main development session ran regression tests.

- Shared queries could match hidden owner ancestors or filter on private tags. [Sharing tests](../tests/sharing.py) verified visible-name matching and rejection of owner tag filters.
- Pending thumbnail work could outlive authorization. The decoder now rechecks grant and file identity before caching results. [Camera tests](../tests/camera.py) revoked access during single and batch HEIC processing.
- A re-added member could resume a pre-removal grant cursor. A durable permission generation now invalidates affected and delegated cursors, conservatively including unrelated grants. [Sync tests](../tests/changes.py) covered reauthorization before any root rename and grant replacement.

All three regressions passed locally and on the deployed Linux binary. [Release evidence](m11-dod.md#m111-change-feed) covers both milestones. Review was source-only. No public exposure or third-party audit.

## Release evidence

Release `20270102T063441Z.QLibDVWC` passed formatting, locked fast-jpeg build, Clippy, 27 Rust tests locally and on Linux, all 17 requested integration suites, playback, TLS rehearsal and [migration rehearsal](../tests/schema6.py). The Linux candidate passed recovery, device and rollback checks before activation. Deployment, verify.sh and media-linux.sh exited successfully. The process executable matched current and the cached build. Served HTML, JS and CSS matched local files. Anonymous GET requests to devices and recovery returned 401.

Before migration the stopped service's SQLite database was backed up at `/mnt/storage/disk1/my_cloud_gen2/rollback/schema5-pp1k_6q2/meta.db` (85,999,616 bytes). Independent post-deploy verification confirmed private permissions, checksum, integrity, foreign keys, schema 5 and unchanged account records. Live schema 6 includes all three new tables. Previous release `20270101T194316Z.30HWGzvB` remains present. [Rollback limits](ops.md#schema-6-deployment-and-rollback) apply. Restart cleared web sessions.

REST, DAV and LAN checks passed before and after deployment. Archive writes returned 403. The mount check passed with /mnt/storage/disk1/archive as source and ro,nosuid,nodev,noexec intact. Health timer active. Backup and recovery timers disabled. SMART unknown. No production backup scheduling or DNS changes.

Apply the [shared release gates](roadmap.md#release-gates).
