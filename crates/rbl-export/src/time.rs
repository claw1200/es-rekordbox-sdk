//! The moments an export stamps on what it writes, in the forms rekordbox uses.

use std::time::{SystemTime, UNIX_EPOCH};

pub fn now() -> String {
    chrono::Utc::now().format(rb_model::TIMESTAMP_FORMAT).to_string()
}

pub fn unix_millis() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
}

/// Today's date where the machine is, `YYYY-MM-DD`.
///
/// The one place rekordbox writes local time rather than UTC: the date an
/// export was created, in `exportLibrary.db` and as the name of the day's
/// history. Late in the evening west of Greenwich the UTC date is already
/// tomorrow, which is how our exports came to be dated a day after
/// rekordbox's.
pub fn local_date() -> String {
    chrono::Local::now().format("%Y-%m-%d").to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn now_has_the_shape_rekordbox_writes() {
        let stamp = now();
        assert_eq!(stamp.len(), "2026-02-24 00:53:12.292 +00:00".len(), "{stamp}");
        assert!(stamp.ends_with(" +00:00"), "{stamp}");
        assert_eq!(stamp.as_bytes().get(19), Some(&b'.'));
    }

    #[test]
    fn the_local_date_is_within_a_day_of_utc() {
        let near: Vec<String> = [-1, 0, 1]
            .map(|days| (chrono::Utc::now() + chrono::Duration::days(days)).format("%Y-%m-%d").to_string())
            .into();
        assert!(near.contains(&local_date()), "{} is not near {near:?}", local_date());
    }
}
