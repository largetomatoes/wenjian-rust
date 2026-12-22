use crate::store::{Result, digest_file, is_book_id};
use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::{self, Receiver};

pub const CURRENT: &str = concat!(env!("CARGO_PKG_VERSION"), "-build57");
pub const DISPLAY_VERSION: &str = concat!("问间·Rust ", env!("CARGO_PKG_VERSION"), "（57）");
const PROJECT: &str = "https://github.com/largetomatoes/wenjian-rust";
const API: &str = "https://api.github.com/repos/largetomatoes/wenjian-rust/releases/latest";
const INDEX:&str="https://largetomatoes.github.io/wenjian-web/updates/rust-latest.json";
const MAX_RELEASE: u64 = 512 * 1024;
const MAX_ARCHIVE: u64 = 512 * 1024 * 1024;

#[derive(Clone)]
pub struct Update {
    pub tag: String,
    pub file: String,
    url: String,
    hash: String,
    size: u64,
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    state: String,
    browser_download_url: String,
    digest: Option<String>,
    size: u64,
}

pub enum Outcome {
    Checked(Option<Update>),
    Downloaded(PathBuf),
}

pub type Job = Receiver<std::result::Result<Outcome, String>>;

pub fn release_page() -> String {
    format!("{PROJECT}/releases/latest")
}

fn run(operation: impl FnOnce() -> Result<Outcome> + Send + 'static) -> Result<Job> {
    let (send, receive) = mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name("wenjian-update".into())
        .spawn(move || {
            let _ = send.send(operation().map_err(|error| error.to_string()));
        })?;
    Ok(receive)
}

pub fn check(current: String) -> Result<Job> {
    run(move || {
        let release: Release = match get(API,MAX_RELEASE) {
            Ok(data)=>serde_json::from_slice(&data)?,
            Err(original)=>{
                let bytes=get(INDEX,MAX_RELEASE).map_err(|_|original)?;
                serde_json::from_slice(&bytes)?
            }
        };
        #[cfg(windows)]
        let arch="windows-x64";
        #[cfg(not(windows))]
        let arch = match std::env::consts::ARCH {
            "aarch64" => "arm64",
            "x86_64" => "x64",
            _ => return Err("当前 Mac 架构没有更新包。".into()),
        };
        Ok(Outcome::Checked(pick(release, &current, arch)?))
    })
}

pub fn download(update: Update, target: PathBuf) -> Result<Job> {
    run(move || {
        download_to(&update, &target)?;
        Ok(Outcome::Downloaded(target))
    })
}

fn version(value: &str) -> Option<([u64;3],u64)> {
    let (value,build) = match value.split_once("-build") {
        Some((version,b)) if !b.is_empty() && b.bytes().all(|c|c.is_ascii_digit()) => (version,b.parse().ok()?),
        Some(_) => return None,
        None => (value,0),
    };
    let input = value.strip_prefix('v').unwrap_or(value);
    let mut numbers = [0; 3];
    let mut parts = input.split('.');
    for (i, number) in numbers.iter_mut().enumerate() {
        let Some(next) = parts.next() else {
            return (i >= 2).then_some((numbers,build));
        };
        if next.is_empty() || !next.bytes().all(|ch| ch.is_ascii_digit()) {
            return None;
        }
        *number = next.parse().ok()?;
    }
    parts.next().is_none().then_some((numbers,build))
}

fn pick(release: Release, current: &str, arch: &str) -> Result<Option<Update>> {
    let label = release
        .tag_name
        .strip_prefix('v')
        .ok_or("发布标签格式不受支持。")?;
    if release.draft
        || release.prerelease
        || version(label).ok_or("发布版本格式不受支持。")?
            <= version(current).ok_or("无法读取本机版本。")?
    {
        return Ok(None);
    }
    let file = if arch=="windows-x64" {
        format!("Wenjian-Rust-{label}-Windows-x64-Setup.exe")
    }else{format!("Wenjian-Rust-{label}-macOS-{arch}.zip")};
    let asset = release
        .assets
        .iter()
        .find(|asset| asset.name == file && asset.state == "uploaded")
        .ok_or("发现新版，当前平台的安装包尚未发布。")?;
    let url = format!("{PROJECT}/releases/download/{}/{file}", release.tag_name);
    if asset.browser_download_url != url || !(1..=MAX_ARCHIVE).contains(&asset.size) {
        return Err("更新附件的路径或大小无效。".into());
    }
    let hash = asset
        .digest
        .as_deref()
        .and_then(|v| v.strip_prefix("sha256:"))
        .filter(|v| is_book_id(v))
        .ok_or("更新包缺少有效的 SHA256 校验值。")?;
    Ok(Some(Update {
        tag: release.tag_name,
        file,
        url,
        hash: hash.into(),
        size: asset.size,
    }))
}

fn curl(limit: u64, timeout: u64) -> Result<Command> {
    #[cfg(windows)]
    let mut command={
        use std::os::windows::process::CommandExt;
        let system=std::env::var_os("SystemRoot").ok_or("找不到 Windows 系统目录。")?;
        let mut command=Command::new(PathBuf::from(system).join("System32/curl.exe"));
        command.creation_flags(0x0800_0000);
        command
    };
    #[cfg(not(windows))]
    let mut command = Command::new("/usr/bin/curl");
    command.args([
        "-q",
        "--silent",
        "--show-error",
        "--location",
        "--max-redirs",
        "4",
        "--proto",
        "=https",
        "--proto-redir",
        "=https",
        "--connect-timeout",
        "10",
        "--max-time",
        &timeout.to_string(),
        "--max-filesize",
        &limit.to_string(),
        "--user-agent",
        "Wenjian-Rust-Update",
    ]);
    Ok(command)
}

fn get(url: &str, limit: u64) -> Result<Vec<u8>> {
    let result = curl(limit, 30)?
        .args([
            "--header",
            "Accept: application/vnd.github+json",
            "--write-out",
            "\n%{http_code}",
            "--url",
            url,
        ])
        .output()?;
    if !result.status.success() {
        return Err("暂时无法连接 GitHub，请稍后重试。".into());
    }
    let separator = result
        .stdout
        .iter()
        .rposition(|byte| *byte == b'\n')
        .ok_or("发布服务未返回状态。")?;
    let (bytes, status) = result.stdout.split_at(separator);
    match &status[1..] {
        b"200" if bytes.len() as u64 <= limit => Ok(bytes.to_vec()),
        b"403" | b"429" => Err("GitHub 更新检查达到访问限额，请稍后重试。".into()),
        b"404" => Err("GitHub 暂无可检查的正式发行版。".into()),
        _ => Err("暂时无法读取 GitHub 发布信息，请稍后重试。".into()),
    }
}

fn verify_download(update: &Update, path: &Path) -> Result<()> {
    if path.metadata()?.len() != update.size || digest_file(path)? != update.hash {
        return Err("更新包完整性检查失败。请重新下载。".into());
    }
    Ok(())
}

fn download_to(update: &Update, target: &Path) -> Result<()> {
    let parent = target
        .parent()
        .ok_or("请选择更新包保存位置。")?
        .canonicalize()?;
    let name = target.file_name().ok_or("请选择更新包文件名。")?;
    let target = parent.join(name);
    if target.symlink_metadata().is_ok() {
        return Err("目标文件已存在，请换一个保存位置。".into());
    }
    let stage = parent.join(format!(".wenjian-update-{}", uuid::Uuid::new_v4().simple()));
    crate::portable_fs::private_dir(&stage, false)?;
    let result = (|| -> Result<()> {
        let payload = stage.join("download.zip");
        crate::portable_fs::private_file(&payload)?;
        let status = curl(update.size, 300)?
            .args(["--fail", "--output"])
            .arg(&payload)
            .args(["--url", &update.url])
            .output()?;
        if !status.status.success() {
            return Err("更新包下载未完成，请稍后重试。".into());
        }
        verify_download(update, &payload)?;
        std::fs::OpenOptions::new()
            .write(true)
            .open(&payload)?
            .sync_all()?;
        crate::portable_fs::publish_new(&payload, &target)?;
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&stage);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn example() -> Release {
        let tag = "v0.1.2";
        let file = "Wenjian-Rust-0.1.2-macOS-arm64.zip";
        Release {
            tag_name: tag.into(),
            draft: false,
            prerelease: false,
            assets: vec![Asset {
                name: file.into(),
                state: "uploaded".into(),
                browser_download_url: format!("{PROJECT}/releases/download/{tag}/{file}"),
                digest: Some(format!("sha256:{}", "a".repeat(64))),
                size: 40,
            }],
        }
    }

    #[test]
    fn selects_only_new_stable_packages_for_the_same_architecture() {
        let mut same = example();
        same.tag_name = "v0.1".into();
        assert!(pick(same, "0.1.0", "arm64").unwrap().is_none());
        assert!(pick(example(), "0.1.0", "arm64").unwrap().is_some());
        assert!(pick(example(), "0.1.0", "x64").is_err());
        let mut early = example();
        early.prerelease = true;
        assert!(pick(early, "0.1.0", "arm64").unwrap().is_none());
        let mut wrong = example();
        wrong.assets[0].browser_download_url = "https://example.invalid/download.zip".into();
        assert!(pick(wrong, "0.1.0", "arm64").is_err());
        let mut unchecked = example();
        unchecked.assets[0].digest = None;
        assert!(pick(unchecked, "0.1.0", "arm64").is_err());
    }
    #[test]
    fn candidate_cross_platform_update_paths() {
        for (platform,suffix) in [("arm64","macOS-arm64.zip"),("windows-x64","Windows-x64-Setup.exe")] {
            let mut r=example();
            r.tag_name="v0.2".into();
            r.assets[0].name=format!("Wenjian-Rust-0.2-{suffix}");
            r.assets[0].browser_download_url=format!("{PROJECT}/releases/download/v0.2/{}",r.assets[0].name);
            assert!(pick(r,"0.1.0-build56",platform).unwrap().is_some());
        }
        assert!(version(CURRENT)>version("v0.2"));
    }
    #[test]
    fn build_numbers_are_numeric_and_may_skip_releases() {
        let mut r = example();
        r.tag_name = "v0.1.0-build47".into();
        let file = "Wenjian-Rust-0.1.0-build47-macOS-arm64.zip";
        r.assets[0].name = file.into();
        r.assets[0].browser_download_url = format!("{PROJECT}/releases/download/{}/{file}",r.tag_name);
        assert!(pick(r,"0.1.0-build9","arm64").unwrap().is_some());
        assert!(version("0.1.0-build46") < version(CURRENT));
        assert!(version("0.1.0-build47") < version(CURRENT));
        assert!(version("0.1.0-build48") < version(CURRENT));
        let (_, build) = version(CURRENT).unwrap();
        let next = format!("{}-build{}", env!("CARGO_PKG_VERSION"), build+1);
        assert!(version(&next) > version(CURRENT));
        assert!(version("0.1.0-build99") < version("0.1.1"));
        assert!(version("0.1.0-build47-alpha").is_none());
    }
    #[test]
    fn checks_length_and_hash_before_accepting_download() -> Result<()> {
        let path =
            std::env::temp_dir().join(format!("wenjian-update-fixture-{}", uuid::Uuid::new_v4()));
        let payload = b"sample ZIP bytes";
        let mut file = crate::portable_fs::private_file(&path)?;
        std::io::Write::write_all(&mut file, payload)?;
        drop(file);
        let mut update = pick(example(), "0.1.0", "arm64")?.unwrap();
        update.size = payload.len() as u64;
        assert!(verify_download(&update, &path).is_err());
        update.hash = digest_file(&path)?;
        verify_download(&update, &path)?;
        update.size += 1;
        assert!(verify_download(&update, &path).is_err());
        std::fs::remove_file(path)?;
        Ok(())
    }
}
