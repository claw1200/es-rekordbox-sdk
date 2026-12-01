//! One reconciliation and accounting model for previews and execution.
use crate::engine::{
    incremental, snapshot::Snapshot, ExportOptions, Manifest, Result, SourceMyTag, SourcePlaylist, SourceTrack,
};
use std::path::Path;

#[derive(Debug)]
pub struct SyncPlan {
    pub tracks: Vec<SourceTrack>,
    pub playlists: Vec<SourcePlaylist>,
    pub estimate: crate::engine::estimate::Estimate,
    pub database_bytes: u64,
    pub asset_bytes: u64,
    pub peak_bytes: u64,
    pub net_additional_bytes: i64,
    pub approximate: bool,
    pub unknown_size: bool,
    pub kept_existing: usize,
    /// The selected playlists edited on the stick that this sync writes on
    /// purpose; see [`crate::engine::reconcile::Prepared::device_additions`].
    pub device_additions: std::collections::BTreeSet<u32>,
    /// See [`crate::engine::reconcile::Prepared::replaced`].
    pub(crate) replaced: Vec<crate::engine::reconcile::ReplacedCopy>,
}

pub fn preview(
    destination: &Path,
    tracks: &[SourceTrack],
    playlists: &[SourcePlaylist],
    tags: &[SourceMyTag],
    options: &ExportOptions<'_>,
) -> Result<SyncPlan> {
    let _inspection = incremental::Inspection::new();
    let _lease = rb_storage::durable::read_lease(destination)?;
    if destination.join(crate::engine::PUBLICATION).exists() {
        return Err(crate::engine::ExportError::Conflict(
            "This USB requires recovery before its space can be estimated. Sync it to recover.".into(),
        ));
    }
    let previous = Manifest::load(destination);
    let signatures = incremental::databases(destination)?;
    if let Some(manifest) = previous.as_ref().filter(|m| {
        m.generation.as_ref().is_some_and(|g| {
            g.request == incremental::request(tracks, playlists, tags, options).unwrap_or_default()
                && g.databases == signatures
                && incremental::inputs(tracks).is_ok_and(|inputs| inputs == g.inputs)
                && incremental::receipts_match(destination, g).unwrap_or(false)
        }) && options.settings_files.is_empty()
    }) {
        return Ok(SyncPlan {
            tracks: tracks.to_vec(),
            playlists: playlists.to_vec(),
            estimate: crate::engine::estimate::Estimate {
                tracks_kept: manifest.tracks.len(),
                reuse_bytes: manifest.tracks.iter().map(|t| t.copy_stamp.map_or(t.size, |s| s.0)).sum(),
                ..Default::default()
            },
            database_bytes: 0,
            asset_bytes: 0,
            peak_bytes: 0,
            net_additional_bytes: 0,
            approximate: false,
            unknown_size: false,
            kept_existing: manifest.generation.as_ref().map_or(0, |g| g.kept_existing),
            device_additions: std::collections::BTreeSet::new(),
            replaced: Vec::new(),
        });
    }
    let mut before = previous
        .as_ref()
        .filter(|m| m.generation.as_ref().is_some_and(|g| g.databases == signatures))
        .and_then(|m| m.baseline.clone())
        .map_or_else(|| Snapshot::read(destination), Ok)?;
    let db_id = options.sync.map_or(0, |s| s.db_id);
    let playlist_record =
        crate::engine::reconcile::playlist_namespace(destination, &mut before, previous.as_ref(), db_id);
    let rewritten = crate::engine::reconcile::rewritten(
        playlist_record.as_ref(),
        &before,
        previous.as_ref(),
        tracks,
        playlists,
        db_id,
    );
    before.check_baseline_except(previous.as_ref(), db_id, &rewritten)?;
    from_baseline(destination, &before, previous.as_ref(), tracks, playlists, options, playlist_record.as_ref())
}

pub(crate) fn from_baseline(
    destination: &Path,
    before: &Snapshot,
    previous: Option<&Manifest>,
    tracks: &[SourceTrack],
    playlists: &[SourcePlaylist],
    options: &ExportOptions<'_>,
    record: Option<&crate::engine::sync_record::SyncRecord>,
) -> Result<SyncPlan> {
    let db_id = options.sync.map_or(0, |s| s.db_id);
    let crate::engine::reconcile::Prepared { tracks, playlists, device_additions, replaced } =
        crate::engine::reconcile::prepare(
            destination,
            before,
            previous,
            tracks,
            playlists,
            db_id,
            options.keep_unlisted,
            record,
        )?;
    let estimate = crate::engine::estimate::estimate_inspected(
        destination,
        db_id,
        &tracks,
        false,
        options.compatibility,
        options.converter,
        Some(before),
        options.cache,
    );
    let trusted = incremental::trusted_paths(destination, previous)?;
    let recorded: std::collections::HashMap<_, _> =
        previous.into_iter().flat_map(|m| &m.tracks).map(|t| (t.key(), t)).collect();
    let selected: std::collections::HashSet<_> =
        tracks.iter().map(|t| crate::engine::track_key(t.id, &t.source_path.to_string_lossy())).collect();
    let mut asset_bytes = 0_u64;
    let mut artwork_sources = std::collections::HashSet::new();
    for track in &tracks {
        let key = crate::engine::track_key(track.id, &track.source_path.to_string_lossy());
        let old = recorded.get(&key).copied();
        let unchanged = old.is_some_and(|c| {
            incremental::analysis_recipe(track, &c.audio)
                .and_then(|r| incremental::converted_recipe(r, &c.conversion, c.conversion_info))
                .is_ok_and(|r| {
                    previous
                        .and_then(|m| m.generation.as_ref())
                        .is_some_and(|g| g.analysis_recipes.get(&key) == Some(&r))
                })
                && c.analysis_extensions
                    .iter()
                    .all(|e| trusted.contains(&format!("{}/ANLZ0000.{e}", c.anlz_dir.trim_start_matches('/'))))
        });
        if !unchanged {
            if let Some(base) = &track.analysis_source {
                for ext in ["DAT", "EXT", "2EX"] {
                    asset_bytes += std::fs::metadata(base.with_extension(ext)).map_or(0, |m| allocation(m.len() + 256));
                }
            } else {
                asset_bytes += track.analysis.iter().map(|(_, b)| allocation(b.len() as u64 + 256)).sum::<u64>();
            }
        }
        if let Some(image) = &track.artwork {
            if !artwork_sources.insert(image.clone()) {
                continue;
            }
            let source_unchanged = previous.and_then(|m| m.generation.as_ref()).is_some_and(|g| {
                g.inputs
                    .get(&image.to_string_lossy().into_owned())
                    .is_some_and(|old| incremental::revision(image).is_ok_and(|r| r == *old))
                    && old.is_some_and(|c| !c.artwork.is_empty() && trusted.contains(c.artwork.trim_start_matches('/')))
            });
            if !source_unchanged {
                for (_, medium) in crate::engine::artwork_names(1) {
                    asset_bytes += std::fs::metadata(crate::engine::artwork_source(image, medium))
                        .map_or(0, |m| allocation(m.len()));
                }
            }
        }
    }
    let root = crate::engine::export_root(destination);
    let old_database_bytes: u64 =
        ["rekordbox/export.pdb", "rekordbox/exportExt.pdb", "rekordbox/exportLibrary.db", "exportstudio/manifest.json"]
            .iter()
            .map(|p| std::fs::metadata(root.join(p)).map_or(0, |m| allocation(m.len())))
            .sum();
    let entry_count: usize = playlists.iter().map(|p| p.track_indices.len()).sum();
    let database_bytes = old_database_bytes
        .max(256 * 1024 + tracks.len() as u64 * 4096 + entry_count as u64 * 32 + playlists.len() as u64 * 1024);
    let old_replacements: u64 = previous
        .into_iter()
        .flat_map(|m| &m.tracks)
        .filter(|c| {
            selected.contains(&c.key())
                && estimate.actions.get(&c.key()).is_some_and(|action| {
                    matches!(
                        action,
                        crate::engine::estimate::AudioAction::Copy | crate::engine::estimate::AudioAction::Convert
                    )
                })
        })
        .map(|c| std::fs::metadata(crate::engine::under(destination, &c.audio)).map_or(0, |m| allocation(m.len())))
        .sum();
    let staged = estimate.copy_bytes.saturating_add(asset_bytes).saturating_add(database_bytes);
    let reclaimed = estimate.free_bytes.saturating_add(old_database_bytes).saturating_add(old_replacements);
    let peak_bytes = staged.saturating_add(64 * 1024).saturating_add(estimate.uncertain_adoption_bytes);
    let net = i128::from(staged) - i128::from(reclaimed);
    let kept_existing = tracks.iter().filter(|t| t.source_unavailable).count();
    let uncertain_revisions = tracks.iter().any(|t| {
        let key = crate::engine::track_key(t.id, &t.source_path.to_string_lossy());
        recorded.get(&key).is_some_and(|old| {
            estimate.actions.get(&key).is_some_and(|a| {
                matches!(a, crate::engine::estimate::AudioAction::Copy | crate::engine::estimate::AudioAction::Convert)
            }) && incremental::revision(&t.source_path).is_ok_and(|r| r.is_some_and(|r| r.size == old.size))
        })
    });
    let unknown_size = uncertain_revisions
        || estimate.uncertain_adoption_bytes > 0
        || ((options.compatibility.is_some() || options.converter.is_some())
            && tracks.iter().any(|t| t.duration_sec == 0 && !t.device.as_ref().is_some_and(|d| d.preserve)));
    Ok(SyncPlan {
        tracks,
        playlists,
        approximate: true,
        estimate,
        database_bytes,
        asset_bytes,
        peak_bytes,
        net_additional_bytes: i64::try_from(net).unwrap_or(if net < 0 { i64::MIN } else { i64::MAX }),
        unknown_size,
        kept_existing,
        device_additions,
        replaced,
    })
}

fn allocation(bytes: u64) -> u64 {
    bytes.div_ceil(4096).saturating_mul(4096)
}

impl SyncPlan {
    /// The plan as a review shows it. `up_to_date`: see [`up_to_date`].
    pub(crate) fn summary(&self, up_to_date: bool) -> rb_model::conflict::PlanSummary {
        use crate::engine::estimate::AudioAction;
        let count = |wanted: &[AudioAction]| self.estimate.actions.values().filter(|a| wanted.contains(a)).count();
        rb_model::conflict::PlanSummary {
            tracks: self.tracks.len(),
            playlists: self.playlists.len(),
            estimated_peak_bytes: (!self.unknown_size).then_some(self.peak_bytes),
            approximate: self.approximate,
            copy: count(&[AudioAction::Copy]),
            convert: count(&[AudioAction::Convert]),
            keep: count(&[AudioAction::Reuse, AudioAction::Adopt, AudioAction::InPlace]),
            remove: self.estimate.tracks_removed,
            up_to_date,
        }
    }
}

/// Whether the stick already holds exactly what this export would write: the same request, from sources and
/// device databases unchanged since, with every output still as it was left.
pub(crate) fn up_to_date(
    destination: &Path,
    previous: Option<&Manifest>,
    request: &str,
    signatures: &std::collections::BTreeMap<String, Option<String>>,
    tracks: &[SourceTrack],
    options: &ExportOptions<'_>,
) -> bool {
    options.settings_files.is_empty()
        && previous.and_then(|m| m.generation.as_ref()).is_some_and(|g| {
            g.transform_version == incremental::TRANSFORM_VERSION
                && g.request == request
                && g.databases == *signatures
                && incremental::inputs(tracks).is_ok_and(|inputs| inputs == g.inputs)
                && incremental::receipts_match(destination, g).unwrap_or(false)
        })
}
