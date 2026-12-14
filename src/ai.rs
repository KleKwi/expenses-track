//! Transport-independent rules. A successful HTTP status alone is not a usable reply.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Protocol {
    OpenAi,
    Claude,
}
impl Protocol {
    pub fn route(self) -> &'static str {
        match self {
            Self::OpenAi => "/v1/chat/completions",
            Self::Claude => "/v1/messages",
        }
    }
    /// Accept only a normal completion, never partial output, tool calls or refusals.
    pub fn complete_text(
        self,
        stop: Option<&str>,
        blocks: impl IntoIterator<Item = Option<String>>,
    ) -> Result<String, &'static str> {
        let expected = match self {
            Self::OpenAi => "stop",
            Self::Claude => "end_turn",
        };
        if stop != Some(expected) {
            return Err("模型未正常结束，请重新生成");
        }
        let mut text = String::new();
        for (i, part) in blocks.into_iter().enumerate() {
            if self == Self::OpenAi && i != 0 {
                return Err("模型返回多个候选，请重试");
            }
            let part = part.ok_or("回复包含不支持的内容")?;
            if part.len() > 65536 - text.len() {
                return Err("回复过长，请缩短问题");
            }
            text.push_str(&part);
        }
        if text.trim().is_empty() {
            return Err("模型未返回有效文本");
        }
        Ok(text)
    }
}
#[cfg(test)]
mod tests {
    use super::Protocol::*;
    #[test]
    fn only_complete_text_is_accepted() {
        assert_eq!(
            OpenAi
                .complete_text(Some("stop"), [Some("草稿".into())])
                .unwrap(),
            "草稿"
        );
        assert_eq!(
            Claude
                .complete_text(Some("end_turn"), [Some("午".into()), Some("餐".into())])
                .unwrap(),
            "午餐"
        );
        for (protocol, stop) in [(OpenAi, "stop"), (Claude, "end_turn")] {
            for reason in [
                None,
                Some("length"),
                Some("max_tokens"),
                Some("tool_use"),
                Some("refusal"),
            ] {
                assert!(protocol.complete_text(reason, [Some("{}".into())]).is_err())
            }
            for parts in [
                vec![],
                vec![Some(" ".into())],
                vec![Some("{}".into()), None],
                vec![Some("啊".repeat(22000))],
            ] {
                assert!(protocol.complete_text(Some(stop), parts).is_err())
            }
        }
        assert!(
            OpenAi
                .complete_text(Some("stop"), [Some("a".into()), Some("b".into())])
                .is_err()
        );
    }
}
