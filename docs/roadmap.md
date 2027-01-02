# Delivery sequence M6–M11

Proposed scope. All gates remain open until evidence is recorded. P0 protects data or gates exposure. P1 covers operations and scale. P2 extends client features.

| Stage | Specification | Acceptance |
|---|---|---|
| M6 | [Reliability and recovery](m6-spec.md) | [DoD](m6-dod.md) |
| M7 | [Administration](m7-spec.md) | [DoD](m7-dod.md) |
| M8 | [Performance](m8-spec.md) | [DoD](m8-dod.md) |
| M9 | [Media](m9-spec.md) | [DoD](m9-dod.md) |
| M10 | [Security](m10-spec.md) | [DoD](m10-dod.md) |
| M11 | [Synchronization](m11-spec.md) | [DoD](m11-dod.md) |

## Release gates

Retain Rust, SQLite WAL with one bounded writer, local storage and vanilla JS. No migration without verified backup and rollback. No archive writes, mount changes, production backup target selection or automatic pruning. Use temporary data and synthetic accounts for mutation tests.

Record formatting, locked build, warning-free Clippy, workspace tests, affected integrations and browser tests for UI changes. Deploy via deploy/mini-server.sh and run deploy/verify.sh. Record actual process release, mount source and flags, test evidence, limitations and rollback. Keep the prior binary and data. A stage closes only when every gate has evidence.
