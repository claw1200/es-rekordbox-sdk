//! Per-device display and browse settings, ported from rbxport's `rbl-devices`.
//!
//! Display choices live in `DEVSETTING.DAT`; browse categories, sort options,
//! the sub-column, device name and color labels live in `exportLibrary.db`.
//! Name, labels, the browse menus and the Device Library background are also stored in `export.pdb`.
//! Reads never recover or modify a volume. Writes require prior export recovery,
//! serialize with exports via the storage lease, and publish changed files together.

use std::path::{Path, PathBuf};

pub use rb_onelibrary::settings::{ColorName, MenuSlot, StickSettings};
use rb_storage::durable::{self, Publication};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WaveformColor {
    #[default]
    Blue,
    Rgb,
    TriBand,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WaveformPosition {
    #[default]
    Center,
    Left,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OverviewWaveform {
    #[default]
    Half,
    Full,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum KeyDisplay {
    #[default]
    Classic,
    Alphanumeric,
}

/// The four understood display fields. All other bytes are preserved on write.
#[derive(Debug, Clone)]
pub struct DevSetting {
    pub overview: OverviewWaveform,
    pub color: WaveformColor,
    pub key_display: KeyDisplay,
    pub position: WaveformPosition,
    file: [u8; 140],
}

impl PartialEq for DevSetting {
    fn eq(&self, other: &Self) -> bool {
        self.encode() == other.encode()
    }
}

impl Eq for DevSetting {}

const BODY_AT: usize = 0x68;
const CHECKSUM_AT: usize = 0x88;
const JOURNAL: &str = ".exportstudio-publication";

impl Default for DevSetting {
    fn default() -> Self {
        let mut file = [0; 140];
        file[..4].copy_from_slice(&0x60_u32.to_le_bytes());
        for (offset, text) in [(4, "PIONEER DJ"), (0x24, "rekordbox"), (0x44, "7.2.11")] {
            file[offset..offset + text.len()].copy_from_slice(text.as_bytes());
        }
        file[0x64..BODY_AT].copy_from_slice(&32_u32.to_le_bytes());
        file[BODY_AT..BODY_AT + 14].copy_from_slice(&[0x78, 0x56, 0x34, 0x12, 1, 0, 0, 0, 1, 1, 1, 1, 1, 1]);
        let checksum = crc16(&file[BODY_AT..CHECKSUM_AT]);
        file[CHECKSUM_AT..CHECKSUM_AT + 2].copy_from_slice(&checksum.to_le_bytes());
        Self {
            overview: OverviewWaveform::Half,
            color: WaveformColor::Blue,
            key_display: KeyDisplay::Classic,
            position: WaveformPosition::Center,
            file,
        }
    }
}

fn crc16(bytes: &[u8]) -> u16 {
    let mut crc = 0_u16;
    for byte in bytes {
        crc ^= u16::from(*byte) << 8;
        for _ in 0..8 {
            crc = if crc & 0x8000 == 0 { crc << 1 } else { (crc << 1) ^ 0x1021 };
        }
    }
    crc
}

/// CDJ-2000NXS2 and older players write 0 for the fields they predate.
const UNSET_BY_OLDER_PLAYERS: u8 = 0;

trait DisplayByte: Copy + PartialEq + Sized + 'static {
    const AT: usize;
    const CODES: &'static [(u8, Self)];

    fn decode(byte: u8) -> Option<Self> {
        Self::CODES.iter().find(|(code, _)| *code == byte).map(|(_, value)| *value)
    }

    fn code(self) -> u8 {
        Self::CODES.iter().find(|(_, value)| *value == self).map_or(UNSET_BY_OLDER_PLAYERS, |(code, _)| *code)
    }

    fn read(file: &[u8; 140]) -> Option<Self> {
        Self::decode(file[Self::AT])
    }

    fn write_unless_equivalent(self, file: &mut [u8; 140]) {
        if Self::read(file) != Some(self) {
            file[Self::AT] = self.code();
        }
    }
}

impl DisplayByte for OverviewWaveform {
    const AT: usize = BODY_AT + 9;
    const CODES: &'static [(u8, Self)] = &[(1, Self::Half), (2, Self::Full)];
}

impl DisplayByte for WaveformColor {
    const AT: usize = BODY_AT + 10;
    const CODES: &'static [(u8, Self)] = &[(1, Self::Blue), (3, Self::Rgb), (4, Self::TriBand)];
}

impl DisplayByte for KeyDisplay {
    const AT: usize = BODY_AT + 12;
    const CODES: &'static [(u8, Self)] =
        &[(1, Self::Classic), (2, Self::Alphanumeric), (UNSET_BY_OLDER_PLAYERS, Self::Classic)];
}

impl DisplayByte for WaveformPosition {
    const AT: usize = BODY_AT + 13;
    const CODES: &'static [(u8, Self)] = &[(1, Self::Center), (2, Self::Left), (UNSET_BY_OLDER_PLAYERS, Self::Center)];
}

impl DevSetting {
    /// Rejects damaged files and unknown display values instead of normalizing them.
    pub fn parse(bytes: &[u8]) -> Option<Self> {
        let file: [u8; 140] = bytes.try_into().ok()?;
        if file[..4] != 0x60_u32.to_le_bytes()
            || file[0x64..BODY_AT] != 32_u32.to_le_bytes()
            || u16::from_le_bytes([file[0x88], file[0x89]]) != crc16(&file[BODY_AT..CHECKSUM_AT])
        {
            return None;
        }
        Some(Self {
            overview: DisplayByte::read(&file)?,
            color: DisplayByte::read(&file)?,
            key_display: DisplayByte::read(&file)?,
            position: DisplayByte::read(&file)?,
            file,
        })
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut file = self.file;
        self.overview.write_unless_equivalent(&mut file);
        self.color.write_unless_equivalent(&mut file);
        self.key_display.write_unless_equivalent(&mut file);
        self.position.write_unless_equivalent(&mut file);
        let checksum = crc16(&file[BODY_AT..CHECKSUM_AT]);
        file[CHECKSUM_AT..CHECKSUM_AT + 2].copy_from_slice(&checksum.to_le_bytes());
        file.to_vec()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceSettings {
    pub dev: Option<DevSetting>,
    pub library: Option<StickSettings>,
    pub device_library_background: Option<u8>,
    pub has_device_library: bool,
    pub has_one_library: bool,
}

#[derive(Debug, thiserror::Error)]
pub enum SettingsError {
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error("could not access exportLibrary.db: {0}")]
    Library(#[from] rb_onelibrary::Error),
    #[error("{0}")]
    Invalid(String),
}

/// Uses the same visible/hidden root selection as device library reads.
pub fn export_root(mount_point: &Path) -> PathBuf {
    crate::paths::pioneer_dir(mount_point).0
}

fn require_recovered(mount_point: &Path) -> Result<(), SettingsError> {
    if !mount_point.is_dir() {
        return Err(SettingsError::Invalid("Device is not mounted".into()));
    }
    if mount_point.join(JOURNAL).try_exists()? {
        return Err(SettingsError::Invalid("Device recovery is required before accessing settings".into()));
    }
    Ok(())
}

/// Read-only, under the same shared lease used by device/export readers.
/// Missing groups are `None`; unreadable or unsupported files are errors.
pub fn read(mount_point: &Path) -> Result<DeviceSettings, SettingsError> {
    read_snapshot(mount_point, read_files)
}

fn read_snapshot(
    mount_point: &Path,
    mut load: impl FnMut(&Path) -> Result<DeviceSettings, SettingsError>,
) -> Result<DeviceSettings, SettingsError> {
    let lease = durable::read_lease(mount_point)?;
    require_recovered(mount_point)?;
    let snapshot = load(mount_point);
    if lease.is_none() {
        let retry_lease = durable::read_lease(mount_point)?;
        if retry_lease.is_some() {
            require_recovered(mount_point)?;
            return load(mount_point);
        }
    }
    snapshot
}

fn read_files(mount_point: &Path) -> Result<DeviceSettings, SettingsError> {
    let root = export_root(mount_point);
    for path in [
        root.clone(),
        root.join("rekordbox"),
        root.join("DEVSETTING.DAT"),
        root.join("rekordbox/export.pdb"),
        root.join("rekordbox/exportLibrary.db"),
        root.join("rekordbox/exportLibrary.db-wal"),
        root.join("rekordbox/exportLibrary.db-shm"),
    ] {
        match std::fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                return Err(SettingsError::Invalid(format!("Settings path is a symbolic link: {}", path.display())));
            }
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(error.into()),
            _ => {}
        }
    }
    let dev = match std::fs::read(root.join("DEVSETTING.DAT")) {
        Ok(bytes) => Some(DevSetting::parse(&bytes).ok_or_else(|| {
            SettingsError::Invalid("Unsupported or damaged DEVSETTING.DAT; it has not been changed".into())
        })?),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(error.into()),
    };
    let library_path = root.join("rekordbox/exportLibrary.db");
    let has_one_library = library_path.try_exists()?;
    let library = if has_one_library { Some(StickSettings::read_strict(&library_path)?) } else { None };
    let pdb_path = root.join("rekordbox/export.pdb");
    let has_device_library = pdb_path.try_exists()?;
    let device_library_background = if has_device_library {
        let bytes = std::fs::read(pdb_path)?;
        let pdb = rb_pdb::Pdb::parse_strict(&bytes).map_err(|error| SettingsError::Invalid(error.to_string()))?;
        pdb.property_strict()
            .map_err(|error| SettingsError::Invalid(error.to_string()))?
            .map(|property| property.background_color)
    } else {
        None
    };
    Ok(DeviceSettings { dev, library, device_library_background, has_device_library, has_one_library })
}

/// Updates only changed groups. Does not create either device library.
pub fn write(mount_point: &Path, settings: &DeviceSettings) -> Result<(), SettingsError> {
    write_inner(mount_point, None, settings)
}

/// Optimistic update: refuses a stale snapshot rather than overwriting another editor.
pub fn write_changes(
    mount_point: &Path,
    current: &DeviceSettings,
    settings: &DeviceSettings,
) -> Result<(), SettingsError> {
    write_inner(mount_point, Some(current), settings)
}

fn write_inner(
    mount_point: &Path,
    expected: Option<&DeviceSettings>,
    settings: &DeviceSettings,
) -> Result<(), SettingsError> {
    require_recovered(mount_point)?;
    let publication = Publication::new_unrecovered(mount_point, JOURNAL)?;
    require_recovered(mount_point)?;
    let current = read_files(mount_point)?;
    if expected.is_some_and(|expected| *expected != current) {
        return Err(SettingsError::Invalid("Device settings changed; reload them before saving".into()));
    }
    let dev_changed = settings.dev.is_some() && settings.dev != current.dev;
    let library_changed = settings.library.is_some() && settings.library != current.library;
    let background_changed = settings.device_library_background.is_some()
        && settings.device_library_background != current.device_library_background;
    if !dev_changed && !library_changed && !background_changed {
        return Ok(());
    }
    if settings.device_library_background.is_some_and(|color| color > 8)
        || settings.library.as_ref().is_some_and(|library| !(0..=8).contains(&library.background_color_type))
    {
        return Err(SettingsError::Invalid("Background color must be between 0 and 8".into()));
    }
    let root = export_root(mount_point);
    let relative = root.strip_prefix(mount_point).map_err(std::io::Error::other)?;
    let staged_root = publication.stage().join(relative);
    durable::create_dir_all(staged_root.join("rekordbox"))?;
    let mut files = Vec::new();
    if dev_changed {
        if let Some(dev) = &settings.dev {
            durable::write(&staged_root.join("DEVSETTING.DAT"), &dev.encode())?;
            files.push(relative.join("DEVSETTING.DAT"));
        }
    }
    if library_changed {
        if !current.has_one_library {
            return Err(SettingsError::Invalid("Browse settings require an existing OneLibrary".into()));
        }
        if let Some(library) = &settings.library {
            let staged = staged_root.join("rekordbox/exportLibrary.db");
            std::fs::copy(root.join("rekordbox/exportLibrary.db"), &staged)?;
            let wal = root.join("rekordbox/exportLibrary.db-wal");
            if wal.try_exists()? {
                std::fs::copy(wal, staged_root.join("rekordbox/exportLibrary.db-wal"))?;
            }
            library.write(&staged)?;
            files.extend([
                relative.join("rekordbox/exportLibrary.db-wal"),
                relative.join("rekordbox/exportLibrary.db-shm"),
                relative.join("rekordbox/exportLibrary.db"),
            ]);
        }
    }
    if library_changed || background_changed {
        if current.has_device_library {
            let bytes = std::fs::read(root.join("rekordbox/export.pdb"))?;
            let next = updated_pdb(
                &bytes,
                if library_changed { settings.library.as_ref() } else { None },
                settings.device_library_background,
            )?;
            if next != bytes {
                durable::write(&staged_root.join("rekordbox/export.pdb"), &next)?;
                files.push(relative.join("rekordbox/export.pdb"));
            }
        } else if background_changed {
            return Err(SettingsError::Invalid("Device Library background requires an existing export.pdb".into()));
        }
    }
    publication.commit(&files)?;
    Ok(())
}

/// The `categories` (type 17) and `sorts` (type 18) rows of `export.pdb`
/// for a stick's device settings, in the order rekordbox writes them: the
/// hidden rows by id, then the shown ones by position [OBS 7.2.11 reference
/// rows]. A player that reads only `export.pdb`, such as the XDJ-1000, takes
/// its Category, Sort and Column settings from these rows, not from
/// `exportLibrary.db` (#619). The slots are numbered and filtered as
/// `exportLibrary.db` gets them, so both describe the same menu. The
/// defaults give rekordbox's reference bytes.
#[must_use]
pub fn menu_rows(settings: &rb_onelibrary::settings::StickSettings) -> (Vec<Vec<u8>>, Vec<Vec<u8>>) {
    use rb_onelibrary::build::reference::MENU_ITEMS;
    use rb_onelibrary::settings::{renumbered, MenuSlot};
    let ordered = |slots: &[MenuSlot]| {
        let known = |s: &MenuSlot| MENU_ITEMS.iter().any(|(id, _, _)| *id == s.menu_item);
        let mut slots: Vec<MenuSlot> = renumbered(slots).into_iter().filter(known).collect();
        slots.sort_by_key(|s| (s.visible, if s.visible { s.seq } else { s.id }));
        slots
    };
    let id = |value: i64| u16::try_from(value).unwrap_or(0);
    let categories = ordered(&settings.categories)
        .iter()
        .map(|s| rb_pdb::rows::category_row(id(s.menu_item), id(s.id), s.visible, id(s.seq)))
        .collect();
    let sorts = ordered(&settings.sorts)
        .iter()
        .map(|s| {
            let seq = u8::try_from(s.seq).unwrap_or(0);
            rb_pdb::rows::sort_row(id(s.menu_item), id(s.id), s.visible, seq, settings.sub_column == Some(s.menu_item))
        })
        .collect();
    (categories, sorts)
}

fn updated_pdb(
    bytes: &[u8],
    library: Option<&StickSettings>,
    background: Option<u8>,
) -> Result<Vec<u8>, SettingsError> {
    let mut next = bytes.to_vec();
    if let Some(library) = library {
        let rows: Vec<_> = library
            .colors
            .iter()
            .map(|color| {
                let id = u16::try_from(color.id).map_err(|_| SettingsError::Invalid("Invalid color id".into()))?;
                Ok(rb_pdb::rows::color_row(id, &color.name))
            })
            .collect::<Result<_, SettingsError>>()?;
        next = rb_pdb::build::replace_single_page_table(&next, 6, &rows)
            .ok_or_else(|| SettingsError::Invalid("Cannot update export.pdb color labels".into()))?;
        // A player that reads only export.pdb takes its Category, Sort and Column settings from here. A stick
        // written without these tables keeps them as they are, as rbxport's `rbl-devices` does.
        let (categories, sorts) = menu_rows(library);
        for (page_type, rows) in [(17, categories), (18, sorts)] {
            if let Some(replaced) = rb_pdb::build::replace_single_page_table(&next, page_type, &rows) {
                next = replaced;
            }
        }
    }
    let pdb = rb_pdb::Pdb::parse_strict(&next).map_err(|error| SettingsError::Invalid(error.to_string()))?;
    if let Some(current) = pdb.property_strict().map_err(|error| SettingsError::Invalid(error.to_string()))? {
        let mut property = current.clone();
        if let Some(library) = library {
            property.device_name.clone_from(&library.device_name);
        }
        if let Some(background) = background {
            property.background_color = background;
        }
        if property != current {
            let row = rb_pdb::rows::property_row(&property)
                .ok_or_else(|| SettingsError::Invalid("Invalid Device Library property".into()))?;
            next = rb_pdb::build::replace_single_page_table(&next, 19, &[row])
                .ok_or_else(|| SettingsError::Invalid("Cannot update Device Library property".into()))?;
        }
    } else if background.is_some() || library.is_some() {
        return Err(SettingsError::Invalid("Device Library has no readable property row".into()));
    }
    Ok(next)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn damaged_pdb_structure_and_property_rows_block_reads_and_writes() {
        let mut builder = rb_pdb::build::FileBuilder::new(4096);
        let property = rb_pdb::rows::PdbProperty { created_date: "2026-10-31".into(), ..Default::default() };
        builder.add_table(19, &[rb_pdb::rows::property_row(&property).unwrap()]);
        let valid = builder.finish();
        let parsed = rb_pdb::Pdb::parse_strict(&valid).unwrap();
        let table = parsed.table(rb_pdb::PageType::Property).unwrap();
        let row = parsed.rows(table)[0];
        let mut cases = Vec::new();
        let mut header = vec![0; 28];
        header[4..8].copy_from_slice(&4096_u32.to_le_bytes());
        header[8..12].copy_from_slice(&1_u32.to_le_bytes());
        cases.push(header);
        cases.push(valid[..valid.len() - 1].to_vec());
        let mut wrong_type = valid.clone();
        wrong_type[row.page_offset + 8..row.page_offset + 12].copy_from_slice(&7_u32.to_le_bytes());
        cases.push(wrong_type);
        let mut cycle = valid.clone();
        let first = table.first_page as usize * 4096;
        cycle[first + 12..first + 16].copy_from_slice(&table.first_page.to_le_bytes());
        cases.push(cycle);
        let mut bad_offset = valid.clone();
        bad_offset[row.page_offset + 4096 - 6..row.page_offset + 4096 - 4].copy_from_slice(&4095_u16.to_le_bytes());
        cases.push(bad_offset);
        let mut unknown_property = valid.clone();
        unknown_property[row.offset] = 0;
        cases.push(unknown_property);
        let mut crossed_heap = valid.clone();
        crossed_heap[row.offset + 12] = 0x40;
        crossed_heap[row.offset + 13..row.offset + 15].copy_from_slice(&4096_u16.to_le_bytes());
        cases.push(crossed_heap);
        for bytes in cases {
            let volume = tempfile::tempdir().unwrap();
            let root = volume.path().join("PIONEER/rekordbox");
            std::fs::create_dir_all(&root).unwrap();
            std::fs::write(root.join("export.pdb"), &bytes).unwrap();
            assert!(read(volume.path()).is_err());
            let mut desired = read_files(tempfile::tempdir().unwrap().path()).unwrap();
            desired.dev = Some(DevSetting::default());
            assert!(write(volume.path(), &desired).is_err());
            assert_eq!(std::fs::read(root.join("export.pdb")).unwrap(), bytes);
            assert!(!volume.path().join("PIONEER/DEVSETTING.DAT").exists());
        }
    }

    #[test]
    fn missing_pdb_property_refuses_name_mirroring_atomically() {
        let volume = tempfile::tempdir().unwrap();
        rb_usb::engine::create_library(volume.path(), None, &[], None).unwrap();
        let root = export_root(volume.path());
        let mut builder = rb_pdb::build::FileBuilder::new(4096);
        builder.add_table(6, &[rb_pdb::rows::color_row(1, "Pink")]);
        let bytes = builder.finish();
        std::fs::write(root.join("rekordbox/export.pdb"), &bytes).unwrap();
        let current = read(volume.path()).unwrap();
        assert!(current.has_device_library);
        assert_eq!(current.device_library_background, None);
        let before = std::fs::read(root.join("rekordbox/exportLibrary.db")).unwrap();
        let mut next = current.clone();
        next.dev = Some(DevSetting::default());
        next.library.as_mut().unwrap().device_name = "NEW NAME".into();
        assert!(write_changes(volume.path(), &current, &next).unwrap_err().to_string().contains("property row"));
        assert_eq!(std::fs::read(root.join("rekordbox/exportLibrary.db")).unwrap(), before);
        assert_eq!(std::fs::read(root.join("rekordbox/export.pdb")).unwrap(), bytes);
        assert!(!root.join("DEVSETTING.DAT").exists());
        assert_eq!(read(volume.path()).unwrap(), current);
    }

    #[test]
    fn first_writer_during_unlocked_read_causes_a_locked_retry() {
        for initial_error in [false, true] {
            let volume = tempfile::tempdir().unwrap();
            let mut calls = 0;
            let snapshot = read_snapshot(volume.path(), |path| {
                calls += 1;
                let before = read_files(path)?;
                if calls == 1 {
                    let mut next = before.clone();
                    next.dev = Some(DevSetting { color: WaveformColor::Rgb, ..Default::default() });
                    write_changes(path, &before, &next)?;
                    if initial_error {
                        return Err(SettingsError::Invalid("Transient unlocked read failure".into()));
                    }
                }
                Ok(before)
            })
            .unwrap();
            assert_eq!(calls, 2);
            assert_eq!(snapshot.dev.unwrap().color, WaveformColor::Rgb);
        }
        let volume = tempfile::tempdir().unwrap();
        read(volume.path()).unwrap();
        assert!(!volume.path().join(".rbxport-write.lock").exists());
    }

    #[test]
    fn captured_rekordbox_display_file_round_trips() {
        let bytes: [u8; 140] = [
            0x60, 0x00, 0x00, 0x00, 0x50, 0x49, 0x4f, 0x4e, 0x45, 0x45, 0x52, 0x20, 0x44, 0x4a, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x72, 0x65, 0x6b, 0x6f, 0x72, 0x64, 0x62, 0x6f, 0x78, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x37, 0x2e, 0x32, 0x2e,
            0x38, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x20, 0x00, 0x00, 0x00, 0x78, 0x56, 0x34, 0x12,
            0x01, 0x00, 0x00, 0x00, 0x01, 0x01, 0x04, 0x01, 0x01, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x8f, 0x1a, 0x00, 0x00,
        ];
        let display = DevSetting::parse(&bytes).unwrap();
        assert_eq!(display.color, WaveformColor::TriBand);
        assert_eq!(display.encode(), bytes.to_vec());
    }

    #[test]
    fn captured_cdj_2000nxs2_display_file_reads_unset_fields_as_defaults_and_keeps_them() {
        let bytes: [u8; 140] = [
            0x60, 0x00, 0x00, 0x00, 0x50, 0x49, 0x4f, 0x4e, 0x45, 0x45, 0x52, 0x20, 0x44, 0x4a, 0x00, 0x20, 0x20, 0x20,
            0x20, 0x20, 0x20, 0x20, 0x20, 0x20, 0x20, 0x20, 0x20, 0x20, 0x20, 0x20, 0x20, 0x20, 0x20, 0x20, 0x20, 0x20,
            0x43, 0x44, 0x4a, 0x2d, 0x32, 0x30, 0x30, 0x30, 0x4e, 0x58, 0x53, 0x32, 0x00, 0x20, 0x20, 0x20, 0x20, 0x20,
            0x20, 0x20, 0x20, 0x20, 0x20, 0x20, 0x20, 0x20, 0x20, 0x20, 0x20, 0x20, 0x20, 0x20, 0x31, 0x2e, 0x38, 0x35,
            0x00, 0x20, 0x20, 0x20, 0x20, 0x20, 0x20, 0x20, 0x20, 0x20, 0x20, 0x20, 0x20, 0x20, 0x20, 0x20, 0x20, 0x20,
            0x20, 0x20, 0x20, 0x20, 0x20, 0x20, 0x20, 0x20, 0x20, 0x20, 0x20, 0x00, 0x00, 0x00, 0x78, 0x56, 0x34, 0x12,
            0x01, 0x00, 0x00, 0x00, 0x01, 0x01, 0x03, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x0a, 0xe0, 0x00, 0x00,
        ];
        let mut display = DevSetting::parse(&bytes).unwrap();
        assert_eq!(display.key_display, KeyDisplay::Classic);
        assert_eq!(display.position, WaveformPosition::Center);
        assert_eq!(display.color, WaveformColor::Rgb);
        assert_eq!(display.encode(), bytes.to_vec());
        display.position = WaveformPosition::Left;
        let next = display.encode();
        assert_eq!(next[WaveformPosition::AT], 2);
        assert_eq!(next[KeyDisplay::AT], UNSET_BY_OLDER_PLAYERS);
    }

    #[test]
    fn display_round_trip_preserves_unknown_bytes() {
        assert_eq!(crc16(b"123456789"), 0x31c3);
        let mut original = DevSetting::default();
        original.file[0x20] = 77;
        original.file[BODY_AT + 18] = 91;
        original.file[139] = 42;
        let bytes = original.encode();
        let mut parsed = DevSetting::parse(&bytes).unwrap();
        assert_eq!(parsed.encode(), bytes);
        parsed.key_display = KeyDisplay::Alphanumeric;
        let next = parsed.encode();
        let differences: Vec<_> = (0..140).filter(|index| bytes[*index] != next[*index]).collect();
        assert!(differences.contains(&(BODY_AT + 12)));
        assert!(differences.iter().all(|index| [BODY_AT + 12, 0x88, 0x89].contains(index)));
        let mut damaged = bytes;
        damaged[110] ^= 1;
        assert!(DevSetting::parse(&damaged).is_none());
    }

    #[test]
    fn edited_display_is_a_reusable_snapshot_and_no_op_write() {
        let volume = tempfile::tempdir().unwrap();
        let current = read(volume.path()).unwrap();
        let mut edited = current.clone();
        edited.dev = Some(DevSetting { color: WaveformColor::Rgb, ..Default::default() });
        write_changes(volume.path(), &current, &edited).unwrap();
        assert_eq!(read(volume.path()).unwrap(), edited);

        let path = export_root(volume.path()).join("DEVSETTING.DAT");
        let marker = std::time::UNIX_EPOCH + std::time::Duration::from_secs(123_456);
        let file = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
        file.set_times(std::fs::FileTimes::new().set_modified(marker)).unwrap();
        drop(file);
        let modified = std::fs::metadata(&path).unwrap().modified().unwrap();
        write(volume.path(), &edited).unwrap();
        assert_eq!(std::fs::metadata(&path).unwrap().modified().unwrap(), modified);

        let mut next = edited.clone();
        next.dev.as_mut().unwrap().position = WaveformPosition::Left;
        write_changes(volume.path(), &edited, &next).unwrap();
        assert_eq!(read(volume.path()).unwrap(), next);
        let mut changed_unknown = next.dev.clone().unwrap();
        changed_unknown.file[BODY_AT + 18] ^= 1;
        assert_ne!(next.dev.unwrap(), changed_unknown);
    }

    #[test]
    fn display_only_write_and_stale_snapshot() {
        let volume = tempfile::tempdir().unwrap();
        let current = read(volume.path()).unwrap();
        let mut next = current.clone();
        next.dev = Some(DevSetting::default());
        write_changes(volume.path(), &current, &next).unwrap();
        assert_eq!(read(volume.path()).unwrap().dev, next.dev);
        assert!(!volume.path().join("PIONEER/rekordbox/exportLibrary.db").exists());
        assert!(write_changes(volume.path(), &current, &next).is_err());
    }

    #[test]
    fn all_library_settings_round_trip_and_display_does_not_rewrite_databases() {
        let volume = tempfile::tempdir().unwrap();
        rb_usb::engine::create_library(volume.path(), None, &[], None).unwrap();
        let current = read(volume.path()).unwrap();
        let mut next = current.clone();
        let library = next.library.as_mut().unwrap();
        library.device_name = "FRIDAY".into();
        library.background_color_type = 8;
        library.categories[0].visible = !library.categories[0].visible;
        library.sorts[0].visible = !library.sorts[0].visible;
        library.sub_column = Some(library.sorts[1].menu_item);
        library.colors[0].name = "Favorites".into();
        next.device_library_background = Some(4);
        write_changes(volume.path(), &current, &next).unwrap();
        let saved = read(volume.path()).unwrap();
        let library = saved.library.as_ref().unwrap();
        assert_eq!(library.device_name, "FRIDAY");
        assert_eq!(library.background_color_type, 8);
        assert_eq!(library.sub_column, next.library.as_ref().unwrap().sub_column);
        assert_eq!(library.categories, rb_onelibrary::settings::renumbered(&next.library.as_ref().unwrap().categories));
        assert_eq!(library.sorts, rb_onelibrary::settings::renumbered(&next.library.as_ref().unwrap().sorts));
        assert_eq!(library.colors[0].name, "Favorites");
        assert_eq!(saved.device_library_background, Some(4));
        let root = export_root(volume.path());
        let pdb = std::fs::read(root.join("rekordbox/export.pdb")).unwrap();
        let property = rb_pdb::Pdb::parse(&pdb).unwrap().property().unwrap();
        assert_eq!(property.device_name, "FRIDAY");
        let db = std::fs::read(root.join("rekordbox/exportLibrary.db")).unwrap();
        let mut display = saved.clone();
        display.dev = Some(DevSetting { color: WaveformColor::TriBand, ..Default::default() });
        write_changes(volume.path(), &saved, &display).unwrap();
        assert_eq!(std::fs::read(root.join("rekordbox/exportLibrary.db")).unwrap(), db);
        assert_eq!(std::fs::read(root.join("rekordbox/export.pdb")).unwrap(), pdb);
    }

    #[test]
    fn a_menu_change_is_written_into_export_pdb_too() {
        let volume = tempfile::tempdir().unwrap();
        rb_usb::engine::create_library(volume.path(), None, &[], None).unwrap();
        let current = read(volume.path()).unwrap();

        // BPM shown as a category and chosen as the column beside the title.
        let mut next = current.clone();
        let library = next.library.as_mut().unwrap();
        let bpm = library.categories.iter_mut().find(|c| c.menu_item == 5).unwrap();
        bpm.visible = true;
        bpm.seq = 11;
        library.sub_column = Some(5);
        write_changes(volume.path(), &current, &next).unwrap();

        let bytes = std::fs::read(export_root(volume.path()).join("rekordbox/export.pdb")).unwrap();
        let pdb = rb_pdb::Pdb::parse(&bytes).unwrap();
        let rows = |kind| {
            let table = pdb.table(kind).unwrap();
            pdb.rows(table).iter().map(|row| bytes[row.offset..row.offset + 8].to_vec()).collect::<Vec<_>>()
        };
        let categories = rows(rb_pdb::PageType::Categories);
        let sorts = rows(rb_pdb::PageType::Sorts);
        assert!(categories.contains(&vec![0x05, 0x00, 0x06, 0x00, 0x05, 0x00, 0x0b, 0x00]), "BPM shown eleventh");
        assert!(
            sorts.contains(&vec![0x05, 0x00, 0x04, 0x00, 0x02, 0x05, 0x00, 0x00]),
            "BPM the column beside the title"
        );
        assert!(sorts.contains(&vec![0x15, 0x00, 0x07, 0x00, 0x01, 0x00, 0x00, 0x00]), "COMMENTS no longer the column");
    }

    #[test]
    fn hidden_root_corruption_and_pending_recovery() {
        let volume = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(volume.path().join(".PIONEER")).unwrap();
        let current = read(volume.path()).unwrap();
        let mut next = current.clone();
        next.dev = Some(DevSetting::default());
        write_changes(volume.path(), &current, &next).unwrap();
        let path = volume.path().join(".PIONEER/DEVSETTING.DAT");
        assert!(path.exists());
        std::fs::write(&path, b"damaged").unwrap();
        assert!(read(volume.path()).is_err());
        assert!(write(volume.path(), &next).is_err());
        assert_eq!(std::fs::read(path).unwrap(), b"damaged");
        std::fs::create_dir(volume.path().join(".exportstudio-publication")).unwrap();
        assert!(read(volume.path()).unwrap_err().to_string().contains("recovery"));
        assert!(write(volume.path(), &next).is_err());
    }

    #[test]
    fn missing_mount_is_not_created() {
        let parent = tempfile::tempdir().unwrap();
        let missing = parent.path().join("unplugged");
        assert!(read(&missing).is_err());
        let current = read(parent.path()).unwrap();
        assert!(write(&missing, &current).is_err());
        assert!(!missing.exists());
    }

    #[cfg(unix)]
    #[test]
    fn linked_export_root_is_not_written() {
        let volume = tempfile::tempdir().unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(elsewhere.path(), volume.path().join("PIONEER")).unwrap();
        assert!(read(volume.path()).is_err());
        let current = read(elsewhere.path()).unwrap();
        assert!(write(volume.path(), &DeviceSettings { dev: Some(DevSetting::default()), ..current }).is_err());
        assert!(!elsewhere.path().join("DEVSETTING.DAT").exists());
    }
}
