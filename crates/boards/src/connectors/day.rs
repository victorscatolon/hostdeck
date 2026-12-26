//! Tools that keep a deadline as a moment, when the app only shows the day.
use jiff::civil::Date;
use jiff::tz::TimeZone;
use jiff::{Error, Timestamp};

/// Day of a moment where the user is, as `YYYY-MM-DD`.
pub fn of(moment: &str, zone: TimeZone) -> Option<String> {
    let at: Timestamp = moment.parse().ok()?;
    Some(at.to_zoned_datetime(zone).date().to_string())
}

/// Noon of the day where the user is, which is the same day for almost everyone else.
pub fn noon(day: &str, zone: TimeZone) -> Result<String, Error> {
    let day: Date = day.parse()?;
    Ok(day
        .at(12, 0, 0, 0)
        .to_zoned_datetime(zone)?
        .timestamp()
        .to_string())
}

pub fn millis(moment: &str) -> Option<u64> {
    let at: Timestamp = moment.parse().ok()?;
    u64::try_from(at.as_millisecond()).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::tz::offset;

    #[test]
    fn the_day_is_the_one_of_the_user() {
        let west = || TimeZone::fixed(offset(-3));
        assert_eq!(
            of("2026-01-11T01:00:00.000Z", west()).as_deref(),
            Some("2026-01-10")
        );
        let noon = noon("2026-01-10", west()).unwrap();
        assert_eq!(noon, "2026-01-10T15:00:00Z");
        assert_eq!(of(&noon, west()).as_deref(), Some("2026-01-10"));
        assert_eq!(of("", west()), None);
        assert!(super::noon("10/01/2026", west()).is_err());
        assert_eq!(millis("1970-01-01T00:00:01.500Z"), Some(1500));
    }
}
