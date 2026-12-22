//! Device-only preferences. An unreadable file must never prevent opening a library.
use crate::store::Result;
use std::{
    fs::{self, OpenOptions},
    io::{Read, Write},
    os::unix::fs::OpenOptionsExt,
    path::Path,
};
const LIMIT: u64 = 256 * 1024;
pub fn load<T: serde::de::DeserializeOwned>(root: &Path, key: &str) -> Option<T> {
    if !valid(key) {
        return None;
    }
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(root.join(format!(".wenjian-ui-{key}")))
        .ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.len() > LIMIT {
        return None;
    }
    let mut buf = Vec::new();
    file.take(LIMIT + 1).read_to_end(&mut buf).ok()?;
    serde_json::from_slice(&buf).ok()
}
fn valid(key: &str) -> bool {
    !key.is_empty()
        && key.len() < 128
        && key.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
}
pub fn save(root: &Path, key: &str, value: &impl serde::Serialize) -> Result<()> {
    let bytes = serde_json::to_vec(value)?;
    if !valid(key) || bytes.len() as u64 > LIMIT {
        return Err("无法保存本机视图偏好。".into());
    }
    let stage = root.join(format!(".wenjian-ui-{}.tmp", uuid::Uuid::new_v4().simple()));
    let result = (|| -> Result<()> {
        let mut f = crate::portable_fs::private_file(&stage)?;
        f.write_all(&bytes)?;
        drop(f);
        fs::rename(&stage, root.join(format!(".wenjian-ui-{key}")))?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(stage);
    }
    result
}
#[test]
fn damaged_or_oversized_preferences() {
    let p = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    fs::create_dir(&p).unwrap();
    assert!(save(&p, "../escape", &12).is_err());
    save(&p, "writing", &12).unwrap();
    assert!(save(&p, "writing", &"a".repeat(LIMIT as usize)).is_err());
    assert_eq!(load::<u32>(&p, "writing"), Some(12));
    fs::write(p.join(".wenjian-ui-writing"), b"{").unwrap();
    assert_eq!(load::<u32>(&p, "writing"), None);
    fs::remove_dir_all(p).unwrap();
}
