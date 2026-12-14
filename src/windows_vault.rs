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
impl WindowsVault {
    pub fn restore(&self, session: &mut Session, target: Target) -> Result<(), &'static str> {
        session.clear();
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
        let key = decode(&target, bytes)?;
        session.enable(target, key)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::Protocol::*;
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
