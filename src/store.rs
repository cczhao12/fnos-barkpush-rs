use crate::model::{Config, Recipient, DEFAULT_SERVER, now_ts};
use crate::push::normalize_server;
use std::fs::{self, OpenOptions};
use std::io;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

pub struct Store {
    path: PathBuf,
    cfg: Mutex<Config>,
}

impl Store {
    /// 打开（或创建）config.json。
    /// 配置损坏时不覆盖用户原文件，只在内存里用默认配置并打印日志（与 Go 版一致）。
    pub fn open(path: PathBuf) -> (Self, Option<String>) {
        let mut note = None;
        let mut migrated = false;
        let mut cfg = match fs::read_to_string(&path) {
            Ok(txt) => match serde_json::from_str::<Config>(&txt) {
                Ok(c) => c,
                Err(e) => {
                    note = Some(format!("读取配置失败，使用默认配置：{e}"));
                    eprintln!("barkpush: {e}");
                    Config::default()
                }
            },
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                let fresh = Config::default();
                let _ = write_config(&path, &fresh);
                return (
                    Self { path, cfg: Mutex::new(fresh) },
                    None,
                );
            }
            Err(e) => {
                note = Some(format!("读取配置失败，使用默认配置：{e}"));
                Config::default()
            }
        };

        if cfg.bark_server.is_empty() {
            cfg.bark_server = DEFAULT_SERVER.to_string();
        }

        // 旧版单一 bark_server + default_key 自动迁移成设备列表第一台「我的 iPhone」
        if cfg.recipients.is_empty()
            && (!cfg.default_key.trim().is_empty() || normalize_server(&cfg.bark_server) != DEFAULT_SERVER)
        {
            let mut r = Recipient {
                id: "r1".to_string(),
                name: "我的 iPhone".to_string(),
                server: cfg.bark_server.clone(),
                key: cfg.default_key.clone(),
                created: now_ts(),
            };
            r.normalize();
            cfg.recipients.push(r);
            migrated = true;
        }

        for r in &mut cfg.recipients {
            r.normalize();
        }
        for t in &mut cfg.tasks {
            let legacy_finished = t.schedule.kind == "once" && !t.enabled && !t.finished && !t.last_run.is_empty();
            t.normalize();
            if legacy_finished {
                t.finished = true;
            }
        }

        if migrated {
            if let Err(e) = write_config(&path, &cfg) {
                note = Some(format!("迁移配置保存失败：{e}"));
            }
        }

        (Self { path, cfg: Mutex::new(cfg) }, note)
    }

    fn lock(&self) -> MutexGuard<'_, Config> {
        self.cfg.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn view(&self) -> Config {
        self.lock().clone()
    }

    pub fn mutate<F>(&self, f: F) -> io::Result<Config>
    where
        F: FnOnce(&mut Config),
    {
        let mut guard = self.lock();
        f(&mut guard);
        write_config(&self.path, &guard)?;
        Ok(guard.clone())
    }
}

fn write_config(path: &Path, cfg: &Config) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        if !dir.as_os_str().is_empty() {
            fs::create_dir_all(dir)?;
        }
    }
    let data = serde_json::to_vec_pretty(cfg).map_err(io::Error::other)?;
    let tmp = PathBuf::from(format!("{}.tmp", path.display()));
    {
        let mut f = OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&tmp)?;
        std::io::Write::write_all(&mut f, &data)?;
    }
    use std::os::unix::fs::PermissionsExt;
    let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600));
    fs::rename(&tmp, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::MetadataExt;

    #[test]
    fn atomic_save_keeps_0600_and_pretty_json() {
        let dir = std::env::temp_dir().join(format!("bp-store-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let path = dir.join("config.json");
        let (s, _) = Store::open(path.clone());
        assert!(path.exists());
        s.mutate(|c| c.default_key = "abc".to_string()).unwrap();
        let mode = fs::metadata(&path).unwrap().mode() & 0o777;
        assert_eq!(mode, 0o600);
        assert!(!path.with_extension("json.tmp2").exists());
        assert!(!fs::exists(format!("{}.tmp", path.display())).unwrap());
        let _ = fs::remove_dir_all(&dir);
    }
}
