# M10 Security — Technical specification

P0 before any public access or remote sync. Can proceed after M6 independently of media work. Storage encryption step 4.5 stays excluded.

[Roadmap](roadmap.md) · [Companion document](m10-dod.md)

## M10.1 TLS rollout

Agree hostname, certificate source and client trust first. Stage existing rustls or proxy configuration. Monitor renewal. Keep rollback within trusted LAN.

## M10.2 Recovery

Use expiring single-use reset credentials with generic responses and rate limits. Store only digests of recovery codes. Prevent TOTP replay. Audit without secrets.

## M10.3 Devices

List and revoke trusted devices separately from sessions and app tokens. Require recent authentication for sensitive changes. Bound trust lifetime.

## M10.4 Access review

Document permission matrix for owner, delegated grants, groups, public links and file requests across REST, DAV and media. Preserve archive read-only invariant.

Apply the [shared release gates](roadmap.md#release-gates).
