//! Explicit authorization. Never serialize the key or include it in Debug.
use crate::ai::Protocol;
#[cfg(windows)]
#[path = "transport.rs"]
mod transport;
#[cfg(windows)]
#[path = "windows_vault.rs"]
mod windows_vault;
use std::sync::Arc;
#[cfg(windows)]
pub use windows_vault::WindowsVault;
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub(crate) protocol: Protocol,
    pub(crate) endpoint: url::Url,
    pub(crate) model: String,
}
impl Target {
    pub fn destination(&self) -> String {
        format!("{} · {}", self.endpoint, self.model)
    }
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
    Interpretation,
}
#[derive(Default)]
pub struct Session {
    active: Option<(Arc<Target>, String)>,
}
pub struct Permit {
    generation: Arc<Target>,
    purpose: Purpose,
}
/// The vault must bind saved secrets to the exact target, not just a model name.
pub trait Vault {
    fn store(&mut self, target: &Target, key: &str) -> Result<(), &'static str>;
    fn remove(&mut self) -> Result<(), &'static str>;
}
impl Session {
    pub fn remember(
        &mut self,
        target: Target,
        key: String,
        vault: &mut impl Vault,
    ) -> Result<(), &'static str> {
        self.clear();
        Self::validate(&key)?;
        vault.store(&target, &key)?;
        self.active = Some((Arc::new(target), key));
        Ok(())
    }
    pub fn forget(&mut self, vault: &mut impl Vault) -> Result<(), &'static str> {
        self.clear();
        vault.remove()
    }
    fn validate(key: &str) -> Result<(), &'static str> {
        if key.is_empty() || !key.bytes().all(|b| b.is_ascii_graphic()) {
            return Err("密钥为空或包含非法字符");
        }
        Ok(())
    }
    pub fn enable(&mut self, target: Target, key: String) -> Result<(), &'static str> {
        self.clear();
        Self::validate(&key)?;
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
/// Separate from the live session: a failed probe or save must not revoke it.
pub struct PendingService {
    target: Target,
    key: String,
}
pub struct TestedService(PendingService);
impl PendingService {
    pub fn new(target: Target, key: String) -> Result<Self, &'static str> {
        Session::validate(&key)?;
        Ok(Self { target, key })
    }
    fn check(
        self,
        send: impl FnOnce(&Target, &str, &str) -> Result<String, &'static str>,
    ) -> Result<TestedService, &'static str> {
        let reply = send(&self.target, &self.key, "Reply only with OK.")?;
        if reply.trim().is_empty() {
            return Err("测试未收到有效回复");
        }
        Ok(TestedService(self))
    }
}
impl TestedService {
    pub fn target(&self) -> &Target {
        &self.0.target
    }
    pub fn activate(
        &self,
        current: &Target,
        vault: Option<&mut dyn Vault>,
    ) -> Result<(Target, Arc<Session>), &'static str> {
        if current != self.target() {
            return Err("配置已变更，请重新测试");
        }
        let mut session = Session::default();
        session.enable(current.clone(), self.0.key.clone())?;
        if let Some(v) = vault {
            v.store(current, &self.0.key)?;
        }
        Ok((current.clone(), Arc::new(session)))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use Protocol::*;
    use Purpose::*;
    #[test]
    fn probe_is_isolated_and_bound_to_exact_configuration() {
        let t = Target::new(OpenAi, "https://example.org", "m").unwrap();
        let pending = || PendingService::new(t.clone(), "fixture".into()).unwrap();
        assert!(pending().check(|_, _, _| Err("限流")).is_err());
        let checked = pending()
            .check(|target, _, body| {
                assert_eq!(target, &t);
                assert_eq!(body, "Reply only with OK.");
                Ok("OK".into())
            })
            .unwrap();
        let (_, active) = checked.activate(&t, None).unwrap();
        struct Denied;
        impl Vault for Denied {
            fn store(&mut self, _: &Target, _: &str) -> Result<(), &'static str> {
                Err("不可用")
            }
            fn remove(&mut self) -> Result<(), &'static str> {
                unreachable!()
            }
        }
        assert!(checked.activate(&t, Some(&mut Denied)).is_err());
        for other in [
            Target::new(Claude, "https://example.org", "m"),
            Target::new(OpenAi, "https://example.org", "other"),
            Target::new(OpenAi, "https://other.example.org", "m"),
        ] {
            assert!(checked.activate(&other.unwrap(), None).is_err())
        }
        assert!(active.authorize(&t, Draft).is_some());
    }
    #[test]
    fn vault_errors_do_not_grant_or_preserve_access() {
        struct Fake(bool);
        impl Vault for Fake {
            fn store(&mut self, _: &Target, _: &str) -> Result<(), &'static str> {
                self.0.then_some(()).ok_or("保存失败")
            }
            fn remove(&mut self) -> Result<(), &'static str> {
                Err("删除失败")
            }
        }
        let target = || Target::new(OpenAi, "https://example.org", "model").unwrap();
        let mut s = Session::default();
        let mut vault = Fake(false);
        assert_eq!(
            s.remember(target(), "fixture".into(), &mut vault),
            Err("保存失败")
        );
        assert!(s.authorize(&target(), Draft).is_none());
        vault.0 = true;
        s.remember(target(), "fixture".into(), &mut vault).unwrap();
        let old = s.authorize(&target(), Draft).unwrap();
        assert_eq!(s.forget(&mut vault), Err("删除失败"));
        assert!(s.redeem(old, Draft).is_none());
        assert!(s.authorize(&target(), Draft).is_none());
    }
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
        let query = s.authorize(&target(), ExpenseSummary).unwrap();
        assert!(s.redeem(query, Interpretation).is_none());
        let explain = s.authorize(&target(), Interpretation).unwrap();
        assert!(s.redeem(explain, ExpenseSummary).is_none());
        let old = permit(&s);
        s.enable(target(), "replacement".into()).unwrap();
        assert!(s.redeem(old, Draft).is_none());
        let old = permit(&s);
        s.clear();
        assert!(s.redeem(old, Draft).is_none());
        assert!(s.enable(target(), "invalid\r\n".into()).is_err());
    }
}
