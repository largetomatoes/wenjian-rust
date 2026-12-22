use crate::app::{Controller, button, ns, rect};
use crate::{backup, store::Result};
use objc2::{MainThreadOnly, rc::Retained, sel};
use objc2_app_kit::*;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};

struct Job {
    target: PathBuf,
    result: Receiver<Result<usize>>,
}

pub struct Recovery {
    window: Retained<NSWindow>,
    message: Retained<NSTextField>,
    details: Retained<NSTextField>,
    progress: Retained<NSProgressIndicator>,
    open: Retained<NSButton>,
    job: Option<Job>,
    restored: Option<PathBuf>,
}

impl Recovery {
    pub fn new(owner: &Controller) -> Self {
        let mtm = owner.mtm();
        let frame = rect(0.0, 0.0, 522.0, 190.0);
        let window = unsafe {
            NSWindow::initWithContentRect_styleMask_backing_defer(
                mtm.alloc(),
                frame,
                NSWindowStyleMask::Titled | NSWindowStyleMask::Closable,
                NSBackingStoreType::Buffered,
                false,
            )
        };
        window.setTitle(&ns("问间 · 恢复资料库"));
        unsafe { window.setReleasedWhenClosed(false) };
        window.center();
        let pane = NSView::initWithFrame(mtm.alloc(), frame);
        window.setContentView(Some(&pane));
        let message = NSTextField::labelWithString(&ns(""), mtm);
        message.setFont(Some(&NSFont::boldSystemFontOfSize(16.0)));
        message.setFrame(rect(20.0, 142.0, 482.0, 27.0));
        pane.addSubview(&message);
        let details = NSTextField::wrappingLabelWithString(&ns(""), mtm);
        details.setTextColor(Some(&NSColor::secondaryLabelColor()));
        details.setFrame(rect(20.0, 81.0, 482.0, 48.0));
        details.setSelectable(true);
        pane.addSubview(&details);
        let progress =
            NSProgressIndicator::initWithFrame(mtm.alloc(), rect(20.0, 64.0, 482.0, 13.0));
        progress.setIndeterminate(true);
        progress.setDisplayedWhenStopped(false);
        pane.addSubview(&progress);
        let open = button(
            owner,
            "打开恢复的资料库",
            sel!(openRecoveredLibrary:),
            rect(342.0, 16.0, 164.0, 32.0),
        );
        open.setEnabled(false);
        pane.addSubview(&open);
        Self {
            window,
            message,
            details,
            progress,
            open,
            job: None,
            restored: None,
        }
    }

    pub fn busy(&self) -> bool {
        self.job.is_some()
    }

    pub fn show(&self) {
        self.window.makeKeyAndOrderFront(None);
    }

    pub fn start(&mut self, source: PathBuf, target: PathBuf) -> Result<()> {
        let destination = target.clone();
        self.start_worker(target, "正在校验并恢复备份…", move || {
            backup::restore_new(&source, &destination)
        })
    }

    pub fn start_legacy(&mut self, source: PathBuf, target: PathBuf) -> Result<()> {
        let destination = target.clone();
        self.start_worker(target, "正在校验并迁移旧版备份…", move || {
            let result = std::process::Command::new(std::env::current_exe()?)
                .arg("--migrate-legacy-backup")
                .arg(source)
                .arg(destination)
                .stdin(std::process::Stdio::null())
                .output()?;
            if !result.status.success() {
                let message = String::from_utf8_lossy(&result.stderr);
                return Err(if message.trim().is_empty() {
                    "旧版资料迁移中断。已保留原备份。".into()
                } else {
                    message.trim().to_owned().into()
                });
            }
            let counts: std::collections::BTreeMap<String, usize> =
                serde_json::from_slice(&result.stdout)?;
            Ok(counts
                .get("book_files_verified")
                .copied()
                .unwrap_or_default())
        })
    }

    fn start_worker(
        &mut self,
        target: PathBuf,
        title: &str,
        work: impl FnOnce() -> Result<usize> + Send + 'static,
    ) -> Result<()> {
        if self.busy() {
            self.show();
            return Err("已有一份备份正在处理。".into());
        }
        let (send, result) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("wenjian-library-restore".into())
            .spawn(move || {
                let _ = send.send(work());
            })?;
        self.job = Some(Job { target, result });
        self.restored = None;
        self.open.setEnabled(false);
        self.message.setStringValue(&ns(title));
        self.details
            .setStringValue(&ns("校验完成后可单独打开新资料库。"));
        unsafe { self.progress.startAnimation(None) };
        self.show();
        Ok(())
    }

    pub fn poll(&mut self) {
        let Some(job) = &self.job else {
            return;
        };
        let result = match job.result.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err("恢复任务中断，请重试。".into()),
        };
        let Some(job) = self.job.take() else {
            return;
        };
        unsafe { self.progress.stopAnimation(None) };
        match result {
            Ok(count) => {
                self.message
                    .setStringValue(&ns(&format!("资料库恢复完成（{count} 本书）")));
                self.details
                    .setStringValue(&ns(&job.target.to_string_lossy()));
                self.details
                    .setToolTip(Some(&ns(&job.target.to_string_lossy())));
                self.restored = Some(job.target);
                self.open.setEnabled(true);
            }
            Err(error) => self.error(&error.to_string()),
        }
    }

    pub fn error(&self, details: &str) {
        self.message.setStringValue(&ns("无法完成恢复或打开资料库"));
        self.details.setStringValue(&ns(details));
        self.details.setToolTip(Some(&ns(details)));
    }

    pub fn restored(&self) -> Option<&Path> {
        self.restored.as_deref()
    }
}

pub fn launch(path: &Path) -> Result<()> {
    use std::process::{Command, Stdio};
    let mut child = Command::new(std::env::current_exe()?)
        .arg("--library")
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}
