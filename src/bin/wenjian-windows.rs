#![cfg_attr(windows, windows_subsystem = "windows")]
// The platform modules also contain commands used by the Mac interface.
#![allow(dead_code)]

include!("../portable_app_modules.rs");

use std::{path::PathBuf, process::ExitCode};
use store::Result;

fn run() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    if let Some(mode) = args.next() {
        if mode == "--preview" {
            let root = PathBuf::from(args.next().ok_or("缺少独立测试目录。")?);
            let assets = PathBuf::from(args.next().ok_or("缺少 PDF.js 静态资源路径。")?);
            if args.next().is_some() {
                return Err("测试入口只接受两个参数。".into());
            }
            let service = server::Service::start(root, assets)?;
            println!("{}", service.url);
            std::io::Write::flush(&mut std::io::stdout())?;
            loop {
                std::thread::park();
            }
        }
        if mode == "--backup" || mode == "--restore" {
            let from = PathBuf::from(args.next().ok_or("缺少来源目录。")?);
            let to = PathBuf::from(args.next().ok_or("缺少目标目录。")?);
            if args.next().is_some() {
                return Err("备份与恢复仅接受两个目录。".into());
            }
            let count = if mode == "--backup" {
                backup::export(&from, &to)?
            } else {
                backup::restore_new(&from, &to)?
            };
            println!("{count}");
            return Ok(());
        }
        return Err("不支持的问间参数。".into());
    }
    #[cfg(windows)]
    {
        let local =
            PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or("无法读取本机应用资料目录。")?);
        let root = local.join("WenjianRust");
        let executable = std::env::current_exe()?;
        let resources = executable
            .parent()
            .ok_or("找不到安装目录。")?
            .join("resources");
        return desktop::run(root, resources);
    }
    #[cfg(not(windows))]
    Err("此入口用于 Windows。Mac 测试请使用 --preview。".into())
}

fn main() -> ExitCode {
    if let Err(error) = run() {
        eprintln!("问间启动失败：{error}");
        #[cfg(windows)]
        desktop::error_dialog(&error.to_string());
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}
