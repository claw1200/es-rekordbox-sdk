# rb-anlz

Reads, writes, and locates rekordbox analysis files (`.DAT`, `.EXT`, `.2EX`). It handles
format bytes and what they mean; it does not analyse audio. Parts began as rbxport's
`rbl-anlz`; see [UPSTREAM.md](../../UPSTREAM.md).

## Start here

Begin with `parse`, `Anlz`, and `Section` in [`src/anlz.rs`](src/anlz.rs). Sections keep
tag-specific header bytes and payload separately, so unknown tags survive a round trip.
[`tests/parse.rs`](tests/parse.rs) shows the expected behaviour.

## Code map

| File in `src/` | Responsibility |
| --- | --- |
| [`lib.rs`](src/lib.rs) | Locating a track's three files under a share folder or stick. |
| [`anlz.rs`](src/anlz.rs) | File framing, sections, cue entries and colour tables. |
| [`decode.rs`](src/decode.rs) | Waveforms, beat grid and cues as the app draws them. |
| [`write.rs`](src/write.rs) | Building files, swapping tags in place, the timeline shift. |
| [`build.rs`](src/build.rs) | Waveform and grid tags from Export Studio's analysis. |
| [`encode.rs`](src/encode.rs) | rbxport's analysis-file authoring and device previews. |
| [`phrase.rs`](src/phrase.rs) | Song structure (`PSSI`): reading, writing, export masking. |
| [`cues.rs`](src/cues.rs) | Cue lists written to a stick. |
| [`grid.rs`](src/grid.rs) | Beat-grid edits. |
| [`vocal.rs`](src/vocal.rs) | Vocal data. |

## Contracts and safety

Do not interpret tag header fields as payload. Preserve unknown sections and test
byte-level round trips. File edits must use disposable fixtures, never installed
analysis files. Format support is not proof of physical-player compatibility.

## Run focused checks

```sh
cargo test -p rb-anlz
cargo clippy -p rb-anlz --all-targets
```
