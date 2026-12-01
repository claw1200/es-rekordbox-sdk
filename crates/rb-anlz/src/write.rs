//! Changing analysis files: swapping tags in place and building the path tag.

use rbl_anlz::{Anlz, AnlzError, Beat, Section};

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
    let file = rbl_anlz::parse(data)?;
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
    let mut built = rbl_anlz::write::beat_grid_section(&beats);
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
    let patches = timeline_patches(&rbl_anlz::parse(data)?, offset_ms);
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
    let columns = (offset_ms as f64 * rate as f64 / 1000.0).round() as i64;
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

#[cfg(test)]
mod tests {
    use super::*;

    fn file(sections: Vec<Section>) -> Vec<u8> {
        Anlz { header_extra: vec![0; 16], sections }.to_bytes()
    }

    fn other(kind: &[u8; 4]) -> Section {
        Section::new(kind, Vec::new(), vec![1, 2, 3, 4])
    }

    fn read(data: &[u8]) -> Anlz {
        rbl_anlz::parse(data).unwrap()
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
        assert!(timeline_patches(&read(&data), 0).is_empty());
        // Under half a column the waveforms stay put.
        assert!(timeline_patches(&read(&file(vec![detail(b"PWV3", 1, &[1, 2])])), 3).is_empty());
    }

    #[test]
    fn path_edits_preserve_unknown_sections() {
        let unknown = other(b"ZZZZ");
        let original = file(vec![path_tag("?/old.wav"), unknown.clone()]);
        let patched = replace_tags(&original, &[path_tag("?/new.wav")]).unwrap();
        assert_eq!(read(&patched).section(b"ZZZZ"), Some(&unknown));
    }
}
