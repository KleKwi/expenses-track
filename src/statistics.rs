//! Inclusive ranges. Comparison totals never truncate to chart width.
use crate::import::valid_day;
use rusqlite::{Connection, Error, Result};
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Period {
    Week,
    Month,
    LastMonth,
    Year,
    LastYear,
    Custom(String, String),
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Span {
    pub start: String,
    pub end: String,
    pub days: i64,
}
impl Span {
    fn new(db: &Connection, start: String, end: String) -> Result<Self> {
        if !valid_day(&start) || !valid_day(&end) || start > end {
            return Err(Error::InvalidQuery);
        }
        let days = db.query_row(
            "SELECT CAST(julianday(?2)-julianday(?1) AS INTEGER)+1",
            [&start, &end],
            |r| r.get(0),
        )?;
        Ok(Self { start, end, days })
    }
}
impl Period {
    pub fn spans(&self, db: &Connection, anchor: &str, yoy: bool) -> Result<(Span, Span)> {
        if !valid_day(anchor) {
            return Err(Error::InvalidQuery);
        }
        let date = |day: &str, a: &str, b: &str| -> Result<String> {
            db.query_row("SELECT date(?1,?2,?3)", [day, a, b], |r| r.get(0))
        };
        let calendar = |day: &str, start: &str, offset: &str, length: &str| {
            let first = date(day, start, offset)?;
            let last = date(&first, length, "-1 day")?;
            Span::new(db, first, last)
        };
        let current = match self {
            Self::Week => calendar(anchor, "-6 days", "weekday 1", "+7 days")?,
            Self::Month | Self::LastMonth => calendar(
                anchor,
                "start of month",
                if *self == Self::Month {
                    "+0 months"
                } else {
                    "-1 month"
                },
                "+1 month",
            )?,
            Self::Year | Self::LastYear => calendar(
                anchor,
                "start of year",
                if *self == Self::Year {
                    "+0 years"
                } else {
                    "-1 year"
                },
                "+1 year",
            )?,
            Self::Custom(a, b) => Span::new(db, a.clone(), b.clone())?,
        };
        let start = &current.start;
        let previous = match self {
            Self::Year | Self::LastYear => calendar(start, "start of year", "-1 year", "+1 year")?,
            Self::Month | Self::LastMonth => calendar(
                start,
                "start of month",
                if yoy { "-1 year" } else { "-1 month" },
                "+1 month",
            )?,
            Self::Week if yoy => calendar(start, "-364 days", "+0 days", "+7 days")?,
            Self::Custom(..) if yoy => Span::new(
                db,
                date(start, "-1 year", "floor")?,
                date(&current.end, "-1 year", "floor")?,
            )?,
            _ => Span::new(
                db,
                date(start, &format!("-{} days", current.days), "+0 days")?,
                date(start, "-1 day", "+0 days")?,
            )?,
        };
        Ok((current, previous))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn whole_calendar_comparisons() -> Result<()> {
        let db = Connection::open_in_memory()?;
        let (a, b) = Period::Month.spans(&db, "2026-11-14", false)?;
        assert_eq!((a.days, b.days), (30, 31));
        let (a, b) = Period::LastMonth.spans(&db, "2024-03-31", true)?;
        assert_eq!((a.days, b.days), (29, 28));
        for p in [Period::Year, Period::LastYear] {
            let (a, b) = p.spans(&db, "2025-01-01", false)?;
            assert_eq!(a.days + b.days, 731);
        }
        let (a, b) = Period::Week.spans(&db, "2025-01-05", false)?;
        assert_eq!(a.start, "2024-12-30");
        assert_eq!(b.end, "2024-12-29");
        let p = Period::Custom("2024-02-29".into(), "2024-03-01".into());
        assert_eq!(p.spans(&db, "2025-01-01", true)?.1.start, "2023-02-28");
        assert_eq!(p.spans(&db, "2025-01-01", false)?.1.start, "2024-02-27");
        assert!(
            Period::Custom("2024-02-30".into(), "2024-03-01".into())
                .spans(&db, "2025-01-01", false)
                .is_err()
        );
        Ok(())
    }
}
