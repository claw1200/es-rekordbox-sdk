//! A stick track's analysis files, and the cues a stick holds for each track.

use std::path::Path;

use rb_anlz::{decode, Anlz};

use crate::model::{Cue, Device, LibraryKind, Track};
use crate::paths::volume_path;

/// The `.DAT`, `.EXT` and `.2EX` of one stick track. A file that is missing or can't be read is `None`.
#[derive(Default)]
pub struct AnalysisFiles {
    pub dat: Option<Anlz>,
    pub ext: Option<Anlz>,
    pub ex2: Option<Anlz>,
}

impl AnalysisFiles {
    #[must_use]
    pub fn read(volume: &Path, track: &Track) -> Self {
        let Some(base) = (!track.analysis.is_empty()).then(|| volume_path(&track.analysis, volume).ok()).flatten()
        else {
            return Self::default();
        };
        let read = |suffix: &str| Anlz::read(&base.with_extension(suffix)).ok();
        Self { dat: read("DAT"), ext: read("EXT"), ex2: read("2EX") }
    }
}

impl From<decode::Cue> for Cue {
    fn from(cue: decode::Cue) -> Self {
        Self {
            kind: i64::from(cue.library_kind),
            start_ms: i64::from(cue.start_ms),
            end_ms: cue.loop_end_ms.map(i64::from),
            color_index: cue.color_code.map(i64::from),
            comment: cue.comment,
            active_loop: cue.library_kind == ACTIVE_LOOP_KIND,
            beat_loop: 0,
        }
    }
}

const ACTIVE_LOOP_KIND: u32 = 4;

impl Device {
    /// A track's cues. `export.pdb` has no cue table, and rekordbox can leave `exportLibrary.db`'s
    /// empty, so a track without database cues takes them from its analysis files, as players do.
    #[must_use]
    pub fn cues(&self, track: &Track, files: &AnalysisFiles) -> Vec<Cue> {
        let has_database_cues = self.kind == LibraryKind::OneLibrary && !track.cues.is_empty();
        if has_database_cues {
            return track.cues.clone();
        }
        decode::cues(files.dat.as_ref(), files.ext.as_ref()).into_iter().map(Cue::from).collect()
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use rb_anlz::cues::{sections, ExportCue};
    use rb_anlz::AnlzBuilder;

    use super::*;

    fn stick_cues() -> [ExportCue; 2] {
        [
            ExportCue { kind: 1, time_ms: 25, color_code: 21, ..Default::default() },
            ExportCue { kind: 0, time_ms: 494, loop_time_ms: Some(2369), active_loop: true, ..Default::default() },
        ]
    }

    fn analysis_file(volume: &Path, suffix: &str, extended: bool) {
        let mut file = AnlzBuilder::new();
        file.path("?/song.mp3");
        for section in sections(&stick_cues(), extended) {
            file.copy_section(&section);
        }
        let path = volume.join("PIONEER/USBANLZ/P001/00000001").join(format!("ANLZ0000.{suffix}"));
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, file.finish()).unwrap();
    }

    fn device(kind: LibraryKind, track: Track) -> Device {
        Device {
            kind,
            root_name: "PIONEER".into(),
            device_name: String::new(),
            tracks: vec![track],
            playlists: Vec::new(),
            histories: Vec::new(),
        }
    }

    fn track() -> Track {
        Track { analysis: "/PIONEER/USBANLZ/P001/00000001/ANLZ0000.DAT".into(), ..Track::default() }
    }

    #[test]
    fn a_device_library_track_takes_its_cues_from_its_analysis_files() {
        let volume = tempfile::tempdir().unwrap();
        analysis_file(volume.path(), "DAT", false);
        let track = track();
        let stick = device(LibraryKind::DeviceLibrary, track.clone());
        let from_dat = stick.cues(&track, &AnalysisFiles::read(volume.path(), &track));
        let read: Vec<_> = from_dat.iter().map(|cue| (cue.kind, cue.start_ms, cue.end_ms, cue.active_loop)).collect();
        assert_eq!(read, [(1, 25, None, false), (4, 494, Some(2369), true)]);

        analysis_file(volume.path(), "EXT", true);
        let from_ext = stick.cues(&track, &AnalysisFiles::read(volume.path(), &track));
        assert_eq!(from_ext.iter().filter(|cue| cue.kind == 1).count(), 1, "the EXT is read in place of the DAT");
        assert_eq!(from_ext[0].color_index, Some(21));
    }

    #[test]
    fn a_onelibrary_track_keeps_its_database_cues() {
        let volume = tempfile::tempdir().unwrap();
        analysis_file(volume.path(), "EXT", true);
        let database_cue = Cue { kind: 2, start_ms: 7, ..Cue::default() };
        let track = Track { cues: vec![database_cue.clone()], ..track() };
        let stick = device(LibraryKind::OneLibrary, track.clone());
        assert_eq!(stick.cues(&track, &AnalysisFiles::read(volume.path(), &track)), [database_cue]);
    }

    #[test]
    fn a_onelibrary_track_with_an_empty_cue_table_takes_its_cues_from_its_analysis_files() {
        let volume = tempfile::tempdir().unwrap();
        analysis_file(volume.path(), "EXT", true);
        let track = track();
        let stick = device(LibraryKind::OneLibrary, track.clone());
        let found = stick.cues(&track, &AnalysisFiles::read(volume.path(), &track));
        assert_eq!(found.iter().map(|cue| (cue.kind, cue.start_ms)).collect::<Vec<_>>(), [(1, 25), (0, 494)]);
    }

    #[test]
    fn a_track_without_analysis_has_no_files() {
        let files = AnalysisFiles::read(Path::new("/nowhere"), &Track::default());
        assert!(files.dat.is_none() && files.ext.is_none() && files.ex2.is_none());
    }
}
