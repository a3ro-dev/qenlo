# Qenlo portable file format (`.qn`) v1

Status: Implemented and covered by round-trip, shape, version, checksum, tombstone,
and non-overwrite tests. Multi-byte values use little-endian byte order. Readers must reject
unknown versions, non-zero reserved bytes, impossible shapes, duplicate IDs,
non-unit or non-finite vectors, and checksum mismatches.

## Layout

| Offset | Size | Field |
| ---: | ---: | --- |
| 0 | 8 | Magic bytes `QENLODB\0` |
| 8 | 4 | Format version (`1`, `u32`) |
| 12 | 4 | Vector dimension (`u32`, non-zero) |
| 16 | 8 | Canonical generation (`u64`) |
| 24 | 8 | Total row slots including tombstones (`u64`) |
| 32 | 8 | Live row count (`u64`) |
| 40 | variable | Fixed-width row records |
| EOF - 4 | 4 | CRC32 of all preceding bytes (`u32`) |

Each row is `32 + dimension * 4` bytes:

| Relative offset | Size | Field |
| ---: | ---: | --- |
| 0 | 8 | Public ID (`u64`, unique within the snapshot) |
| 8 | 8 | User ID (`u64`) |
| 16 | 8 | Timestamp (`i64`) |
| 24 | 1 | Live flag (`0` or `1`) |
| 25 | 7 | Reserved, all zero |
| 32 | `dimension * 4` | Normalized IEEE-754 binary32 vector values |

The exact file length is:

```text
40 + rows * (32 + dimension * 4) + 4
```

## Semantics

- `.qn` is the canonical portable interchange artifact and MIME/file-association target.
- Export is create-only and atomic: Qenlo writes a sibling `.qn.pending`, syncs it,
  renames it, and syncs the parent directory. Existing targets are not overwritten.
- Import self-heals an interrupted export only when the target is absent and the
  complete pending file passes normal shape, record, and checksum validation. The
  recovery is reported in collection statistics. Invalid pending files are preserved.
- Import validates the complete file before returning a mutable in-memory collection.
- Export preserves the generation and existing tombstones. Compaction releases deleted IDs for reuse, so a later export may omit those tombstones.
- Derived CPU and GPU indexes, telemetry, locks, and embedding models are not serialized.
  They represent local, replaceable state and rebuild after import.

## Durability boundary

Version 1 is a portable snapshot, not the live write-ahead-log container. Durable
collections continue to use Qenlo's tested directory snapshot/WAL protocol and can
be exported to `.qn` at a committed generation. A future live single-file revision
must define dual-superblock publication, recovery, locking, and torn-write behavior
before it can replace that protocol.

The forward-support commitment and alpha.4 compatibility fixture are described
in the [compatibility policy](compatibility.md).
