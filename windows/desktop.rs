use crate::{backend, backup, native_sync, server::Service, store::Result};
use std::path::{Path, PathBuf};
use tao::{
    dpi::LogicalSize,
    event::{Event, WindowEvent},
    event_loop::{ControlFlow, EventLoopBuilder},
    platform::windows::{IconExtWindows, WindowBuilderExtWindows},
    window::{Icon, WindowBuilder},
};
use uuid::Uuid;
use wry::{NewWindowResponse, WebContext, WebViewBuilder};

enum Action {
    Import(Option<i64>),
    Backup,
    Restore,
    ChooseLibrary,
    Sync(SyncAction),
    Exit,
    Finished(serde_json::Value),
}

#[derive(serde::Deserialize)]
#[serde(tag = "operation", rename_all = "snake_case", deny_unknown_fields)]
enum SyncAction {
    Connect { account: String, password: String },
    Check,
    Push,
    Pull,
    Forget,
}

pub fn run(root: PathBuf, resources: PathBuf) -> Result<()> {
    crate::portable_fs::private_dir(&root, true)?;
    let root = root.canonicalize()?;
    let session_path = root.join("WebView2");
    let config = root.join("active-library.json");
    let default_library = root.join("资料库");
    let selected = if config.is_file() {
        let selected: PathBuf = serde_json::from_slice(&std::fs::read(&config)?)?;
        if (selected != default_library && !selected.starts_with(root.join("恢复的资料库")))
            || !selected.join(crate::store::DATABASE).is_file()
        {
            return Err("找不到上次打开的资料库，请恢复资料库路径。".into());
        }
        selected
    } else {
        default_library
    };
    let icon = resources
        .parent()
        .and_then(|path| Icon::from_path(path.join("AppIcon.ico"), None).ok());
    let service = Service::start(selected, resources)?;
    let mut context = WebContext::new(Some(session_path));
    let event_loop = EventLoopBuilder::<Action>::with_user_event().build();
    let window = WindowBuilder::new()
        .with_title("问间")
        .with_window_icon(icon.clone())
        .with_taskbar_icon(icon)
        .with_inner_size(LogicalSize::new(1310.0, 855.0))
        .with_min_inner_size(LogicalSize::new(780.0, 570.0))
        .with_visible(false)
        .build(&event_loop)?;
    let window_url = service.url.clone();
    let ipc_url = service.url.clone();
    let proxy = event_loop.create_proxy();
    let ipc = proxy.clone();
    let webview = WebViewBuilder::new_with_web_context(&mut context)
        .with_url(&service.url)
        .with_background_color((233,237,231,255))
        .with_new_window_req_handler(|_,_|NewWindowResponse::Deny)
        .with_navigation_handler(move |target| target.starts_with(&window_url))
        .with_ipc_handler(move |message| {
            if !message.uri().to_string().starts_with(&ipc_url) { return; }
            let action = match message.body().as_str() {
                "import" => Action::Import(None),
                import if import.starts_with("import:") => {
                    let Ok(folder) = import["import:".len()..].parse::<i64>() else { return; };
                    Action::Import(Some(folder))
                }
                "backup" => Action::Backup,
                "restore" => Action::Restore,
                "choose-library" => Action::ChooseLibrary,
                "exit" => Action::Exit,
                json if json.len() <= 3500 => match serde_json::from_str(json) {
                    Ok(action) => Action::Sync(action),
                    Err(_) => return,
                },
                _ => return,
            };
            let _ = ipc.send_event(action);
        })
        .build(&window).map_err(|error|format!("无法启动 Microsoft Edge WebView2。请检查 Windows 的 WebView2 运行时后重试。\n{error}"))?;
    window.set_visible(true);

    let mut busy = false;
    event_loop.run(move |event,_,flow| {
        *flow=ControlFlow::Wait;
        let action=match event {
            Event::WindowEvent {event:WindowEvent::CloseRequested,..} =>{
                let _=webview.evaluate_script("window.wenjianClose ? window.wenjianClose() : window.ipc.postMessage('exit')");
                return;
            }
            Event::UserEvent(action)=>action,
            _=>return,
        };
        match action {
            Action::Exit if !busy => *flow=ControlFlow::Exit,
            Action::Exit => {
                let _ = webview.evaluate_script("window.wenjianNativeResult?.({error:'正在处理资料库，请完成后再退出。',busy:true})");
            }
            Action::Finished(value) => {
                busy = false;
                let _=webview.evaluate_script(&format!("window.wenjianNativeResult?.({value})"));
            }
            _ if busy => {
                let _ = webview.evaluate_script("window.wenjianNativeResult?.({error:'已有一项资料库操作正在进行。',busy:true})");
            }
            action => {
                busy = true;
                let _ = webview.evaluate_script("window.wenjianNativeBusy?.()");
                let reply=proxy.clone();
                let root=root.clone();
                let source=service.root.clone();
                let store=service.store.clone();
                std::thread::spawn(move || {
                    let result = operate(action,&root,&source,&store);
                    let response = match result {
                        Ok(value)=>value,
                        Err(error)=>serde_json::json!({"error":error.to_string()}),
                    };
                    let _=reply.send_event(Action::Finished(response));
                });
            }
        }
    });
}

fn select_library(root: &Path, chosen: &Path) -> Result<()> {
    use std::io::Write;
    let pointer = root.join("active-library.json");
    let staged = root.join(format!(".active-library-{}.json", Uuid::new_v4().simple()));
    let result = (|| -> Result<()> {
        let mut file = crate::portable_fs::private_file(&staged)?;
        serde_json::to_writer(&mut file, &chosen)?;
        file.flush()?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&staged, pointer)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&staged);
    }
    result
}

fn operate(
    action: Action,
    root: &Path,
    source: &Path,
    store: &std::sync::Mutex<crate::store::Store>,
) -> Result<serde_json::Value> {
    use serde_json::json;
    match action {
        Action::Import(folder) => {
            let Some(path) = rfd::FileDialog::new()
                .set_title("导入书籍")
                .add_filter("PDF / EPUB", &["pdf", "epub"])
                .pick_file()
            else {
                return Ok(json!(null));
            };
            let id = backend::import(
                &*store.lock().map_err(|_| "本机资料库暂不可用。")?,
                &path,
                folder,
            )?;
            Ok(json!({"book":id}))
        }
        Action::Backup => {
            let Some(parent) = rfd::FileDialog::new()
                .set_title("选择备份的保存位置")
                .pick_folder()
            else {
                return Ok(json!(null));
            };
            let target = parent.join(format!("问间完整备份-{}", crate::store::clock_ms()));
            let count = backup::export(source, &target)?;
            Ok(json!({"message":format!("完整备份已保存，包含 {count} 本书。"),"location":target}))
        }
        Action::Restore | Action::ChooseLibrary => {
            let Some(pick) = rfd::FileDialog::new()
                .set_title("选择问间资料库或完整备份")
                .pick_folder()
            else {
                return Ok(json!(null));
            };
            let directory = root.join("恢复的资料库");
            crate::portable_fs::private_dir(&directory, true)?;
            let pick = pick.canonicalize()?;
            let chosen = if matches!(action, Action::ChooseLibrary) && pick == root.join("资料库")
            {
                backup::profile_path(&pick)?
            } else if matches!(action, Action::ChooseLibrary) && pick.starts_with(&directory) {
                backup::profile_path(&pick)?
            } else {
                let new = directory.join(format!("资料库-{}", Uuid::new_v4().simple()));
                backup::restore_new(&pick, &new)?;
                new
            };
            select_library(root, &chosen)?;
            Ok(
                json!({"message":"资料库已就绪。退出问间后重新打开，即可进入选中的资料库。","location":chosen}),
            )
        }
        Action::Sync(action) => {
            let job = match action {
                SyncAction::Connect { account, password } => {
                    native_sync::connect_new(source.to_path_buf(), account, password)?
                }
                SyncAction::Check => {
                    native_sync::connect_saved(source.to_path_buf(), native_sync::Action::Check)?
                }
                SyncAction::Push => {
                    native_sync::connect_saved(source.to_path_buf(), native_sync::Action::Push)?
                }
                SyncAction::Pull => {
                    let directory = root.join("恢复的资料库");
                    crate::portable_fs::private_dir(&directory, true)?;
                    let download = directory.join(format!("坚果云-{}", Uuid::new_v4().simple()));
                    native_sync::connect_saved(
                        source.to_path_buf(),
                        native_sync::Action::Pull(download),
                    )?
                }
                SyncAction::Forget => {
                    native_sync::forget_saved()?;
                    return Ok(json!({"message":"已清除坚果云连接。"}));
                }
            };
            let report = job.recv()??;
            if let Some(library) = report.downloaded {
                select_library(root, &library)?;
                Ok(json!({"message": format!("{} 重新打开问间后进入云端副本。", report.message)}))
            } else {
                Ok(json!({"message": report.message}))
            }
        }
        _ => Ok(json!(null)),
    }
}

pub fn error_dialog(message: &str) {
    rfd::MessageDialog::new()
        .set_title("问间")
        .set_description(message)
        .set_level(rfd::MessageLevel::Error)
        .show();
}
