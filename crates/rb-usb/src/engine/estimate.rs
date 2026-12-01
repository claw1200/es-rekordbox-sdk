//! What a sync would put on a stick, worked out without writing anything.
//!
//! The answer comes from the same record the sync itself trusts: a track the
//! manifest says is on the stick, from a source whose size and modification
//! time have not changed, is not copied again. Nothing is hashed here, so an
//! estimate stays quick on a large selection; a sync that finds the bytes
//! differ copies more than this says.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;

use crate::engine::converter::Target;
use crate::engine::manifest::{track_key, Manifest};
use crate::engine::snapshot::Snapshot;
use crate::engine::{
    in_place_paths, owns_library_file, path_key, previous_in_place, source_stamp, under, AudioConverter,
    CompatibilityFormat, SourceTrack,
};

/// The space a sync would use and give back on one stick.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Estimate {
    pub actions: BTreeMap<String, AudioAction>,
    pub uncertain_adoption_bytes: u64,
    /// Source bytes of the tracks that would be copied: new ones, and ones
    /// whose source changed since they were written.
    pub copy_bytes: u64,
    /// Bytes of the tracks the stick already holds and the sync leaves alone.
    pub reuse_bytes: u64,
    /// Bytes of audio on the stick that the sync would remove.
    pub free_bytes: u64,
    pub tracks_new: usize,
    pub tracks_changed: usize,
    pub tracks_kept: usize,
    pub tracks_removed: usize,
    /// Selected tracks whose audio file could not be found.
    pub tracks_missing: usize,
    /// A copied track would be converted, so the bytes it takes on the stick
    /// are not known until it has been.
    pub approximate: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioAction {
    Reuse,
    Adopt,
    InPlace,
    Copy,
    Convert,
    Missing,
}

/// The audio path of each library track the stick's database already holds
/// for library `db_id`, by library id: the first device row naming it, as a
/// sync ties them. Empty for no library (`db_id` 0), or when the stick's
/// database cannot be read; the sync itself says why.
fn held_copies(destination: &Path, db_id: u64) -> BTreeMap<u64, String> {
    if db_id == 0 {
        return BTreeMap::new();
    }
    let Ok(snapshot) = Snapshot::read(destination) else { return BTreeMap::new() };
    held_copies_from(&snapshot, db_id)
}

fn held_copies_from(snapshot: &Snapshot, db_id: u64) -> BTreeMap<u64, String> {
    let Some(library) = snapshot.merged_library() else { return BTreeMap::new() };
    let paths: BTreeMap<u32, &str> = library.tracks.iter().map(|t| (t.id, t.path.as_str())).collect();
    let mut held = BTreeMap::new();
    for (device, (db, content)) in &snapshot.identity {
        if *db != db_id || *content == 0 {
            continue;
        }
        if let Some(path) = paths.get(device).filter(|p| !p.is_empty()) {
            held.entry(*content).or_insert_with(|| (*path).to_owned());
        }
    }
    held
}

/// What syncing `tracks` to `destination` would cost, given the stick's
/// manifest (ignored when it belongs to a library other than `db_id`).
pub fn estimate(
    destination: &Path,
    db_id: u64,
    tracks: &[SourceTrack],
    delete_unlisted_music: bool,
    compatibility: Option<CompatibilityFormat>,
) -> Estimate {
    estimate_inspected(destination, db_id, tracks, delete_unlisted_music, compatibility, None, None, None)
}

#[allow(clippy::too_many_arguments, reason = "the export's own options, passed apart so `estimate` needs none")]
pub(crate) fn estimate_inspected(
    destination: &Path,
    db_id: u64,
    tracks: &[SourceTrack],
    delete_unlisted_music: bool,
    compatibility: Option<CompatibilityFormat>,
    converter: Option<&dyn AudioConverter>,
    snapshot: Option<&Snapshot>,
    cache: Option<&crate::engine::cache::PreparationCache>,
) -> Estimate {
    let previous = Manifest::load(destination).filter(|m| m.db_id == db_id);
    let previous_place = previous_in_place(destination, previous.as_ref());
    let on_stick = in_place_paths(destination, tracks, &previous_place);
    let held = snapshot.map_or_else(|| held_copies(destination, db_id), |s| held_copies_from(s, db_id));
    // The first entry per key, as a lookup by key finds it; built once, so a
    // large stick is not searched once per track.
    let mut recorded: HashMap<String, &crate::engine::ManifestTrack> = HashMap::new();
    for entry in previous.iter().flat_map(|m| &m.tracks) {
        recorded.entry(entry.key()).or_insert(entry);
    }
    let mut claimed: BTreeSet<String> = on_stick.iter().flatten().map(|p| path_key(p)).collect();
    let mut result = Estimate::default();
    let mut seen = HashSet::new();

    for (index, track) in tracks.iter().enumerate() {
        let key = track_key(track.id, &track.source_path.to_string_lossy());
        seen.insert(key.clone());
        let Ok(meta) = std::fs::metadata(&track.source_path) else {
            result.tracks_missing += 1;
            result.actions.insert(key, AudioAction::Missing);
            continue;
        };
        let (size, modified) = source_stamp(&meta);
        let preserved = track.device.as_ref().is_some_and(|d| d.preserve);
        let conversion = compatibility
            .filter(|_| !preserved)
            .map(|format| Target::Builtin(format.audio()))
            .filter(|_| {
                cache.map_or_else(
                    || rb_audio::compatibility::needs_conversion(&track.source_path).unwrap_or(false),
                    |cache| cache.needs_conversion(&track.source_path).unwrap_or(false),
                )
            })
            .or_else(|| {
                converter.filter(|c| !preserved && c.wants(&track.source_path).unwrap_or(false)).map(Target::External)
            });
        // The library's own file, already where the stick needs it; a converted copy goes beside it.
        if conversion.is_none() && on_stick.get(index).is_some_and(Option::is_some) {
            result.tracks_kept += 1;
            result.actions.insert(key, AudioAction::InPlace);
            continue;
        }
        let profile = conversion.as_ref().map_or("", Target::profile);
        let carried = recorded.get(&key).copied();
        // The stick's own copy of a track another writer exported from this
        // library, which the sync keeps as it is (`adopted_paths`).
        // The row reconciliation took over names the copy; failing that, the
        // first row the stick holds for the track.
        let held_audio = track
            .device
            .as_ref()
            .filter(|d| !d.preserve && !d.audio.is_empty())
            .map(|d| &d.audio)
            .or_else(|| held.get(&track.id));
        let recorded_here = |audio: &String| carried.is_some_and(|c| path_key(&c.audio) == path_key(audio));
        let adopted = conversion.is_none()
            && track.id != 0
            && held_audio.is_some_and(|audio| {
                !recorded_here(audio)
                    && std::fs::metadata(under(destination, audio)).is_ok_and(|m| m.is_file() && m.len() == size)
                    && claimed.insert(path_key(audio))
            });
        if adopted {
            result.tracks_kept += 1;
            result.reuse_bytes += size;
            result.uncertain_adoption_bytes += size;
            result.actions.insert(key, AudioAction::Adopt);
            continue;
        }
        let unchanged = carried.is_some_and(|c| {
            !c.in_place
                && c.size == size
                && c.modified == modified
                && c.conversion == profile
                && (!matches!(conversion, Some(Target::External(_))) || c.conversion_info.is_some())
                && crate::engine::copy_stamp(&under(destination, &c.audio))
                    .is_ok_and(|now| crate::engine::same_copy(c.copy_stamp, now))
                && previous.as_ref().and_then(|m| m.generation.as_ref()).is_none_or(|g| {
                    g.inputs.get(&track.source_path.to_string_lossy().into_owned()).is_none_or(|old| {
                        crate::engine::incremental::revision(&track.source_path).is_ok_and(|now| now == *old)
                    })
                })
        });
        if unchanged {
            result.tracks_kept += 1;
            result.reuse_bytes += size;
            result.actions.insert(key, AudioAction::Reuse);
            continue;
        }
        if carried.is_some() {
            result.tracks_changed += 1;
        } else {
            result.tracks_new += 1;
        }
        result.copy_bytes += conversion.map_or(size, |target| {
            let target = match target {
                Target::Builtin(format) => format,
                Target::External(converter) => return converter.estimate_bytes(u64::from(track.duration_sec)),
            };
            if let Some(size) = cache.and_then(|cache| cache.converted_size(&track.source_path, target)) {
                return size;
            }
            let duration = cache
                .and_then(|cache| cache.properties(&track.source_path).ok())
                .and_then(|p| p.frames.zip(p.sample_rate.filter(|rate| *rate > 0)))
                .map_or(u64::from(track.duration_sec), |(frames, rate)| frames.div_ceil(u64::from(rate)));
            match target {
                rb_audio::compatibility::Format::Wav | rb_audio::compatibility::Format::Aiff => {
                    duration.saturating_add(1).saturating_mul(44_100 * 4).saturating_add(4096)
                }
                rb_audio::compatibility::Format::Mp3 => {
                    duration.saturating_add(1).saturating_mul(40_000).saturating_add(8192)
                }
            }
        });
        result.actions.insert(key, if conversion.is_some() { AudioAction::Convert } else { AudioAction::Copy });
        result.approximate |= conversion.is_some();
    }

    if let Some(manifest) = previous.as_ref() {
        let loose: BTreeSet<u64> = manifest.loose.iter().copied().collect();
        for entry in manifest.tracks.iter().filter(|t| !seen.contains(&t.key())) {
            // The library's own files are never the sync's to delete, and a
            // track put on the stick on its own stays unless cleanup is on.
            if owns_library_file(destination, entry) {
                continue;
            }
            if !delete_unlisted_music && loose.contains(&entry.library_id) {
                continue;
            }
            result.tracks_removed += 1;
            let on_disk = std::fs::metadata(under(destination, &entry.audio)).map_or(entry.size, |m| m.len());
            result.free_bytes += on_disk;
        }
    }
    result
}
