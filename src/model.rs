use chrono::{DateTime, Duration, Local};
use serde::{Deserialize, Deserializer, Serialize};

pub const DEFAULT_SERVER: &str = "https://api.day.app";
pub const HISTORY_LIMIT: usize = 120;
pub const TS_FMT: &str = "%Y-%m-%d %H:%M:%S";

/// 旧配置里数组可能写成 null，反序列化时统一收成空数组，保证写回 JSON 时也是 [] 而不是 null。
fn null_vec<'de, D>(d: D) -> Result<Vec<i32>, D::Error>
where
    D: Deserializer<'de>,
{
    Ok(Option::<Vec<i32>>::deserialize(d)?.unwrap_or_default())
}

fn null_vec_rec<'de, D>(d: D) -> Result<Vec<Recipient>, D::Error>
where
    D: Deserializer<'de>,
{
    Ok(Option::<Vec<Recipient>>::deserialize(d)?.unwrap_or_default())
}

fn null_vec_task<'de, D>(d: D) -> Result<Vec<Task>, D::Error>
where
    D: Deserializer<'de>,
{
    Ok(Option::<Vec<Task>>::deserialize(d)?.unwrap_or_default())
}

fn null_vec_hist<'de, D>(d: D) -> Result<Vec<History>, D::Error>
where
    D: Deserializer<'de>,
{
    Ok(Option::<Vec<History>>::deserialize(d)?.unwrap_or_default())
}

#[derive(Serialize, Deserialize, Clone, Default, Debug)]
pub struct Schedule {
    #[serde(rename = "type", default)]
    pub kind: String,
    #[serde(default)]
    pub time: String,
    /// 0=周一 … 6=周日
    #[serde(default, deserialize_with = "null_vec")]
    pub weekdays: Vec<i32>,
    #[serde(default)]
    pub dom: i32,
    #[serde(default, deserialize_with = "null_vec", skip_serializing_if = "Vec::is_empty")]
    pub doms: Vec<i32>,
    #[serde(default)]
    pub datetime: String,
    #[serde(default)]
    pub minutes: i64,
    #[serde(default)]
    pub start: String,
    #[serde(default)]
    pub hours: i64,
}

#[derive(Serialize, Deserialize, Clone, Default, Debug)]
pub struct Task {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub recipient_id: String,
    #[serde(default)]
    pub server: String,
    #[serde(default)]
    pub key: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub level: String,
    #[serde(default)]
    pub group: String,
    #[serde(default)]
    pub sound: String,
    #[serde(default)]
    pub volume: i32,
    #[serde(default)]
    pub icon: String,
    #[serde(default)]
    pub schedule: Schedule,
    #[serde(default)]
    pub created: String,
    #[serde(default)]
    pub last_run: String,
    #[serde(default)]
    pub last_result: String,
    #[serde(default)]
    pub last_result_ok: bool,
    #[serde(default)]
    pub finished: bool,
}

#[derive(Serialize, Deserialize, Clone, Default, Debug)]
pub struct Recipient {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub server: String,
    #[serde(default)]
    pub key: String,
    #[serde(default)]
    pub created: String,
}

#[derive(Serialize, Deserialize, Clone, Default, Debug)]
pub struct History {
    #[serde(default)]
    pub time: String,
    #[serde(default)]
    pub task: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub level: String,
    #[serde(default)]
    pub recipient: String,
    #[serde(default)]
    pub ok: bool,
    #[serde(default)]
    pub message: String,
    #[serde(default)]
    pub reason: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Config {
    #[serde(default = "default_server_str")]
    pub bark_server: String,
    #[serde(default)]
    pub default_key: String,
    #[serde(default, deserialize_with = "null_vec_rec")]
    pub recipients: Vec<Recipient>,
    #[serde(default, deserialize_with = "null_vec_task")]
    pub tasks: Vec<Task>,
    #[serde(default, deserialize_with = "null_vec_hist")]
    pub history: Vec<History>,
}

fn default_server_str() -> String {
    DEFAULT_SERVER.to_string()
}

impl Default for Config {
    fn default() -> Self {
        Self {
            bark_server: default_server_str(),
            default_key: String::new(),
            recipients: Vec::new(),
            tasks: Vec::new(),
            history: Vec::new(),
        }
    }
}

/// 返回给前端的任务视图：任务全部字段 + next_run + recipient_name（与 Go 的嵌入结构 JSON 展开一致）。
#[derive(Serialize, Clone, Debug)]
pub struct TaskView {
    #[serde(flatten)]
    pub task: Task,
    pub next_run: String,
    pub recipient_name: String,
}

#[derive(Serialize, Clone, Debug)]
pub struct StateResp {
    pub version: String,
    pub now: String,
    pub bark_server: String,
    pub default_key: String,
    pub recipients: Vec<Recipient>,
    pub tasks: Vec<TaskView>,
    pub history: Vec<History>,
}

pub fn now_ts() -> String {
    Local::now().format(TS_FMT).to_string()
}

pub fn valid_level(l: &str) -> bool {
    matches!(l, "active" | "timeSensitive" | "passive" | "critical")
}

pub fn trim_limit(s: &str, n: usize) -> String {
    s.trim().chars().take(n).collect()
}

impl Task {
    /// 倒计时只在保存那一刻折算成绝对单次任务，进程重启不会重新倒数。
    pub fn resolve_countdown(&mut self, now: DateTime<Local>) {
        let s = &mut self.schedule;
        if s.kind != "countdown" {
            return;
        }
        let hours = s.hours.clamp(0, 720);
        let minutes = s.minutes.clamp(0, 59);
        let mut total = hours * 60 + minutes;
        if total < 1 {
            total = 1;
        }
        s.kind = "once".to_string();
        let target = now + Duration::minutes(total);
        s.datetime = target.format(TS_FMT).to_string();
        s.hours = 0;
        s.minutes = 0;
    }

    pub fn normalize(&mut self) {
        self.name = trim_limit(&self.name, 60);
        if self.name.is_empty() {
            self.name = "未命名任务".to_string();
        }
        self.server = self.server.trim().to_string();
        self.key = self.key.trim().to_string();
        self.title = trim_limit(&self.title, 120);
        self.body = trim_limit(&self.body, 2000);
        self.group = trim_limit(&self.group, 60);
        self.sound = trim_limit(&self.sound, 60);
        self.volume = self.volume.clamp(0, 10);
        self.icon = trim_limit(&self.icon, 300);
        if !valid_level(&self.level) {
            self.level = "active".to_string();
        }

        let s = &mut self.schedule;
        if !matches!(s.kind.as_str(), "daily" | "weekly" | "monthly" | "once" | "interval") {
            s.kind = "daily".to_string();
        }
        s.dom = s.dom.clamp(1, 31);
        if !s.doms.is_empty() {
            let mut doms: Vec<i32> = s.doms.iter().copied().filter(|d| (1..=31).contains(d)).collect();
            doms.sort_unstable();
            doms.dedup();
            if !doms.is_empty() {
                s.dom = doms[0];
                s.doms = doms;
            } else {
                s.doms.clear();
            }
        }
        if s.time.is_empty() {
            s.time = "09:00".to_string();
        }
        if s.minutes < 1 {
            s.minutes = 60;
        }
        let mut wd: Vec<i32> = s.weekdays.iter().copied().filter(|d| (0..=6).contains(d)).collect();
        wd.sort_unstable();
        wd.dedup();
        s.weekdays = wd;
    }
}

impl Recipient {
    pub fn normalize(&mut self) {
        self.id = self.id.trim().to_string();
        self.name = trim_limit(&self.name, 30);
        if self.name.is_empty() {
            self.name = "未命名设备".to_string();
        }
        self.server = crate::push::normalize_server(&self.server);
        self.key = self.key.trim().to_string();
        if self.created.is_empty() {
            self.created = now_ts();
        }
    }
}

pub fn find_recipient<'a>(c: &'a Config, id: &str) -> Option<&'a Recipient> {
    let id = id.trim();
    if id.is_empty() {
        return None;
    }
    c.recipients.iter().find(|r| r.id == id)
}

pub fn find_task<'a>(c: &'a Config, id: &str) -> Option<&'a Task> {
    c.tasks.iter().find(|t| t.id == id)
}

pub fn add_history(c: &mut Config, h: History) {
    c.history.insert(0, h);
    c.history.truncate(HISTORY_LIMIT);
}

/// 收件人优先级：任务选中的设备 > 任务单独填的 server/key > 设备列表第一台 > 全局默认。
pub fn resolve_target(c: &Config, t: &Task) -> (String, String, String) {
    if let Some(r) = find_recipient(c, &t.recipient_id) {
        return (r.server.clone(), r.key.clone(), r.name.clone());
    }
    if !t.server.trim().is_empty() || !t.key.trim().is_empty() {
        let s = if t.server.trim().is_empty() { c.bark_server.clone() } else { t.server.clone() };
        let k = if t.key.trim().is_empty() { c.default_key.clone() } else { t.key.clone() };
        return (s, k, "自定义地址".to_string());
    }
    if let Some(r) = c.recipients.first() {
        return (r.server.clone(), r.key.clone(), r.name.clone());
    }
    (c.bark_server.clone(), c.default_key.clone(), "默认地址".to_string())
}
