# M7 Administration — Technical specification

P1 after M6 status formats and recovery safeguards. Reuse existing admin checks and metrics.

[Roadmap](roadmap.md) · [Companion document](m7-dod.md)

## M7.1 Admin boundary

Serve paginated admin endpoints and vanilla UI. Check role per request, CSRF on mutations and audit actor, action and outcome. Never expose password hashes or token secrets.

## M7.2 Accounts

Extend existing users and groups UI with membership changes, session listing and revocation. Protect last administrator and distinguish DAV tokens.

## M7.3 Quotas

Define logical per-owner live bytes, separate version and trash metrics. Reserve space across REST, DAV and shared uploads. Exclude external archive. Release reservations on failure.

## M7.4 Operations

Chart bounded CPU, RAM, disk throughput and queue samples. Paginate audit. Show index cursor, job errors, backup freshness and dry-run retention. Allow only explicit supported actions.

Apply the [shared release gates](roadmap.md#release-gates).
