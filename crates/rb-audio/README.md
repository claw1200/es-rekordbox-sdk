# rb-audio

Audio files as rekordbox and its players see them. It reads where rekordbox's timeline
starts in a file, and converts audio to a format every player plays. It does not decode
for analysis; that belongs to the app. The conversion began as rbxport's `rbl-audio`;
see [UPSTREAM.md](../../UPSTREAM.md).

## Code map

| File in `src/` | Responsibility |
| --- | --- |
| [`lib.rs`](src/lib.rs) | Timeline questions asked of a file path, and the error type. |
| [`mpeg.rs`](src/mpeg.rs) | Where rekordbox's timeline starts in an MP3, and why. |
| [`compatibility.rs`](src/compatibility.rs) | Whether a file needs converting, and streaming conversion to WAV, AIFF or MP3 at 44.1 kHz. |

## Contracts and safety

Never open a source file for writing. Conversion keeps stereo, and cues must not move:
the tests check the signal, not just the header. Add fixtures for codec, rate, channel
and truncated-input changes rather than relying on a music collection.

## Run focused checks

```sh
cargo test -p rb-audio
cargo clippy -p rb-audio --all-targets
```
