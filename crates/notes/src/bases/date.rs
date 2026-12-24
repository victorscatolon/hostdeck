//! Civil dates, durations and Moment-style formats, all in local time with a fixed offset.
use std::fmt::Write;

pub const SECOND: i64 = 1000;
pub const MINUTE: i64 = 60 * SECOND;
pub const HOUR: i64 = 60 * MINUTE;
pub const DAY: i64 = 24 * HOUR;
/// Average month of the Gregorian calendar.
const MONTH: f64 = 30.436875 * DAY as f64;
/// Same range as in JavaScript.
const MAX: f64 = 8.64e15;

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
const WEEKDAYS: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];

/// Milliseconds since 1970 of the local clock, not of UTC.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Date {
    pub ms: i64,
    pub has_time: bool,
}

/// Months are apart because they have no fixed length.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Duration {
    pub months: f64,
    pub ms: f64,
}

pub struct Fields {
    pub year: i64,
    pub month: i64,
    pub day: i64,
    pub hour: i64,
    pub minute: i64,
    pub second: i64,
    pub milli: i64,
}

/// Days since 1970-01-01 (Howard Hinnant's algorithm).
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
}

fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month, doy - (153 * mp + 2) / 5 + 1)
}

fn days_in_month(year: i64, month: i64) -> i64 {
    match month {
        4 | 6 | 9 | 11 => 30,
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28,
        _ => 31,
    }
}

impl Date {
    pub fn from_utc(ms: f64, offset_minutes: i32) -> Option<Self> {
        let local = ms + f64::from(offset_minutes) * MINUTE as f64;
        Self::new(local, true)
    }
    fn new(ms: f64, has_time: bool) -> Option<Self> {
        (ms.abs() <= MAX).then_some(Self {
            ms: ms.floor() as i64,
            has_time,
        })
    }
    pub fn utc_ms(self, offset_minutes: i32) -> i64 {
        self.ms - i64::from(offset_minutes) * MINUTE
    }
    pub fn date(self) -> Self {
        Self {
            ms: self.ms.div_euclid(DAY) * DAY,
            has_time: false,
        }
    }
    pub fn fields(self) -> Fields {
        let (year, month, day) = civil_from_days(self.ms.div_euclid(DAY));
        let rest = self.ms.rem_euclid(DAY);
        Fields {
            year,
            month,
            day,
            hour: rest / HOUR,
            minute: rest / MINUTE % 60,
            second: rest / SECOND % 60,
            milli: rest % SECOND,
        }
    }

    /// `strict` wants the whole date, which is how a property is recognised as one.
    pub fn parse(text: &str, offset_minutes: i32, strict: bool) -> Option<Self> {
        let mut r = Reader(text.trim());
        let year = r.digits(4, 4)?;
        if !strict && r.0.is_empty() {
            return Self::civil(year, 1, 1);
        }
        r.eat("-")?;
        let min = if strict { 2 } else { 1 };
        let month = r.digits(min, 2)?;
        if !strict && r.0.is_empty() {
            return Self::civil(year, month, 1);
        }
        r.eat("-")?;
        let day = r.digits(min, 2)?;
        let mut date = Self::civil(year, month, day)?;
        if r.0.is_empty() {
            return Some(date);
        }
        r.eat("T").or_else(|| r.eat("t")).or_else(|| r.eat(" "))?;
        let hour = r.digits(min, 2)?;
        r.eat(":")?;
        let minute = r.digits(2, 2)?;
        let mut second = 0;
        let mut milli = 0;
        if r.eat(":").is_some() {
            second = r.digits(2, 2)?;
            if r.eat(".").is_some() {
                let len = r.0.bytes().take_while(u8::is_ascii_digit).count();
                let digits = r.0.get(..len).filter(|d| !d.is_empty())?;
                let three: String = digits.chars().chain("00".chars()).take(3).collect();
                milli = three.parse().ok()?;
                r.0 = &r.0[len..];
            }
        }
        if hour > 23 || minute > 59 || second > 59 {
            return None;
        }
        date.ms += hour * HOUR + minute * MINUTE + second * SECOND + milli;
        date.has_time = true;
        r.0 = r.0.trim_start();
        if r.0.is_empty() {
            return Some(date);
        }
        // With a zone, it is converted to the local one.
        let mut zone = 0;
        if r.eat("Z").or_else(|| r.eat("z")).is_none() {
            let sign = if r.eat("-").is_some() {
                -1
            } else {
                r.eat("+")?;
                1
            };
            let hours = r.digits(2, 2)?;
            let _ = r.eat(":");
            let minutes = if r.0.is_empty() { 0 } else { r.digits(2, 2)? };
            zone = sign * (hours * 60 + minutes);
        }
        date.ms += (i64::from(offset_minutes) - zone) * MINUTE;
        r.0.is_empty().then_some(date)
    }

    fn civil(year: i64, month: i64, day: i64) -> Option<Self> {
        let valid = (1..=12).contains(&month) && (1..=days_in_month(year, month)).contains(&day);
        valid.then(|| Self {
            ms: days_from_civil(year, month, day) * DAY,
            has_time: false,
        })
    }

    pub fn add(self, d: Duration, sign: f64) -> Option<Self> {
        let whole = d.months.trunc() * sign;
        let mut ms = self.ms;
        if whole != 0.0 {
            if whole.abs() > 4_000_000.0 {
                return None;
            }
            let f = self.fields();
            let months = f.year * 12 + f.month - 1 + whole as i64;
            let (year, month) = (months.div_euclid(12), months.rem_euclid(12) + 1);
            let day = f.day.min(days_in_month(year, month));
            ms = days_from_civil(year, month, day) * DAY + self.ms.rem_euclid(DAY);
        }
        let rest = d.ms + d.months.fract() * MONTH;
        let mut date = Self::new(ms as f64 + (rest * sign).round(), self.has_time)?;
        date.has_time |= date.ms.rem_euclid(DAY) != 0;
        Some(date)
    }

    /// With or without the time, as the date itself.
    pub fn iso(self) -> String {
        self.format(
            if self.has_time {
                "YYYY-MM-DD[T]HH:mm:ss"
            } else {
                "YYYY-MM-DD"
            },
            0,
        )
    }

    pub fn format(self, format: &str, offset_minutes: i32) -> String {
        let mut out = String::new();
        self.write(&mut out, format, offset_minutes);
        out
    }

    fn write(self, out: &mut String, format: &str, offset: i32) {
        const TOKENS: [&str; 60] = [
            "YYYYYY", "YYYYY", "YYYY", "YY", "Y", "Qo", "Q", "MMMM", "MMM", "MM", "Mo", "M",
            "DDDD", "DDDo", "DDD", "DD", "Do", "D", "dddd", "ddd", "dd", "do", "d", "e", "E", "ww",
            "wo", "w", "WW", "Wo", "W", "gggg", "gg", "GGGG", "GG", "HH", "H", "hh", "h", "kk",
            "k", "mm", "m", "ss", "s", "SSS", "SS", "S", "A", "a", "ZZ", "Z", "X", "x", "LTS",
            "LT", "LLLL", "LLL", "LL", "L",
        ];
        let f = self.fields();
        let days = self.ms.div_euclid(DAY);
        // 1970-01-01 was a Thursday.
        let weekday = (days + 4).rem_euclid(7);
        let day_of_year = days - days_from_civil(f.year, 1, 1) + 1;
        let hour12 = (f.hour + 11) % 12 + 1;
        let month = MONTHS[(f.month - 1).clamp(0, 11) as usize];
        let name = WEEKDAYS[weekday.clamp(0, 6) as usize];
        let mut rest = format;
        while let Some(c) = rest.chars().next() {
            if c == '['
                && let Some(end) = rest.find(']')
            {
                out.push_str(&rest[1..end]);
                rest = &rest[end + 1..];
                continue;
            }
            if c == '\\' {
                rest = &rest[1..];
                if let Some(escaped) = rest.chars().next() {
                    out.push(escaped);
                    rest = &rest[escaped.len_utf8()..];
                }
                continue;
            }
            let Some(token) = TOKENS.iter().find(|t| rest.starts_with(**t)) else {
                // Lowercase `l` is the short version of `L`.
                let run = rest.bytes().take_while(|b| *b == b'l').count().min(4);
                let short = [
                    "",
                    "M/D/YYYY",
                    "MMM D, YYYY",
                    "MMM D, YYYY h:mm A",
                    "ddd, MMM D, YYYY h:mm A",
                ];
                if run > 0 {
                    self.write(out, short[run], offset);
                    rest = &rest[run..];
                } else {
                    out.push(c);
                    rest = &rest[c.len_utf8()..];
                }
                continue;
            };
            rest = &rest[token.len()..];
            // Writing to a String cannot fail.
            let _ = match *token {
                "YYYYYY" => write!(out, "{:+07}", f.year),
                "YYYYY" => write!(out, "{:05}", f.year),
                "YYYY" => write!(out, "{:04}", f.year),
                "YY" => write!(out, "{:02}", f.year.rem_euclid(100)),
                "Y" => write!(out, "{}", f.year),
                "Qo" => write!(out, "{}", ordinal((f.month + 2) / 3)),
                "Q" => write!(out, "{}", (f.month + 2) / 3),
                "MMMM" => write!(out, "{month}"),
                "MMM" => write!(out, "{}", &month[..3]),
                "MM" => write!(out, "{:02}", f.month),
                "Mo" => write!(out, "{}", ordinal(f.month)),
                "M" => write!(out, "{}", f.month),
                "DDDD" => write!(out, "{day_of_year:03}"),
                "DDDo" => write!(out, "{}", ordinal(day_of_year)),
                "DDD" => write!(out, "{day_of_year}"),
                "DD" => write!(out, "{:02}", f.day),
                "Do" => write!(out, "{}", ordinal(f.day)),
                "D" => write!(out, "{}", f.day),
                "dddd" => write!(out, "{name}"),
                "ddd" => write!(out, "{}", &name[..3]),
                "dd" => write!(out, "{}", &name[..2]),
                "do" => write!(out, "{}", ordinal(weekday)),
                "d" | "e" => write!(out, "{weekday}"),
                "E" => write!(out, "{}", (weekday + 6) % 7 + 1),
                "ww" => write!(out, "{:02}", week(days, 0, 1).1),
                "wo" => write!(out, "{}", ordinal(week(days, 0, 1).1)),
                "w" => write!(out, "{}", week(days, 0, 1).1),
                "WW" => write!(out, "{:02}", week(days, 1, 4).1),
                "Wo" => write!(out, "{}", ordinal(week(days, 1, 4).1)),
                "W" => write!(out, "{}", week(days, 1, 4).1),
                "gggg" => write!(out, "{:04}", week(days, 0, 1).0),
                "gg" => write!(out, "{:02}", week(days, 0, 1).0.rem_euclid(100)),
                "GGGG" => write!(out, "{:04}", week(days, 1, 4).0),
                "GG" => write!(out, "{:02}", week(days, 1, 4).0.rem_euclid(100)),
                "HH" => write!(out, "{:02}", f.hour),
                "H" => write!(out, "{}", f.hour),
                "hh" => write!(out, "{hour12:02}"),
                "h" => write!(out, "{hour12}"),
                "kk" => write!(out, "{:02}", (f.hour + 23) % 24 + 1),
                "k" => write!(out, "{}", (f.hour + 23) % 24 + 1),
                "mm" => write!(out, "{:02}", f.minute),
                "m" => write!(out, "{}", f.minute),
                "ss" => write!(out, "{:02}", f.second),
                "s" => write!(out, "{}", f.second),
                "SSS" => write!(out, "{:03}", f.milli),
                "SS" => write!(out, "{:02}", f.milli / 10),
                "S" => write!(out, "{}", f.milli / 100),
                "A" => write!(out, "{}", if f.hour < 12 { "AM" } else { "PM" }),
                "a" => write!(out, "{}", if f.hour < 12 { "am" } else { "pm" }),
                "Z" | "ZZ" => {
                    let sign = if offset < 0 { '-' } else { '+' };
                    let colon = if *token == "Z" { ":" } else { "" };
                    let minutes = offset.unsigned_abs();
                    write!(out, "{sign}{:02}{colon}{:02}", minutes / 60, minutes % 60)
                }
                "X" => write!(out, "{}", self.utc_ms(offset).div_euclid(SECOND)),
                "x" => write!(out, "{}", self.utc_ms(offset)),
                long => {
                    let format = match long {
                        "LTS" => "h:mm:ss A",
                        "LT" => "h:mm A",
                        "LLLL" => "dddd, MMMM D, YYYY h:mm A",
                        "LLL" => "MMMM D, YYYY h:mm A",
                        "LL" => "MMMM D, YYYY",
                        _ => "MM/DD/YYYY",
                    };
                    self.write(out, format, offset);
                    Ok(())
                }
            };
        }
    }

    /// Such as `3 days ago`.
    pub fn relative(self, now: Self) -> String {
        let text = humanize((self.ms - now.ms) as f64);
        if self.ms > now.ms {
            format!("in {text}")
        } else {
            format!("{text} ago")
        }
    }
}

/// Year and week. `first` is the first day of the week and `january` the day of January that is
/// always in week 1.
fn week(days: i64, first: i64, january: i64) -> (i64, i64) {
    let start = |year: i64| {
        let day = days_from_civil(year, 1, january);
        day - (day + 4 - first).rem_euclid(7)
    };
    let year = civil_from_days(days).0;
    let year = if days >= start(year + 1) {
        year + 1
    } else if days < start(year) {
        year - 1
    } else {
        year
    };
    (year, (days - start(year)) / 7 + 1)
}

fn ordinal(n: i64) -> String {
    let suffix = match (n % 10, n % 100) {
        (_, 11..=13) => "th",
        (1, _) => "st",
        (2, _) => "nd",
        (3, _) => "rd",
        _ => "th",
    };
    format!("{n}{suffix}")
}

/// With the thresholds of Moment.
fn humanize(ms: f64) -> String {
    let ms = ms.abs();
    let seconds = (ms / SECOND as f64).round();
    let minutes = (ms / MINUTE as f64).round();
    let hours = (ms / HOUR as f64).round();
    let days = (ms / DAY as f64).round();
    let months = (ms / MONTH).round();
    let years = (ms / (MONTH * 12.0)).round();
    match () {
        () if seconds < 45.0 => "a few seconds".into(),
        () if minutes <= 1.0 => "a minute".into(),
        () if minutes < 45.0 => format!("{minutes} minutes"),
        () if hours <= 1.0 => "an hour".into(),
        () if hours < 22.0 => format!("{hours} hours"),
        () if days <= 1.0 => "a day".into(),
        () if days < 26.0 => format!("{days} days"),
        () if months <= 1.0 => "a month".into(),
        () if months < 11.0 => format!("{months} months"),
        () if years <= 1.0 => "a year".into(),
        () => format!("{years} years"),
    }
}

impl Duration {
    pub fn from_ms(ms: f64) -> Self {
        Self { months: 0.0, ms }
    }
    /// `1 week`, `7d`, `-2h` or several together, such as `1d 12h`.
    pub fn parse(text: &str) -> Option<Self> {
        let mut rest = text.trim();
        let mut total = Self::from_ms(0.0);
        if rest.is_empty() {
            return None;
        }
        while !rest.is_empty() {
            let len = rest
                .char_indices()
                .find(|(i, c)| !(c.is_ascii_digit() || *c == '.' || *i == 0 && "+-".contains(*c)))
                .map_or(rest.len(), |(i, _)| i);
            let amount: f64 = rest[..len].parse().ok()?;
            rest = rest[len..].trim_start();
            let len = rest
                .find(|c: char| !c.is_ascii_alphabetic())
                .unwrap_or(rest.len());
            let unit = &rest[..len];
            rest = rest[len..].trim_start_matches([' ', ',']);
            let ms = match unit {
                "M" => {
                    total.months += amount;
                    continue;
                }
                "m" => MINUTE,
                _ => match unit.to_ascii_lowercase().as_str() {
                    "y" | "year" | "years" => {
                        total.months += amount * 12.0;
                        continue;
                    }
                    "month" | "months" => {
                        total.months += amount;
                        continue;
                    }
                    "w" | "week" | "weeks" => 7 * DAY,
                    "d" | "day" | "days" => DAY,
                    "h" | "hour" | "hours" => HOUR,
                    "minute" | "minutes" => MINUTE,
                    "s" | "second" | "seconds" => SECOND,
                    "ms" | "millisecond" | "milliseconds" => 1,
                    _ => return None,
                },
            };
            total.ms += amount * ms as f64;
        }
        Some(total)
    }
    pub fn total_ms(self) -> f64 {
        self.months * MONTH + self.ms
    }
    pub fn scale(self, by: f64) -> Self {
        Self {
            months: self.months * by,
            ms: self.ms * by,
        }
    }
    /// Whole length in the unit, with decimals.
    pub fn field(self, name: &str) -> Option<f64> {
        let ms = self.total_ms();
        Some(match name {
            "years" if self.ms == 0.0 => self.months / 12.0,
            "months" if self.ms == 0.0 => self.months,
            "years" => ms / (MONTH * 12.0),
            "months" => ms / MONTH,
            "weeks" => ms / (7 * DAY) as f64,
            "days" => ms / DAY as f64,
            "hours" => ms / HOUR as f64,
            "minutes" => ms / MINUTE as f64,
            "seconds" => ms / SECOND as f64,
            "milliseconds" => ms,
            _ => return None,
        })
    }
    pub fn text(self) -> String {
        let text = humanize(self.total_ms());
        if self.total_ms() < 0.0 {
            format!("-{text}")
        } else {
            text
        }
    }
}

struct Reader<'a>(&'a str);

impl Reader<'_> {
    fn eat(&mut self, text: &str) -> Option<()> {
        self.0 = self.0.strip_prefix(text)?;
        Some(())
    }
    fn digits(&mut self, min: usize, max: usize) -> Option<i64> {
        let len = self
            .0
            .bytes()
            .take(max)
            .take_while(u8::is_ascii_digit)
            .count();
        if len < min {
            return None;
        }
        let value = self.0[..len].parse().ok()?;
        self.0 = &self.0[len..];
        Some(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn date(text: &str) -> Date {
        Date::parse(text, 0, false).unwrap()
    }

    #[test]
    fn civil_days_round_trip() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(days_from_civil(2000, 3, 1), 11_017);
        for days in (-800_000..800_000).step_by(13) {
            let (y, m, d) = civil_from_days(days);
            assert_eq!(days_from_civil(y, m, d), days);
        }
    }

    #[test]
    fn parses() {
        assert_eq!(date("2024-05-01").iso(), "2024-05-01");
        assert_eq!(date("2024-05-01 9:05").iso(), "2024-05-01T09:05:00");
        assert_eq!(date("2024-05").iso(), "2024-05-01");
        assert_eq!(date("2024-05-01T10:00:00.25").fields().milli, 250);
        let zoned = Date::parse("2024-05-01T01:00:00Z", -180, true).unwrap();
        assert_eq!(zoned.iso(), "2024-04-30T22:00:00");
        let zoned = Date::parse("2024-05-01T01:00+02:00", 0, true).unwrap();
        assert_eq!(zoned.iso(), "2024-04-30T23:00:00");
        for bad in [
            "",
            "2024",
            "2024-05",
            "2024-5-1",
            "2024-02-30",
            "2024-13-01",
            "2024-05-01x",
            "2024-05-01 25:00",
            "2024-05-01T10:00:00.",
            "2024-05-01 é",
        ] {
            assert_eq!(Date::parse(bad, 0, true), None, "{bad}");
        }
    }

    #[test]
    fn formats() {
        let d = date("2024-01-05 15:04:09.078");
        for (format, expected) in [
            ("YYYY-MM-DD HH:mm:ss", "2024-01-05 15:04:09"),
            ("YY M D H h m s", "24 1 5 15 3 4 9"),
            (
                "MMMM MMM Do dddd ddd dd d E",
                "January Jan 5th Friday Fri Fr 5 5",
            ),
            ("DDD DDDD Q", "5 005 1"),
            ("hh:mm A a", "03:04 PM pm"),
            ("SSS SS S", "078 07 0"),
            ("GGGG-[W]WW gggg w", "2024-W01 2024 1"),
            ("[Today is] dddd", "Today is Friday"),
            ("L LL LT", "01/05/2024 January 5, 2024 3:04 PM"),
            ("l", "1/5/2024"),
            ("LLLL", "Friday, January 5, 2024 3:04 PM"),
            ("Z ZZ", "-03:00 -0300"),
            ("X", "1704477849"),
            ("é ]", "é ]"),
        ] {
            assert_eq!(d.format(format, -180), expected, "{format}");
        }
    }

    #[test]
    fn weeks() {
        for (day, iso) in [
            ("2021-01-03", "2020-53"),
            ("2021-01-04", "2021-01"),
            ("2024-12-30", "2025-01"),
            ("2026-12-31", "2026-53"),
        ] {
            assert_eq!(date(day).format("GGGG-WW", 0), iso, "{day}");
        }
        assert_eq!(date("2024-12-29").format("gggg-ww", 0), "2025-01");
        assert_eq!(date("2024-12-28").format("gggg-ww", 0), "2024-52");
    }

    #[test]
    fn adds() {
        let add = |d: &str, by: &str, sign| {
            date(d)
                .add(Duration::parse(by).unwrap(), sign)
                .unwrap()
                .iso()
        };
        assert_eq!(add("2024-01-31", "1M", 1.0), "2024-02-29");
        assert_eq!(add("2024-03-31", "1 month", -1.0), "2024-02-29");
        assert_eq!(add("2024-02-29", "1y", 1.0), "2025-02-28");
        assert_eq!(add("2024-01-01", "1 week", -1.0), "2023-12-25");
        assert_eq!(add("2024-01-01", "90m", 1.0), "2024-01-01T01:30:00");
        assert_eq!(add("2024-01-01", "1d 12h", 1.0), "2024-01-02T12:00:00");
        let far = Duration::parse("999999999y").unwrap();
        assert_eq!(date("2024-01-01").add(far, 1.0), None);
    }

    #[test]
    fn durations() {
        assert_eq!(
            Duration::parse("2 hours").unwrap().field("minutes"),
            Some(120.0)
        );
        assert_eq!(Duration::parse("1M").unwrap().field("months"), Some(1.0));
        assert_eq!(Duration::parse("1.5d").unwrap().field("hours"), Some(36.0));
        assert_eq!(Duration::parse("2y").unwrap().field("years"), Some(2.0));
        for bad in ["", "7", "d", "7 parsecs", "é", "1..d", "-"] {
            assert_eq!(Duration::parse(bad), None, "{bad}");
        }
        assert_eq!(Duration::parse("3d").unwrap().text(), "3 days");
    }

    #[test]
    fn relative() {
        let now = date("2024-06-15 12:00");
        for (day, expected) in [
            ("2024-06-15 11:59:50", "a few seconds ago"),
            ("2024-06-15 11:30", "30 minutes ago"),
            ("2024-06-15 14:00", "in 2 hours"),
            ("2024-06-12 12:00", "3 days ago"),
            ("2024-07-15 12:00", "in a month"),
            ("2020-06-15 12:00", "4 years ago"),
        ] {
            assert_eq!(date(day).relative(now), expected);
        }
    }
}
