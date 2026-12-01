//! The song structure (`PSSI`): the phrases rekordbox draws above the waveform, laid out as
//! Deep Symmetry's ANLZ notes describe.

use std::fmt;

use crate::{Anlz, Section};

use crate::decode::{be16, be32};
use crate::PHRASE_TAG;

const ENTRY_BYTES_IN_HEADER: usize = 0;
const ENTRY_COUNT_IN_HEADER: usize = 4;
/// The body starts inside the tag header and runs on through the payload.
const BODY_IN_HEADER: usize = 6;

const END_BEAT_IN_BODY: usize = 8;
const ENTRIES_IN_BODY: usize = 14;
const SMALLEST_ENTRY: usize = 24;

const FIRST_BEAT_IN_ENTRY: usize = 2;
const KIND_IN_ENTRY: usize = 4;
const INTRO_CHORUS_OUTRO_VARIANT_IN_ENTRY: usize = 0x07;
const IS_UP_3_IN_ENTRY: usize = 0x09;
const IS_UP_2_IN_ENTRY: usize = 0x13;
const HAS_FILL_IN_IN_ENTRY: usize = 0x15;
const FILL_IN_BEAT_IN_ENTRY: usize = 0x16;

/// rekordbox 6 XORs the body with this pad, every byte raised by the phrase count. rekordbox 7
/// leaves the files in its own library plain, and nothing in the file says which it is.
const MASK: [u8; 19] =
    [0xCB, 0xE1, 0xEE, 0xFA, 0xE5, 0xEE, 0xAD, 0xEE, 0xE9, 0xD2, 0xE9, 0xEB, 0xE1, 0xE9, 0xF3, 0xE8, 0xE9, 0xF4, 0xE1];

/// The character rekordbox gives the whole track, which decides what each phrase kind means.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mood {
    High,
    Mid,
    Low,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PhraseKind {
    Intro,
    Verse,
    Up,
    Down,
    Bridge,
    Chorus,
    Outro,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Phrase {
    /// 1-based, counting the beats of the `PQTZ` grid.
    pub first_beat: u16,
    /// `None` for a kind rekordbox has no name for.
    pub kind: Option<PhraseKind>,
    pub variant: Option<u8>,
    pub fill_in_beat: Option<u16>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SongStructure {
    pub mood: Mood,
    /// Where the last phrase ends; the audio may run on past it.
    pub end_beat: u16,
    pub phrases: Vec<Phrase>,
}

impl fmt::Display for Phrase {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = match self.kind {
            None => "?",
            Some(PhraseKind::Intro) => "INTRO",
            Some(PhraseKind::Verse) => "VERSE",
            Some(PhraseKind::Up) => "UP",
            Some(PhraseKind::Down) => "DOWN",
            Some(PhraseKind::Bridge) => "BRIDGE",
            Some(PhraseKind::Chorus) => "CHORUS",
            Some(PhraseKind::Outro) => "OUTRO",
        };
        match self.variant {
            Some(variant) => write!(f, "{name} {variant}"),
            None => f.write_str(name),
        }
    }
}

/// The song structure, or none when the file has no readable `PSSI`.
#[must_use]
pub fn song_structure(ext: &Anlz) -> Option<SongStructure> {
    let section = ext.section(PHRASE_TAG)?;
    let entry_bytes = be32(&section.header, ENTRY_BYTES_IN_HEADER)? as usize;
    let phrase_count = be16(&section.header, ENTRY_COUNT_IN_HEADER)?;
    if entry_bytes < SMALLEST_ENTRY {
        return None;
    }
    let mut body = [section.header.get(BODY_IN_HEADER..)?, &section.payload].concat();
    let mood = if let Some(mood) = read_mood(&body) {
        mood
    } else {
        unmask(&mut body, phrase_count);
        read_mood(&body)?
    };
    let phrases = body
        .get(ENTRIES_IN_BODY..)?
        .chunks_exact(entry_bytes)
        .take(usize::from(phrase_count))
        .filter_map(|entry| read_phrase(mood, entry))
        .collect();
    Some(SongStructure { mood, end_beat: be16(&body, END_BEAT_IN_BODY)?, phrases })
}

fn read_mood(body: &[u8]) -> Option<Mood> {
    let code = be16(body, 0)?;
    [Mood::High, Mood::Mid, Mood::Low].into_iter().find(|&mood| mood_code(mood) == code)
}

fn unmask(body: &mut [u8], phrase_count: u16) {
    let raise = phrase_count.to_be_bytes()[1];
    for (byte, pad) in body.iter_mut().zip(MASK.iter().cycle()) {
        *byte ^= pad.wrapping_add(raise);
    }
}

fn read_phrase(mood: Mood, entry: &[u8]) -> Option<Phrase> {
    let (kind, variant) = kind_and_variant(mood, be16(entry, KIND_IN_ENTRY)?, entry);
    let has_fill_in = entry.get(HAS_FILL_IN_IN_ENTRY).is_some_and(|&flag| flag != 0);
    Some(Phrase {
        first_beat: be16(entry, FIRST_BEAT_IN_ENTRY)?,
        kind,
        variant,
        fill_in_beat: if has_fill_in { be16(entry, FILL_IN_BEAT_IN_ENTRY) } else { None },
    })
}

fn kind_and_variant(mood: Mood, kind: u16, entry: &[u8]) -> (Option<PhraseKind>, Option<u8>) {
    let flag = |at: usize| entry.get(at).copied().unwrap_or(0);
    let first_or_second = if flag(INTRO_CHORUS_OUTRO_VARIANT_IN_ENTRY) == 1 { 1 } else { 2 };
    let up_variant = if flag(IS_UP_3_IN_ENTRY) != 0 {
        3
    } else if flag(IS_UP_2_IN_ENTRY) != 0 {
        2
    } else {
        1
    };
    match (mood, kind) {
        (Mood::High, 1) => (Some(PhraseKind::Intro), Some(first_or_second)),
        (Mood::High, 2) => (Some(PhraseKind::Up), Some(up_variant)),
        (Mood::High, 3) => (Some(PhraseKind::Down), None),
        (Mood::High, 5) => (Some(PhraseKind::Chorus), Some(first_or_second)),
        (Mood::High, 6) => (Some(PhraseKind::Outro), Some(first_or_second)),
        (Mood::Mid | Mood::Low, 1) => (Some(PhraseKind::Intro), None),
        (Mood::Mid, 2..=7) => (Some(PhraseKind::Verse), u8::try_from(kind - 1).ok()),
        (Mood::Low, 2..=4) => (Some(PhraseKind::Verse), Some(1)),
        (Mood::Low, 5..=7) => (Some(PhraseKind::Verse), Some(2)),
        (Mood::Mid | Mood::Low, 8) => (Some(PhraseKind::Bridge), None),
        (Mood::Mid | Mood::Low, 9) => (Some(PhraseKind::Chorus), None),
        (Mood::Mid | Mood::Low, 10) => (Some(PhraseKind::Outro), None),
        _ => (None, None),
    }
}

/// The flags beside the stored kind that pick a high-mood phrase's numbered variant.
#[derive(Default)]
struct VariantFlags {
    first_intro_chorus_or_outro: bool,
    is_up_2: bool,
    is_up_3: bool,
}

/// The stored kind of a phrase, or none for a kind the mood has no slot for (an `UP` in a mid-mood
/// track, say).
fn stored_kind(mood: Mood, kind: PhraseKind, variant: Option<u8>) -> Option<(u16, VariantFlags)> {
    let first = VariantFlags { first_intro_chorus_or_outro: variant != Some(2), ..VariantFlags::default() };
    let plain = |stored: u16| Some((stored, VariantFlags::default()));
    match (mood, kind) {
        (Mood::High, PhraseKind::Intro) => Some((1, first)),
        (Mood::High, PhraseKind::Up) => Some((
            2,
            VariantFlags { is_up_2: variant == Some(2), is_up_3: variant == Some(3), ..VariantFlags::default() },
        )),
        (Mood::High, PhraseKind::Down) => plain(3),
        (Mood::High, PhraseKind::Chorus) => Some((5, first)),
        (Mood::High, PhraseKind::Outro) => Some((6, first)),
        (Mood::Mid | Mood::Low, PhraseKind::Intro) => plain(1),
        (Mood::Mid, PhraseKind::Verse) => plain(u16::from(variant.unwrap_or(1).clamp(1, 6)) + 1),
        (Mood::Low, PhraseKind::Verse) => plain(if variant == Some(2) { 5 } else { 2 }),
        (Mood::Mid | Mood::Low, PhraseKind::Bridge) => plain(8),
        (Mood::Mid | Mood::Low, PhraseKind::Chorus) => plain(9),
        (Mood::Mid | Mood::Low, PhraseKind::Outro) => plain(10),
        _ => None,
    }
}

fn mood_code(mood: Mood) -> u16 {
    match mood {
        Mood::High => 1,
        Mood::Mid => 2,
        Mood::Low => 3,
    }
}

/// `section` masked as rekordbox masks a phrase tag on a stick. A tag that is already masked, or isn't a
/// phrase tag, comes back unchanged.
#[must_use]
pub fn masked_for_export(section: &Section) -> Section {
    let plain = section.tag.0 == *PHRASE_TAG
        && section
            .header
            .get(BODY_IN_HEADER..)
            .is_some_and(|body| read_mood(&[body, &section.payload].concat()).is_some());
    let Some(phrase_count) = be16(&section.header, ENTRY_COUNT_IN_HEADER).filter(|_| plain) else {
        return section.clone();
    };
    let mut body = [&section.header[BODY_IN_HEADER..], &section.payload].concat();
    unmask(&mut body, phrase_count);
    let (header_body, payload) = body.split_at(section.header.len() - BODY_IN_HEADER);
    Section::new(PHRASE_TAG, [&section.header[..BODY_IN_HEADER], header_body].concat(), payload.to_vec())
}

/// A `PSSI` tag holding `structure`, unmasked as rekordbox 7 writes into its own library. Phrases
/// of a kind the mood has no slot for are left out.
#[must_use]
pub fn song_structure_tag(structure: &SongStructure) -> Section {
    let entries: Vec<[u8; SMALLEST_ENTRY]> = structure
        .phrases
        .iter()
        .filter_map(|phrase| Some((phrase, stored_kind(structure.mood, phrase.kind?, phrase.variant)?)))
        .enumerate()
        .map(|(index, (phrase, (kind, flags)))| {
            let mut entry = [0u8; SMALLEST_ENTRY];
            entry[..2].copy_from_slice(&u16::try_from(index + 1).unwrap_or(u16::MAX).to_be_bytes());
            entry[FIRST_BEAT_IN_ENTRY..FIRST_BEAT_IN_ENTRY + 2].copy_from_slice(&phrase.first_beat.to_be_bytes());
            entry[KIND_IN_ENTRY..KIND_IN_ENTRY + 2].copy_from_slice(&kind.to_be_bytes());
            entry[INTRO_CHORUS_OUTRO_VARIANT_IN_ENTRY] = u8::from(flags.first_intro_chorus_or_outro);
            entry[IS_UP_2_IN_ENTRY] = u8::from(flags.is_up_2);
            entry[IS_UP_3_IN_ENTRY] = u8::from(flags.is_up_3);
            if let Some(beat) = phrase.fill_in_beat {
                entry[HAS_FILL_IN_IN_ENTRY] = 1;
                entry[FILL_IN_BEAT_IN_ENTRY..].copy_from_slice(&beat.to_be_bytes());
            }
            entry
        })
        .collect();

    let mut header = u32::try_from(SMALLEST_ENTRY).unwrap_or(u32::MAX).to_be_bytes().to_vec();
    header.extend(u16::try_from(entries.len()).unwrap_or(u16::MAX).to_be_bytes());
    header.extend(mood_code(structure.mood).to_be_bytes());
    header.resize(BODY_IN_HEADER + END_BEAT_IN_BODY, 0);
    header.extend(structure.end_beat.to_be_bytes());
    header.resize(BODY_IN_HEADER + ENTRIES_IN_BODY, 0);
    Section::new(PHRASE_TAG, header, entries.concat())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    struct Entry {
        first_beat: u16,
        kind: u16,
        intro_chorus_outro_variant: u8,
        is_up_2: u8,
        is_up_3: u8,
        fill_in_beat: Option<u16>,
    }

    fn entry(first_beat: u16, kind: u16) -> Entry {
        Entry { first_beat, kind, intro_chorus_outro_variant: 0, is_up_2: 0, is_up_3: 0, fill_in_beat: None }
    }

    fn pssi(mood: u16, end_beat: u16, entries: &[Entry], masked: bool) -> Vec<u8> {
        let count = u16::try_from(entries.len()).unwrap();
        let mut body = mood.to_be_bytes().to_vec();
        body.extend([0; 6]);
        body.extend(end_beat.to_be_bytes());
        body.extend([0; 4]);
        for (index, e) in entries.iter().enumerate() {
            let mut bytes = [0u8; SMALLEST_ENTRY];
            bytes[0..2].copy_from_slice(&u16::try_from(index + 1).unwrap().to_be_bytes());
            bytes[2..4].copy_from_slice(&e.first_beat.to_be_bytes());
            bytes[4..6].copy_from_slice(&e.kind.to_be_bytes());
            bytes[INTRO_CHORUS_OUTRO_VARIANT_IN_ENTRY] = e.intro_chorus_outro_variant;
            bytes[IS_UP_2_IN_ENTRY] = e.is_up_2;
            bytes[IS_UP_3_IN_ENTRY] = e.is_up_3;
            if let Some(beat) = e.fill_in_beat {
                bytes[HAS_FILL_IN_IN_ENTRY] = 1;
                bytes[FILL_IN_BEAT_IN_ENTRY..].copy_from_slice(&beat.to_be_bytes());
            }
            body.extend(bytes);
        }
        if masked {
            unmask(&mut body, count);
        }
        let mut header = u32::try_from(SMALLEST_ENTRY).unwrap().to_be_bytes().to_vec();
        header.extend(count.to_be_bytes());
        header.extend(&body[..ENTRIES_IN_BODY]);
        analysis_file(Section::new(PHRASE_TAG, header, body[ENTRIES_IN_BODY..].to_vec()))
    }

    fn analysis_file(section: Section) -> Vec<u8> {
        Anlz { header_extra: vec![0; 16], sections: vec![section] }.to_bytes()
    }

    fn read(data: &[u8]) -> Option<SongStructure> {
        song_structure(&crate::parse(data).unwrap())
    }

    fn written_and_read(structure: &SongStructure) -> SongStructure {
        read(&analysis_file(song_structure_tag(structure))).unwrap()
    }

    fn festival_anthem() -> Vec<Entry> {
        vec![
            Entry { intro_chorus_outro_variant: 1, ..entry(1, 1) },
            entry(65, 2),
            Entry { is_up_2: 1, ..entry(129, 2) },
            Entry { intro_chorus_outro_variant: 1, fill_in_beat: Some(253), ..entry(193, 5) },
            entry(257, 3),
            Entry { is_up_3: 1, ..entry(321, 2) },
            entry(385, 5),
            entry(449, 6),
        ]
    }

    fn labels(structure: &SongStructure) -> Vec<String> {
        structure.phrases.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn reads_a_high_mood_track_with_its_variants() {
        let structure = read(&pssi(1, 513, &festival_anthem(), false)).unwrap();
        assert_eq!(structure.mood, Mood::High);
        assert_eq!(structure.end_beat, 513);
        assert_eq!(labels(&structure), ["INTRO 1", "UP 1", "UP 2", "CHORUS 1", "DOWN", "UP 3", "CHORUS 2", "OUTRO 2"]);
        assert_eq!(structure.phrases[3].fill_in_beat, Some(253));
        assert_eq!(structure.phrases[4].first_beat, 257);
    }

    #[test]
    fn masked_and_plain_files_read_the_same() {
        let plain = read(&pssi(1, 513, &festival_anthem(), false));
        let masked = read(&pssi(1, 513, &festival_anthem(), true));
        assert_eq!(plain, masked);
    }

    #[test]
    fn mid_and_low_moods_name_verses_differently() {
        let entries = || vec![entry(1, 1), entry(33, 4), entry(65, 6), entry(97, 9), entry(129, 10)];
        let mid = read(&pssi(2, 161, &entries(), false)).unwrap();
        let low = read(&pssi(3, 161, &entries(), false)).unwrap();
        assert_eq!(labels(&mid), ["INTRO", "VERSE 3", "VERSE 5", "CHORUS", "OUTRO"]);
        assert_eq!(labels(&low), ["INTRO", "VERSE 1", "VERSE 2", "CHORUS", "OUTRO"]);
    }

    #[test]
    fn export_masking_matches_rekordbox_6_and_leaves_masked_tags_alone() {
        let plain = phrase_section(&pssi(1, 513, &festival_anthem(), false));
        let masked = masked_for_export(&plain);
        assert_eq!(analysis_file(masked.clone()), pssi(1, 513, &festival_anthem(), true));
        assert_eq!(masked_for_export(&masked), masked);
        let other = Section::new(b"PQTZ", vec![0; 12], vec![1, 2, 3]);
        assert_eq!(masked_for_export(&other), other);
    }

    fn phrase_section(file: &[u8]) -> Section {
        crate::parse(file).unwrap().sections.remove(0)
    }

    #[test]
    fn files_without_a_readable_structure_have_none() {
        let mut garbled = pssi(1, 513, &festival_anthem(), false);
        let body_start = 28 + 12 + BODY_IN_HEADER;
        garbled[body_start..body_start + 2].copy_from_slice(&7u16.to_be_bytes());
        assert_eq!(read(&garbled), None);
    }

    #[test]
    fn written_structures_read_back_unchanged() {
        for (mood, entries) in [
            (1, festival_anthem()),
            (2, vec![entry(1, 1), entry(33, 4), entry(65, 7), entry(97, 8), entry(129, 9), entry(161, 10)]),
            (3, vec![entry(1, 1), entry(33, 2), entry(65, 5), entry(97, 9), entry(129, 10)]),
        ] {
            let original = read(&pssi(mood, 513, &entries, false)).unwrap();
            assert_eq!(written_and_read(&original), original);
        }
    }

    #[test]
    fn written_tags_match_the_layout_rekordbox_7_writes() {
        let original = read(&pssi(1, 513, &festival_anthem(), false)).unwrap();
        assert_eq!(analysis_file(song_structure_tag(&original)), pssi(1, 513, &festival_anthem(), false));
    }

    #[test]
    fn phrases_the_mood_has_no_slot_for_are_left_out() {
        let phrase = |first_beat, kind| Phrase { first_beat, kind: Some(kind), variant: None, fill_in_beat: None };
        let mid = SongStructure {
            mood: Mood::Mid,
            end_beat: 97,
            phrases: vec![phrase(1, PhraseKind::Intro), phrase(33, PhraseKind::Up), phrase(65, PhraseKind::Chorus)],
        };
        let read = written_and_read(&mid);
        assert_eq!(read.phrases.iter().map(ToString::to_string).collect::<Vec<_>>(), ["INTRO", "CHORUS"]);
        assert_eq!(read.phrases[1].first_beat, 65);
    }
}
