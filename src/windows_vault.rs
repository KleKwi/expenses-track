use super::{Session, Target, Vault};
use windows_sys::Win32::{
    Foundation::{ERROR_NOT_FOUND, GetLastError},
    Security::Credentials::*,
};

pub struct WindowsVault;
const INVALID: &str = "凭据无效或与当前服务不匹配，请重新授权";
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
