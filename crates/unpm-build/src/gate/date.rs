//! UTC calendar date parsing and exception expiry checks without extra dependencies.

use anyhow::{Result, bail};
use std::fmt;
use std::time::{SystemTime, UNIX_EPOCH};

/// Proleptic Gregorian calendar date (`YYYY-MM-DD`).
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Date {
    pub year: i32,
    pub month: u8,
    pub day: u8,
}

fn is_leap_year(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || (year % 400 == 0)
}

fn days_in_month(year: i32, month: u8) -> u8 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap_year(year) => 29,
        2 => 28,
        _ => 0,
    }
}

/// Howard Hinnant's `civil_from_days` algorithm: days since 1970-01-01 to Gregorian date.
fn civil_from_days(z: i64) -> Date {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64; // [0, 146096]
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365; // [0, 399]
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // [0, 365]
    let mp = (5 * doy + 2) / 153; // [0, 11]
    let d = doy - (153 * mp + 2) / 5 + 1; // [1, 31]
    let m = if mp < 10 { mp + 3 } else { mp - 9 }; // [1, 12]
    let year = (y + if m <= 2 { 1 } else { 0 }) as i32;
    Date {
        year,
        month: m as u8,
        day: d as u8,
    }
}

impl Date {
    /// Strictly parse a `YYYY-MM-DD` date string.
    pub fn parse(s: &str) -> Result<Self> {
        let bytes = s.as_bytes();
        if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
            bail!("invalid date {s:?}: expected YYYY-MM-DD");
        }
        let year_str = &s[0..4];
        let month_str = &s[5..7];
        let day_str = &s[8..10];
        if !year_str.bytes().all(|b| b.is_ascii_digit())
            || !month_str.bytes().all(|b| b.is_ascii_digit())
            || !day_str.bytes().all(|b| b.is_ascii_digit())
        {
            bail!("invalid date {s:?}: expected ASCII digits in YYYY-MM-DD");
        }
        let year: i32 = year_str.parse()?;
        let month: u8 = month_str.parse()?;
        let day: u8 = day_str.parse()?;
        if !(1..=12).contains(&month) {
            bail!("invalid month in date {s:?}");
        }
        let max_day = days_in_month(year, month);
        if day < 1 || day > max_day {
            bail!("invalid day in date {s:?}");
        }
        Ok(Self { year, month, day })
    }

    /// Return the current UTC calendar date.
    pub fn today_utc() -> Result<Self> {
        let dur = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|e| anyhow::anyhow!("system clock before Unix epoch: {e}"))?;
        let days = (dur.as_secs() / 86_400) as i64;
        Ok(civil_from_days(days))
    }
}

impl fmt::Display for Date {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }
}

/// Validate that an exception has a non-empty reason, valid expiry date, and has not expired.
pub fn check_exception_valid(id: &str, reason: &str, expires: &str, as_of: Date) -> Result<()> {
    if reason.trim().is_empty() {
        bail!("exception {id:?} must include a non-empty reason");
    }
    let exp = Date::parse(expires)
        .map_err(|e| anyhow::anyhow!("exception {id:?} has invalid expires date: {e}"))?;
    if as_of > exp {
        bail!("exception {id:?} expired on {exp} (checked as of {as_of})");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_valid_and_rejects_invalid_dates() {
        assert_eq!(
            Date::parse("2026-12-23").unwrap(),
            Date {
                year: 2026,
                month: 12,
                day: 23
            }
        );
        assert_eq!(Date::parse("2024-02-29").unwrap().to_string(), "2024-02-29");
        assert_eq!(Date::parse("2000-02-29").unwrap().to_string(), "2000-02-29");
        assert!(Date::parse("2025-02-29").is_err());
        assert!(Date::parse("1900-02-29").is_err());
        assert!(Date::parse("2026-04-31").is_err());
        assert!(Date::parse("2026-13-01").is_err());
        assert!(Date::parse("2026-00-10").is_err());
        assert!(Date::parse("2026-1-1").is_err());
        assert!(Date::parse("2026-12-23T00:00:00Z").is_err());
    }

    #[test]
    fn civil_from_days_matches_known_dates() {
        assert_eq!(civil_from_days(0).to_string(), "1970-01-01");
        assert_eq!(civil_from_days(-1).to_string(), "1969-12-31");
        assert_eq!(civil_from_days(10_957).to_string(), "2000-01-01");
        assert_eq!(civil_from_days(19_782).to_string(), "2024-02-29");
        assert_eq!(civil_from_days(20_810).to_string(), "2026-12-23");
    }

    #[test]
    fn exception_expiry_enforced() {
        let as_of = Date::parse("2026-12-23").unwrap();
        assert!(check_exception_valid("EX-1", "waiting for upstream", "2026-12-23", as_of).is_ok());
        assert!(check_exception_valid("EX-1", "waiting for upstream", "2027-01-01", as_of).is_ok());
        assert!(check_exception_valid("EX-1", "waiting for upstream", "2026-12-22", as_of).is_err());
        assert!(check_exception_valid("EX-1", "   ", "2027-01-01", as_of).is_err());
        assert!(check_exception_valid("EX-1", "reason", "not-a-date", as_of).is_err());
    }
}
