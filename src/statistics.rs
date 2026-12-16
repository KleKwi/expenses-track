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
use super::{Matches, Receiver, Worker};
use std::collections::BTreeMap;
#[derive(Debug)]
pub struct Report {
    pub current: Span,
    pub previous: Span,
    pub totals: Matches,
    pub comparison: Matches,
    pub highest: i64,
    pub merchants: BTreeMap<Option<String>, i128>,
}
impl Worker {
    pub fn statistics(
        &self,
        period: Period,
        anchor: Option<String>,
        yoy: bool,
    ) -> super::Result<Receiver<super::Result<Report>>> {
        self.with_ledger(move |ledger| {
            report(&ledger.0, period, anchor, yoy).map_err(|e| e.to_string())
        })
    }
}
fn report(db: &Connection, period: Period, anchor: Option<String>, yoy: bool) -> Result<Report> {
    let tx = db.unchecked_transaction()?;
    let day = match anchor {
        Some(day) => day,
        None => tx.query_row("SELECT date('now','localtime')", [], |r| r.get(0))?,
    };
    let (current, previous) = period.spans(&tx, &day, yoy)?;
    let mut merchants = BTreeMap::new();
    let mut highest = 0;
    let mut collect = |span: &Span, rank: bool| -> Result<Matches> {
        let mut totals = Matches {
            range: Some((span.start.clone(), span.end.clone())),
            ..Default::default()
        };
        // Attribute linked refunds to the original merchant, on the refund date.
        let mut q = tx.prepare(
            "SELECT e.kind,e.amount_fen,coalesce(c.name,''),e.occurred_day,
 nullif(trim(coalesce(o.merchant,e.merchant)),'') FROM entries e
 LEFT JOIN categories c ON c.id=e.category_id
 LEFT JOIN entries o ON o.id=e.original_id AND e.kind='refund'
 WHERE e.deleted_at IS NULL AND e.kind<>'transfer' AND e.occurred_day BETWEEN ?1 AND ?2",
        )?;
        let mut rows = q.query([&span.start, &span.end])?;
        while let Some(row) = rows.next()? {
            let kind: String = row.get(0)?;
            let amount: i64 = row.get(1)?;
            totals.record(&kind, amount, row.get(2)?, row.get(3)?)?;
            if rank && kind != "income" {
                let signed = if kind == "expense" {
                    highest = highest.max(amount);
                    i128::from(amount)
                } else {
                    -i128::from(amount)
                };
                *merchants
                    .entry(row.get::<_, Option<String>>(4)?)
                    .or_default() += signed;
            }
        }
        Ok(totals)
    };
    let totals = collect(&current, true)?;
    let comparison = collect(&previous, false)?;
    tx.commit()?;
    Ok(Report {
        current,
        previous,
        totals,
        comparison,
        highest,
        merchants,
    })
}
#[test]
fn full_period_includes_ten_thousand_rows_and_prior_last_day() -> Result<()> {
    let db = Connection::open_in_memory()?;
    db.execute_batch("CREATE TABLE entries(id INTEGER PRIMARY KEY,kind,amount_fen,occurred_day,merchant,original_id,category_id,deleted_at);
 CREATE TABLE categories(id INTEGER PRIMARY KEY,name);INSERT INTO categories VALUES(1,'餐饮');
 WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<10000)
 INSERT INTO entries SELECT i,'expense',i,'2026-11-01','甲',NULL,1,NULL FROM n;
 INSERT INTO entries VALUES (10001,'expense',500,'2026-10-31','乙',NULL,1,NULL),
 (10002,'refund',350,'2026-11-30',NULL,10001,1,NULL),
 (10003,'transfer',900,'2026-11-03',NULL,NULL,NULL,NULL),
 (10004,'income',80000,'2026-11-05',NULL,NULL,NULL,NULL),
 (10005,'expense',99999,'2026-11-03',NULL,NULL,1,'deleted');")?;
    let r = report(&db, Period::Month, Some("2026-11-02".into()), false)?;
    assert_eq!(
        (r.totals.count, r.totals.income, r.totals.expense, r.highest),
        (10002, 80000, 50004650, 10000)
    );
    assert_eq!(r.comparison.expense, 500);
    assert_eq!(r.merchants[&Some("乙".into())], -350);
    assert_eq!(r.totals.daily["2026-11-30"], -350);
    assert_eq!(r.totals.categories["餐饮"], r.totals.expense);
    Ok(())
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
