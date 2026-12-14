//! Alipay personal transaction detail export (not the merchant reconciliation format).
use super::{Candidate, Outcome, SourceRow, read_csv, valid_day};
use crate::{money::Money, storage::Entry};
use std::borrow::Cow;

const HEADER: [&str; 12] = [
    "交易时间",
    "交易分类",
    "交易对方",
    "对方账号",
    "商品说明",
    "收/支",
    "金额",
    "收/付款方式",
    "交易状态",
    "交易订单号",
    "商家订单号",
    "备注",
];

#[cfg(windows)]
fn gbk(bytes: &[u8]) -> Result<String, String> {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn MultiByteToWideChar(
            code_page: u32,
            flags: u32,
            input: *const u8,
            len: i32,
            output: *mut u16,
            capacity: i32,
        ) -> i32;
    }
    let len = i32::try_from(bytes.len()).map_err(|_| "支付宝文件过大")?;
    let mut wide = vec![0u16; bytes.len()];
    // SAFETY: both buffers live through the call, with lengths in bytes and UTF-16
    // units respectively. CP936 + MB_ERR_INVALID_CHARS rejects invalid sequences.
    let n = unsafe { MultiByteToWideChar(936, 8, bytes.as_ptr(), len, wide.as_mut_ptr(), len) };
    if n <= 0 {
        return Err("支付宝 CSV 编码无效".into());
    }
    String::from_utf16(&wide[..n as usize]).map_err(|_| "支付宝 CSV 编码无效".into())
}

#[cfg(not(windows))]
fn gbk(_: &[u8]) -> Result<String, String> {
    Err("请将支付宝账单另存为 UTF-8 CSV".into())
}

fn columns(row: &SourceRow) -> Option<&[String]> {
    let fields = row.fields.as_slice();
    match fields.len() {
        12 => Some(fields),
        13 if fields[12].trim().is_empty() => Some(&fields[..12]),
        _ => None,
    }
}

pub fn decode(bytes: &[u8]) -> Result<Vec<super::Candidate>, String> {
    if bytes.len() > super::MAX_BYTES {
        return Err("文件超过 10 MiB".into());
    }
    let text = match std::str::from_utf8(bytes) {
        Ok(s) => Cow::Borrowed(s),
        Err(_) => Cow::Owned(gbk(bytes)?),
    };
    let rows = read_csv(text.as_bytes())?;
    let header = rows
        .iter()
        .position(|r| r.fields.first().is_some_and(|v| v.trim() == HEADER[0]))
        .ok_or("缺少支付宝交易表头")?;
    let fields = columns(&rows[header]).ok_or("支付宝表头列数不符")?;
    if !fields.iter().map(|v| v.trim()).eq(HEADER) {
        return Err("不支持的支付宝交易表头".into());
    }
    let mut accounts = rows[..header].iter().filter_map(|r| {
        let field = r.fields.first()?.trim().strip_prefix("支付宝账户")?;
        field.strip_prefix([':', '：']).map(str::trim)
    });
    let account = accounts.next().ok_or("缺少支付宝账户标识")?;
    if account.is_empty() || account.len() > 128 || accounts.next().is_some() {
        return Err("支付宝账户标识异常".into());
    }
    let data = &rows[header + 1..];
    if data.is_empty() {
        return Err("没有支付宝交易记录".into());
    }
    Ok(data
        .iter()
        .map(|row| {
            let fields = columns(row);
            let refund = fields.is_some_and(|f| {
                f[8].trim() == "退款成功"
                    && matches!(f[5].trim(), "收入" | "不计收支")
                    && (f[1].contains("退款")
                        || (f[1].trim() == "交通出行" && f[5].trim() == "不计收支"))
            });
            let transfer = fields.is_some_and(|f| {
                matches!(
                    (f[1].trim(), f[5].trim(), f[8].trim()),
                    ("余额充值", "不计收支", "交易成功" | "充值成功")
                        | ("余额提现", "不计收支", "交易成功" | "提现成功")
                )
            });
            let bill = fields.is_some_and(|f| {
                matches!(
                    (f[1].trim(), f[5].trim(), f[8].trim()),
                    ("充值缴费", "支出", "交易成功" | "充值成功" | "支付成功")
                )
            });
            let mut state = fields.map_or(Outcome::Invalid("支付宝列数不符"), |f| {
                classify(f, refund || transfer || bill)
            });
            if transfer && let Outcome::Ready(e) = &mut state {
                e.category.clear();
            }
            let manual_only = (refund || transfer || bill) && matches!(state, Outcome::Ready(_));
            Candidate {
                manual_only,
                event: (manual_only && !bill).then_some(if transfer {
                    crate::storage::ImportEvent::Transfer
                } else {
                    crate::storage::ImportEvent::Refund(None)
                }),
                line: row.line,
                account: format!("alipay:{account}"),
                external_id: row.fields.get(9).map_or("", |id| id.trim()).into(),
                state,
            }
        })
        .collect())
}

fn classify(f: &[String], special: bool) -> Outcome {
    let income = if special {
        false
    } else {
        match (f[1].trim(), f[5].trim(), f[8].trim()) {
            ("信用借还", "不计收支", "还款成功") => {
                return Outcome::Review("信用还款可能重复计算消费，请核对本金、利息及手续费");
            }
            ("账户存取", "不计收支", "交易成功") => {
                return Outcome::Review("账户存取需核对资金归属，不能直接认定为本人划转");
            }
            ("转账红包", "收入", "交易成功") => {
                return Outcome::Review("转账红包需区分实际收入、代收和垫付返还");
            }
            _ => (),
        }
        match f[8].trim() {
            "交易关闭" | "交易失败" | "支付失败" => {
                return Outcome::Skipped("交易未成功");
            }
            "交易成功" | "支付成功" => {}
            _ => return Outcome::Review("支付宝交易状态需核对"),
        }
        let income = match f[5].trim() {
            "收入" => true,
            "支出" => false,
            _ => return Outcome::Review("非普通收支"),
        };
        if [1, 4, 11].iter().any(|&i: &usize| {
            [
                "退款", "退回", "退货", "转账", "还款", "充值", "提现", "理财", "红包", "撤销",
                "冲正",
            ]
            .iter()
            .any(|word| f[i].contains(*word))
        }) {
            return Outcome::Review(if [4, 11].iter().any(|&i: &usize| f[i].contains("还款")) {
                "含还款信息，请区分已记消费和单独收取的费用"
            } else if [4, 11].iter().any(|&i: &usize| f[i].contains("充值")) {
                "含充值信息，请核对是否已在实际消费时记账"
            } else {
                "特殊交易需核对"
            });
        }
        income
    };
    if f[9].trim().is_empty() || f[9].trim() == "-" {
        return Outcome::Review("缺少支付宝交易订单号");
    }
    let Some((day, time)) = f[0].trim().split_once(' ') else {
        return Outcome::Invalid("交易时间格式错误");
    };
    let valid_time = match time.as_bytes() {
        [h, i, b':', m, n, b':', s, t] => {
            [h, i, m, n, s, t].iter().all(|b| b.is_ascii_digit())
                && time <= "23:59:59"
                && *m <= b'5'
                && *s <= b'5'
        }
        _ => false,
    };
    if !valid_day(day) || !valid_time {
        return Outcome::Invalid("交易日期或时间无效");
    }
    let amount = match Money::parse_yuan(&f[6]) {
        Ok(amount) => amount,
        Err(_) if matches!(f[6].trim(), "0" | "0.0" | "0.00") => {
            return Outcome::Skipped("零元交易，不计收支");
        }
        Err(reason) => return Outcome::Invalid(reason),
    };
    let category = match (income, f[1].trim()) {
        (false, "餐饮美食") => "餐饮",
        (false, "交通出行") => "交通",
        (false, "医疗健康") => "医疗",
        (false, "休闲娱乐") => "娱乐",
        (true, "工资薪金") => "工资",
        _ => "未分类",
    };
    Outcome::Ready(Entry {
        merchant: match f[2].trim() {
            "" | "/" => None,
            s if s.chars().count() > 200 || s.chars().any(char::is_control) => {
                return Outcome::Review("支付宝交易对方过长或含控制字符");
            }
            s => Some(s.to_owned()),
        },
        occurred_time: Some(time.to_owned()),
        income,
        day: day.into(),
        fen: amount.fen(),
        category: category.into(),
        note: if f[11].trim().is_empty() {
            &f[4]
        } else {
            &f[11]
        }
        .trim()
        .into(),
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn sample() -> String {
        format!(
            "\u{feff}支付宝账户：demo\r\n\r\n{},\r\n2024-02-29 23:59:00,餐饮美食,,,\"茶,点\",支出,1.20,,交易成功,00012\t,999,,\r\n",
            HEADER.join(",")
        )
    }

    #[test]
    fn counterparty_is_not_the_product() {
        let csv = sample().replace("餐饮美食,,,", "餐饮美食, 茶馆 ,,");
        let rows = decode(csv.as_bytes()).unwrap();
        assert!(
            matches!(&rows[0].state,Outcome::Ready(e) if e.merchant.as_deref()==Some("茶馆") && e.note=="茶,点")
        );
        let invalid = csv.replace("茶馆", &"店".repeat(201));
        assert!(matches!(
            decode(invalid.as_bytes()).unwrap()[0].state,
            Outcome::Review(_)
        ));
    }
    #[test]
    fn physical_line_and_order() {
        let rows = decode(sample().as_bytes()).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].line, 4);
        assert_eq!(rows[0].account, "alipay:demo");
        assert_eq!(rows[0].external_id, "00012");
        assert!(
            matches!(&rows[0].state, Outcome::Ready(e) if !e.income && e.fen == 120 && e.category == "餐饮" && e.note == "茶,点" && e.merchant.is_none() && e.occurred_time.as_deref()==Some("23:59:00"))
        );
    }

    #[test]
    fn balance_transfer_needs_confirmation() {
        let parse = |kind: &str, status: &str, direction: &str| {
            decode(
                sample()
                    .replace("餐饮美食", kind)
                    .replace("交易成功", status)
                    .replace("支出", direction)
                    .as_bytes(),
            )
            .unwrap()
            .remove(0)
        };
        for (kind, status) in [("余额充值", "充值成功"), ("余额提现", "交易成功")] {
            let c = parse(kind, status, "不计收支");
            assert!(c.manual_only && c.event == Some(crate::storage::ImportEvent::Transfer));
            assert!(matches!(c.state,Outcome::Ready(e) if e.category.is_empty() && e.fen==120));
        }
        for (kind, status, direction) in [
            ("转账", "交易成功", "不计收支"),
            ("余额充值", "交易成功", "支出"),
            ("余额提现", "充值成功", "不计收支"),
            ("余额提现", "处理中", "不计收支"),
        ] {
            let c = parse(kind, status, direction);
            assert!(c.event.is_none() && matches!(c.state, Outcome::Review(_)));
        }
    }
    #[test]
    fn ambiguous_movements_explain_why_they_are_not_posted() {
        for (kind, direction, status, keyword, reason) in [
            ("信用借还", "不计收支", "还款成功", "还款", "信用还款"),
            ("账户存取", "不计收支", "交易成功", "提现", "账户存取"),
            ("转账红包", "收入", "交易成功", "红包", "转账红包"),
            ("商业服务", "支出", "交易成功", "还款", "含还款"),
            ("文化休闲", "支出", "交易成功", "充值", "含充值"),
        ] {
            let data = sample()
                .replace("餐饮美食", kind)
                .replace("支出", direction)
                .replace("交易成功", status)
                .replace("茶,点", keyword);
            let c = decode(data.as_bytes()).unwrap().remove(0);
            assert!(
                matches!(c.state,Outcome::Review(s) if s.starts_with(reason))
                    && !c.manual_only
                    && c.event.is_none()
            );
        }
    }
    #[test]
    fn bill_payments_require_explicit_expense_confirmation() {
        let data = sample().replace("餐饮美食", "充值缴费");
        let parse = |s: &str| decode(s.as_bytes()).unwrap().remove(0);
        for status in ["交易成功", "充值成功", "支付成功"] {
            let c = parse(&data.replace("交易成功", status));
            assert!(c.manual_only && c.event.is_none());
            assert!(
                matches!(c.state,Outcome::Ready(e) if !e.income && e.fen==120 && e.category=="未分类")
            );
        }
        for s in [
            data.replace("支出", "收入"),
            data.replace("支出", "不计收支"),
            data.replace("交易成功", "充值中"),
            data.replace("交易成功", "交易关闭"),
            data.replace("1.20", "1.201"),
        ] {
            let c = parse(&s);
            assert!(!c.manual_only && c.event.is_none() && !matches!(c.state, Outcome::Ready(_)));
        }
    }
    #[test]
    fn transport_refund_is_never_an_automatic_charge() {
        let data = sample()
            .replace("餐饮美食", "交通出行")
            .replace("交易成功", "退款成功");
        let parse = |s: &str| decode(s.as_bytes()).unwrap().remove(0);
        let refund = data.replace("支出", "不计收支");
        let c = parse(&refund);
        assert!(c.manual_only && c.event == Some(crate::storage::ImportEvent::Refund(None)));
        assert!(
            matches!(c.state,Outcome::Ready(e) if e.category=="交通" && !e.income && e.fen==120)
        );
        for s in [
            data,
            refund.replace("退款成功", "退款中"),
            refund.replace("00012", ""),
            refund.replace("不计收支", "收入"),
        ] {
            let c = parse(&s);
            assert!(c.event.is_none() && matches!(c.state, Outcome::Review(_)));
        }
    }
    #[test]
    fn refund_requires_manual_selection_and_replays() {
        let data = sample()
            .replace("交易成功", "退款成功")
            .replace("餐饮美食", "退款")
            .replace("支出", "不计收支");
        let dir = std::env::temp_dir().join(format!(
            "refund-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&dir).unwrap();
        let db = crate::storage::Worker::start(dir.join("test.db")).unwrap();
        let preview = || {
            db.preview(decode(data.as_bytes()).unwrap())
                .unwrap()
                .recv()
                .unwrap()
                .unwrap()
        };
        let mut p = preview();
        assert_eq!(p.totals().pending, 1);
        assert!(p.batch().is_err());
        p.choose(0, true).unwrap();
        assert_eq!(p.totals().expense, -120);
        db.post_batch(p.batch().unwrap())
            .unwrap()
            .recv()
            .unwrap()
            .unwrap();
        assert_eq!(preview().items[0].status, crate::storage::Status::Existing);
        db.shutdown().unwrap();
        std::fs::remove_file(dir.join("test.db")).unwrap();
        std::fs::remove_file(dir.join("test.lock")).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }
    #[test]
    fn conservative_outcomes() {
        let state = |a: &str, b: &str| {
            decode(sample().replace(a, b).as_bytes())
                .unwrap()
                .remove(0)
                .state
        };
        for (a, b) in [
            ("交易成功", "退款成功"),
            ("餐饮美食", "转账"),
            ("支出", "不计收支"),
            ("00012", ""),
            ("交易成功", "未知"),
        ] {
            assert!(matches!(state(a, b), Outcome::Review(_)));
        }
        assert!(matches!(state("交易成功", "交易关闭"), Outcome::Skipped(_)));
        assert!(matches!(state("1.20", "0.00"), Outcome::Skipped(_)));
        for (a, b) in [
            ("2024", "2023"),
            ("23:", "24:"),
            ("1.20", "1.201"),
            ("999,,", "999,,x"),
        ] {
            assert!(matches!(state(a, b), Outcome::Invalid(_)));
        }
        assert!(decode(sample().replace("金额", "其他").as_bytes()).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn strict_cp936() {
        assert_eq!(gbk(&[0xd6, 0xd0, 0xce, 0xc4]).unwrap(), "中文");
        assert!(gbk(&[0xd6]).is_err());
    }
}
