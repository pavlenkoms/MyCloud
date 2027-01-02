# M11 Synchronization — Technical specification

P2 after M6 recovery, M7 quotas, M8 load checks and M10 transport and device controls.

[Roadmap](roadmap.md) · [Companion document](m11-dod.md)

## M11.1 Change feed

Use durable scoped cursors with tombstones, stable IDs and bounded pagination. Handle grant loss and expired history via explicit rescan. Do not rely on transient event bus.

## M11.2 Resumable upload

Bind upload ID to principal and destination. Validate offsets, total size, quota and digest. Persist progress and atomically finalize with permission recheck.

## M11.3 Folder sync

Track baseline revisions per client. Use conditional mutations. Preserve conflicting copies and require explicit delete policy. Ignore symlinks outside root.

## M11.4 Camera upload

Provide opt-in destination, network and charging policy, persistent retry queue and duplicate suppression. Preserve original bytes and capture metadata.

Apply the [shared release gates](roadmap.md#release-gates).
