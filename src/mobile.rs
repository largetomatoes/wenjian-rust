#![cfg(feature = "mobile")]
#![allow(dead_code)]

include!("portable_app_modules.rs");

use std::ffi::{CStr, CString, c_char};
use std::path::PathBuf;
use std::sync::Mutex;

static SERVICE: Mutex<Option<server::Service>> = Mutex::new(None);

fn open(root: PathBuf, assets: PathBuf) -> store::Result<String> {
    let mut service = SERVICE.lock().map_err(|_| "无法访问已打开的本机资料库。")?;
    if let Some(service) = service.as_ref() {
        return Ok(service.url.clone());
    }
    let opened = server::Service::start(root, assets)?;
    let url = opened.url.clone();
    *service = Some(opened);
    Ok(url)
}

/// # Safety
/// Both arguments must be valid NUL-terminated UTF-8 strings for the duration of this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wenjian_mobile_start(
    root: *const c_char,
    assets: *const c_char,
) -> *mut c_char {
    let result = std::panic::catch_unwind(|| -> store::Result<String> {
        if root.is_null() || assets.is_null() {
            return Err("缺少本机资料目录。".into());
        }
        let root = unsafe { CStr::from_ptr(root) }.to_str()?;
        let assets = unsafe { CStr::from_ptr(assets) }.to_str()?;
        open(PathBuf::from(root), PathBuf::from(assets))
    });
    let message = match result {
        Ok(Ok(url)) => url,
        Ok(Err(error)) => format!("无法打开问间：{error}"),
        Err(_) => "无法打开问间的本机资料库。".into(),
    };
    CString::new(message).map_or(std::ptr::null_mut(), CString::into_raw)
}

/// # Safety
/// The pointer must have been returned by wenjian_mobile_start and be released exactly once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wenjian_mobile_free(value: *mut c_char) {
    if !value.is_null() {
        drop(unsafe { CString::from_raw(value) });
    }
}
