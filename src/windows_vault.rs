use super::{Session, Target, Vault};
use windows_sys::Win32::{
    Foundation::{ERROR_NOT_FOUND, GetLastError},
    Security::Credentials::*,
};

pub struct WindowsVault;
const INVALID: &str = "凭据无效或与当前服务不匹配，请重新授权";
#[cfg(test)]
fn name() -> Vec<u16> {
    // Library test binaries must never resolve the production credential name.
    let id = std::env::var("EXPENSES_TEST_VAULT_ID")
        .ok()
        .and_then(|s| s.parse::<u128>().ok())
        .unwrap_or_else(|| u128::from(std::process::id()));
    format!("ExpensesTrack/Test/Vault/{id}\0")
        .encode_utf16()
        .collect()
}
#[cfg(not(test))]
fn name() -> Vec<u16> {
    "ExpensesTrack/AI/v1\0".encode_utf16().collect()
}
// Store the binding inside the same opaque record as the secret. Both fields reject newlines.
fn binding(t: &Target) -> String {
    format!("{}\n{}\n{}\n", t.protocol.route(), t.endpoint, t.model)
}
fn encode(t: &Target, key: &str) -> Result<Vec<u8>, &'static str> {
    Session::validate(key)?;
    let mut bytes = binding(t).into_bytes();
    if bytes.len() + key.len() > CRED_MAX_CREDENTIAL_BLOB_SIZE as usize {
        return Err("配置或密钥过长，无法保存到系统凭据库");
    }
    bytes.extend_from_slice(key.as_bytes());
    Ok(bytes)
}
fn decode(t: &Target, bytes: &[u8]) -> Result<String, &'static str> {
    let key = std::str::from_utf8(bytes)
        .map_err(|_| INVALID)?
        .strip_prefix(&binding(t))
        .ok_or(INVALID)?;
    Session::validate(key)?;
    Ok(key.to_owned())
}
impl Vault for WindowsVault {
    fn store(&mut self, target: &Target, key: &str) -> Result<(), &'static str> {
        let mut bytes = encode(target, key)?;
        let mut id = name();
        let c = CREDENTIALW {
            Type: CRED_TYPE_GENERIC,
            TargetName: id.as_mut_ptr(),
            CredentialBlob: bytes.as_mut_ptr(),
            CredentialBlobSize: bytes.len() as u32,
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            ..Default::default()
        };
        // SAFETY: id is NUL-terminated and both buffers live through the synchronous call.
        let ok = unsafe { CredWriteW(&c, 0) };
        bytes.fill(0);
        if ok == 0 {
            return Err("Windows 凭据保存失败，可选择仅本次会话使用");
        }
        Ok(())
    }
    fn remove(&mut self) -> Result<(), &'static str> {
        // SAFETY: name is a live NUL-terminated UTF-16 buffer for the call.
        let id = name();
        if unsafe {
            CredDeleteW(id.as_ptr(), CRED_TYPE_GENERIC, 0) == 0 && GetLastError() != ERROR_NOT_FOUND
        } {
            return Err("本次授权已撤销，但 Windows 凭据删除失败，请重试");
        }
        Ok(())
    }
}
struct Record(*mut CREDENTIALW);
impl Drop for Record {
    fn drop(&mut self) {
        // SAFETY: Record owns exactly one successful CredReadW allocation.
        unsafe { CredFree(self.0.cast()) }
    }
}
fn saved_target(bytes: &[u8]) -> Result<Target, &'static str> {
    use crate::ai::Protocol::*;
    let mut fields = std::str::from_utf8(bytes)
        .map_err(|_| INVALID)?
        .splitn(4, '\n');
    let route = fields.next().ok_or(INVALID)?;
    let protocol = [OpenAi, Claude]
        .into_iter()
        .find(|p| p.route() == route)
        .ok_or(INVALID)?;
    let target = Target::new(
        protocol,
        fields.next().ok_or(INVALID)?,
        fields.next().ok_or(INVALID)?,
    )
    .map_err(|_| INVALID)?;
    if !bytes.starts_with(binding(&target).as_bytes()) {
        return Err(INVALID);
    }
    Session::validate(fields.next().ok_or(INVALID)?)?;
    Ok(target)
}
impl WindowsVault {
    pub fn saved_target(&self) -> Result<Target, &'static str> {
        self.read(saved_target)
    }
    pub fn restore(&self, session: &mut Session, target: Target) -> Result<(), &'static str> {
        session.clear();
        let key = self.read(|bytes| decode(&target, bytes))?;
        session.enable(target, key)
    }
    fn read<T>(
        &self,
        consume: impl FnOnce(&[u8]) -> Result<T, &'static str>,
    ) -> Result<T, &'static str> {
        let mut ptr = std::ptr::null_mut();
        let id = name();
        // SAFETY: valid target and output pointer. Only use the allocation on success.
        if unsafe { CredReadW(id.as_ptr(), CRED_TYPE_GENERIC, 0, &mut ptr) } == 0 {
            return Err("Windows 凭据不存在或无法读取，请重新授权");
        }
        if ptr.is_null() {
            return Err(INVALID);
        }
        let record = Record(ptr);
        // SAFETY: the returned structure and blob remain valid until record drops.
        let c = unsafe { &*record.0 };
        if c.CredentialBlob.is_null()
            || c.CredentialBlobSize == 0
            || c.CredentialBlobSize > CRED_MAX_CREDENTIAL_BLOB_SIZE
        {
            return Err(INVALID);
        }
        let bytes =
            unsafe { std::slice::from_raw_parts(c.CredentialBlob, c.CredentialBlobSize as usize) };
        consume(bytes)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::Protocol::*;
    #[test]
    #[ignore = "使用独立临时 Windows 凭据，跨进程验证后清理"]
    fn isolated_vault_restart() {
        use crate::authorization::Purpose::Draft;
        use std::{
            process::Command,
            time::{SystemTime, UNIX_EPOCH},
        };
        let Ok(stage) = std::env::var("EXPENSES_TEST_VAULT_STAGE") else {
            let id = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
                .to_string();
            let run = |stage: &str| {
                Command::new(std::env::current_exe().unwrap())
                    .args([
                        "--exact",
                        "authorization::windows_vault::tests::isolated_vault_restart",
                        "--ignored",
                        "--nocapture",
                    ])
                    .env("EXPENSES_TEST_VAULT_STAGE", stage)
                    .env("EXPENSES_TEST_VAULT_ID", &id)
                    .status()
                    .unwrap()
                    .success()
            };
            assert!(run("save"));
            let restored = run("restore");
            let removed = run("remove");
            assert!(removed && run("absent"));
            assert!(restored);
            return;
        };
        let id = std::env::var("EXPENSES_TEST_VAULT_ID")
            .unwrap()
            .parse::<u128>()
            .unwrap();
        assert!(id > u128::from(u32::MAX));
        let mut vault = WindowsVault;
        let mut session = Session::default();
        let target = Target::new(OpenAi, "https://fixture.invalid", "fixture").unwrap();
        match stage.as_str() {
            "save" => {
                let mut ptr = std::ptr::null_mut();
                let key = name();
                // SAFETY: key is NUL terminated and ptr is writable. Never replace an existing record.
                if unsafe { CredReadW(key.as_ptr(), CRED_TYPE_GENERIC, 0, &mut ptr) } != 0 {
                    let _existing = Record(ptr);
                    panic!("测试凭据已存在");
                }
                assert_eq!(unsafe { GetLastError() }, ERROR_NOT_FOUND);
                session
                    .remember(target, "fixture-only".into(), &mut vault)
                    .unwrap();
            }
            "restore" => {
                assert_eq!(vault.saved_target().unwrap(), target);
                vault.restore(&mut session, target.clone()).unwrap();
                let permit = session.authorize(&target, Draft).unwrap();
                assert!(session.redeem(permit, Draft).unwrap().1 == "fixture-only");
                let other = Target::new(OpenAi, "https://other.invalid", "fixture").unwrap();
                assert!(vault.restore(&mut session, other.clone()).is_err());
                assert!(
                    session.authorize(&target, Draft).is_none()
                        && session.authorize(&other, Draft).is_none()
                );
            }
            "remove" => {
                session.forget(&mut vault).unwrap();
                session.forget(&mut vault).unwrap();
            }
            "absent" => {
                assert!(vault.saved_target().is_err());
                assert!(vault.restore(&mut session, target.clone()).is_err());
                assert!(session.authorize(&target, Draft).is_none());
            }
            _ => panic!("未知测试阶段"),
        }
    }
    #[test]
    fn saved_target_roundtrip_rejects_corrupt_records() {
        for p in [OpenAi, Claude] {
            let t = Target::new(p, "https://example.org/gateway", "模型").unwrap();
            let blob = encode(&t, "fixture").unwrap();
            assert_eq!(saved_target(&blob).unwrap(), t);
            assert!(!t.destination().contains("fixture"));
            assert!(saved_target(&blob[..blob.len() - 7]).is_err());
        }
        for s in [
            "bad",
            "/v1/messages\nhttp://example.org/v1/messages\nm\nk",
            "/v1/messages\nhttps://example.org/v1/messages\nm\nk\nmore",
        ] {
            assert!(saved_target(s.as_bytes()).is_err())
        }
    }
    #[test]
    fn vault_blob_checks_binding_and_size() {
        let t = Target::new(OpenAi, "https://example.org", "m").unwrap();
        let bytes = encode(&t, "fixture").unwrap();
        assert!(decode(&t, &bytes).unwrap() == "fixture");
        for other in [
            Target::new(Claude, "https://example.org", "m"),
            Target::new(OpenAi, "https://example.org/custom", "m"),
            Target::new(OpenAi, "https://example.org", "model"),
        ] {
            assert!(decode(&other.unwrap(), &bytes).is_err())
        }
        assert!(decode(&t, &[255]).is_err());
        assert!(encode(&t, &"a".repeat(3000)).is_err());
        assert!(encode(&t, "a\nb").is_err());
    }
}
