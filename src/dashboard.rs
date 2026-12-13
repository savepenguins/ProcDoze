use crate::{
    config::Config,
    engine::{Adjustment, DIFFERENT, MANAGED, TUNED, TUNE_FAILED, UNREADABLE},
    process::{self, Process},
    service::{Link, FAILED, WAIT_LASSO},
    startup,
};
use std::collections::{BTreeMap, HashMap, VecDeque};
use windows_sys::{
    Wdk::System::SystemInformation::{
        NtQuerySystemInformation, SystemProcessorPerformanceInformation,
    },
    Win32::System::SystemInformation::{GetLocalTime, GlobalMemoryStatusEx, MEMORYSTATUSEX},
};

pub use crate::config::Choice;
pub enum Edit {
    Rule {
        rule: Choice,
    },
    Balance {
        enabled: bool,
        total: u32,
        per_process: u32,
        restore: u32,
        delay_ms: u32,
        min_ms: u32,
        max_ms: u32,
    },
}

fn update(c: &mut Config, ids: &[u32], edit: Edit) -> Result<(), String> {
    match edit {
        Edit::Rule { mut rule } => {
            rule.name = rule.name.trim().to_lowercase();
            if !crate::config::valid_name(&rule.name) {
                return Err("실행 파일을 확인하세요.".into());
            }
            for v in [&mut rule.sets, &mut rule.affinity] {
                v.sort_unstable();
                v.dedup();
            }
            rule.cpu(ids)?;
            if rule.empty() {
                c.profiles.remove(&rule.name);
            } else {
                c.profiles.insert(rule.name.clone(), rule);
            }
        }
        Edit::Balance {
            enabled,
            total,
            per_process,
            restore,
            delay_ms,
            min_ms,
            max_ms,
        } => {
            c.balance = enabled;
            c.total = total;
            c.per_process = per_process;
            c.restore = restore;
            c.delay_ms = delay_ms;
            c.min_ms = min_ms;
            c.max_ms = max_ms;
        }
    }
    c.rules(ids)
        .map_err(|_| "CPU 범위와 조정 기준을 확인하세요.".to_string())?;
    Ok(())
}

#[derive(Default)]
pub struct Totals {
    pub count: u64,
    pub elapsed: u64,
    pub active: HashMap<u32, u64>,
}
#[derive(Default)]
pub struct Dashboard {
    pub audio: crate::audio::Control,
    pub status: Option<u32>,
    pub physical: Vec<u8>,
    pub foreground: u32,
    pub totals: HashMap<String, Totals>,
    pub logging: bool,
    cursor: u64,

    modes: HashMap<(u32, u64), (u32, String)>,
    pub log: VecDeque<String>,
    pub serial: u64,
    pub start: String,
    pub ram: (u64, u64),
    pub history: VecDeque<f64>,
    last: Option<(u64, u64)>,
    previous: HashMap<(u32, u64), u64>,
    perf: Vec<[u64; 6]>,
    pub cores: Vec<u8>,
    buffer: Vec<u64>,
    pub ids: Vec<u32>,
}

pub fn now() -> String {
    let mut t = Default::default();
    unsafe {
        GetLocalTime(&mut t);
    }
    format!("{:02}:{:02}:{:02}", t.wHour, t.wMinute, t.wSecond)
}

pub struct Row {
    pub name: String,
    pub process: Option<Process>,
    pub cpu: Option<u32>,
    pub flags: u32,
}
impl Row {
    pub fn managed(&self) -> bool {
        self.flags & MANAGED != 0
    }
    pub fn created(&self) -> u64 {
        self.process.as_ref().map_or(0, |p| p.created)
    }
    pub fn id(&self) -> (String, u32, u64) {
        (self.name.clone(), self.pid(), self.created())
    }
    pub fn pid(&self) -> u32 {
        self.process.as_ref().map_or(0, |p| p.pid)
    }
    pub fn ram(&self) -> usize {
        self.process.as_ref().map_or(0, |p| p.working_set)
    }
    pub fn base(&self) -> i32 {
        self.process.as_ref().map_or(0, |p| p.base)
    }
}

fn key(p: &Process) -> (u32, u64) {
    (p.pid, p.created)
}

impl Dashboard {
    fn push(&mut self, line: String) {
        if self.logging {
            use std::io::Write;
            let path = startup::local("events.log");
            if path.metadata().is_ok_and(|m| m.len() >= 1048576) {
                let _ = std::fs::rename(&path, path.with_extension("old"));
            }
            if let Ok(mut f) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
            {
                let _ = writeln!(f, "{line}");
            }
        }
        self.log.push_back(line);
        if self.log.len() > 100 {
            self.log.pop_front();
        }
        self.serial += 1;
    }
    pub fn record(&mut self, module: &str, name: &str, pid: u32, action: &str) {
        let id = if pid == 0 {
            String::new()
        } else {
            format!(" (PID {pid})")
        };
        self.push(format!(
            "[{}] [{module}] {name}{id}  {}",
            now(),
            crate::tray::tr(action)
        ));
    }
    fn adjustment(&mut self, when: u64, e: Adjustment) {
        let stat = self.totals.entry(e.name.clone()).or_default();
        let reason = match e.reason {
            0 => {
                stat.count += 1;
                stat.active.insert(e.pid, when);
                "Normal → Below Normal"
            }
            1 => "Foreground",
            2 => "Focus unavailable",
            3 => "Policy changed",
            4 => "Time limit",
            5 => "CPU recovered",
            6 => "Process exited",
            7 => "Control paused",
            _ => "Adjustment ended",
        };
        let label = if e.reason != 0 {
            stat.active.remove(&e.pid);
            stat.elapsed += e.duration;
            format!(
                "Adjustment ended · {reason} · {:.1}s",
                e.duration as f64 / 1000.
            )
        } else {
            reason.into()
        };
        let mut t = Default::default();
        unsafe { GetLocalTime(&mut t) };
        let age = unsafe { windows_sys::Win32::System::SystemInformation::GetTickCount64() }
            .saturating_sub(when);
        let tod = (t.wHour as u64 * 3600000
            + t.wMinute as u64 * 60000
            + t.wSecond as u64 * 1000
            + t.wMilliseconds as u64
            + 86400000
            - age % 86400000)
            % 86400000
            / 1000;
        self.push(format!(
            "[{:02}:{:02}:{:02}] [ProBalance] {} ({})  {label}  CPU {:.1}% / Total {:.1}%",
            tod / 3600,
            tod / 60 % 60,
            tod % 60,
            e.name,
            e.pid,
            e.usage as f64 / 10.,
            e.total as f64 / 10.
        ));
    }
    fn event(&mut self, pid: u32, name: &str, from: u32, to: u32) {
        for (bit, module, on, off) in [
            (1, "CPU", "Rule applied", "Rule released"),
            (TUNED, "Policy", "Applied", "Released"),
            (TUNE_FAILED, "Policy", "Apply failed", "Error cleared"),
            (DIFFERENT, "Verify", "Value changed", "Mismatch cleared"),
            (UNREADABLE, "Verify", "Read failed", "Read error cleared"),
            (4, "CPU", "Apply failed", "Error cleared"),
            (8, "ProBalance", "Adjustment failed", "Error cleared"),
            (16, "Priority", "Rule applied", "Rule released"),
            (32, "Priority", "Apply failed", "Error cleared"),
        ] {
            if (from ^ to) & bit != 0 {
                let action = if to & bit != 0 { on } else { off };
                self.record(module, name, pid, action);
            }
        }
    }

    pub fn monitor(&mut self, link: Option<&Link>) {
        if self.start.is_empty() {
            self.start = format!("[{}] Starting Collect Logs...", now());
        }
        if self.ids.is_empty() {
            (self.ids, self.physical) = process::layout().unwrap_or_default();
        }
        self.status = link.and_then(Link::status);
        if let Some(bus) = link {
            for (tick, e) in bus.events(&mut self.cursor) {
                self.adjustment(tick, e);
            }
        }
        if let Ok(times) = process::times() {
            if let Some((sum, idle)) = self.last.replace(times) {
                let dt = times.0.saturating_sub(sum);
                if dt > 0 {
                    let busy = dt.saturating_sub(times.1.saturating_sub(idle));
                    self.history.push_back(100. * busy as f64 / dt as f64);
                    if self.history.len() > 60 {
                        self.history.pop_front();
                    }
                }
            }
        }
        let Some(value) = self.status else {
            self.modes.clear();
            return;
        };
        if value & (FAILED | WAIT_LASSO) != 0 {
            self.modes.clear();
            return;
        }
        let Some(rows) = link.and_then(Link::managed) else {
            return;
        };
        if rows.len() == self.modes.len()
            && rows
                .iter()
                .all(|&(pid, created, f)| self.modes.get(&(pid, created)).is_some_and(|a| a.0 == f))
        {
            return;
        }
        let mut old = std::mem::take(&mut self.modes);
        let mut lookup = None;
        for (pid, created, f) in rows {
            let id = (pid, created);
            let (prev, name) = old.remove(&id).unwrap_or_else(|| {
                let procs = lookup
                    .get_or_insert_with(|| process::snapshot(&mut self.buffer).unwrap_or_default());
                (
                    0,
                    procs
                        .iter()
                        .find(|p| key(p) == id)
                        .map(|p| p.name.clone())
                        .unwrap_or_else(|| format!("PID {pid}")),
                )
            });
            if prev != f {
                self.event(pid, &name, prev, f);
            }
            self.modes.insert(id, (f, name));
        }
        for ((pid, _), (f, name)) in old {
            self.event(pid, &name, f, 0);
        }
    }

    fn cpu_load(&mut self) -> u64 {
        // SYSTEM_PROCESSOR_PERFORMANCE_INFORMATION has idle, kernel and user times first.
        let mut counters = vec![[0u64; 6]; self.ids.len()];
        let mut bytes = 0;
        let result = unsafe {
            NtQuerySystemInformation(
                SystemProcessorPerformanceInformation,
                counters.as_mut_ptr().cast(),
                (counters.len() * 48) as u32,
                &mut bytes,
            )
        };
        if result < 0 || bytes as usize != counters.len() * 48 {
            return 0;
        }
        let mut sum = 0;
        self.cores = counters
            .iter()
            .zip(&self.perf)
            .map(|(p, q)| {
                let total = (p[1] + p[2]).saturating_sub(q[1] + q[2]);
                sum += total;
                (total.saturating_sub(p[0].saturating_sub(q[0])) * 100 / total.max(1)) as u8
            })
            .collect();
        self.perf = counters;
        sum
    }

    pub fn clear_window(&mut self) {
        self.previous = HashMap::new();

        self.perf.clear();
        self.cores.clear();
        self.buffer = Vec::new();
    }

    pub fn paused_sample(&mut self) {
        self.previous.clear();
        self.measure();
    }
    fn measure(&mut self) -> u64 {
        let dt = self.cpu_load();
        let mut mem = MEMORYSTATUSEX {
            dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
            ..Default::default()
        };
        unsafe {
            GlobalMemoryStatusEx(&mut mem);
        }
        self.ram = (
            mem.ullTotalPhys.saturating_sub(mem.ullAvailPhys),
            mem.ullTotalPhys,
        );
        dt
    }
    pub fn snapshot(&mut self) -> Result<Vec<Row>, String> {
        let dt = self.measure();
        let procs = process::snapshot(&mut self.buffer).map_err(|_| "프로세스 조회 실패")?;
        let mut next = HashMap::with_capacity(procs.len());
        let rows = procs
            .into_iter()
            .map(|p| {
                let id = key(&p);
                let cpu = self
                    .previous
                    .get(&id)
                    .filter(|_| dt != 0)
                    .map(|v| (p.time.saturating_sub(*v) * 1000 / dt).min(1000) as u32);
                next.insert(id, p.time);
                Row {
                    flags: self.modes.get(&id).map_or(0, |s| s.0),
                    cpu,
                    name: p.name.clone(),
                    process: Some(p),
                }
            })
            .collect();
        self.previous = next;
        Ok(rows)
    }

    pub fn batch(
        &self,
        changes: Vec<Choice>,
    ) -> Result<(Config, BTreeMap<String, Choice>), String> {
        let mut cfg = startup::read()?;
        for rule in changes {
            update(&mut cfg, &self.ids, Edit::Rule { rule })?;
        }
        startup::save(&cfg)?;
        let rules = cfg.profiles.clone();
        Ok((cfg, rules))
    }
    pub fn settings(
        &self,
        edit: Option<Edit>,
    ) -> Result<(Config, BTreeMap<String, Choice>), String> {
        if self.ids.is_empty() {
            return Err("논리 CPU를 확인할 수 없습니다.".into());
        }
        let mut cfg = startup::read()?;
        if let Some(edit) = edit {
            update(&mut cfg, &self.ids, edit)?;
            startup::save(&cfg)?;
        }
        cfg.rules(&self.ids)?;
        let rules = cfg.profiles.clone();
        Ok((cfg, rules))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn log_survives_closing_the_window() {
        let mut d = Dashboard::default();
        d.monitor(None);
        assert!(d.start.ends_with("Starting Collect Logs..."));
        d.adjustment(
            1,
            Adjustment {
                name: "worker.exe".into(),
                pid: 21,
                ..Default::default()
            },
        );
        d.clear_window();
        d.adjustment(
            5501,
            Adjustment {
                name: "worker.exe".into(),
                pid: 21,
                reason: 1,
                duration: 5500,
                ..Default::default()
            },
        );
        assert_eq!(d.totals["worker.exe"].elapsed, 5500);
        assert!(d.log[1].contains("Foreground"));
        for _ in 0..110 {
            d.event(21, "worker.exe", 0, 1);
        }
        assert_eq!(d.log.len(), 100);
        assert!(d.log.back().unwrap().contains("[CPU]"));
    }
    #[test]
    fn edit_without_rule_syntax() {
        let ids: Vec<_> = (256..268).collect();
        let mut c: Config = serde_json::from_str(include_str!("../settings.json")).unwrap();
        let initial = c.profiles.clone();
        let mut r = Choice {
            name: "App.exe".into(),
            sets: vec![2, 4],
            affinity: vec![2, 3, 4],
            priority: Some(crate::config::Priority::BelowNormal),
            excluded: true,
            ..Default::default()
        };
        update(&mut c, &ids, Edit::Rule { rule: r.clone() }).unwrap();
        r.name = "app.exe".into();
        assert_eq!(c.profiles["app.exe"], r);
        r.affinity = vec![1];
        assert!(update(&mut c, &ids, Edit::Rule { rule: r.clone() }).is_err());
        r.name = "x.exe\nother.exe".into();
        assert!(update(&mut c, &ids, Edit::Rule { rule: r }).is_err());
        update(
            &mut c,
            &ids,
            Edit::Rule {
                rule: Choice {
                    name: "APP.EXE".into(),
                    ..Default::default()
                },
            },
        )
        .unwrap();
        assert_eq!(c.profiles, initial);
        let rule = Choice {
            name: "priority.exe".into(),
            priority: Some(crate::config::Priority::Normal),
            ..Default::default()
        };
        update(&mut c, &ids, Edit::Rule { rule: rule.clone() }).unwrap();
        let saved = Config::parse(&serde_json::to_string(&c).unwrap()).unwrap();
        assert_eq!(saved.profiles["priority.exe"], rule);
        assert_eq!(saved.rules(&ids).unwrap().cpu.len(), 0);
        assert!(serde_json::from_str::<crate::config::Priority>(r#""Realtime""#).is_err());
    }
}
