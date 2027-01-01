//! The machine's time zone, for the one place JavaScript reads a clock time as
//! local: a date-time written without a zone. Read from the system's zone file
//! (TZif), so that no dependency and no `unsafe` call is needed.

use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};

/// Offsets from UTC, in milliseconds.
#[derive(Debug, Default, Clone)]
pub struct Zone {
    /// Before the first transition.
    first: i64,
    /// (instant, offset from it on), ascending.
    changes: Vec<(i64, i64)>,
}

impl Zone {
    fn offset_at(&self, utc_ms: i64) -> i64 {
        let n = self.changes.partition_point(|(at, _)| *at <= utc_ms);
        n.checked_sub(1)
            .and_then(|i| self.changes.get(i))
            .map_or(self.first, |(_, offset)| *offset)
    }

    /// The wall clock's reading at an instant, given as if it were UTC.
    pub fn local_of(&self, utc_ms: i64) -> i64 {
        utc_ms + self.offset_at(utc_ms)
    }

    /// The instant a wall clock reading names. A reading that happens twice is
    /// the earlier one; one the clock skips moves forward by the gap.
    pub fn utc_of(&self, local_ms: i64) -> i64 {
        const DAY: i64 = 86_400_000;
        let before = self.offset_at(local_ms - DAY);
        let after = self.offset_at(local_ms + DAY);
        let holds = |offset: i64| {
            let utc = local_ms - offset;
            (self.offset_at(utc) == offset).then_some(utc)
        };
        match (holds(before), holds(after)) {
            (Some(a), Some(b)) => a.min(b),
            (Some(a), None) => a,
            (None, Some(b)) => b,
            (None, None) => local_ms - before,
        }
    }

    /// The 64-bit block of a version 2+ zone file. The system's files list
    /// every change up to 2037; past that the last offset is kept.
    fn parse(data: &[u8]) -> Option<Zone> {
        fn be(bytes: &[u8]) -> i64 {
            let negative = bytes.first().is_some_and(|b| b & 0x80 != 0);
            bytes.iter().fold(if negative { -1 } else { 0 }, |n, b| {
                (n << 8) | i64::from(*b)
            })
        }
        // isut, isstd, leap, time, type, char counts.
        fn counts(data: &[u8], at: usize) -> Option<[usize; 6]> {
            let head = data.get(at..at.checked_add(44)?)?;
            if !head.starts_with(b"TZif") {
                return None;
            }
            let mut out = [0; 6];
            for (i, count) in out.iter_mut().enumerate() {
                *count = usize::try_from(be(head.get(20 + i * 4..24 + i * 4)?)).ok()?;
                if *count > data.len() {
                    return None;
                }
            }
            Some(out)
        }
        let [ut, std, leap, time, types, chars] = counts(data, 0)?;
        let second = 44 + time * 5 + types * 6 + chars + leap * 8 + std + ut;
        let [_, _, _, time, types, _] = counts(data, second)?;
        let times = data.get(second + 44..)?.get(..time * 8)?;
        let indexes = data.get(second + 44 + time * 8..)?.get(..time)?;
        let records = data.get(second + 44 + time * 9..)?.get(..types * 6)?;
        let offset = |i: usize| -> Option<i64> { Some(be(records.get(i * 6..i * 6 + 4)?) * 1000) };
        let changes = times
            .as_chunks::<8>()
            .0
            .iter()
            .zip(indexes)
            .map(|(at, i)| Some((be(at).saturating_mul(1000), offset(usize::from(*i))?)))
            .collect::<Option<Vec<_>>>()?;
        Some(Zone {
            first: offset(0)?,
            changes,
        })
    }

    /// `TZ` as Node takes it: unset is the machine's zone, a name is looked up,
    /// and anything unreadable is UTC.
    pub fn load(tz: Option<&str>) -> Zone {
        let path = match tz.map(|t| t.strip_prefix(':').unwrap_or(t)) {
            None => PathBuf::from("/etc/localtime"),
            Some(name) if name.starts_with('/') => PathBuf::from(name),
            Some("") => return Zone::default(),
            Some(name) => PathBuf::from("/usr/share/zoneinfo").join(name),
        };
        std::fs::read(path)
            .ok()
            .and_then(|data| Zone::parse(&data))
            .unwrap_or_default()
    }
}

static HELD: Mutex<Option<(Option<String>, Zone)>> = Mutex::new(None);

/// The machine's zone now.
pub fn here() -> Zone {
    Zone::load(std::env::var("TZ").ok().as_deref())
}

/// The UTC milliseconds of a local clock time given as if it were UTC.
pub fn utc_of_local(local_ms: i64) -> i64 {
    let tz = std::env::var("TZ").ok();
    let mut held = HELD.lock().unwrap_or_else(PoisonError::into_inner);
    if held.as_ref().is_none_or(|(of, _)| *of != tz) {
        let zone = Zone::load(tz.as_deref());
        *held = Some((tz, zone));
    }
    held.as_ref()
        .map_or(local_ms, |(_, zone)| zone.utc_of(local_ms))
}

/// The local clock reading of an instant, given as if it were UTC.
pub fn local_of_utc(utc_ms: i64) -> i64 {
    // Refreshes the held zone as a side effect.
    let _ = utc_of_local(utc_ms);
    let held = HELD.lock().unwrap_or_else(PoisonError::into_inner);
    held.as_ref()
        .map_or(utc_ms, |(_, zone)| zone.local_of(utc_ms))
}

fn written(zone: &Zone, utc_ms: i64) -> String {
    let local = zone.local_of(utc_ms);
    let minutes = (local - utc_ms) / 60_000;
    let sign = if minutes < 0 { '-' } else { '+' };
    let (h, m) = (minutes.abs() / 60, minutes.abs() % 60);
    let clock = crate::js::iso(local);
    format!("{}{sign}{h:02}:{m:02}", clock.trim_end_matches('Z'))
}

/// Now, as the clock on the wall shows it: `2027-01-05T09:30:00.120+02:00`.
pub fn now_iso_local() -> String {
    written(&here(), crate::js::now_ms())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::js::date_parse;

    fn at(text: &str) -> i64 {
        date_parse(&format!("{text}Z")).unwrap_or_default()
    }

    // The answers of `Date.parse` with TZ=Europe/Bucharest.
    #[test]
    fn local_times_across_both_changes() {
        let zone = Zone::load(Some("Europe/Bucharest"));
        for (local, utc) in [
            ("2026-01-15T12:00", "2026-01-15T10:00"),
            ("2026-07-15T12:00", "2026-07-15T09:00"),
            // Skipped: moved forward.
            ("2026-03-29T03:30", "2026-03-29T01:30"),
            ("2026-03-29T02:59", "2026-03-29T00:59"),
            ("2026-03-29T04:00", "2026-03-29T01:00"),
            // Twice: the earlier.
            ("2026-10-25T03:30", "2026-10-25T00:30"),
            ("2026-10-25T04:00", "2026-10-25T02:00"),
        ] {
            assert_eq!(zone.utc_of(at(local)), at(utc), "{local}");
        }
    }

    #[test]
    fn an_unknown_zone_and_a_damaged_file_are_utc() {
        assert_eq!(Zone::load(Some("Nowhere/Else")).utc_of(5), 5);
        assert_eq!(Zone::load(Some("")).utc_of(5), 5);
        for bad in [&b""[..], b"TZif", b"TZif2\xff\xff\xff\xff"] {
            assert!(Zone::parse(bad).is_none());
        }
        let mut long = b"TZif2".to_vec();
        long.resize(44, 0xff);
        assert!(Zone::parse(&long).is_none());
    }

    #[test]
    fn an_instant_is_written_with_its_offset() {
        let zone = |name: &str, clock: &str| written(&Zone::load(Some(name)), at(clock));
        assert_eq!(
            zone("Europe/Bucharest", "2027-01-05T09:30"),
            "2027-01-05T11:30:00.000+02:00"
        );
        assert_eq!(
            zone("America/St_Johns", "2027-01-05T00:10"),
            "2027-01-04T20:40:00.000-03:30"
        );
        assert_eq!(
            zone("", "2027-01-05T09:30"),
            "2027-01-05T09:30:00.000+00:00"
        );
    }
}
