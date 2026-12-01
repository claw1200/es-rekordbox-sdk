//! Writing analysis files: building them section by section, swapping tags in place, and the path tag.
//!
//! Sections carry their own framing, so re-emitting a parsed file reproduces it byte for byte. `PVDI`
//! (vocals) and other tags nothing here authors are copied through rather than invented or dropped.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    reason = "values are rounded and clamped to the range the format stores; float-to-int casts saturate"
)]

use rb_model::FourCc;

use crate::{Anlz, AnlzError, Beat, Section, SECTION_FRAME};

use crate::build::DETAIL_RATE;
use crate::decode::{self, be32};

/// Detail waveforms: one entry per column, at the rate the tag's header names.
const DETAIL_WAVES: [&[u8; 4]; 3] = [b"PWV3", b"PWV5", b"PWV7"];

/// The `PPTH` tag holding the audio file's path as the analysis files record it.
#[must_use]
pub fn path_tag(name: &str) -> Section {
    let mut body: Vec<u8> = name.encode_utf16().flat_map(u16::to_be_bytes).collect();
    body.extend([0, 0]);
    Section::new(b"PPTH", u32::try_from(body.len()).unwrap_or(0).to_be_bytes().to_vec(), body)
}

/// `data` with the tags of the given kinds swapped in place, or added at the end when the file has none.
/// Every other tag is kept byte for byte.
pub fn replace_tags(data: &[u8], replace: &[Section]) -> Result<Vec<u8>, AnlzError> {
    patch_tags(data, replace, &[])
}

/// Like [`replace_tags`], and the tags of the `drop` kinds are removed.
pub fn patch_tags(data: &[u8], replace: &[Section], drop: &[&[u8; 4]]) -> Result<Vec<u8>, AnlzError> {
    let file = crate::parse(data)?;
    let mut pending: Vec<&Section> = replace.iter().collect();
    let mut sections = Vec::with_capacity(file.sections.len());
    for section in file.sections {
        if let Some(at) = pending.iter().position(|r| r.tag == section.tag) {
            sections.push(pending.remove(at).clone());
        } else if !replace.iter().any(|r| r.tag == section.tag) && !drop.iter().any(|kind| section.tag.0 == **kind) {
            sections.push(section);
        }
    }
    sections.extend(pending.into_iter().cloned());
    Ok(Anlz { sections, ..file }.to_bytes())
}

/// The beat grid `beats` in place of `grid`'s, keeping the rest of its header.
#[must_use]
pub fn build_beatgrid(grid: &Section, times: &[u32], beats: &[u16], bpms: &[f64]) -> Section {
    let beats: Vec<Beat> = times
        .iter()
        .zip(beats)
        .zip(bpms)
        .map(|((&time_ms, &beat_number), bpm)| Beat {
            beat_number,
            tempo_x100: (bpm * 100.0).round_ties_even() as u16,
            time_ms,
        })
        .collect();
    let mut built = crate::write::beat_grid_section(&beats);
    if let Some(kept) = grid.header.get(..8) {
        built.header[..8].copy_from_slice(kept);
    }
    built
}

/// An empty `PQT2`, as rekordbox writes for many tracks. Its per-beat data can't be rebuilt, so players fall back to `PQTZ`.
#[must_use]
pub fn clear_extended_beatgrid(grid: &Section) -> Section {
    let mut header = grid.header.clone();
    if let Some(counts) = header.get_mut(12..) {
        counts.fill(0);
    }
    Section::new(b"PQT2", header, Vec::new())
}

/// The tags of one analysis file rebuilt for audio whose timeline moved by `offset_ms`: beats move by the
/// offset (any that would land before 0 are dropped) and detail waveforms by whole columns, silent ones
/// filling the start or the earliest dropped. The extended grid is cleared. Preview waveforms span the
/// whole track and are kept: a delay is far less than one of their columns.
#[must_use]
pub fn timeline_patches(file: &Anlz, offset_ms: i64) -> Vec<Section> {
    if offset_ms == 0 {
        return Vec::new();
    }
    let mut out = Vec::new();
    if let (Some(grid), Some(pqtz)) = (decode::beatgrid(file), file.section(b"PQTZ")) {
        let keep: Vec<usize> = (0..grid.times.len()).filter(|i| i64::from(grid.times[*i]) + offset_ms >= 0).collect();
        let times: Vec<u32> =
            keep.iter().map(|i| u32::try_from(i64::from(grid.times[*i]) + offset_ms).unwrap_or(u32::MAX)).collect();
        let beats: Vec<u16> = keep.iter().map(|i| grid.beats[*i]).collect();
        let bpms: Vec<f64> = keep.iter().map(|i| grid.bpms[*i]).collect();
        out.push(build_beatgrid(pqtz, &times, &beats, &bpms));
    }
    if let Some(pqt2) = file.section(b"PQT2").filter(|grid| grid.header.len() >= 12) {
        out.push(clear_extended_beatgrid(pqt2));
    }
    for kind in DETAIL_WAVES {
        if let Some(shifted) = file.section(kind).and_then(|wave| shift_columns(wave, offset_ms)) {
            out.push(shifted);
        }
    }
    out
}

/// `data`, an analysis file, with [`timeline_patches`] applied.
pub fn shift_timeline(data: &[u8], offset_ms: i64) -> Result<Vec<u8>, AnlzError> {
    if offset_ms == 0 {
        return Ok(data.to_vec());
    }
    let patches = timeline_patches(&crate::parse(data)?, offset_ms);
    patch_tags(data, &patches, &[])
}

/// A detail waveform tag moved by `offset_ms`, rounded to whole columns. `None` when it doesn't move or
/// its header can't be read.
#[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss, reason = "a delay of a few seconds at most")]
fn shift_columns(wave: &Section, offset_ms: i64) -> Option<Section> {
    let width = be32(&wave.header, 0)? as usize;
    let declared = be32(&wave.header, 4)? as usize;
    if width == 0 {
        return None;
    }
    let rate = match be32(&wave.header, 8)? >> 16 {
        0 => DETAIL_RATE,
        rate => rate,
    };
    let columns = (offset_ms as f64 * f64::from(rate) / 1000.0).round() as i64;
    if columns == 0 {
        return None;
    }
    let body = &wave.payload[..declared.min(wave.payload.len() / width) * width];
    let moved = usize::try_from(columns.unsigned_abs()).ok()? * width;
    let payload =
        if columns > 0 { [vec![0; moved], body.to_vec()].concat() } else { body[moved.min(body.len())..].to_vec() };
    let mut header = wave.header.clone();
    header[4..8].copy_from_slice(&u32::try_from(payload.len() / width).ok()?.to_be_bytes());
    Some(Section { header, payload, ..wave.clone() })
}

/// The `PMAI` header bytes rekordbox writes after the 12-byte frame.
///
/// Taken from real files; the meaning of the fields is not documented, so they
/// are reproduced rather than derived.
const DEFAULT_HEADER_EXTRA: [u8; 16] = [0, 0, 0, 1, 0, 1, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0];

fn be16_bytes(v: u16) -> [u8; 2] {
    v.to_be_bytes()
}
fn be32_bytes(v: u32) -> [u8; 4] {
    v.to_be_bytes()
}

/// Renders a file from its header extras and sections.
pub fn render(header_extra: &[u8], sections: &[Section]) -> Vec<u8> {
    let len_header = SECTION_FRAME + header_extra.len();
    let body_len: usize = sections.iter().map(|s| SECTION_FRAME + s.header.len() + s.payload.len()).sum();

    let mut out = Vec::with_capacity(len_header + body_len);
    out.extend_from_slice(b"PMAI");
    out.extend_from_slice(&be32_bytes(u32::try_from(len_header).unwrap_or(0)));
    out.extend_from_slice(&be32_bytes(u32::try_from(len_header + body_len).unwrap_or(0)));
    out.extend_from_slice(header_extra);

    for section in sections {
        out.extend_from_slice(&section.tag.0);
        out.extend_from_slice(&be32_bytes(section.len_header()));
        out.extend_from_slice(&be32_bytes(section.len_tag()));
        out.extend_from_slice(&section.header);
        out.extend_from_slice(&section.payload);
    }
    out
}

/// One `PQTZ` section for a grid.
///
/// Separate from the builder so an existing file's grid can be replaced
/// without rebuilding the file around it.
#[must_use]
pub fn beat_grid_section(beats: &[Beat]) -> Section {
    let mut header = Vec::with_capacity(12);
    header.extend_from_slice(&be32_bytes(0));
    // The low 16 bits are the signed grid offset, initially zero.
    header.extend_from_slice(&be32_bytes(0x0008_0000));
    header.extend_from_slice(&be32_bytes(u32::try_from(beats.len()).unwrap_or(0)));

    let mut payload = Vec::with_capacity(beats.len() * 8);
    for beat in beats {
        payload.extend_from_slice(&be16_bytes(beat.beat_number));
        payload.extend_from_slice(&be16_bytes(beat.tempo_x100));
        payload.extend_from_slice(&be32_bytes(beat.time_ms));
    }
    Section::new(b"PQTZ", header, payload)
}

/// An empty `PQT2` section: see [`AnlzBuilder::extended_grid_empty`].
#[must_use]
pub fn extended_grid_empty_section() -> Section {
    let mut header = vec![0_u8; 44];
    header[4..8].copy_from_slice(&be32_bytes(0x0100_0002));
    Section::new(b"PQT2", header, Vec::new())
}

/// Builds an ANLZ file section by section.
#[derive(Debug)]
pub struct AnlzBuilder {
    header_extra: Vec<u8>,
    sections: Vec<Section>,
}

impl Default for AnlzBuilder {
    fn default() -> Self {
        Self::new()
    }
}

/// `PVBR` with no seek table: 401 zero words after a zero header word,
/// which is what rekordbox itself writes for 65 of 400 reference `.DAT`
/// files [OBS] — the ones with no VBR frames to index.
#[must_use]
pub fn vbr_table_zero_section() -> Section {
    Section::new(b"PVBR", be32_bytes(0).to_vec(), vec![0; 401 * 4])
}

impl AnlzBuilder {
    pub fn new() -> Self {
        Self { header_extra: DEFAULT_HEADER_EXTRA.to_vec(), sections: Vec::new() }
    }

    /// Reproduces an existing file's header bytes, for re-emission.
    pub fn header_extra(&mut self, bytes: &[u8]) -> &mut Self {
        self.header_extra = bytes.to_vec();
        self
    }

    /// `PPTH` — the path of the audio, UTF-16BE with a NUL terminator.
    pub fn path(&mut self, path: &str) -> &mut Self {
        let mut text: Vec<u8> = Vec::new();
        for unit in path.encode_utf16() {
            text.extend_from_slice(&unit.to_be_bytes());
        }
        text.extend_from_slice(&[0, 0]);
        let header = be32_bytes(u32::try_from(text.len()).unwrap_or(0)).to_vec();
        self.sections.push(Section::new(b"PPTH", header, text));
        self
    }

    /// `PQTZ` — the beat grid.
    pub fn beat_grid(&mut self, beats: &[Beat]) -> &mut Self {
        self.sections.push(beat_grid_section(beats));
        self
    }

    /// `PWAV` / `PWV2` — one byte per column.
    pub fn waveform_preview(&mut self, tag: &[u8; 4], data: &[u8]) -> &mut Self {
        let mut header = Vec::with_capacity(8);
        header.extend_from_slice(&be32_bytes(u32::try_from(data.len()).unwrap_or(0)));
        header.extend_from_slice(&be32_bytes(0x0001_0000));
        self.sections.push(Section::new(tag, header, data.to_vec()));
        self
    }

    /// `PWV3`..`PWV7` — a stride per column.
    ///
    /// The third header word is constant per tag in every one of 400
    /// reference `.EXT` files [OBS]: `0x0096_0000` on `PWV3`, `0x0096_0305`
    /// on `PWV5` and `0` on `PWV4`; its meaning is [UNKNOWN] and it is
    /// mirrored rather than derived.
    pub fn waveform_scroll(&mut self, tag: &[u8; 4], stride: u32, data: &[u8]) -> &mut Self {
        let entries = if stride == 0 { 0 } else { data.len() / stride as usize };
        let trailer: u32 = match tag {
            b"PWV5" => 0x0096_0305,
            b"PWV4" => 0,
            _ => 0x0096_0000,
        };
        let mut header = Vec::with_capacity(12);
        header.extend_from_slice(&be32_bytes(stride));
        header.extend_from_slice(&be32_bytes(u32::try_from(entries).unwrap_or(0)));
        // PWV6 has a 20-byte header, not the 24-byte scroll header.
        if tag != b"PWV6" {
            header.extend_from_slice(&be32_bytes(trailer));
        }
        self.sections.push(Section::new(tag, header, data.to_vec()));
        self
    }

    /// Adds the zero VBR seek table to this builder.
    pub fn vbr_table_zero(&mut self) -> &mut Self {
        self.sections.push(vbr_table_zero_section());
        self
    }

    /// The pair of empty cue lists rekordbox writes: hot cues (type 1) then
    /// memory cues (type 0), as `PCOB`; and, for an `.EXT`, the same pair
    /// again as `PCO2`. Headers as in all 400 reference files [OBS]: a `PCOB`
    /// carries the list type, two zero halves and `0xffff_ffff`; a `PCO2`
    /// the type and two zero halves.
    pub fn cue_lists(&mut self, extended: bool) -> &mut Self {
        for kind in [1_u32, 0] {
            let mut header = Vec::with_capacity(12);
            header.extend_from_slice(&be32_bytes(kind));
            header.extend_from_slice(&be16_bytes(0));
            header.extend_from_slice(&be16_bytes(0));
            header.extend_from_slice(&be32_bytes(0xffff_ffff));
            self.sections.push(Section::new(b"PCOB", header, Vec::new()));
        }
        if extended {
            for kind in [1_u32, 0] {
                let mut header = Vec::with_capacity(8);
                header.extend_from_slice(&be32_bytes(kind));
                header.extend_from_slice(&be16_bytes(0));
                header.extend_from_slice(&be16_bytes(0));
                self.sections.push(Section::new(b"PCO2", header, Vec::new()));
            }
        }
        self
    }

    /// An empty `PQT2`: the 44-byte header with its constant `0x0100_0002`
    /// and every count zero, and no payload — the shape 36 of 400 reference
    /// `.EXT` files carry [OBS]. The payload of a filled one is [UNKNOWN]
    /// (see `Anlz::has_extended_grid`), so an empty one is the honest form.
    pub fn extended_grid_empty(&mut self) -> &mut Self {
        self.sections.push(extended_grid_empty_section());
        self
    }

    /// An empty cue list, which is what the share tree holds.
    pub fn empty_cue_list(&mut self, extended: bool) -> &mut Self {
        self.empty_cue_list_of(extended, 0)
    }

    /// An empty cue list of one type: 0 the memory cues, 1 the hot cues. A
    /// real file carries one of each.
    pub fn empty_cue_list_of(&mut self, extended: bool, list_type: u32) -> &mut Self {
        let mut header = Vec::with_capacity(12);
        header.extend_from_slice(&be32_bytes(list_type));
        header.extend_from_slice(&be16_bytes(0));
        header.extend_from_slice(&be16_bytes(0)); // zero entries
        header.extend_from_slice(&be32_bytes(0));
        let tag: &[u8; 4] = if extended { b"PCO2" } else { b"PCOB" };
        self.sections.push(Section::new(tag, header, Vec::new()));
        self
    }

    /// Copies a section through unchanged. This is what preserves `PSSI` and
    /// `PVDI` on re-emission: rekordbox authored them and we cannot.
    pub fn copy_section(&mut self, section: &Section) -> &mut Self {
        self.sections.push(section.clone());
        self
    }

    /// Adds a section from raw parts.
    pub fn raw(&mut self, tag: FourCc, header: Vec<u8>, payload: Vec<u8>) -> &mut Self {
        self.sections.push(Section { tag, header, payload });
        self
    }

    pub fn finish(&self) -> Vec<u8> {
        render(&self.header_extra, &self.sections)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    fn file(sections: Vec<Section>) -> Vec<u8> {
        Anlz { header_extra: vec![0; 16], sections }.to_bytes()
    }

    fn other(kind: &[u8; 4]) -> Section {
        Section::new(kind, Vec::new(), vec![1, 2, 3, 4])
    }

    fn read(data: &[u8]) -> Anlz {
        crate::parse(data).unwrap()
    }

    #[test]
    fn swaps_the_path_tag_and_keeps_the_rest() {
        let data = file(vec![path_tag("?/old.wav"), other(b"PQTZ")]);
        let patched = replace_tags(&data, &[path_tag("?/new name.wav")]).unwrap();
        let parsed = read(&patched);
        assert_eq!(parsed.path().as_deref(), Some("?/new name.wav"));
        assert_eq!(parsed.section(b"PQTZ"), Some(&other(b"PQTZ")));
        assert_eq!(parsed.sections[0].tag.0, *b"PPTH", "replaced in place");
    }

    #[test]
    fn adds_a_tag_the_file_lacks() {
        let patched = replace_tags(&file(vec![other(b"PQTZ")]), &[path_tag("?/a.wav")]).unwrap();
        assert!(read(&patched).section(b"PPTH").is_some());
    }

    #[test]
    fn drops_the_kinds_asked_and_every_extra_copy_of_a_replaced_kind() {
        let data = file(vec![other(b"PSSI"), other(b"PCOB"), other(b"PCOB"), other(b"PQTZ")]);
        let patched = read(&patch_tags(&data, &[Section::new(b"PCOB", Vec::new(), Vec::new())], &[b"PSSI"]).unwrap());
        let kinds: Vec<[u8; 4]> = patched.sections.iter().map(|s| s.tag.0).collect();
        assert_eq!(kinds, [*b"PCOB", *b"PQTZ"]);
    }

    #[test]
    fn refuses_other_files_and_bad_headers() {
        assert!(replace_tags(b"nope", &[]).is_err());
        for header in (0u32..12).chain([13, u32::MAX]) {
            let mut data = b"PMAI".to_vec();
            data.extend(header.to_be_bytes());
            data.extend(12u32.to_be_bytes());
            assert!(patch_tags(&data, &[], &[]).is_err(), "header length {header}");
        }
    }

    #[test]
    fn accepts_a_twelve_byte_pmai_header() {
        let mut data = b"PMAI".to_vec();
        data.extend(12u32.to_be_bytes());
        data.extend(12u32.to_be_bytes());
        assert_eq!(patch_tags(&data, &[], &[]).unwrap(), data);
        let patched = read(&replace_tags(&data, &[path_tag("?/a.wav")]).unwrap());
        assert_eq!(patched.sections, [path_tag("?/a.wav")]);
    }

    fn detail(kind: &[u8; 4], width: u32, body: &[u8]) -> Section {
        let count = u32::try_from(body.len()).unwrap() / width;
        Section::new(
            kind,
            [width.to_be_bytes(), count.to_be_bytes(), (150u32 << 16).to_be_bytes()].concat(),
            body.to_vec(),
        )
    }

    fn columns(file: &Anlz, kind: &[u8; 4]) -> (u32, Vec<u8>) {
        let wave = file.section(kind).unwrap();
        (be32(&wave.header, 4).unwrap(), wave.payload.clone())
    }

    fn shifted(offset_ms: i64) -> Anlz {
        let grid = crate::build::beatgrid_tag(&[(1, 12800, 10), (2, 12800, 479), (3, 12800, 948)]);
        let data = file(vec![
            grid,
            detail(b"PWV3", 1, &[1, 2, 3, 4, 5]),
            detail(b"PWV5", 2, &[1, 1, 2, 2, 3, 3]),
            detail(b"PWV7", 3, &[1, 1, 1, 2, 2, 2]),
            detail(b"PWV4", 6, &[9; 12]),
        ]);
        read(&shift_timeline(&data, offset_ms).unwrap())
    }

    #[test]
    fn a_later_timeline_moves_beats_and_pads_detail_waveforms() {
        let moved = shifted(23);
        let grid = decode::beatgrid(&moved).unwrap();
        assert_eq!(grid.times, [33, 502, 971]);
        assert_eq!(grid.beats, [1, 2, 3]);
        // 23 ms is 3.45 columns at 150 a second.
        assert_eq!(columns(&moved, b"PWV3"), (8, vec![0, 0, 0, 1, 2, 3, 4, 5]));
        assert_eq!(columns(&moved, b"PWV5"), (6, [vec![0; 6], vec![1, 1, 2, 2, 3, 3]].concat()));
        assert_eq!(columns(&moved, b"PWV7"), (5, [vec![0; 9], vec![1, 1, 1, 2, 2, 2]].concat()));
        assert_eq!(moved.section(b"PWV4"), Some(&detail(b"PWV4", 6, &[9; 12])));
    }

    #[test]
    fn an_earlier_timeline_drops_what_falls_before_the_start() {
        let moved = shifted(-20);
        let grid = decode::beatgrid(&moved).unwrap();
        assert_eq!(grid.times, [459, 928]);
        assert_eq!(grid.beats, [2, 3]);
        assert_eq!(columns(&moved, b"PWV3"), (2, vec![4, 5]));
        assert_eq!(columns(&moved, b"PWV5"), (0, Vec::new()));
        assert_eq!(columns(&moved, b"PWV7"), (0, Vec::new()));
    }

    #[test]
    fn a_grid_moved_wholly_before_the_start_is_emptied_and_a_malformed_extended_grid_is_left() {
        assert!(decode::beatgrid(&shifted(-1000)).is_none());
        let data = file(vec![other(b"PQT2")]);
        assert_eq!(read(&shift_timeline(&data, 23).unwrap()).section(b"PQT2"), Some(&other(b"PQT2")));
    }

    #[test]
    fn no_offset_changes_nothing() {
        let data = file(vec![detail(b"PWV3", 1, &[1, 2]), other(b"PQT2")]);
        assert_eq!(shift_timeline(&data, 0).unwrap(), data);
        assert_eq!(timeline_patches(&read(&data), 0), []);
        // Under half a column the waveforms stay put.
        assert_eq!(timeline_patches(&read(&file(vec![detail(b"PWV3", 1, &[1, 2])])), 3), []);
    }

    #[test]
    fn path_edits_preserve_unknown_sections() {
        let unknown = other(b"ZZZZ");
        let original = file(vec![path_tag("?/old.wav"), unknown.clone()]);
        let patched = replace_tags(&original, &[path_tag("?/new.wav")]).unwrap();
        assert_eq!(read(&patched).section(b"ZZZZ"), Some(&unknown));
    }
}
