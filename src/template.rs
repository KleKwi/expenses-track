//! Native CNY template v1: two header records followed by data through EOF.
use super::SourceRow;
use crate::{
    money::Money,
    storage::{EXPENSE, Entry, INCOME},
};
#[derive(Debug)]
pub struct Candidate {
    pub manual_only: bool,
    pub event: Option<crate::storage::ImportEvent>,
    pub line: usize,
    pub account: String,
    pub external_id: String,
    pub state: Outcome,
}
#[derive(Debug)]
pub enum Outcome {
    Ready(Entry),
    Skipped(&'static str),
    Review(&'static str),
    Invalid(&'static str),
}
const HEADER: [&str; 8] = [
    "账户标识",
    "交易号",
    "日期",
    "收支",
    "金额（元）",
    "分类",
    "备注",
    "状态",
];
pub fn ledger_v1(rows: &[SourceRow]) -> Result<Vec<Candidate>, &'static str> {
    let [version, header, data @ ..] = rows else {
        return Err("缺少模板或表头");
    };
    if version.fields.first().map(String::as_str) != Some("账本流水-v1")
        || version.fields.iter().skip(1).any(|v| !v.is_empty())
        || header.fields != HEADER
    {
        return Err("未知模板，请使用账本流水-v1 的完整表头");
    }
    if data.is_empty() {
        return Err("没有交易记录");
    }
    Ok(data
        .iter()
        .map(|r| Candidate {
            manual_only: false,
            event: None,
            line: r.line,
            account: r.fields.first().map_or("", |s| s.trim()).into(),
            external_id: r.fields.get(1).map_or("", |s| s.trim()).into(),
            state: classify(&r.fields),
        })
        .collect())
}
fn classify(fields: &[String]) -> Outcome {
    let [_, _, day, kind, amount, category, note, status] = fields else {
        return Outcome::Invalid("列数不是 8");
    };
    match status.trim() {
        "成功" => {}
        "失败" | "关闭" | "未完成" => return Outcome::Skipped("交易未成功"),
        _ => return Outcome::Review("交易状态需核对"),
    }
    let income = match kind.trim() {
        "收入" => true,
        "支出" => false,
        _ => return Outcome::Review("交易类型需核对，不能自动计入收支"),
    };
    let day = day.trim();
    if !valid_day(day) {
        return Outcome::Invalid("日期应为有效的 YYYY-MM-DD");
    }
    let amount = match Money::parse_yuan(amount) {
        Ok(n) => n,
        Err(e) => return Outcome::Invalid(e),
    };
    let category = category.trim();
    let categories = if income { INCOME } else { EXPENSE };
    let category = if categories.contains(&category) {
        category
    } else {
        "未分类"
    };
    Outcome::Ready(Entry {
        merchant: None,
        occurred_time: None,
        income,
        day: day.into(),
        fen: amount.fen(),
        category: category.into(),
        note: note.clone(),
    })
}
pub(crate) fn valid_day(s: &str) -> bool {
    if s.len() != 10
        || !s.bytes().enumerate().all(|(i, b)| {
            if i == 4 || i == 7 {
                b == b'-'
            } else {
                b.is_ascii_digit()
            }
        })
    {
        return false;
    }
    let y = s[..4].parse::<u32>().unwrap();
    let m = s[5..7].parse::<u32>().unwrap();
    let d = s[8..].parse::<u32>().unwrap();
    let max = match m {
        2 if y % 400 == 0 || (y % 4 == 0 && y % 100 != 0) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        1..=12 => 31,
        _ => 0,
    };
    y > 0 && d > 0 && d <= max
}
#[cfg(test)]
mod tests {
    use super::*;
    fn sample() -> Vec<SourceRow> {
        super::super::read_csv(&include_bytes!("../ledger-v1.csv")[..]).unwrap()
    }
    #[test]
    fn example() {
        let result = ledger_v1(&sample()).unwrap();
        assert_eq!(result.len(), 3);
        assert_eq!(result[0].external_id, "0001");
        assert_eq!(result[0].line, 3);
        assert!(
            matches!(&result[0].state,Outcome::Ready(e) if !e.income&&e.fen==1230&&e.note=="早餐,咖啡")
        );
        assert!(matches!(&result[1].state,Outcome::Ready(e) if e.income&&e.fen==900001));
        assert!(matches!(result[2].state, Outcome::Skipped(_)));
    }
    #[test]
    fn invalid_lines_and_unknown_template() {
        let mut rows = sample();
        for (index, value) in [
            (2, "1900-02-29"),
            (2, "2026-04-31"),
            (2, "0000-01-01"),
            (4, "0.009"),
            (4, "-2"),
        ] {
            let mut f = rows[2].fields.clone();
            f[index] = value.into();
            assert!(matches!(classify(&f), Outcome::Invalid(_)));
        }
        rows[2].fields[3] = "退款".into();
        assert!(matches!(
            ledger_v1(&rows).unwrap()[0].state,
            Outcome::Review(_)
        ));
        rows[1].fields.swap(1, 2);
        assert!(ledger_v1(&rows).is_err());
    }
}
