//! Explicit session-only access. Never serialize the key or include it in Debug.
use crate::ai::Protocol;
use std::sync::Arc;
#[derive(Debug, PartialEq, Eq)]
pub struct Target {
    pub(crate) protocol: Protocol,
    pub(crate) endpoint: url::Url,
    pub(crate) model: String,
}
impl Target {
    pub fn new(protocol: Protocol, base: &str, model: &str) -> Result<Self, &'static str> {
        if model.trim().is_empty() || model.chars().any(char::is_control) {
            return Err("请填写有效模型名");
        }
        Ok(Self {
            protocol,
            endpoint: protocol.endpoint(base)?,
            model: model.trim().into(),
        })
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Purpose {
    Draft,
    ExpenseSummary,
}
#[derive(Default)]
pub struct Session {
    active: Option<(Arc<Target>, String)>,
}
pub struct Permit {
    generation: Arc<Target>,
    purpose: Purpose,
}
impl Session {
    pub fn enable(&mut self, target: Target, key: String) -> Result<(), &'static str> {
        self.clear();
        if key.is_empty() || !key.bytes().all(|b| b.is_ascii_graphic()) {
            return Err("密钥为空或包含非法字符");
        }
        self.active = Some((Arc::new(target), key));
        Ok(())
    }
    pub fn clear(&mut self) {
        self.active = None;
    }
    pub fn authorize(&self, target: &Target, purpose: Purpose) -> Option<Permit> {
        let (active, _) = self.active.as_ref()?;
        (active.as_ref() == target).then(|| Permit {
            generation: active.clone(),
            purpose,
        })
    }
    pub fn redeem(&self, permit: Permit, purpose: Purpose) -> Option<(&Target, &str)> {
        let (active, key) = self.active.as_ref()?;
        (permit.purpose == purpose && Arc::ptr_eq(active, &permit.generation))
            .then_some((active.as_ref(), key.as_str()))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use Protocol::*;
    use Purpose::*;
    #[test]
    fn session_rejects_changed_targets_and_stale_permits() {
        let target = || Target::new(OpenAi, "https://example.org", "model").unwrap();
        let mut s = Session::default();
        assert!(s.authorize(&target(), Draft).is_none());
        s.enable(target(), "test-only".into()).unwrap();
        for t in [
            Target::new(Claude, "https://example.org", "model"),
            Target::new(OpenAi, "https://other.example.org", "model"),
            Target::new(OpenAi, "https://example.org", "other"),
        ] {
            assert!(s.authorize(&t.unwrap(), Draft).is_none())
        }
        let permit = |s: &Session| s.authorize(&target(), Draft).unwrap();
        assert!(s.redeem(permit(&s), ExpenseSummary).is_none());
        assert!(s.redeem(permit(&s), Draft).is_some());
        let old = permit(&s);
        s.enable(target(), "replacement".into()).unwrap();
        assert!(s.redeem(old, Draft).is_none());
        let old = permit(&s);
        s.clear();
        assert!(s.redeem(old, Draft).is_none());
        assert!(s.enable(target(), "invalid\r\n".into()).is_err());
    }
}
