use crate::model::{Schedule, Task, TS_FMT};
use chrono::{DateTime, Datelike, Duration, Local, NaiveDate, NaiveDateTime, TimeZone, Timelike};

/// 本应用约定 0=周一 … 6=周日。chrono 的 num_days_from_monday 正好也是这个定义。
pub fn weekday_mon(dt: &DateTime<Local>) -> usize {
    dt.weekday().num_days_from_monday() as usize
}

pub fn parse_hm(s: &str) -> (u32, u32) {
    let parts: Vec<&str> = s.trim().splitn(2, ':').collect();
    if parts.len() == 2 {
        if let (Ok(h), Ok(m)) = (parts[0].trim().parse::<u32>(), parts[1].trim().parse::<u32>()) {
            if h <= 23 && m <= 59 {
                return (h, m);
            }
        }
    }
    (9, 0)
}

pub fn parse_datetime(s: &str) -> Option<DateTime<Local>> {
    let s = s.trim();
    if s.is_empty() {
        return None;
    }
    const FORMATS: [&str; 5] = [
        "%Y-%m-%d %H:%M:%S",
        "%Y-%m-%d %H:%M",
        "%Y-%m-%dT%H:%M:%S",
        "%Y-%m-%dT%H:%M",
        "%Y/%m/%d %H:%M",
    ];
    for fmt in FORMATS {
        if let Ok(nd) = NaiveDateTime::parse_from_str(s, fmt) {
            if let Some(dt) = Local.from_local_datetime(&nd).single().or_else(|| Local.from_local_datetime(&nd).earliest()) {
                return Some(dt);
            }
        }
    }
    None
}

pub fn format_ts(dt: DateTime<Local>) -> String {
    dt.format(TS_FMT).to_string()
}

fn at_clock(day: &DateTime<Local>, h: u32, m: u32) -> DateTime<Local> {
    let nd = NaiveDate::from_ymd_opt(day.year(), day.month(), day.day())
        .and_then(|d| d.and_hms_opt(h, m, 0))
        .expect("valid clock");
    Local.from_local_datetime(&nd).single().unwrap_or_else(|| Local.from_local_datetime(&nd).earliest().unwrap())
}

fn days_in_month(y: i32, m: u32) -> u32 {
    let (ny, nm) = if m == 12 { (y + 1, 1) } else { (y, m + 1) };
    NaiveDate::from_ymd_opt(ny, nm, 1).unwrap().pred_opt().unwrap().day()
}

fn dom_of(y: i32, m: u32, dom: i32) -> i32 {
    let d = days_in_month(y, m) as i32;
    dom.clamp(1, d)
}

pub fn monthly_days(s: &Schedule) -> Vec<i32> {
    if !s.doms.is_empty() {
        let mut days: Vec<i32> = s.doms.iter().copied().filter(|d| (1..=31).contains(d)).collect();
        days.sort_unstable();
        days.dedup();
        if !days.is_empty() {
            return days;
        }
    }
    vec![s.dom.clamp(1, 31)]
}

fn monthly_times_in(y: i32, m: u32, s: &Schedule, h: u32, min: u32) -> Vec<DateTime<Local>> {
    let mut seen = Vec::new();
    let mut out = Vec::new();
    for raw in monthly_days(s) {
        let day = dom_of(y, m, raw);
        if seen.contains(&day) {
            continue;
        }
        seen.push(day);
        let nd = NaiveDate::from_ymd_opt(y, m, day as u32).unwrap().and_hms_opt(h, min, 0).unwrap();
        if let Some(dt) = Local.from_local_datetime(&nd).single().or_else(|| Local.from_local_datetime(&nd).earliest()) {
            out.push(dt);
        }
    }
    out.sort();
    out
}

fn monthly_occurrence(s: &Schedule, now: DateTime<Local>, forward: bool) -> Option<DateTime<Local>> {
    let (h, m) = parse_hm(&s.time);
    for i in 0..=3i64 {
        let offset = if forward { i } else { -i };
        let base = now.year() as i64 * 12 + (now.month0() as i64) + offset;
        let y = base.div_euclid(12) as i32;
        let mo = (base.rem_euclid(12) + 1) as u32;
        let cands = monthly_times_in(y, mo, s, h, m);
        if forward {
            for dt in cands {
                if dt > now {
                    return Some(dt);
                }
            }
        } else {
            for dt in cands.into_iter().rev() {
                if dt <= now {
                    return Some(dt);
                }
            }
        }
    }
    None
}

fn interval_base(t: &Task, now: DateTime<Local>) -> DateTime<Local> {
    if let Some(s) = parse_datetime(&t.schedule.start) {
        return s;
    }
    if let Some(c) = parse_datetime(&t.created) {
        return c;
    }
    let nd = now.date_naive().and_hms_opt(now.hour(), now.minute(), 0).unwrap();
    Local.from_local_datetime(&nd).single().unwrap()
}

/// 最近一个本应触发的时刻（<= now）。
pub fn prev_occurrence(t: &Task, now: DateTime<Local>) -> Option<DateTime<Local>> {
    let s = &t.schedule;
    let (h, m) = parse_hm(&s.time);
    match s.kind.as_str() {
        "once" => {
            let dt = parse_datetime(&s.datetime)?;
            if dt > now { None } else { Some(dt) }
        }
        "interval" => {
            let minutes = if s.minutes < 1 { 60 } else { s.minutes };
            let base = interval_base(t, now);
            if base > now {
                return None;
            }
            let i = now.signed_duration_since(base).num_minutes() / minutes;
            if i < 1 {
                None
            } else {
                Some(base + Duration::minutes(i * minutes))
            }
        }
        "monthly" => monthly_occurrence(s, now, false),
        "weekly" => {
            if s.weekdays.is_empty() {
                return None;
            }
            for off in 0..=7 {
                let day = now - Duration::days(off);
                if !s.weekdays.contains(&(weekday_mon(&day) as i32)) {
                    continue;
                }
                let dt = at_clock(&day, h, m);
                if dt <= now {
                    return Some(dt);
                }
            }
            None
        }
        _ => {
            let mut dt = at_clock(&now, h, m);
            if dt > now {
                dt -= Duration::days(1);
            }
            Some(dt)
        }
    }
}

/// 下一次触发时刻（严格 > now）。
pub fn next_occurrence(t: &Task, now: DateTime<Local>) -> Option<DateTime<Local>> {
    let s = &t.schedule;
    let (h, m) = parse_hm(&s.time);
    match s.kind.as_str() {
        "once" => {
            let dt = parse_datetime(&s.datetime)?;
            if dt > now { Some(dt) } else { None }
        }
        "interval" => {
            let minutes = if s.minutes < 1 { 60 } else { s.minutes };
            let base = interval_base(t, now);
            if base > now {
                return Some(base + Duration::minutes(minutes));
            }
            let i = now.signed_duration_since(base).num_minutes() / minutes + 1;
            Some(base + Duration::minutes(i * minutes))
        }
        "monthly" => monthly_occurrence(s, now, true),
        "weekly" => {
            if s.weekdays.is_empty() {
                return None;
            }
            for off in 0..=7 {
                let day = now + Duration::days(off);
                if !s.weekdays.contains(&(weekday_mon(&day) as i32)) {
                    continue;
                }
                let dt = at_clock(&day, h, m);
                if dt > now {
                    return Some(dt);
                }
            }
            None
        }
        _ => {
            let mut dt = at_clock(&now, h, m);
            if dt <= now {
                dt += Duration::days(1);
            }
            Some(dt)
        }
    }
}
