//! Transport-independent rules. A successful HTTP status alone is not a usable reply.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Protocol {
    OpenAi,
    Claude,
}
impl Protocol {
    /// Return the exact destination to display before authorizing a request.
    pub fn endpoint(self, base: &str) -> Result<url::Url, &'static str> {
        const INVALID: &str = "请填写不含凭据、查询参数或片段的 HTTPS 服务地址";
        if base
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || c == '\\')
        {
            return Err(INVALID);
        }
        let (_, rest) = base.split_once("://").ok_or(INVALID)?;
        let authority = rest.split('/').next().ok_or(INVALID)?;
        if authority.is_empty() || authority.contains('@') {
            return Err(INVALID);
        }
        let mut url = url::Url::parse(base).map_err(|_| INVALID)?;
        if url.scheme() != "https"
            || !url.has_host()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
            || url.port() == Some(0)
        {
            return Err(INVALID);
        }
        let path = url.path().trim_end_matches('/');
        let prefix = if let Some(prefix) = path.strip_suffix(self.route()) {
            prefix
        } else if [Self::OpenAi, Self::Claude]
            .iter()
            .any(|p| path.ends_with(p.route()))
        {
            return Err("请求路径与选定协议不符");
        } else {
            path.strip_suffix("/v1").unwrap_or(path)
        };
        if prefix.ends_with("/v1") {
            return Err("服务地址包含重复版本路径");
        }
        url.set_path(&format!("{prefix}{}", self.route()));
        Ok(url)
    }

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
    fn endpoint_preserves_prefix_and_rejects_unsafe_targets() {
        for protocol in [OpenAi, Claude] {
            let base = "https://example.org:8443/proxy%20api";
            let expected = format!("{base}{}", protocol.route());
            for suffix in ["", "/", "/v1", "/v1/", protocol.route()] {
                assert_eq!(
                    protocol
                        .endpoint(&format!("{base}{suffix}"))
                        .unwrap()
                        .as_str(),
                    expected
                )
            }
            for bad in [
                "http://example.org",
                "https:///bad",
                "https://@example.org",
                "https://user:pass@example.org",
                "https://example.org?key=secret",
                "https://example.org/#fragment",
                "https://example.org:0",
                "https://example.org/v1/v1",
                "https://a\\b",
                "https://a\nb",
            ] {
                assert!(protocol.endpoint(bad).is_err(), "{bad}")
            }
        }
        assert!(
            Claude
                .endpoint("https://example.org/v1/chat/completions")
                .is_err()
        );
        assert_eq!(
            OpenAi.endpoint("https://example.org").unwrap().as_str(),
            "https://example.org/v1/chat/completions"
        );
    }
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
