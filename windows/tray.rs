//! Close to the tray only after the editor confirms its pending writes.
use std::cell::{Cell,RefCell};
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use tao::event_loop::EventLoopProxy;
use windows::{core::{w,PCWSTR}, Win32::{Foundation::*,UI::{Shell::*,WindowsAndMessaging::*}}};
use super::Action;

const TRAY_EVENT:u32=WM_APP+236;
const ID:usize=57;

thread_local! {
    static LIVE:Cell<bool>=const {Cell::new(false)};
    static RESTART:Cell<u32>=const {Cell::new(0)};
    static CALLBACK:RefCell<Option<EventLoopProxy<Action>>>=const {RefCell::new(None)};
}

pub fn active()->bool {LIVE.get()}

fn notify(hwnd:HWND, icon:HICON, op:NOTIFY_ICON_MESSAGE)->bool{
    let mut data=NOTIFYICONDATAW{
        cbSize:std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd:hwnd,uID:ID as u32,uFlags:NIF_ICON|NIF_MESSAGE|NIF_TIP,
        uCallbackMessage:TRAY_EVENT,hIcon:icon,..Default::default()
    };
    for (to,ch) in data.szTip.iter_mut().zip("问间 · 点击恢复，右键退出".encode_utf16()){*to=ch;}
    unsafe{Shell_NotifyIconW(op,&data).as_bool()}
}
fn show(hwnd:HWND){
    unsafe{
        let _=ShowWindow(hwnd,if IsIconic(hwnd).as_bool(){SW_RESTORE}else{SW_SHOW});
        let _=SetForegroundWindow(hwnd);
    }
}

pub fn reveal_existing() -> bool {
    unsafe extern "system" fn find(hwnd:HWND,param:LPARAM)->windows::core::BOOL{
        unsafe{
            if !GetPropW(hwnd,w!("WenjianRustWindow.v1")).is_invalid(){
                *(param.0 as *mut HWND)=hwnd;
                return false.into();
            }
        }
        true.into()
    }
    let mut hwnd=HWND::default();
    unsafe{
        let _=EnumWindows(Some(find),LPARAM((&mut hwnd as *mut HWND) as isize));
        if hwnd.is_invalid(){return false;}
        let _=ShowWindowAsync(hwnd,SW_RESTORE);
        let _=SetForegroundWindow(hwnd);
    }
    true
}

unsafe extern "system" fn callback(hwnd:HWND,msg:u32,wp:WPARAM,lp:LPARAM,_id:usize,icon:usize)->LRESULT{
    let icon=HICON(icon as _);
    unsafe{
        if msg==TRAY_EVENT && wp.0==ID {
            match lp.0 as u32{
                WM_LBUTTONUP | WM_LBUTTONDBLCLK=>show(hwnd),
                WM_RBUTTONUP=>{
                    if let Ok(menu)=CreatePopupMenu(){
                        let _=AppendMenuW(menu,MF_STRING,1,w!("打开问间"));
                        let _=AppendMenuW(menu,MF_STRING,2,w!("保存并退出"));
                        let mut point=POINT::default();
                        let _=GetCursorPos(&mut point);
                        let _=SetForegroundWindow(hwnd);
                        let cmd=TrackPopupMenu(menu,TPM_RETURNCMD|TPM_RIGHTBUTTON,point.x,point.y,None,hwnd,None).0;
                        let _=DestroyMenu(menu);
                        let _=PostMessageW(Some(hwnd),WM_NULL,WPARAM(0),LPARAM(0));
                        if cmd==1{show(hwnd);}
                        if cmd==2{
                            show(hwnd);
                            CALLBACK.with_borrow(|slot|if let Some(tx)=slot{let _=tx.send_event(Action::Quit);});
                        }
                    }
                }
                _=>{}
            }
            return LRESULT(0);
        }
        if msg!=0&&msg==RESTART.get(){
            LIVE.set(notify(hwnd,icon,NIM_ADD));
            if !active(){show(hwnd);}
        }
        if msg==WM_NCDESTROY{
            if LIVE.replace(false){notify(hwnd,icon,NIM_DELETE);}
            let _=RemovePropW(hwnd,w!("WenjianRustWindow.v1"));
            let _=RemoveWindowSubclass(hwnd,Some(callback),ID);
            let _=DestroyIcon(icon);
            CALLBACK.replace(None);
        }
        DefSubclassProc(hwnd,msg,wp,lp)
    }
}

pub fn install(handle:isize,path:&Path,proxy:EventLoopProxy<Action>){
    let wide:Vec<u16>=path.as_os_str().encode_wide().chain([0]).collect();
    let hwnd=HWND(handle as _);
    unsafe{
        let Ok(image)=LoadImageW(None,PCWSTR(wide.as_ptr()),IMAGE_ICON,20,20,LR_LOADFROMFILE) else{return;};
        let icon=HICON(image.0);
        if !SetWindowSubclass(hwnd,Some(callback),ID,icon.0 as usize).as_bool(){
            let _=DestroyIcon(icon);
            return;
        }
        let _=SetPropW(hwnd,w!("WenjianRustWindow.v1"),Some(HANDLE(1usize as _)));
        RESTART.set(RegisterWindowMessageW(w!("TaskbarCreated")));
        CALLBACK.replace(Some(proxy));
        LIVE.set(notify(hwnd,icon,NIM_ADD));
    }
}
