use crate::backup;
use crate::native_sync::credentials;
use crate::store::{DATABASE, Result, digest_file, is_book_id};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::{SystemTime, UNIX_EPOCH};

const PREFIX: &str = "wenjian-rust-v1";
const MAX_OBJECT: u64 = 5 * 1024 * 1024 * 1024;
const MAX_METADATA: u64 = 8 * 1024 * 1024;
const RUN: &str = "aliyun_v4_request";
const PAYLOAD: &str = "UNSIGNED-PAYLOAD";

#[derive(Deserialize, Serialize)]
pub struct Config {
    pub bucket: String,
    pub region: String,
    pub access_id: String,
    pub secret: String,
}

fn service() -> &'static str {
    if crate::is_mac_candidate() {
        "com.wenjian.local-rust.mac-candidate.oss"
    } else {
        "com.wenjian.local-rust.native-preview.oss"
    }
}

pub fn load() -> Result<Option<Config>> {
    credentials::load_value(service())
}

pub fn forget() -> Result<()> {
    credentials::forget_from(service())
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Object {
    hash: String,
    bytes: u64,
}

impl Object {
    fn key(&self) -> String {
        format!("{PREFIX}/objects/{}", self.hash)
    }

    fn validate(&self) -> Result<()> {
        if !(1..=MAX_OBJECT).contains(&self.bytes) || !is_book_id(&self.hash) {
            return Err("OSS 备份对象的大小或校验值无效。".into());
        }
        Ok(())
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Book {
    object: Object,
    extension: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    version: u8,
    database: Object,
    books: Vec<Book>,
}

pub struct Entry {
    pub key: String,
    pub label: String,
}

pub enum Action {
    Check(Config),
    Save,
    List,
    Restore(Entry, PathBuf),
}

pub enum Outcome {
    Connected,
    Saved(usize),
    Listed(Vec<Entry>),
    Restored(usize, PathBuf),
}

pub type Job = Receiver<std::result::Result<Outcome, String>>;

pub fn start(root: PathBuf, action: Action) -> Result<Job> {
    let (send, job) = mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name("wenjian-oss-backup".into())
        .spawn(move || {
            let _ = send.send(run(&root, action).map_err(|error| error.to_string()));
        })?;
    Ok(job)
}

fn run(root: &Path, action: Action) -> Result<Outcome> {
    let stage = std::env::temp_dir().join(format!("wenjian-oss-{}", uuid::Uuid::new_v4().simple()));
    crate::portable_fs::private_dir(&stage, false)?;
    let result = (|| {
        if let Action::Check(config) = action {
            config.validate()?;
            config.list(&stage.join("response"))?;
            credentials::save_value(service(), &config)?;
            return Ok(Outcome::Connected);
        }
        let config = load()?.ok_or("请先在问间里连接阿里云 OSS。")?;
        config.validate()?;
        match action {
            Action::Check(_) => unreachable!(),
            Action::Save => config.backup(root, &stage).map(Outcome::Saved),
            Action::List => config.list(&stage.join("response")).map(Outcome::Listed),
            Action::Restore(entry, path) => {
                let count = config.restore(&entry, &path, &stage)?;
                Ok(Outcome::Restored(count, path))
            }
        }
    })();
    let _ = fs::remove_dir_all(stage);
    result
}

fn stamp() -> Result<String> {
    let seconds = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
    let seconds = libc::time_t::try_from(seconds)?;
    let mut time = std::mem::MaybeUninit::uninit();
    if unsafe { libc::gmtime_r(&seconds, time.as_mut_ptr()) }.is_null() {
        return Err("无法读取 OSS 请求时间。".into());
    }
    let time = unsafe { time.assume_init() };
    Ok(format!(
        "{:04}{:02}{:02}T{:02}{:02}{:02}Z",
        time.tm_year + 1900,
        time.tm_mon + 1,
        time.tm_mday,
        time.tm_hour,
        time.tm_min,
        time.tm_sec
    ))
}

fn token(value: &str, lower_only: bool, min: usize, max: usize) -> bool {
    (min..=max).contains(&value.len())
        && !value.starts_with('-')
        && !value.ends_with('-')
        && value.bytes().all(|byte| {
            byte.is_ascii_lowercase()
                || byte.is_ascii_digit()
                || byte == b'-'
                || !lower_only && byte.is_ascii_uppercase()
        })
}

fn hmac(key: &[u8], message: &[u8]) -> [u8; 32] {
    let mut padded = [0_u8; 64];
    if key.len() > padded.len() {
        padded[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        padded[..key.len()].copy_from_slice(key);
    }
    let mut inner = Sha256::new();
    inner.update(padded.map(|byte| byte ^ 0x36));
    inner.update(message);
    let mut outer = Sha256::new();
    outer.update(padded.map(|byte| byte ^ 0x5c));
    outer.update(inner.finalize());
    outer.finalize().into()
}

fn signature(
    secret: &str,
    region: &str,
    time: &str,
    method: &str,
    canonical_path: &str,
    query: &str,
    headers: &str,
    additional: &str,
) -> String {
    let date = &time[..8];
    let scope = format!("{date}/{region}/oss/{RUN}");
    let canonical =
        format!("{method}\n{canonical_path}\n{query}\n{headers}\n{additional}\n{PAYLOAD}");
    let hash = Sha256::digest(canonical.as_bytes());
    let to_sign = format!("OSS4-HMAC-SHA256\n{time}\n{scope}\n{hash:x}");
    let date_key = hmac(format!("aliyun_v4{secret}").as_bytes(), date.as_bytes());
    let region_key = hmac(&date_key, region.as_bytes());
    let service_key = hmac(&region_key, b"oss");
    let signing_key = hmac(&service_key, RUN.as_bytes());
    let mac = hmac(&signing_key, to_sign.as_bytes());
    mac.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn entry(key: &str, date: &str) -> Option<Entry> {
    let filename = key
        .strip_prefix(&format!("{PREFIX}/manifests/"))?
        .strip_suffix(".json")?;
    let (inverse, guid) = filename.split_once('-')?;
    if inverse.len() != 20
        || inverse.parse::<u64>().is_err()
        || guid.len() != 32
        || !guid.bytes().all(|b| b.is_ascii_hexdigit())
        || !(10..=32).contains(&date.len())
        || !date
            .bytes()
            .all(|b| b.is_ascii_digit() || b"-T:Z+.".contains(&b))
    {
        return None;
    }
    Some(Entry {
        key: key.into(),
        label: date.into(),
    })
}

impl Config {
    fn validate(&self) -> Result<()> {
        if !token(&self.bucket, true, 3, 63)
            || !token(&self.region, true, 2, 40)
            || !token(&self.access_id, false, 8, 128)
            || !(8..=128).contains(&self.secret.len())
            || !self
                .secret
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"-_+/=".contains(&byte))
        {
            return Err("请核对 OSS Bucket、地域 ID 和 AccessKey。".into());
        }
        Ok(())
    }

    fn request(
        &self,
        method: &str,
        key: &str,
        query: &str,
        output: &Path,
        max: u64,
        input: Option<&Path>,
    ) -> Result<u16> {
        let time = stamp()?;
        let mut headers = format!("x-oss-content-sha256:{PAYLOAD}\nx-oss-date:{time}\n");
        if input.is_some() {
            headers.push_str("x-oss-forbid-overwrite:true\n");
        }
        let mac = signature(
            &self.secret,
            &self.region,
            &time,
            method,
            &format!("/{}/{key}", self.bucket),
            query,
            &headers,
            "",
        );
        let auth = format!(
            "Authorization: OSS4-HMAC-SHA256 Credential={}/{}/{}/oss/{RUN},Signature={mac}",
            self.access_id,
            &time[..8],
            self.region
        );
        let suffix = if query.is_empty() {
            String::new()
        } else {
            format!("?{query}")
        };
        let url = format!(
            "https://{}.oss-{}.aliyuncs.com/{key}{suffix}",
            self.bucket, self.region
        );
        let mut curl = Command::new("/usr/bin/curl");
        curl.args([
            "-q",
            "--config",
            "-",
            "--silent",
            "--show-error",
            "--proto",
            "=https",
            "--connect-timeout",
            "10",
            "--max-time",
            "3600",
            "--max-filesize",
            &max.to_string(),
            "--write-out",
            "%{http_code}",
            "--request",
            method,
            "--output",
        ])
        .arg(output)
        .args(["--url", &url]);
        if method == "HEAD" {
            curl.arg("--head");
        }
        if let Some(input) = input {
            curl.arg("--upload-file").arg(input);
        }
        let mut child = curl
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let header_result = (|| -> std::io::Result<()> {
            let mut stdin = child.stdin.take().ok_or(std::io::ErrorKind::BrokenPipe)?;
            for header in std::iter::once(auth.as_str()).chain(headers.lines()) {
                writeln!(stdin, "header = \"{header}\"")?;
            }
            Ok(())
        })();
        let output = child.wait_with_output()?;
        if header_result.is_err() || !output.status.success() {
            return Err("OSS 传输未完成，请检查网络、地域和访问权限。".into());
        }
        Ok(std::str::from_utf8(&output.stdout)?.trim().parse()?)
    }

    fn list(&self, output: &Path) -> Result<Vec<Entry>> {
        let query = format!("list-type=2&max-keys=30&prefix={PREFIX}%2Fmanifests%2F");
        success(self.request("GET", "", &query, output, MAX_METADATA, None)?)?;
        let xml = fs::read_to_string(output)?;
        let xml = roxmltree::Document::parse(&xml).map_err(|_| "OSS 返回的备份列表无效。")?;
        let root = xml.root_element();
        if root.tag_name().name() != "ListBucketResult" {
            return Err("OSS 返回的备份列表格式无效。".into());
        }
        let mut entries = root
            .children()
            .filter(|item| item.tag_name().name() == "Contents")
            .filter_map(|item| {
                let field = |name| {
                    item.children()
                        .find(|child| child.tag_name().name() == name)?
                        .text()
                };
                entry(field("Key")?, field("LastModified")?)
            })
            .collect::<Vec<_>>();
        entries.sort_by(|a, b| a.key.cmp(&b.key));
        Ok(entries)
    }

    fn upload_object(&self, object: &Object, input: &Path, response: &Path) -> Result<()> {
        let key = object.key();
        match self.request("HEAD", &key, "", response, MAX_OBJECT, None)? {
            200 => Ok(()),
            404 => match self.request("PUT", &key, "", response, MAX_METADATA, Some(input))? {
                409 if self.request("HEAD", &key, "", response, MAX_OBJECT, None)? == 200 => Ok(()),
                code => success(code),
            },
            code => success(code),
        }
    }

    fn download_object(&self, object: &Object, target: &Path) -> Result<()> {
        crate::portable_fs::private_file(target)?;
        success(self.request(
            "GET",
            &object.key(),
            "",
            target,
            object.bytes.max(8 * 1024),
            None,
        )?)?;
        if target.metadata()?.len() != object.bytes || digest_file(target)? != object.hash {
            return Err("OSS 上的备份文件未通过完整性校验。".into());
        }
        Ok(())
    }

    fn backup(&self, root: &Path, stage: &Path) -> Result<usize> {
        let local = stage.join("snapshot");
        let count = backup::export(root, &local)?;
        let db = local.join(DATABASE);
        let object = Object {
            hash: digest_file(&db)?,
            bytes: db.metadata()?.len(),
        };
        object.validate()?;
        let books = backup::db_book_files(&db)?
            .into_iter()
            .map(|(hash, format)| {
                let extension = format.extension().to_string();
                let bytes = local
                    .join(format!("library/{hash}.{extension}"))
                    .metadata()?
                    .len();
                let object = Object { hash, bytes };
                object.validate()?;
                Ok(Book { object, extension })
            })
            .collect::<Result<Vec<_>>>()?;
        let manifest = Manifest {
            version: 1,
            database: object,
            books,
        };
        let bytes = serde_json::to_vec(&manifest)?;
        if bytes.len() as u64 > MAX_METADATA {
            return Err("OSS 备份清单过大。".into());
        }
        let response = stage.join("response");
        for book in &manifest.books {
            self.upload_object(
                &book.object,
                &local.join(format!("library/{}.{}", book.object.hash, book.extension)),
                &response,
            )?;
        }
        self.upload_object(&manifest.database, &db, &response)?;
        let manifest_path = stage.join("manifest");
        fs::write(&manifest_path, bytes)?;
        let millis = u64::try_from(SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis())?;
        let key = format!(
            "{PREFIX}/manifests/{:020}-{}.json",
            u64::MAX - millis,
            uuid::Uuid::new_v4().simple()
        );
        success(self.request(
            "PUT",
            &key,
            "",
            &response,
            MAX_METADATA,
            Some(&manifest_path),
        )?)?;
        Ok(count)
    }

    fn restore(&self, entry: &Entry, target: &Path, stage: &Path) -> Result<usize> {
        let index = stage.join("manifest");
        success(self.request("GET", &entry.key, "", &index, MAX_METADATA, None)?)?;
        let manifest: Manifest = serde_json::from_reader(fs::File::open(index)?)?;
        if manifest.version != 1 {
            return Err("OSS 备份格式不兼容。".into());
        }
        manifest.database.validate()?;
        for book in &manifest.books {
            book.object.validate()?;
            if !matches!(book.extension.as_str(), "pdf" | "epub") {
                return Err("OSS 备份含未知格式的书籍。".into());
            }
        }
        let archive = stage.join("archive");
        let library = archive.join("library");
        fs::create_dir_all(&library)?;
        let db = archive.join(DATABASE);
        self.download_object(&manifest.database, &db)?;
        let expected: BTreeSet<_> = backup::db_book_files(&db)?
            .into_iter()
            .map(|(hash, format)| (hash, format.extension().to_string()))
            .collect();
        let declared: BTreeSet<_> = manifest
            .books
            .iter()
            .map(|book| (book.object.hash.clone(), book.extension.clone()))
            .collect();
        if expected != declared || declared.len() != manifest.books.len() {
            return Err("OSS 的书籍清单与资料库不一致。".into());
        }
        for book in &manifest.books {
            self.download_object(
                &book.object,
                &library.join(format!("{}.{}", book.object.hash, book.extension)),
            )?;
        }
        fs::write(
            archive.join(backup::CHECKSUM),
            format!("{}\n", manifest.database.hash),
        )?;
        backup::restore_new(&archive, target)
    }
}

fn success(code: u16) -> Result<()> {
    match code {
        200..=299 => Ok(()),
        301 | 307 => Err("OSS Bucket 所在地域与设置不一致。".into()),
        401 | 403 => Err("OSS 拒绝访问，请核对 AccessKey 和 Bucket 访问权限。".into()),
        _ => Err(format!("OSS 请求未完成（HTTP {code}）。").into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signs_oss_v4_example_with_a_fixture_secret_and_filters_storage_keys() {
        // Canonical request from the OSS V4 example, with a synthetic secret
        // calculated independently using Python hmac.
        let headers = "content-disposition:attachment\ncontent-length:3\ncontent-md5:ICy5YqxZB1uWSwcVLSNLcA==\ncontent-type:text/plain\nx-oss-content-sha256:UNSIGNED-PAYLOAD\nx-oss-date:20250411T064124Z\n";
        assert_eq!(
            signature(
                "yourAccessKeySecret",
                "cn-hangzhou",
                "20250411T064124Z",
                "PUT",
                "/examplebucket/exampleobject",
                "",
                headers,
                "content-disposition;content-length"
            ),
            "d3694c2dfc5371ee6acd35e88c4871ac95a7ba01d3a2f476768fe61218590097"
        );
        let key = format!("{PREFIX}/manifests/{:020}-{}.json", 30, "a".repeat(32));
        assert!(entry(&key, "2026-12-05T01:00:00.000Z").is_some());
        assert!(
            entry(
                &key.replace("manifests/", "manifests/../"),
                "2026-12-05T01:00:00Z"
            )
            .is_none()
        );
        assert!(!token("valid.aliyuncs.com", true, 3, 63));
    }
}
