//! Best effort only. Never pass ledger data, panic payloads or service errors here.
use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
    time::SystemTime,
};
static DIR: OnceLock<PathBuf> = OnceLock::new();
static LOCK: Mutex<()> = Mutex::new(());
const LIMIT: u64 = 1024 * 1024;

pub fn init() {
    let Some(dir) = std::env::var_os("EXPENSES_DATA_DIR")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("LOCALAPPDATA").map(|p| PathBuf::from(p).join("ExpensesTrack"))
        })
        .filter(|p| p.is_absolute())
    else {
        return;
    };
    if DIR.set(dir.join("logs")).is_err() {
        return;
    }
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if let Some(loc) = info.location() {
            let file = Path::new(loc.file())
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("unknown");
            record(&format!("ERROR panic {file}:{}", loc.line()));
        } else {
            event("ERROR panic")
        }
        previous(info);
    }));
    event("INFO application start");
}
pub fn event(message: &'static str) {
    record(message)
}
fn record(message: &str) {
    let Some(dir) = DIR.get() else { return };
    let Ok(_guard) = LOCK.try_lock() else { return };
    let _ = append(dir, message, LIMIT);
}
fn append(dir: &Path, message: &str, limit: u64) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    let path = dir.join("app.log");
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default();
    let line = format!(
        "unix_ms={} pid={} v{} {}\n",
        now.as_millis(),
        std::process::id(),
        env!("CARGO_PKG_VERSION"),
        message
    );
    if fs::metadata(&path).is_ok_and(|m| m.len() + line.len() as u64 > limit) {
        fs::rename(&path, dir.join("app.1.log"))?;
    }
    OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?
        .write_all(line.as_bytes())
}
#[test]
fn rotates_and_tolerates_unwritable_destination() {
    let dir = std::env::temp_dir().join(format!(
        "expenses-log-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    append(&dir, "first", LIMIT).unwrap();
    append(&dir, "second", 1).unwrap();
    append(&dir, "third", 1).unwrap();
    assert!(
        fs::read_to_string(dir.join("app.1.log"))
            .unwrap()
            .contains("second")
    );
    assert!(
        fs::read_to_string(dir.join("app.log"))
            .unwrap()
            .contains("third")
    );
    assert!(append(&dir.join("app.log"), "ignored", LIMIT).is_err());
    fs::remove_dir_all(dir).unwrap();
}
