use crate::store::Result;
use serde::{Deserialize, Serialize};
use windows::{
    Win32::{
        Foundation::ERROR_NOT_FOUND,
        Security::Credentials::{
            CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW, CredDeleteW, CredFree,
            CredReadW, CredWriteW,
        },
    },
    core::{HRESULT, PWSTR, w},
};

const NOT_FOUND: HRESULT = HRESULT::from_win32(ERROR_NOT_FOUND.0);

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Credentials {
    pub account: String,
    pub password: String,
}

pub(super) fn load() -> Result<Option<Credentials>> {
    let mut raw = std::ptr::null_mut();
    let result = unsafe {
        CredReadW(
            w!("WenjianRust/Nutstore"),
            CRED_TYPE_GENERIC,
            None,
            &mut raw,
        )
    };
    if result
        .as_ref()
        .is_err_and(|error| error.code() == NOT_FOUND)
    {
        return Ok(None);
    }
    result.map_err(|error| format!("无法读取 Windows 凭据管理器。{error}"))?;
    if raw.is_null() {
        return Err("Windows 凭据管理器返回了空记录。".into());
    }
    let result = unsafe {
        let credential = &*raw;
        let parsed = if credential.CredentialBlobSize == 0 || credential.CredentialBlob.is_null() {
            Err("保存的坚果云凭据无效。".into())
        } else {
            let bytes = std::slice::from_raw_parts(
                credential.CredentialBlob,
                credential.CredentialBlobSize as usize,
            );
            serde_json::from_slice(bytes).map(Some).map_err(Into::into)
        };
        CredFree(raw.cast());
        parsed
    };
    result
}

pub(super) fn save(connection: &Credentials) -> Result<()> {
    let mut blob = serde_json::to_vec(connection)?;
    if blob.len() > 2560 {
        return Err("坚果云凭据长度超出 Windows 凭据管理器上限。".into());
    }
    let mut target: Vec<u16> = "WenjianRust/Nutstore".encode_utf16().chain([0]).collect();
    let mut account: Vec<u16> = connection.account.encode_utf16().chain([0]).collect();
    let credential = CREDENTIALW {
        Type: CRED_TYPE_GENERIC,
        TargetName: PWSTR(target.as_mut_ptr()),
        CredentialBlobSize: blob.len() as u32,
        CredentialBlob: blob.as_mut_ptr(),
        Persist: CRED_PERSIST_LOCAL_MACHINE,
        UserName: PWSTR(account.as_mut_ptr()),
        ..Default::default()
    };
    unsafe { CredWriteW(&credential, 0) }
        .map_err(|error| format!("无法保存到 Windows 凭据管理器。{error}"))?;
    Ok(())
}

pub(super) fn forget() -> Result<()> {
    let result = unsafe { CredDeleteW(w!("WenjianRust/Nutstore"), CRED_TYPE_GENERIC, None) };
    if result
        .as_ref()
        .is_err_and(|error| error.code() == NOT_FOUND)
    {
        return Ok(());
    }
    result.map_err(|error| format!("无法清除 Windows 凭据。{error}"))?;
    Ok(())
}
