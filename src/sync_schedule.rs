use crate::store::{Result, Store};
use std::io::Write;
use std::path::Path;
use std::time::{Duration, Instant};

const FILE: &str = ".wenjian-auto-sync";
pub const OPTIONS: [u64; 5] = [0, 5, 15, 30, 60];

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Generation(u64, i64);

impl Generation {
    pub fn read(store: &Store) -> Result<Self> {
        let external = store
            .db
            .query_row("PRAGMA data_version", [], |row| row.get(0))?;
        Ok(Self(store.db.total_changes(), external))
    }
}

pub struct Schedule {
    pub minutes: u64,
    next: Instant,
    synced: Option<Generation>,
    root: std::path::PathBuf,
    pause_until: i64,
}

impl Schedule {
    pub fn load(root: &Path) -> Self {
        let minutes = std::fs::read_to_string(root.join(FILE))
            .ok()
            .and_then(|value| value.trim().parse().ok())
            .filter(|value| OPTIONS.contains(value))
            .unwrap_or(0);
        let now = crate::store::clock_ms();
        let pause_until = crate::local_ui::load::<i64>(root, "sync-retry")
            .filter(|until| *until > now && *until <= now + 3_600_000)
            .unwrap_or_default();
        Self {
            root: root.to_owned(),
            pause_until,
            minutes,
            next: Instant::now() + Duration::from_secs(minutes * 60),
            synced: None,
        }
    }

    pub fn set(&mut self, root: &Path, minutes: u64) -> Result<()> {
        if !OPTIONS.contains(&minutes) {
            return Err("不支持的自动同步间隔。".into());
        }
        let temp = root.join(format!("{FILE}.{}", uuid::Uuid::new_v4()));
        let result = (|| -> Result<()> {
            let mut handle = crate::portable_fs::private_file(&temp)?;
            writeln!(handle, "{minutes}")?;
            handle.sync_all()?;
            std::fs::rename(&temp, root.join(FILE))?;
            Ok(())
        })();
        if result.is_err() {
            let _ = std::fs::remove_file(&temp);
        }
        result?;
        self.minutes = minutes;
        self.next = Instant::now() + Duration::from_secs(minutes * 60);
        Ok(())
    }

    pub fn due(&mut self, now: Instant) -> bool {
        if self.minutes == 0 || now < self.next || self.pause_until > crate::store::clock_ms() {
            return false;
        }
        self.next = now + Duration::from_secs(self.minutes * 60);
        true
    }

    pub fn note_throttling(&mut self, error: &str) {
        if ["（503）", "（429）"]
            .iter()
            .any(|code| error.contains(code))
        {
            self.pause_until = crate::store::clock_ms() + 3_600_000;
            let _ = crate::local_ui::save(&self.root, "sync-retry", &self.pause_until);
        }
    }

    pub fn pause_hint(&self) -> Option<String> {
        (self.minutes != 0 && self.pause_until > crate::store::clock_ms()).then(|| {
            format!(
                "坚果云限流或繁忙，自动上传暂缓至 {}",
                crate::question_view::timestamp(self.pause_until)
            )
        })
    }

    pub fn has_upload(&self) -> bool {
        self.synced.is_some()
    }

    pub fn changed(&self, value: Generation) -> bool {
        self.synced != Some(value)
    }

    pub fn finished(&mut self, generation: Generation, result: std::result::Result<(), &str>) {
        match result {
            Ok(()) => {
                self.synced = Some(generation);
                if self.pause_until != 0 {
                    self.pause_until = 0;
                    self.next = Instant::now() + Duration::from_secs(self.minutes * 60);
                    let _ = crate::local_ui::save(&self.root, "sync-retry", &0i64);
                }
            }
            Err(error) => {
                self.note_throttling(error);
                let pause = if [
                    "503",
                    "429",
                    "云端已有其他版本",
                    "多个并行",
                    "上传期间云端",
                    "401",
                    "请先连接坚果云账号",
                ]
                .iter()
                .any(|marker| error.contains(marker))
                {
                    Duration::from_secs(60 * 60)
                } else {
                    Duration::from_secs(15 * 60)
                };
                self.next = self.next.max(Instant::now() + pause);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manual_default_cooldown_and_new_edits() {
        let temp = std::env::temp_dir().join(format!("wenjian-schedule-{}", uuid::Uuid::new_v4()));
        crate::portable_fs::private_dir(&temp, false).unwrap();
        let now = Instant::now();
        let mut value = Schedule::load(&temp);
        assert!(!value.due(now + Duration::from_secs(3600)));
        value.set(&temp, 5).unwrap();
        assert_eq!(Schedule::load(&temp).minutes, 5);
        assert!(!value.due(now + Duration::from_secs(299)));
        assert!(value.due(now + Duration::from_secs(301)));
        let selected = Generation(1, 1);
        value.finished(selected, Ok(()));
        assert!(!value.changed(selected));
        assert!(value.changed(Generation(2, 1)));
        value.finished(Generation(2, 1), Err("坚果云请求失败（503）。"));
        assert!(!value.due(now + Duration::from_secs(3590)));
        assert!(value.changed(Generation(2, 1)));
        let mut reopened = Schedule::load(&temp);
        assert!(reopened.pause_until > crate::store::clock_ms());
        reopened.set(&temp, 15).unwrap();
        assert!(!reopened.due(now + Duration::from_secs(1800)));
        reopened.finished(selected, Ok(()));
        assert_eq!(Schedule::load(&temp).pause_until, 0);
        reopened.note_throttling("坚果云请求失败（429）。");
        assert!(Schedule::load(&temp).pause_until > 0);
        std::fs::remove_dir_all(temp).unwrap();
    }
}
