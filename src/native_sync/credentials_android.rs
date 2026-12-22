use crate::store::Result;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Credentials {
    pub account: String,
    pub password: String,
}

unsafe extern "C" {
    fn wenjian_android_credentials(op:i32, data:*mut u8, len:usize) -> i32;
}

fn call(op:i32,data:&mut [u8])->Result<usize>{
    // Synchronous JNI call, the Java side never receives the native pointer.
    let n=unsafe {wenjian_android_credentials(op,data.as_mut_ptr(),data.len())};
    if n<0 || n as usize>data.len(){
        return Err("无法访问安卓安全存储，请解锁手机后重试。".into())
    }
    Ok(n as usize)
}

pub(super) fn load()->Result<Option<Credentials>> {
    let mut data=vec![0;8192];
    let n=call(0,&mut data)?;
    if n==0 {return Ok(None);}
    Ok(Some(serde_json::from_slice(&data[..n])?))
}
pub(super) fn save(connection:&Credentials)->Result<()>{
    let mut data=serde_json::to_vec(connection)?;
    if data.len()>8192 {return Err("账号信息过长。".into());}
    call(1,&mut data)?;
    Ok(())
}
pub(super) fn forget()->Result<()> {call(2,&mut [])?;Ok(())}
