#![recursion_limit = "512"]

mod app;
mod appearance;
mod article_view;
mod articles;
mod autosave;
mod backup;
mod board;
mod board_format;
mod board_lookup;
mod backlinks;
mod book_scan;
mod bookshelf;
mod bookshelf_view;
mod card_drawer;
mod card_view;
mod cards;
mod comparison;
mod connection_view;
mod connections;
mod cross;
mod cross_layout;
mod cross_picker;
mod cross_routes;
mod drag;
mod epub;
mod epub_pages;
mod epub_toc;
mod epub_view;
mod first_run;
mod first_run_data;
mod laptop_update;
mod last_reading;
mod local_ui;
mod legacy_migration;
mod library_search;
mod library_search_view;
mod mark_colors;
mod mark_color_data;
mod native_sync;
#[cfg(all(test,feature="mobile"))]
mod mobile_cloud;
mod ocr;
mod ocr_data;
mod ocr_correction;
mod oss_backup;
mod pdf;
mod pdf_chapters;
mod pdf_chapters_view;
mod pdf_selection_overlay;
mod plugin_archive;
mod portable_fs;
mod plugin_hub;
mod plugins;
mod process_editor;
mod process_margin;
mod question_collections;
mod question_detail_flow;
mod question_excerpt_view;
mod question_excerpts;
mod question_organization;
mod question_thoughts;
mod question_view;
mod questions;
mod reader_controls;
mod reader_header;
mod reading_boards;
mod reading_note_metadata;
mod reading_notes;
mod reading_records;
mod reading_records_view;
mod reading_shelf_rail;
mod recovery_view;
mod scan_reader;
mod search;
mod store;
mod sync_schedule;
mod workspace_history;
mod workspace_overlay;
mod workspace_settings;
mod writing_notes;
mod zotero;
mod zotero_view;

use objc2::MainThreadMarker;
use std::io::Read;
use std::path::PathBuf;
use store::Result;

fn run() -> Result<()> {
    let mtm = MainThreadMarker::new().ok_or("问间需要在主线程启动。")?;
    let mut args = std::env::args_os().skip(1);
    let mode = args.next();
    if mode.as_deref() == Some(std::ffi::OsStr::new("--stdin-ocr")) {
        watch_ocr_parent(&mut args)?;
        const LIMIT: u64 = 12_000_100;
        let mut image = Vec::new();
        std::io::stdin()
            .lock()
            .take(LIMIT + 1)
            .read_to_end(&mut image)?;
        if image.len() as u64 > LIMIT {
            return Err("识别图像尺寸超限。".into());
        }
        let result = ocr::recognize_browser_image(&image)?;
        serde_json::to_writer(std::io::stdout().lock(), &result)?;
        return Ok(());
    }
    if mode.as_deref() == Some(std::ffi::OsStr::new("--search-worker")) {
        return search::worker(mtm);
    }
    if mode.as_deref() == Some(std::ffi::OsStr::new("--scan-book-worker")) {
        let parent = args
            .next()
            .and_then(|pid| pid.to_str()?.parse().ok())
            .filter(|&pid| pid > 1)
            .ok_or("扫描任务缺少有效的启动方。")?;
        watch_parent(parent)?;
        return book_scan::worker(mtm);
    }
    if mode.as_deref() == Some(std::ffi::OsStr::new("--ocr-worker")) {
        let file = PathBuf::from(args.next().ok_or("缺少扫描书籍。")?);
        let page = args
            .next()
            .and_then(|s| s.to_str()?.parse().ok())
            .ok_or("扫描页码无效。")?;
        let engine = args
            .next()
            .as_deref()
            .and_then(|flag| flag.to_str())
            .map_or(Some(ocr::Engine::Vision), ocr::Engine::parse)
            .ok_or("未知的文字识别引擎。")?;
        watch_ocr_parent(&mut args)?;
        let result = ocr::recognize(&file, page, engine)?;
        serde_json::to_writer(std::io::stdout().lock(), &result)?;
        return Ok(());
    }
    if mode.as_deref() == Some(std::ffi::OsStr::new("--migrate-legacy-copy")) {
        let source = PathBuf::from(args.next().ok_or("缺少原版资料副本。")?);
        let output = PathBuf::from(args.next().ok_or("缺少独立试用资料目录。")?);
        if args.next().is_some() {
            return Err("迁移只接受副本路径和新资料目录。".into());
        }
        return legacy_migration::migrate(mtm, &source, &output);
    }
    if mode.as_deref() == Some(std::ffi::OsStr::new("--migrate-legacy-backup")) {
        let source = PathBuf::from(args.next().ok_or("缺少旧版备份文件。")?);
        let target = PathBuf::from(args.next().ok_or("缺少新资料库的位置。")?);
        if args.next().is_some() {
            return Err("迁移只接受备份文件和新的资料库目录。".into());
        }
        return legacy_migration::migrate_backup(mtm, &source, &target);
    }
    if mode.as_deref() == Some(std::ffi::OsStr::new("--restore-to")) {
        let backup = PathBuf::from(args.next().ok_or("缺少备份路径。")?);
        let target = PathBuf::from(args.next().ok_or("缺少恢复位置。")?);
        if args.next().is_some() {
            return Err("恢复只接受备份及目标两个路径。".into());
        }
        let books = backup::restore_new(&backup, &target)?;
        println!("已验证并恢复 {books} 本书到独立目录。");
        return Ok(());
    }
    if mode.as_deref() == Some(std::ffi::OsStr::new("--library")) {
        let path = PathBuf::from(args.next().ok_or("请选择资料库文件夹。")?);
        if args.next().is_some() {
            return Err("打开资料库只接受一个文件夹。".into());
        }
        let root = backup::profile_path(&path)?;
        let name = root
            .file_name()
            .unwrap_or(root.as_os_str())
            .to_string_lossy();
        return app::run(&root, mtm, None, Some(&name));
    }
    let smoke_mode = match mode.as_deref().and_then(|mode| mode.to_str()) {
        Some("--smoke") => Some(app::SmokeMode::Pdf),
        Some("--smoke-reopen") => Some(app::SmokeMode::ReopenPdf),
        Some("--smoke-scan") => Some(app::SmokeMode::Scan),
        Some("--smoke-scan-fallback") => Some(app::SmokeMode::ScanFallback),
        Some("--smoke-book-scan") => Some(app::SmokeMode::BookScan),
        Some("--smoke-zotero") => Some(app::SmokeMode::Zotero),
        Some("--smoke-reading-records") => Some(app::SmokeMode::ReadingRecords),
        Some("--smoke-reading-boards") => Some(app::SmokeMode::ReadingBoards),
        Some("--smoke-pdf-chapters") => Some(app::SmokeMode::PdfChapters),
        Some("--smoke-pdf-chapters-reopen") => Some(app::SmokeMode::ReopenPdfChapters),
        Some("--smoke-connections") => Some(app::SmokeMode::Connections),
        Some("--smoke-connections-reopen") => Some(app::SmokeMode::ReopenConnections),
        Some("--smoke-epub") => Some(app::SmokeMode::Epub),
        Some("--smoke-epub-cover") => Some(app::SmokeMode::EpubCover),
        Some("--smoke-epub-reopen") => Some(app::SmokeMode::ReopenEpub),
        Some("--smoke-epub-pages") => Some(app::SmokeMode::EpubPages),
        Some("--smoke-epub-pages-reopen") => Some(app::SmokeMode::ReopenEpubPages),
        Some("--smoke-compare") => Some(app::SmokeMode::Compare),
        Some("--smoke-compare-reopen") => Some(app::SmokeMode::ReopenCompare),
        Some("--smoke-compare-scan") => Some(app::SmokeMode::CompareScan),
        Some("--smoke-questions") => Some(app::SmokeMode::Questions),
        Some("--smoke-questions-reopen") => Some(app::SmokeMode::ReopenQuestions),
        Some("--smoke-cards") => Some(app::SmokeMode::Cards),
        Some("--smoke-cards-reopen") => Some(app::SmokeMode::ReopenCards),
        Some("--smoke-cross") => Some(app::SmokeMode::Cross),
        Some("--smoke-cross-reopen") => Some(app::SmokeMode::ReopenCross),
        Some("--smoke-interface") => Some(app::SmokeMode::Interface),
        Some("--smoke-reader-polish") => Some(app::SmokeMode::ReaderPolish),
        Some("--smoke-migrated-library") => Some(app::SmokeMode::MigratedLibrary),
        Some("--smoke-question-pages") => Some(app::SmokeMode::QuestionPages),
        Some("--smoke-materials") => Some(app::SmokeMode::FindMaterials),
        Some("--smoke-materials-reopen") => Some(app::SmokeMode::ReopenMaterials),
        Some("--smoke-articles") => Some(app::SmokeMode::Articles),
        Some("--smoke-articles-reopen") => Some(app::SmokeMode::ReopenArticles),
        Some("--smoke-recovery") => Some(app::SmokeMode::Recovery),
        Some("--smoke-recovery-reopen") => Some(app::SmokeMode::ReopenRecovery),
        Some("--smoke-shelf") => Some(app::SmokeMode::Shelf),
        Some("--smoke-shelf-reopen") => Some(app::SmokeMode::ReopenShelf),
        Some("--smoke-crash-arm") => Some(app::SmokeMode::CrashArm),
        Some("--smoke-crash-reopen") => Some(app::SmokeMode::ReopenCrash),
        Some("--smoke-backup-arm") => Some(app::SmokeMode::BackupArm),
        Some("--smoke-scale") => Some(app::SmokeMode::Scale),
        _ => None,
    };
    if let Some(mode) = smoke_mode {
        let root = PathBuf::from(args.next().ok_or("缺少测试目录。")?);
        let pdf = PathBuf::from(args.next().ok_or("缺少测试书籍。")?);
        let result = PathBuf::from(args.next().ok_or("缺少测试结果位置。")?);
        return app::run(&root, mtm, Some(app::Smoke { pdf, result, mode }), None);
    }
    if mode.is_some() {
        return Err("不支持的参数。".into());
    }
    let mut root = PathBuf::from(std::env::var_os("HOME").ok_or("无法找到个人目录。")?);
    let library = if is_mac_candidate() { "WenjianRustMacCandidate" } else { "WenjianRustNativePreview" };
    root.extend(["Library", "Application Support", library]);
    app::run(&root, mtm, None, None)
}

fn is_mac_candidate() -> bool {
    objc2_foundation::NSBundle::mainBundle()
        .bundleIdentifier()
        .is_some_and(|id| id.to_string() == "com.wenjian.local-rust.mac-candidate")
}

fn watch_ocr_parent(args: &mut impl Iterator<Item = std::ffi::OsString>) -> Result<()> {
    let Some(flag) = args.next() else {
        return Ok(());
    };
    if flag != "--watch-parent" {
        return Err("未知的识别参数。".into());
    }
    let parent = args
        .next()
        .and_then(|pid| pid.to_str()?.parse().ok())
        .filter(|&pid| pid > 1)
        .ok_or("识别进程缺少有效的启动方。")?;
    watch_parent(parent)
}

fn watch_parent(parent: libc::pid_t) -> Result<()> {
    std::thread::Builder::new()
        .name("wenjian-worker-owner".into())
        .spawn(move || {
            while unsafe { libc::getppid() } == parent {
                std::thread::sleep(std::time::Duration::from_millis(200));
            }
            std::process::exit(1);
        })?;
    Ok(())
}

fn main() -> std::process::ExitCode {
    match run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("问间本地版启动失败：{error}");
            if let Some(mtm) = MainThreadMarker::new()
                && std::env::args_os()
                    .nth(1)
                    .is_none_or(|mode| mode == "--library")
            {
                app::startup_error(&error.to_string(), mtm);
            }
            std::process::ExitCode::FAILURE
        }
    }
}
