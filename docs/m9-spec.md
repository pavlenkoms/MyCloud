# M9 Media — Technical specification

P2 after M8 worker limits. Require M6 rollback before metadata changes.

[Roadmap](roadmap.md) · [Companion document](m9-dod.md)

## M9.1 HEIC, HEIF and RAW

Probe decoder capabilities. Limit pixels, decode time and concurrent memory. Prefer embedded RAW previews. Preserve originals and provide download fallback.

## M9.2 Metadata

Normalize camera, lens, capture time, offset and GPS. Preserve unknown timezone. Apply existing grant checks to every derivative and metadata endpoint.

## M9.3 Duplicates

Group by size then streaming digest in background. Scope results to readable items. Recheck identity after hashing. Never auto-delete.

## M9.4 Playback

Preserve Range and hover. Probe hardware decode at runtime, cap sessions and fall back to software. Cancel work on navigation.

Apply the [shared release gates](roadmap.md#release-gates).
