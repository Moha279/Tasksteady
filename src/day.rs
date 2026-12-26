pub use crate::db::Day;
use chrono::{Datelike, Days, NaiveDateTime, TimeDelta};

/// A day runs from 04:00 to 04:00, so late work counts for the evening it belongs to.
pub fn logical_day(local: NaiveDateTime) -> Day {
    (local - TimeDelta::hours(4)).date()
}

/// The Monday of the week `d` is in.
pub fn week_start(d: Day) -> Day {
    d - Days::new(d.weekday().num_days_from_monday() as u64)
}

/// `q` runs from 1 to 4. With 0 it stands for the whole year.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Quarter {
    pub year: i32,
    pub q: u8,
}

impl Quarter {
    pub fn of(d: Day) -> Self {
        Quarter { year: d.year(), q: d.month0() as u8 / 3 + 1 }
    }

    pub fn next(self) -> Self {
        match self.q {
            0 => Quarter { year: self.year + 1, q: 0 },
            4 => Quarter { year: self.year + 1, q: 1 },
            q => Quarter { q: q + 1, ..self },
        }
    }

    pub fn first_day(self) -> Day {
        Day::from_ymd_opt(self.year, self.q.max(1) as u32 * 3 - 2, 1).expect("quarter in range")
    }

    pub fn last_day(self) -> Day {
        self.next().first_day() - Days::new(1)
    }

    pub fn label(self) -> String {
        match self.q {
            0 => return format!("Whole year {}", self.year),
            1 => "January to March",
            2 => "April to June",
            3 => "July to September",
            _ => "October to December",
        }
        .into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(y: i32, m: u32, d: u32) -> Day {
        Day::from_ymd_opt(y, m, d).unwrap()
    }

    #[test]
    fn day_starts_at_four() {
        let at = |h, m| day(2027, 2, 12).and_hms_opt(h, m, 0).unwrap();
        assert_eq!(logical_day(at(3, 59)), day(2027, 2, 11));
        assert_eq!(logical_day(at(4, 0)), day(2027, 2, 12));
    }

    #[test]
    fn week_starts_on_monday() {
        assert_eq!(week_start(day(2027, 2, 11)), day(2027, 2, 8));
        assert_eq!(week_start(day(2027, 2, 8)), day(2027, 2, 8));
    }

    #[test]
    fn quarters() {
        assert_eq!(Quarter { year: 2027, q: 4 }.next(), Quarter { year: 2028, q: 1 });
        assert_eq!(Quarter::of(day(2027, 2, 11)), Quarter { year: 2027, q: 1 });
        assert_eq!(Quarter::of(day(2027, 12, 31)), Quarter { year: 2027, q: 4 });
        assert_eq!(Quarter { year: 2027, q: 1 }.label(), "January to March");
        assert_eq!(Quarter { year: 2028, q: 1 }.first_day(), day(2028, 1, 1));
        assert_eq!(Quarter { year: 2028, q: 1 }.last_day(), day(2028, 3, 31));
    }
}
