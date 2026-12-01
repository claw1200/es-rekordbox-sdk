//! Reading what an analysis file holds: waveforms, the beat grid and cues.

use std::collections::HashMap;

use rbl_anlz::{Anlz, CueEntry, Section};

pub(crate) fn be16(data: &[u8], at: usize) -> Option<u16> {
    data.get(at..at + 2).map(|b| u16::from_be_bytes([b[0], b[1]]))
}

pub(crate) fn be32(data: &[u8], at: usize) -> Option<u32> {
    data.get(at..at + 4).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
}

/// The columns of a waveform tag: its payload and the column count its header declares. Empty tags are none.
fn columns<'a>(file: &'a Anlz, kind: &[u8; 4]) -> Option<(&'a [u8], usize)> {
    let section: &Section = file.section(kind)?;
    let count = be32(&section.header, 4)? as usize;
    (count > 0).then_some((section.payload.as_slice(), count))
}

/// A stored value scaled to 0..=255 the way the interface expects, rounding halves to even.
fn scale(value: u32, stored_max: u32) -> u8 {
    (value as f32 * (255.0_f64 / f64::from(stored_max)) as f32).round_ties_even().clamp(0.0, 255.0) as u8
}

pub struct Rgb {
    pub length: usize,
    pub heights: Vec<u8>,
    pub colors: Vec<u8>,
}

/// The colour waveform (`PWV5`): a height and three colour channels for each column.
#[must_use]
pub fn rgb(ext: &Anlz) -> Option<Rgb> {
    let (body, count) = columns(ext, b"PWV5")?;
    let count = count.min(body.len() / 2);
    let mut heights = Vec::with_capacity(count);
    let mut colors = Vec::with_capacity(count * 3);
    for i in 0..count {
        let packed = u32::from(be16(body, i * 2)?);
        colors.extend([13, 10, 7].map(|shift| scale((packed >> shift) & 7, 7)));
        heights.push(scale((packed >> 2) & 31, 31));
    }
    Some(Rgb { length: count, heights, colors })
}

pub struct Bands {
    pub length: usize,
    pub bands: Vec<u8>,
}

/// Three-band data (`PWV7` detail, `PWV6` preview): low, mid and high for each column.
#[must_use]
pub fn bands(file: &Anlz, kind: &[u8; 4]) -> Option<Bands> {
    let (body, count) = columns(file, kind)?;
    let count = count.min(body.len() / 3);
    let bands =
        body[..count * 3].iter().map(|&b| (f32::from(b) * 2.0).round_ties_even().clamp(0.0, 255.0) as u8).collect();
    Some(Bands { length: count, bands })
}

pub struct Mono {
    pub length: usize,
    pub heights: Vec<u8>,
    pub whiteness: Vec<u8>,
}

/// The older monochrome waveform (`PWV3`).
#[must_use]
pub fn mono(ext: &Anlz) -> Option<Mono> {
    let (body, count) = columns(ext, b"PWV3")?;
    let count = count.min(body.len());
    let heights = body[..count].iter().map(|&b| scale(u32::from(b & 31), 31)).collect();
    let whiteness = body[..count].iter().map(|&b| scale(u32::from(b >> 5), 7)).collect();
    Some(Mono { length: count, heights, whiteness })
}

pub struct Grid {
    pub times: Vec<u32>,
    pub beats: Vec<u16>,
    pub bpms: Vec<f64>,
}

/// The beat grid (`PQTZ`), or none when the file has no beats.
#[must_use]
pub fn beatgrid(dat: &Anlz) -> Option<Grid> {
    let beats = dat.beat_grid().filter(|beats| !beats.is_empty())?;
    Some(Grid {
        times: beats.iter().map(|beat| beat.time_ms).collect(),
        beats: beats.iter().map(|beat| beat.beat_number).collect(),
        bpms: beats.iter().map(|beat| f64::from(beat.tempo_x100) / 100.0).collect(),
    })
}

/// One cue a stick's analysis files hold.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cue {
    /// 0 for a memory cue, otherwise the hot cue slot (1 is A).
    pub slot: u32,
    /// The `djmdCue.Kind` the cue is stored as in a library.
    pub library_kind: u32,
    pub is_loop: bool,
    pub start_ms: u32,
    pub loop_end_ms: Option<u32>,
    pub color_id: u8,
    pub color_code: Option<u8>,
    pub comment: String,
    pub rgb: [u8; 3],
}

impl From<CueEntry> for Cue {
    fn from(entry: CueEntry) -> Self {
        Self {
            slot: entry.hot_cue,
            library_kind: entry.library_kind(),
            is_loop: entry.kind == 2,
            start_ms: entry.time_ms,
            loop_end_ms: (entry.loop_time_ms != u32::MAX).then_some(entry.loop_time_ms),
            color_id: entry.color_id,
            color_code: entry.color_code,
            comment: entry.comment.unwrap_or_default(),
            rgb: entry.rgb.unwrap_or_default(),
        }
    }
}

/// A track's cues, hot and memory: the extended lists (`PCO2`) when it has an EXT, else the DAT's legacy
/// lists (`PCOB`). An EXT can carry both forms of the same cue, so the legacy lists are read only without one.
#[must_use]
pub fn cues(dat: Option<&Anlz>, ext: Option<&Anlz>) -> Vec<Cue> {
    let entries = match (ext, dat) {
        (Some(ext), _) => ext.cue_entries(),
        (None, Some(dat)) => dat.legacy_cue_entries(),
        (None, None) => Vec::new(),
    };
    entries.into_iter().map(Cue::from).collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HotCueColor {
    pub code: Option<u8>,
    pub rgb: String,
}

/// The colour of each hot cue, keyed by slot and start time, from the extended cue list (`PCO2`).
#[must_use]
pub fn hot_cue_colors(ext: &Anlz) -> HashMap<(u32, u32), HotCueColor> {
    cues(None, Some(ext))
        .into_iter()
        .filter(|cue| cue.slot != 0)
        .map(|cue| {
            (
                (cue.slot, cue.start_ms),
                HotCueColor {
                    code: cue.color_code,
                    rgb: format!("#{:02x}{:02x}{:02x}", cue.rgb[0], cue.rgb[1], cue.rgb[2]),
                },
            )
        })
        .collect()
}

const OVERVIEW_COLUMNS: usize = 400;

/// A short overview for a browser row: pooled three-band data and a pooled colour (or older mono) waveform.
#[derive(Default)]
pub struct Overview {
    pub band_length: Option<usize>,
    pub bands: Vec<u8>,
    pub colour_length: Option<usize>,
    pub heights: Vec<u8>,
    pub colors: Vec<u8>,
}

fn window(index: usize, count: usize) -> (usize, usize) {
    (index * count / OVERVIEW_COLUMNS, (index + 1) * count / OVERVIEW_COLUMNS)
}

fn pooled_bands(rows: &[u8]) -> Vec<u8> {
    let count = rows.len() / 3;
    if count <= OVERVIEW_COLUMNS {
        return rows.to_vec();
    }
    let mut out = Vec::with_capacity(OVERVIEW_COLUMNS * 3);
    for index in 0..OVERVIEW_COLUMNS {
        let (start, end) = window(index, count);
        for band in 0..3 {
            out.push((start..end).map(|i| rows[i * 3 + band]).max().unwrap_or(0));
        }
    }
    out
}

fn colour_rows(ext: &Anlz) -> Option<(Vec<u8>, Vec<u8>)> {
    if let Some(rgb) = rgb(ext) {
        return Some((rgb.heights, rgb.colors));
    }
    let (body, count) = columns(ext, b"PWV3")?;
    let count = count.min(body.len());
    let mut heights = Vec::with_capacity(count);
    let mut colors = Vec::with_capacity(count * 3);
    for &b in &body[..count] {
        heights.push(scale(u32::from(b & 31), 31));
        let white = f32::from((b >> 5) & 7) / 7.0;
        colors.extend([
            (40.0 + 180.0 * white).round_ties_even() as u8,
            (110.0 + 130.0 * white).round_ties_even() as u8,
            255,
        ]);
    }
    Some((heights, colors))
}

#[must_use]
pub fn overview(ext: Option<&Anlz>, ex2: Option<&Anlz>) -> Option<Overview> {
    let mut out = Overview::default();
    if let Some(found) = ex2.and_then(|t| bands(t, b"PWV6").or_else(|| bands(t, b"PWV7"))) {
        out.bands = pooled_bands(&found.bands);
        out.band_length = Some(out.bands.len() / 3);
    }
    if let Some((heights, colors)) = ext.and_then(colour_rows) {
        let count = heights.len();
        if count <= OVERVIEW_COLUMNS {
            out.heights = heights;
            out.colors = colors;
        } else {
            for index in 0..OVERVIEW_COLUMNS {
                let (start, end) = window(index, count);
                let peak = (start..end).fold(start, |best, i| if heights[i] > heights[best] { i } else { best });
                out.heights.push(heights[peak]);
                out.colors.extend_from_slice(&colors[peak * 3..peak * 3 + 3]);
            }
        }
        out.colour_length = Some(out.heights.len());
    }
    (out.band_length.is_some() || out.colour_length.is_some()).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rbl_anlz::cues::{sections, ExportCue};

    fn file(sections: Vec<Section>) -> Anlz {
        Anlz { header_extra: Vec::new(), sections }
    }

    fn waveform(kind: &[u8; 4], stride: u32, body: &[u8]) -> Section {
        let count = u32::try_from(body.len()).unwrap() / stride;
        Section::new(kind, [stride.to_be_bytes(), count.to_be_bytes(), 0u32.to_be_bytes()].concat(), body.to_vec())
    }

    #[test]
    fn colour_waveform_columns_are_scaled_to_bytes() {
        // height 31, red 7, green 0, blue 7
        let packed: u16 = (7 << 13) | (7 << 7) | (31 << 2);
        let wave = rgb(&file(vec![waveform(b"PWV5", 2, &packed.to_be_bytes())])).unwrap();
        assert_eq!((wave.length, wave.heights, wave.colors), (1, vec![255], vec![255, 0, 255]));
    }

    #[test]
    fn bands_double_and_clip() {
        let ex2 = file(vec![waveform(b"PWV7", 3, &[10, 100, 200])]);
        assert_eq!(bands(&ex2, b"PWV7").unwrap().bands, vec![20, 200, 255]);
    }

    #[test]
    fn mono_splits_height_and_whiteness() {
        let m = mono(&file(vec![waveform(b"PWV3", 1, &[0b1111_1111])])).unwrap();
        assert_eq!((m.heights, m.whiteness), (vec![255], vec![255]));
    }

    #[test]
    fn beat_grid_reads_beat_tempo_and_time() {
        let beats = [(1, 17450, 250), (2, 17450, 595)].map(|(beat_number, tempo_x100, time_ms)| rbl_anlz::Beat {
            beat_number,
            tempo_x100,
            time_ms,
        });
        let grid = beatgrid(&file(vec![rbl_anlz::write::beat_grid_section(&beats)])).unwrap();
        assert_eq!((grid.times, grid.beats, grid.bpms), (vec![250, 595], vec![1, 2], vec![174.5, 174.5]));
    }

    fn stick_cues() -> [ExportCue; 3] {
        [
            ExportCue { kind: 2, time_ms: 1500, color_code: 46, ..Default::default() },
            ExportCue { kind: 0, time_ms: 494, loop_time_ms: Some(2369), active_loop: true, ..Default::default() },
            ExportCue { kind: 5, time_ms: 9000, ..Default::default() },
        ]
    }

    #[test]
    fn an_ext_gives_every_cue_once_with_its_colour() {
        let ext = file(sections(&stick_cues(), true));
        let found = cues(None, Some(&ext));
        let slots: Vec<_> = found.iter().map(|cue| (cue.slot, cue.start_ms, cue.library_kind)).collect();
        assert_eq!(slots, [(2, 1500, 2), (4, 9000, 5), (0, 494, 0)]);
        assert_eq!(found[0].color_code, Some(46));
        assert_eq!(found[2].loop_end_ms, Some(2369));
        let dat = file(sections(&stick_cues(), false));
        assert_eq!(cues(Some(&dat), Some(&ext)), found, "the DAT's copies are not read beside an EXT");
    }

    #[test]
    fn a_dat_alone_gives_its_legacy_cues() {
        let dat = file(sections(&stick_cues(), false));
        let found = cues(Some(&dat), None);
        let read: Vec<_> = found.iter().map(|cue| (cue.slot, cue.start_ms, cue.library_kind, cue.is_loop)).collect();
        assert_eq!(read, [(2, 1500, 2, false), (0, 494, 4, true)], "the DAT holds memory cues and A to C");
        assert!(found.iter().all(|cue| cue.color_code.is_none() && cue.comment.is_empty()));
        assert!(cues(None, None).is_empty());
    }

    #[test]
    fn hot_cue_colours_are_keyed_by_slot_and_time() {
        let ext = file(sections(&stick_cues(), true));
        let colours = hot_cue_colors(&ext);
        assert_eq!(colours.get(&(2, 1500)).map(|c| c.code), Some(Some(46)));
        assert!(!colours.contains_key(&(0, 494)), "memory cues have no hot cue colour");
    }
}
