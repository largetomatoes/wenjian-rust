use crate::store::Result;
use objc2_core_foundation::{CFBoolean, CFData, CFDictionary, CFRetained, CFString, CFType};
use serde::{Deserialize, Serialize};
use std::ptr::{NonNull, null_mut};

const SERVICE: &str = "com.wenjian.local-rust.native-preview.nutstore";
const SLOT: &str = "connection-v1";
const NOT_FOUND: i32 = -25300;
const DUPLICATE: i32 = -25299;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Credentials {
    pub account: String,
    pub password: String,
}

#[link(name = "Security", kind = "framework")]
unsafe extern "C" {
    static kSecClass: &'static CFString;
    static kSecClassGenericPassword: &'static CFString;
    static kSecAttrService: &'static CFString;
    static kSecAttrAccount: &'static CFString;
    static kSecReturnData: &'static CFString;
    static kSecValueData: &'static CFString;
    fn SecItemCopyMatching(query: &CFDictionary, result: *mut *mut CFType) -> i32;
    fn SecItemAdd(query: &CFDictionary, result: *mut *mut CFType) -> i32;
    fn SecItemUpdate(query: &CFDictionary, attributes: &CFDictionary) -> i32;
    fn SecItemDelete(query: &CFDictionary) -> i32;
}

type Query = CFRetained<CFDictionary<CFString, CFType>>;

fn query(service: &str, extra: Option<(&CFString, &CFType)>) -> Query {
    let service = CFString::from_str(service);
    let account = CFString::from_str(SLOT);
    let mut keys = unsafe { vec![kSecClass, kSecAttrService, kSecAttrAccount] };
    let mut values: Vec<&CFType> = unsafe {
        vec![
            kSecClassGenericPassword.as_ref(),
            service.as_ref(),
            account.as_ref(),
        ]
    };
    if let Some((key, value)) = extra {
        keys.push(key);
        values.push(value);
    }
    CFDictionary::from_slices(&keys, &values)
}

fn status(code: i32) -> Result<()> {
    if code != 0 {
        return Err(format!("无法访问系统钥匙串（{code}）。").into());
    }
    Ok(())
}

#[cfg(target_os = "ios")]
fn service() -> &'static str { "com.wenjian.rust.mobile.nutstore" }

#[cfg(not(target_os = "ios"))]
fn service() -> &'static str {
    if crate::is_mac_candidate() {
        "com.wenjian.local-rust.mac-candidate.nutstore"
    } else {
        SERVICE
    }
}

pub(super) fn load() -> Result<Option<Credentials>> {
    load_from(service())
}

fn load_from(service: &str) -> Result<Option<Credentials>> {
    load_value(service)
}

pub(crate) fn load_value<T: serde::de::DeserializeOwned>(service: &str) -> Result<Option<T>> {
    let lookup = query(
        service,
        Some(unsafe { (kSecReturnData, CFBoolean::new(true).as_ref()) }),
    );
    let mut raw = null_mut();
    let code = unsafe { SecItemCopyMatching(lookup.as_opaque(), &mut raw) };
    if code == NOT_FOUND {
        return Ok(None);
    }
    status(code)?;
    let data =
        unsafe { CFRetained::from_raw(NonNull::new(raw).ok_or("钥匙串未返回连接。")?) };
    let data = data
        .downcast::<CFData>()
        .map_err(|_| "钥匙串连接格式无效。")?;
    serde_json::from_slice(&data.to_vec())
        .map(Some)
        .map_err(|_| "钥匙串中的云存储连接无法读取。".into())
}

pub(super) fn save(credentials: &Credentials) -> Result<()> {
    save_to(service(), credentials)
}

fn save_to(service: &str, credentials: &Credentials) -> Result<()> {
    save_value(service, credentials)
}

pub(crate) fn save_value(service: &str, value: &impl Serialize) -> Result<()> {
    let data = CFData::from_bytes(&serde_json::to_vec(value)?);
    let attribute = unsafe { kSecValueData };
    let change: Query = CFDictionary::from_slices(&[attribute], &[data.as_ref()]);
    let lookup = query(service, None);
    let update = || unsafe { SecItemUpdate(lookup.as_opaque(), change.as_opaque()) };
    let code = update();
    if code != NOT_FOUND {
        return status(code);
    }
    let addition = query(service, Some((attribute, data.as_ref())));
    let code = unsafe { SecItemAdd(addition.as_opaque(), null_mut()) };
    status(if code == DUPLICATE { update() } else { code })
}

pub(super) fn forget() -> Result<()> {
    forget_from(service())
}

pub(crate) fn forget_from(service: &str) -> Result<()> {
    let lookup = query(service, None);
    let code = unsafe { SecItemDelete(lookup.as_opaque()) };
    if code == NOT_FOUND {
        Ok(())
    } else {
        status(code)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires the Mac login keychain; uses a disposable item"]
    fn saved_connection_is_read_updated_and_removed() -> Result<()> {
        let service = format!("{SERVICE}.fixture.{}", std::process::id());
        let outcome = (|| -> Result<()> {
            assert!(load_from(&service)?.is_none());
            let mut connection = Credentials {
                account: "reader@example.invalid".into(),
                password: "first only for testing".into(),
            };
            save_to(&service, &connection)?;
            assert_eq!(load_from(&service)?.unwrap().password, connection.password);
            connection.password = "second only for testing".into();
            save_to(&service, &connection)?;
            assert_eq!(load_from(&service)?.unwrap().password, connection.password);
            Ok(())
        })();
        forget_from(&service)?;
        assert!(load_from(&service)?.is_none());
        outcome
    }
}
