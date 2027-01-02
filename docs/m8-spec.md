# M8 Performance — Technical specification

P1 after M6. Use M7 counters when available. Gate higher-cost M9 and M11 workloads.

[Roadmap](roadmap.md) · [Companion document](m8-dod.md)

## M8.1 Preview queue

Reprioritize on scroll. Visible first, then below viewport, then remaining sorted page. Cancel stale work. Deliver before SQLite writes. Keep cache disposable.

## M8.2 Resource control

Adapt worker limits to CPU, memory, read latency and queue pressure. Bound cache bytes and batch writes. Separate HDD and SSD profiles with conservative fallback.

## M8.3 Large folders

Virtualize visible rows while preserving numbered pagination, focus, selection totals, independent scrolling and video hover. Inspect SQLite plans for common sorts.

For results above 200 entries, file and photo pages containing more than 40 items mount the visible rows, one extra line on each side and the focused row. The outgoing sharing center keeps its variable-height cards. Selection and thumbnail priority follow the full active page of up to 100 items. Arrow keys move between items, Home and End reach page boundaries, and Tab follows the enabled controls. Video playback releases its source when a card leaves the rendered window.

## M8.4 Regression budget

Repeat the four-core M4 scenario with concurrent interactive requests. Keep raw samples and release identifiers.

Apply the [shared release gates](roadmap.md#release-gates).
