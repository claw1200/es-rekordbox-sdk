# USB sync

Copyright (c) 2026 Chris Le. Licensed under GPL-2.0-or-later. See
`licenses/rbxport/LICENSE` and `licenses/rbxport/COPYING`.

`es-usb` links these crates, so that program is a combined work under the same license.

`es-usb` is the command the app runs. It reads one JSON job and
calls the source-record API `rb_usb::export`.

## Origin And Ownership

Much of this SDK began as rbxport 1.9.0's `rbl-*` crates at
`7fb4dad3f88a2cc0cecec0e718b4dde408fd7448`, then the [rbxport repository](https://github.com/chrisle/rbxport).
That code has been modified throughout and is not kept in step with upstream: rbxport
mixes its application into those crates, and this SDK draws its own boundary. By
2026-12-01 every one had been folded into an `rb-*` crate or removed (see
`native/SDK_PLAN.md` in Export Studio, Phase 8):

| rbxport crate | Now |
| --- | --- |
| `rbl-anlz` | `rb-anlz` |
| `rbl-audio` | `rb-audio`'s conversion; its analysis decoding was removed |
| `rbl-core` | `rb-model`, `rb-storage` and `rb-audio`; unused modules removed |
| `rbl-pdb`, `rbl-onelibrary` | `rb-pdb`, `rb-onelibrary` |
| `rbl-export` | `rb-usb`'s `engine` module |
| `rbl-db`, `rbl-index`, `rbl-analysis`, `rbl-devices` | removed |

The copyright notices, `licenses/rbxport` and GPL obligations stay with the code
whatever it is named.

Upstream is a reference, not a dependency. When rbxport fixes something the SDK needs,
port that change with a test and name the upstream commit in the commit message and
below. Ported so far:

- 2bb828d6, 96a59b94, e9b68ab7 (#619): `export.pdb` types 17 and 18 hold the browse
  categories and sorts, written from the stick's settings.
- 33f66970, 23b948eb, 0346919f, 024ce470: read the legacy `.DAT` cue list (`PCOB`) for
  a track without an `.EXT`, honouring its declared count; the `library_kind` of
  bbd8a4d9.
- 6b3dda25, 0a0b5a13: an uncoloured hot cue gets its slot's default colour in every
  slot from A to P, and an uncoloured hot loop gets orange. Export Studio draws
  with the same rule.

Until 2026-12-01 a checksum audit (`check-upstream.mjs`, `upstream-sources.json`)
held unchanged files byte-identical to that commit and recorded each deliberate
change. Git history keeps that record. The crates that only supported rbxport's tests
(`rbl-db`, `rbl-index`, `rbl-analysis`, `rbl-devices`) were removed then.

The exporter keeps Export Studio's `.exportstudio-publication` journal and
`exportstudio` manifest and recovery paths, so existing USB ownership and recovery
records stay usable. The manifest is version 3 and records accepted review decisions
inside the recoverable publication; readers still accept versions 1 and 2.

## SDK Extraction

`rb-model` owns pure primitives and source records, `rb-storage` durable publication,
and `rb-audio` where rekordbox's timeline starts in an MP3. All three began in rbxport's
`rbl-core`, which is gone; its timestamps moved to the export engine, its only user.
`rb-audio` also holds the export's audio conversion from rbxport's `rbl-audio`. That
crate's mono decoding for analysis was removed: Export Studio decodes in its own
analyser.

The local database, device and analysis-file implementations now live in
`rb-library`, `rb-device` and `rb-anlz`; the former `es-db`, `es-device` and
`es-anlz` crates only re-export them. Snapshot profiling belongs to `es-engine`,
not the SDK. Library snapshot and guarded live APIs take explicit database paths;
installed-library discovery remains a separate convenience module.

`rb-usb` owns source-to-engine preparation and application-independent inspection,
export and recovery APIs. Its service input does not expose internal device
identities, manifests, fallback tracks or preparation errors; those stay in the
lower-level `rb_usb::engine`, which its tests drive directly. `es-usb` only
validates the application job envelope and transports typed inspection, decision
and recovery requests. The export engine no longer searches the host for settings:
`rb-usb::Options` supplies the directory explicitly, and settings are staged in
the recoverable publication instead of copied afterward.

`rb-anlz` is the only ANLZ codec. It absorbed rbxport's `rbl-anlz` on 2026-12-01; before
the old `rb-anlz` parser was removed, both read 3,005 files of a real library with no
differences, and every write produced the same bytes as before.

## Job and Sync Contract

`es-usb` accepts schema version 3 only. Version 1/2 jobs and the obsolete
`overwrite` field are rejected. Operations include read-only `inspect`, `export`,
recovery status and explicit recovery. Inspection does not recover or write. Export
re-inspects under the publication lock and requires a current token plus a
resolution for every decision-required diagnostic. The review token binds the
volume root, request, source/database/analysis revisions, settings, previous
manifest and reconciled plan. Accepted choices are recorded with the generation.
There is no general force action: library-wins, restore-from-library and
discard-device-edits are available only where implemented; integrity, ownership,
identity, history and unsafe cross-format conditions remain blockers. Rebuild the
helper and native addon together. Library cues and beat grids replace device edits
during sync; when the library has no analysis, usable device analysis is retained.
Library playlist membership timestamps are supplied for upstream's device-addition
reconciliation.

## Validation

From the repository root, run the standard SDK checks:

```sh
cargo test --workspace --locked
node check-layers.mjs
```

The SDK tests do not require the Export Studio helper. The layer gate ensures
SDK crates cannot depend on app crates at runtime, the model has no I/O
dependencies, and USB export cannot depend on master-library implementations.
Fixtures, filesystem checks, emulator results and physical-device compatibility
are separate evidence; this SDK does not certify hardware or run private upstream
suites.

Phase 4's typed conflict contract and application UI are implemented in the native
workspace. `SDK_PLAN.md` records supported resolutions and verification status.
The SDK is maintained at https://github.com/claw1200/es-rekordbox-sdk and consumed
by Export Studio as a git submodule. It intentionally does not include a CLI.
Copyright and GPL obligations continue to apply after moves and refactors.
