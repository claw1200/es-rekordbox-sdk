# rb-usb

Writes rekordbox-compatible USB exports from caller-supplied source records, and inspects
and recovers them. The export engine began as rbxport's `rbl-export`; see
[UPSTREAM.md](../../UPSTREAM.md).

## Start here

The service API is in [`src/lib.rs`](src/lib.rs): `inspect`, `export`, `recovery_pending`
and `recover`. [`src/prepare.rs`](src/prepare.rs) turns `rb-model` source records into the
engine's input. Below that, [`src/engine.rs`](src/engine.rs) coordinates the export: audio
layout, analysis files, both stick databases, the manifest and verification. Format
encoding is left to `rb-pdb`, `rb-onelibrary`, `rb-anlz` and `rb-audio`.

Follow a fixture through [`tests/export.rs`](tests/export.rs) before changing the pipeline.

## Code map

| File in `src/engine/` | Responsibility |
| --- | --- |
| [`manifest.rs`](src/engine/manifest.rs) | What an export wrote: tracks, playlists and their files. |
| [`sync_record.rs`](src/engine/sync_record.rs) | Sync identities. |
| [`snapshot.rs`](src/engine/snapshot.rs) | Export snapshots. |
| [`reconcile.rs`](src/engine/reconcile.rs) | Sync reconciliation. |
| [`review.rs`](src/engine/review.rs) | Conflicts a sync needs a decision on. |
| [`verification.rs`](src/engine/verification.rs) | Export verification. |
| [`ext_pdb.rs`](src/engine/ext_pdb.rs) | `exportExt.pdb`, the extended database. |
| [`device_library.rs`](src/engine/device_library.rs) | A stick's own playlists, read and edited in one library at a time. |
| [`device_import.rs`](src/engine/device_import.rs) | Copying tracks off a stick, rolled back on failure. |
| [`cache.rs`](src/engine/cache.rs), [`converter.rs`](src/engine/converter.rs) | Audio conversion and its cache. |
| [`incremental.rs`](src/engine/incremental.rs), [`plan.rs`](src/engine/plan.rs), [`estimate.rs`](src/engine/estimate.rs) | What a sync must rewrite, and how long it will take. |

## Contracts and safety

Writes are confined to the selected destination; use temporary destinations in tests.
Preserve stable identities, cross-database path agreement, cancellation, and conflict
handling. A database round trip, FAT32 filesystem validation, firmware playback, and
physical-device behavior are separate results.

## Run focused checks

```sh
cargo test -p rb-usb
cargo clippy -p rb-usb --all-targets
```
