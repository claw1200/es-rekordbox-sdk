//! The whole chain on fixtures: author analysis for a click track, export, verify.
//!
//! No database, no webview, no rekordbox — this is what runs on any machine.
#![allow(clippy::pedantic, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::path::Path;

const SR: u32 = 44_100;
const CLICK_SECONDS: u16 = 20;

/// Writes a 16-bit PCM WAV holding a click track at a known tempo.
fn write_click_wav(path: &Path, bpm: f64, secs: f64) {
    let total = (secs * f64::from(SR)) as usize;
    let period = (60.0 / bpm * f64::from(SR)) as usize;
    let mut samples = vec![0.0_f32; total];
    let mut at = 0;
    while at < total {
        for i in 0..(SR as usize / 200) {
            if at + i >= total {
                break;
            }
            let decay = 1.0 - i as f32 / (SR as f32 / 200.0);
            samples[at + i] += (i as f32 * 0.7).sin() * decay * 0.8;
        }
        at += period;
    }

    let data_len = u32::try_from(samples.len() * 2).unwrap();
    let mut out = Vec::new();
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16_u32.to_le_bytes());
    out.extend_from_slice(&1_u16.to_le_bytes());
    out.extend_from_slice(&1_u16.to_le_bytes());
    out.extend_from_slice(&SR.to_le_bytes());
    out.extend_from_slice(&(SR * 2).to_le_bytes());
    out.extend_from_slice(&2_u16.to_le_bytes());
    out.extend_from_slice(&16_u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for s in &samples {
        out.extend_from_slice(&((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
    }
    std::fs::write(path, out).unwrap();
}

#[test]
fn analyse_author_export_and_read_it_back() {
    let src = tempfile::tempdir().unwrap();
    let dest = common::stick();

    // 1. A track with a tempo we know.
    let audio_path = src.path().join("click-128.wav");
    write_click_wav(&audio_path, 128.0, f64::from(CLICK_SECONDS));

    // 2. The grid and waveform an analyser would find: a beat every 468.75 ms, loud on each click.
    let beats: Vec<rb_anlz::Beat> = (0..40u16)
        .map(|index| rb_anlz::Beat {
            beat_number: index % 4 + 1,
            tempo_x100: 12800,
            time_ms: u32::from(index) * 46875 / 100,
        })
        .collect();
    let preview: Vec<u8> = (0..400).map(|column| if column % 10 == 0 { 0b1111_1111 } else { 0b0010_0011 }).collect();

    // 3. Author analysis files from it.
    let mut builder = rb_anlz::AnlzBuilder::new();
    builder
        .path(&audio_path.to_string_lossy())
        .beat_grid(&beats)
        .waveform_preview(b"PWAV", &preview)
        .empty_cue_list(false);
    let dat = builder.finish();

    // The authored file must be readable by our own parser.
    let parsed = rb_anlz::parse(&dat).unwrap();
    assert_eq!(parsed.beat_grid().unwrap().len(), beats.len());
    assert_eq!(parsed.waveform(b"PWAV").unwrap().1.len(), preview.len());
    assert_eq!(parsed.to_bytes(), dat, "authored files must round-trip exactly");

    // 4. Export.
    let track = rb_usb::engine::SourceTrack {
        source_path: audio_path,
        title: "Click 128".into(),
        artist: "Test".into(),
        album: "Fixtures".into(),
        bpm_x100: 12800,
        duration_sec: CLICK_SECONDS,
        analysis: vec![("DAT".into(), dat)],
        ..rb_usb::engine::SourceTrack::default()
    };
    let playlist = rb_usb::engine::SourcePlaylist {
        name: "Fixture set".into(),
        track_indices: vec![0],
        ..Default::default()
    };
    let report = rb_usb::engine::export(dest.path(), &[track], &[playlist]).unwrap();
    assert_eq!(report.tracks, 1);
    assert_eq!(report.analysis_files, 1);

    // 5. Read the export back the way a player would.
    let check = rb_usb::engine::verify(dest.path()).unwrap();
    assert!(check.is_ok(), "{check:?}");
    assert_eq!(check.tracks, 1);
    assert_eq!(check.playlist_entries, 1);
    assert_eq!(check.analysis_present, 1);

    let bytes = std::fs::read(dest.path().join("PIONEER/rekordbox/export.pdb")).unwrap();
    let pdb = rb_pdb::Pdb::parse(&bytes).unwrap();
    let rows = pdb.track_rows(pdb.table(rb_pdb::PageType::Tracks).unwrap());
    assert_eq!(rows[0].title, "Click 128");
    let exported_bpm = f64::from(rows[0].tempo_x100) / 100.0;
    assert!((exported_bpm - 128.0).abs() < 1.0, "exported {exported_bpm}");

    // And the analysis the database points at must parse.
    let anlz_on_stick = dest.path().join(rows[0].analyze_path.trim_start_matches('/'));
    let reread = rb_anlz::Anlz::read(&anlz_on_stick).unwrap();
    assert_eq!(reread.beat_grid().unwrap().len(), beats.len());
}

#[test]
fn a_track_that_cannot_be_decoded_does_not_break_the_pipeline() {
    let src = tempfile::tempdir().unwrap();
    let path = src.path().join("broken.wav");
    std::fs::write(&path, b"not audio").unwrap();
    assert!(rb_audio::compatibility::inspect(&path).is_err());

    // Exporting it still works: the file exists, so it is copied as-is.
    let dest = common::stick();
    let track = rb_usb::engine::SourceTrack {
        source_path: path,
        title: "Broken".into(),
        ..rb_usb::engine::SourceTrack::default()
    };
    let report = rb_usb::engine::export(dest.path(), &[track], &[]).unwrap();
    assert_eq!(report.tracks, 1);
    assert!(rb_usb::engine::verify(dest.path()).unwrap().is_ok());
}
