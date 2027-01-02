# M8 Performance — Definition of Done

P1 after M6. Use M7 counters when available. Gate higher-cost M9 and M11 workloads.

[Roadmap](roadmap.md) · [Companion document](m8-spec.md)

## M8.1 Preview queue

- [x] Run preview-order and locked-writer media tests in both sort orders. Trace requests and prove no speculative next page.

Release `20270101T102547Z.oipAXQsz` passed two local [Chrome trace runs](../tests/preview-order.mjs) with 101 synthetic JPEGs, 100 per page and an external SQLite write lock. In both runs the first page completed with zero persisted previews. Counts below follow the final scroll at 1150 × 620. The network trace saw offset 100 and the excluded image only after clicking Next.

| Sort and layout | First / last | Visible | Below | Above | Canceled streams | Excluded |
|---|---|---:|---:|---:|---:|---|
| Ascending list | p044 / p043 | 9 | 47 | 44 | 4 | p100 |
| Descending grid | p056 / p057 | 8 | 48 | 44 | 2 | p000 |

A one-row scroll canceled a partly visible batch. A separate interrupted stream retained its first rendered frame without requesting it twice. Sort cancellation preceded the input debounce. The [media fixture](../tests/media.py) tested a warm image against a delayed cold video poster in both request orders. Both arrived before releasing the SQLite lock locally and on the [isolated Linux release](../tests/media-linux.sh). An already executing native decode may finish after client cancellation.

Formatting, locked fast-jpeg build, Clippy, 22 local and Linux release Rust tests, acceptance, media, smoke UI and restore, sharing UI, admin, quota, operations, auth, providers, password and backup UI passed. Deployment and verify.sh passed. The /proc executable matched current and served app.js matched local bytes. REST and DAV succeeded and denied archive writes with 403. The bindfs source remained /mnt/storage/disk1/archive with ro,nosuid,nodev,noexec. Health timer active. Backup and recovery timers disabled. SMART unknown. No migration. Restart cleared web sessions. Release `20270101T101819Z.qWZbB7SJ` retained for rollback.

## M8.2 Resource control

- [x] Compare cold and warm runs with identical fixtures. Record device type, cache size, queue peaks, RSS and throughput. Pressure reduces work and recovery restores it.

Release `20270101T105406Z.POYaTvn0` matched candidate.4UGJDnGk byte for byte. [Raw measurements](m8-preview-samples.txt) from [the Linux fixture](../tests/m4.py) on the four-core mini-server, /dev/sdc1 rotational HDD. Each run started with an empty thumbnail cache and 100 identical 4000×3000 JPEGs of 5,971,733 bytes each. The cold run used fsync and POSIX_FADV_DONTNEED only on test files. The kernel may retain pages. The warm run reread each source. Three streams requested four frames apiece. Interactive listings ran concurrently.

| Source cache | First 12, s | All 100, s | Frames/s | CPU | Peak RSS, MiB | Listing p95, ms | Peak pending frames / bytes | SQLite repeat, s |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| Cold hint | 0.777 | 6.214 | 16.09 | 50.01% | 196.1 | 6.80 | 8 / 180576 | 0.079 |
| Warm | 0.413 | 3.267 | 30.61 | 91.46% | 207.8 | 9.56 | 4 / 90288 | 0.071 |

Both stored 2,257,200 JPEG bytes, returned all 100 images with zero 503 retries and required zero further decodes on replay. The one-second shared writer queue sample peaked at zero. Short bursts can fall between samples. The cold run reduced the input window once. [Isolated pressure checks](../tests/preview-resources.py) occupied all four test I/O slots. Decoder capacity fell from four to three and returned to four. Restart with a 1 MiB cap reduced 4,396,760 derived bytes to 989,271 after regeneration, preserving all 40 original files. The SSD profile was exercised through configuration. No physical SSD throughput claim. [Controller tests](../server/src/preview.rs) cover CPU, memory, slow reads, queue pressure and recovery.

The first release `20270101T104630Z.GRxQ9nXV` reached 66.26% and 69.47% CPU on the separate 1,000-image M4 workload. An optional cache backlog reduced decoders from four to two. The next candidate reached 78.44% with up to 88 pending thumbnails. The final [bounded cache](ops.md#adaptive-preview-limits) kept 48 at peak and decoupled optional writes from decoder throttling. One run took 7.44 s at 85.90% CPU with 99.5 MiB peak RSS and listing / Range p95 of 9.89 / 10.23 ms. All 1,002 events arrived. All requested images were delivered. The cache persisted 981 of 1,001 including the control workload and skipped 20 optional writes. The three-run M8.4 gate remains open.

Formatting, locked build, Clippy, 24 local and Linux release Rust tests, media and Chrome preview order, operations, smoke and restore passed. Earlier M8.2 checks covered quotas, admin, auth, providers, password, backup UI, sharing UI, archive, scheduler and consistency. One stalled Chrome startup in the backup test required a successful isolated rerun. [Linux media checks](../tests/media-linux.sh), deployment and verify.sh passed. The /proc executable matched current. The live profile reported HDD, four workers, eight buffers, 63,725,120 cached bytes and zero evictions. LAN, REST and DAV succeeded. Archive writes returned 403. The source /mnt/storage/disk1/archive retained bindfs ro,nosuid,nodev,noexec. Health timer active. Backup and recovery timers disabled. SMART unknown. No migration. Both activations reset web sessions. The previous release and pre-M8.2 rollback `20270101T102547Z.oipAXQsz` remain available.

## M8.3 Large folders

- [x] Use 100k entries. Browser tests cover keyboard, grid, list, page changes and reverse sort. Bound rendered nodes and verify no duplicates or gaps.

Release `20270101T173053Z.vOWS334O` passed the [large-folder fixture](../tests/large-folders.py) locally with 100,000 synthetic SQLite entries in a temporary data root. No production load test. For each sort in both directions, 100-item API results matched independently sorted slices at offsets 0, 100, 49900, 50000, 99900, 99966 and 100000. A mixed fixture checked the directory boundary and case-insensitive ties. The last local debug run took 80–275 ms per nonempty request. These are individual samples.

The unfiltered [page query](../server/src/folder.sql) counts and selects within one read transaction. It sorts from the nearer end, reverses all order keys together for tail pages and looks up favorites and tags only for selected IDs. EXPLAIN QUERY PLAN showed children(owner,parent) index searches for name, size and date. SQLite still uses temporary B-trees for the remaining order keys and the final page. Counting still visits folder entries. Filtered searches retain their original query.

[Chrome](../tests/large-folders.mjs) traversed every item on sampled pages 1, 2, 501 and reverse pages 1 and 1000. No gaps, duplicates, horizontal overflow or changing list height. At 1150×620 the list peaked at 13 rows and the grid at 28 cards, with up to 392 descendant elements. At 390×770 peaks were 13 and 14. Checks covered arrow keys, Home, End, pinned focus, full-page selection of 785 bytes, deselection after scrolling, page reset and switching back to one column. The [203-item gallery](../tests/window-media.mjs) checked density changes, thumbnail reuse and video hover release and replay. Preview ordering and independent pane scrolling also passed.

Formatting, locked fast-jpeg build, Clippy, 24 local and Linux Rust tests, acceptance, quota, operations, admin, auth, providers, password, backup UI, sharing UI, smoke UI and restore, archive, consistency, local and Linux media and Linux resource tests passed. Deployment and verify.sh passed. The /proc executable matched current. Served app.js and style.css matched local files. LAN, REST and DAV succeeded. Archive writes returned 403. The bindfs source /mnt/storage/disk1/archive retained ro,nosuid,nodev,noexec. Health timer active. Backup and recovery timers disabled. SMART unknown. No migration. Restart cleared web sessions. Rollback binary `20270101T105406Z.POYaTvn0` verified present.

## M8.4 Regression budget

- [x] Three comparable runs show bulk CPU at least 80%, listing and Range p95 below 500 ms, no lost events and no sustained RSS growth. Explain deltas from 7.49 s per 1000 and 100.6 MiB peak.

[Raw samples](m8-bulk-samples.txt) · [Linux runner](../tests/m8-bulk-linux.sh) · [Workload](../tests/m4.py) · [M5 baseline](m5.md)

Run `bash tests/m8-bulk-linux.sh` from the project root. The runner verifies the active executable and archive mount, then starts temporary loopback services on the four-core mini-server. Release `20270101T173053Z.vOWS334O` used the HDD profile. Each trial used a fresh database, four upload clients, eight thumbnail clients and identical 2400×1600 JPEGs with EXIF orientation 6. Every bulk request missed the thumbnail cache. Recently uploaded originals may be in the kernel page cache. The interactive client alternated folder listings and 4 KiB Range requests during generation.

| Trial | 1,000 PUT, s | PUT listing p95, ms | 1,000 previews, s | CPU | Peak RSS, MiB | Listing / Range p95, ms | Pairs | Events / missed |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| 1 | 22.85 | 9.25 | 7.66 | 83.34% | 95.6 | 9.08 / 11.28 | 190 | 1,002 / 0 |
| 2 | 14.57 | 10.89 | 7.52 | 84.93% | 98.1 | 9.70 / 10.70 | 192 | 1,002 / 0 |
| 3 | 19.25 | 9.43 | 7.46 | 85.65% | 98.6 | 8.96 / 10.67 | 189 | 1,002 / 0 |

Median time rose 0.03 s (+0.4%) from 7.49 s, within the 0.20 s trial spread. Median process CPU fell 0.27 percentage points from 85.20%. Both medians imply about 25.5 core-seconds of work. Median process high-water RSS fell 2.5 MiB from 100.6 MiB. The bounded cache peaked at 45 pending entries and 776,430 bytes. It skipped 7, 11 and 2 optional writes. All requested images arrived. The single historical baseline cannot isolate the cause of the memory difference.

A separate process served ten batches of 250 requests with a 1 MiB cache, forcing 2,500 decodes. RSS rose from 57.04 MiB to 66.24 MiB by pass six and reached 66.38 MiB on pass ten. After two warm-up passes the spread was 8.04 MiB, below the 16 MiB guard borrowed from M4. Growth slowed to 0.14 MiB over the final five samples. This short run cannot exclude a slower leak.

The initial shell wrapper was edited during execution and exited with code 127 after all three Python trials and their CPU summary completed. The runner now accepts separate regression and rss-soak modes. The latter passed separately with the same executable hash. Individual latency samples and event counts were checked again offline.

Only tests and documentation changed. The M8.3 deployment, integration and browser evidence above applies to the same executable. Formatting, locked fast-jpeg build, Clippy, workspace tests, acceptance and deploy/verify.sh passed again. The active /proc path and live JS and CSS matched. LAN, REST and DAV succeeded. Archive writes returned 403. The bindfs source /mnt/storage/disk1/archive retained ro,nosuid,nodev,noexec. Health timer active. Backup and recovery timers disabled. SMART unknown. Rollback `20270101T105406Z.POYaTvn0` remains available. No further restart or migration.

Apply the [shared release gates](roadmap.md#release-gates).
