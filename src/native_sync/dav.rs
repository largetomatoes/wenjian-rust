use crate::store::Result;
use std::io::Write;
use std::path::Path;
#[cfg(not(feature="mobile"))]
use std::process::{Command, Stdio};

const SERVER: &str = "https://dav.jianguoyun.com/dav/";
const ROOT: &str = "WenjianRust-v1/";
const LIST_BODY: &str =
    r#"<d:propfind xmlns:d="DAV:"><d:prop><d:resourcetype/></d:prop></d:propfind>"#;
const DIRECTORY_BYTES: u64 = 16 * 1024 * 1024;

#[derive(Clone, Copy)]
enum Request<'a> {
    Probe,
    List,
    MakeCollection,
    Download,
    Upload(&'a Path),
    Head,
}

pub(super) struct Dav {
    base: String,
    credentials: String,
    #[cfg(feature="mobile")]
    agent: ureq::Agent,
    pub account: String,
}

impl Dav {
    pub fn new(account: String, password: String) -> Result<Self> {
        Self::connect(SERVER, account, password)
    }

    pub(super) fn connect(base: &str, account: String, password: String) -> Result<Self> {
        let account = account.trim();
        let password = password.trim();
        if account.is_empty()
            || !account.contains('@')
            || account.contains(':')
            || account.chars().any(char::is_control)
            || password.is_empty()
            || password.chars().any(char::is_control)
        {
            return Err("请输入坚果云邮箱和第三方应用密码。".into());
        }
        #[cfg(feature="mobile")]
        let credentials = {
            use base64::Engine;
            format!("Basic {}",base64::engine::general_purpose::STANDARD.encode(format!("{account}:{password}")))
        };
        #[cfg(not(feature="mobile"))]
        let credentials = format!("{account}:{password}")
            .replace('\\', "\\\\")
            .replace('"', "\\\"");
        Ok(Self {
            base: format!("{base}{ROOT}"),
            credentials,
            #[cfg(feature="mobile")]
            agent: ureq::AgentBuilder::new()
                .redirects(0)
                .timeout_connect(std::time::Duration::from_secs(12))
                .timeout_read(std::time::Duration::from_secs(90))
                .timeout_write(std::time::Duration::from_secs(90))
                .build(),
            account: account.to_ascii_lowercase(),
        })
    }

    pub fn mkdirs(&self, scratch: &Path) -> Result<()> {
        for path in ["", "objects/", "revisions/"] {
            let status = self.request(Request::MakeCollection, path, scratch, 1024 * 1024)?;
            if status != 405 {
                success(status)?;
            }
        }
        Ok(())
    }

    pub fn verify_account(&self, scratch: &Path) -> Result<()> {
        let status = self.request(Request::Probe, "../", scratch, 1024 * 1024)?;
        if status == 401 {
            return Err(
                "坚果云账号验证未通过（HTTP 401）。请核对账号邮箱和第三方应用密码。".into(),
            );
        }
        success(status)?;
        let xml = std::fs::read_to_string(scratch)?;
        if status != 207
            || !roxmltree::Document::parse(&xml)
                .is_ok_and(|body| body.root_element().has_tag_name(("DAV:", "multistatus")))
        {
            return Err("坚果云没有返回有效的 WebDAV 响应。".into());
        }
        Ok(())
    }

    pub fn list_revisions(&self, scratch: &Path) -> Result<Vec<String>> {
        match self.request(Request::List, "revisions/", scratch, DIRECTORY_BYTES)? {
            404 => Ok(Vec::new()),
            409 if self.revisions_are_missing(scratch)? => Ok(Vec::new()),
            409 => Err("坚果云的问间版本目录存在访问冲突（HTTP 409），本次同步已停止。".into()),
            status => {
                success(status)?;
                self.directory_names("revisions/", scratch)
            }
        }
    }

    fn revisions_are_missing(&self, scratch: &Path) -> Result<bool> {
        let status = self.request(Request::List, "", scratch, DIRECTORY_BYTES)?;
        match status {
            404 => Ok(true),
            409 => {
                // Nutstore can also report a conflict on the missing top-level folder.
                success(self.request(Request::List, "../", scratch, DIRECTORY_BYTES)?)?;
                Ok(!self
                    .directory_names("../", scratch)?
                    .iter()
                    .any(|name| name == ROOT.trim_end_matches('/')))
            }
            status => {
                success(status)?;
                Ok(!self
                    .directory_names("", scratch)?
                    .iter()
                    .any(|name| name == "revisions"))
            }
        }
    }

    fn directory_names(&self, key: &str, scratch: &Path) -> Result<Vec<String>> {
        let xml = std::fs::read_to_string(scratch)?;
        let parsed =
            roxmltree::Document::parse(&xml).map_err(|_| "坚果云返回了无法读取的目录。")?;
        if !parsed.root_element().has_tag_name(("DAV:", "multistatus")) {
            return Err("坚果云返回了无法识别的目录。".into());
        }
        let url = self.url(key);
        let base_path = url
            .split("://")
            .nth(1)
            .and_then(|rest| rest.split_once('/'))
            .map(|(_, path)| format!("/{path}"))
            .ok_or("同步地址无效。")?;
        let mut names = Vec::new();
        let mut root_seen = false;
        let responses = parsed
            .root_element()
            .children()
            .filter(|node| node.has_tag_name(("DAV:", "response")));
        // Nutstore can truncate large directory listings. A missing entry in that case is ambiguous.
        if responses.clone().take(750).count() >= 750 {
            return Err("坚果云目录返回的条目达到单次读取上限，已暂停同步。".into());
        }
        for response in responses {
            let raw = response
                .children()
                .find(|node| node.has_tag_name(("DAV:", "href")))
                .and_then(|node| node.text())
                .ok_or("坚果云文件列表缺少路径。")?;
            let path = if let Some((_, absolute)) = raw.split_once("://") {
                absolute
                    .find('/')
                    .map(|start| &absolute[start..])
                    .unwrap_or("")
            } else {
                raw
            };
            if !response.descendants().any(|node| {
                node.has_tag_name(("DAV:", "status"))
                    && node
                        .text()
                        .and_then(|value| value.split_whitespace().nth(1))
                        == Some("200")
            }) {
                return Err("坚果云目录中的文件访问状态无法确认。".into());
            }
            let path = percent_encoding::percent_decode_str(path).decode_utf8()?;
            let path = path.trim_end_matches('/');
            if path == base_path.trim_end_matches('/') {
                root_seen = true;
            } else {
                let name = path
                    .strip_prefix(&base_path)
                    .filter(|name| !name.is_empty() && !name.contains('/'))
                    .ok_or("坚果云返回了同步目录外的文件。")?;
                names.push(name.to_owned());
            }
        }
        if !root_seen {
            return Err("坚果云未返回完整的同步目录。".into());
        }
        Ok(names)
    }

    pub fn download(&self, key: &str, target: &Path, limit: u64) -> Result<()> {
        success(self.request(Request::Download, key, target, limit)?)
    }

    pub fn upload(&self, key: &str, input: &Path, response: &Path) -> Result<bool> {
        let status = self.request(Request::Upload(input), key, response, 1024 * 1024)?;
        if status == 412 {
            return Ok(false);
        }
        success(status)?;
        Ok(true)
    }

    pub fn exists(&self, key: &str, response: &Path) -> Result<bool> {
        let status = self.request(Request::Head, key, response, 1024 * 1024)?;
        if status == 404 {
            return Ok(false);
        }
        success(status)?;
        Ok(true)
    }

    fn url(&self, key: &str) -> String {
        if key == "../" {
            self.base
                .strip_suffix(ROOT)
                .unwrap_or(&self.base)
                .to_owned()
        } else {
            format!("{}{key}", self.base)
        }
    }

    #[cfg(feature="mobile")]
    fn request(&self, request: Request<'_>, key: &str, output: &Path, limit: u64) -> Result<u16> {
        use std::io::Read;
        let method = match request {
            Request::Probe | Request::List => "PROPFIND",
            Request::MakeCollection => "MKCOL",
            Request::Download => "GET",
            Request::Upload(_) => "PUT",
            Request::Head => "HEAD",
        };
        let url=self.url(key);
        if !url.starts_with(SERVER) && !(cfg!(test) && url.starts_with("http://127.0.0.1:")) {
            return Err("坚果云地址无效。".into());
        }
        let req=self.agent.request(method,&url).set("Authorization",&self.credentials);
        let response=match request {
            Request::Probe | Request::List => req
                .set("Depth",if matches!(request,Request::Probe) {"0"} else {"1"})
                .set("Content-Type","application/xml")
                .send_bytes(LIST_BODY.as_bytes()),
            Request::Upload(file) => {
                let stream=std::fs::File::open(file)?;
                req.set("If-None-Match","*")
                    .set("Content-Length",&stream.metadata()?.len().to_string())
                    .send(stream)
            }
            _=>req.call(),
        };
        let response=match response {
            Ok(reply)=>reply,
            Err(ureq::Error::Status(status,_))=>return Ok(status),
            Err(ureq::Error::Transport(_))=>return Err("坚果云连接中断或超时。本机资料已保留，请联网后重试。".into()),
        };
        let code=response.status();
        if !(200..300).contains(&code) || matches!(request,Request::Head) {return Ok(code);}
        if response.header("Content-Length").and_then(|v|v.parse::<u64>().ok()).is_some_and(|v|v>limit){
            return Err("坚果云响应超过预期大小。".into());
        }
        let mut f=std::fs::File::create(output)?;
        let size=std::io::copy(&mut response.into_reader().take(limit.saturating_add(1)),&mut f)?;
        if size>limit{return Err("坚果云返回的文件大小超出校验记录。".into());}
        f.flush()?;
        Ok(code)
    }

    #[cfg(not(feature="mobile"))]
    fn request(&self, request: Request<'_>, key: &str, output: &Path, limit: u64) -> Result<u16> {
        #[cfg(windows)]
        let mut command = {
            use std::os::windows::process::CommandExt;
            let path = std::env::var_os("SystemRoot").ok_or("找不到 Windows 系统目录。")?;
            let mut command = Command::new(std::path::PathBuf::from(path).join("System32/curl.exe"));
            command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
            command
        };
        #[cfg(not(windows))]
        let mut command = Command::new("/usr/bin/curl");
        command
            .args([
                "-q",
                "--silent",
                "--config",
                "-",
                "--connect-timeout",
                "10",
                "--max-time",
                "3600",
                "--speed-time",
                "90",
                "--speed-limit",
                "64",
                "--proto",
                if self.base.starts_with("https:") {
                    "=https"
                } else {
                    "=http"
                },
                "--write-out",
                "%{http_code}",
                "--output",
            ])
            .arg(output);
        if matches!(request, Request::Head) {
            command.arg("--head");
        } else {
            let method = match request {
                Request::Probe | Request::List => "PROPFIND",
                Request::MakeCollection => "MKCOL",
                Request::Download => "GET",
                Request::Upload(_) => "PUT",
                Request::Head => unreachable!(),
            };
            command.args(["--request", method]);
            command.args(["--max-filesize", &limit.max(1).to_string()]);
        }
        if let Request::Upload(source) = request {
            command
                .args(["--header", "If-None-Match: *", "--upload-file"])
                .arg(source);
        } else if matches!(request, Request::Probe | Request::List) {
            let depth = if matches!(request, Request::Probe) {
                "Depth: 0"
            } else {
                "Depth: 1"
            };
            command.args([
                "--header",
                depth,
                "--header",
                "Content-Type: application/xml",
                "--data-binary",
                LIST_BODY,
            ]);
        }
        let mut child = command
            .arg(self.url(key))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let written = writeln!(
            child.stdin.take().ok_or("无法启动坚果云连接。")?,
            "user = \"{}\"",
            self.credentials
        );
        let response = child.wait_with_output()?;
        written?;
        if !response.status.success() {
            return Err(match response.status.code() {
                Some(28) => "坚果云连接或传输超时，请稍后重试。",
                Some(63) => "坚果云返回的文件大小超出校验记录。",
                _ => "无法完成坚果云传输，请检查网络后重试。",
            }
            .into());
        }
        Ok(std::str::from_utf8(&response.stdout)?.parse()?)
    }
}

fn success(status: u16) -> Result<()> {
    match status {
        200..=299 => Ok(()),
        401 => Err("坚果云未授权此请求（HTTP 401）。".into()),
        403 => Err("坚果云拒绝访问（403），请检查第三方应用授权。".into()),
        429 | 503 => Err(format!("坚果云当前限流或暂时不可用（{status}），请稍后重试。").into()),
        507 => Err("坚果云空间或流量不足（507）。".into()),
        _ => Err(format!("坚果云请求失败（{status}）。").into()),
    }
}
