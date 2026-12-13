/// Positive CNY amount. The transaction kind determines its sign.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub struct Money(i64);

impl Money {
    pub fn fen(self) -> i64 {
        self.0
    }

    pub fn parse_yuan(input: &str) -> Result<Self, &'static str> {
        let s = input.trim();
        let (whole, fraction) = match s.split_once('.') {
            Some((_, "")) => return Err("请补全小数部分"),
            Some(parts) => parts,
            None => (s, ""),
        };
        if whole.is_empty()
            || !whole
                .bytes()
                .chain(fraction.bytes())
                .all(|b| b.is_ascii_digit())
        {
            return Err("请输入人民币金额，例如 35.50");
        }
        if fraction.len() > 2 {
            return Err("金额最多保留两位小数");
        }
        let cents = fraction.bytes().chain([b'0', b'0']).take(2);
        let fen = whole
            .bytes()
            .chain(cents)
            .try_fold(0_i64, |n, b| {
                n.checked_mul(10)?.checked_add(i64::from(b - b'0'))
            })
            .ok_or("金额超出范围")?;
        if fen == 0 {
            return Err("金额必须大于零");
        }
        Ok(Self(fen))
    }
}

#[cfg(test)]
mod tests {
    use super::Money;
    #[test]
    fn converts_decimal_without_rounding() {
        for (s, n) in [
            ("35.5", 3550),
            ("0.01", 1),
            (" 12 ", 1200),
            ("0.29", 29),
            ("92233720368547758.07", i64::MAX),
        ] {
            assert_eq!(Money::parse_yuan(s).unwrap().fen(), n);
        }
    }
    #[test]
    fn rejects_invalid_and_overflowing_amounts() {
        for s in [
            "",
            "0.00",
            "-1",
            "+2",
            "1.",
            ".1",
            "1.001",
            "1e3",
            "1.2.3",
            "午餐",
            "92233720368547758.08",
        ] {
            assert!(Money::parse_yuan(s).is_err(), "{s}");
        }
    }
}
