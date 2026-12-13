use crate::{
    config::{Config, Priority, Rule, Rules, Tuning},
    process::{Handle, Process, Tuned},
};
use std::{collections::HashMap, io};
use windows_sys::Win32::System::Threading::*;

pub const POLL_MS: u64 = 1000;

#[derive(Default)]
struct Meter {
    over_ms: u64,
    lowered: Option<u64>,
}

#[derive(Debug, PartialEq)]
enum Action {
    Hold,
    Lower,
    Restore,
}

impl Meter {
    fn decide(
        &mut self,
        cfg: &Config,
        eligible: bool,
        total: f64,
        usage: f64,
        now: u64,
        elapsed: u64,
    ) -> Action {
        if let Some(start) = self.lowered {
            let age = now - start;
            if !eligible
                || (cfg.max_ms != 0 && age >= cfg.max_ms as u64)
                || (age >= cfg.min_ms as u64 && usage <= cfg.restore as f64)
            {
                return Action::Restore;
            }
        } else if eligible && total.ceil() >= cfg.total as f64 && usage >= cfg.per_process as f64 {
            // The first qualifying sample represents one poll, even after a late wake-up.
            self.over_ms += if self.over_ms == 0 {
                elapsed.min(POLL_MS)
            } else {
                elapsed
            };
            if self.over_ms >= cfg.delay_ms as u64 {
                return Action::Lower;
            }
        } else {
            self.over_ms = 0;
        }
        Action::Hold
    }
}

struct Assignment {
    handle: Handle,
    rule: Rule,
    old: Rule,
}
impl Drop for Assignment {
    fn drop(&mut self) {
        let _ = self.handle.undo(&self.rule, &self.old);
    }
}

struct FixedPriority {
    handle: Handle,
    priority: Priority,
    old: u32,
}
impl Drop for FixedPriority {
    fn drop(&mut self) {
        if self.old != self.priority as u32 && self.handle.priority() == self.priority as u32 {
            let _ = self.handle.priority_to(self.old);
        }
    }
}

struct Lowered {
    handle: Handle,
    restore_boost: bool,
}
impl Lowered {
    fn restore(&mut self) -> io::Result<()> {
        // The class and dynamic boost are independent. Undo only our own changes.
        let class = if self.handle.priority() == BELOW_NORMAL_PRIORITY_CLASS {
            self.handle.priority_to(NORMAL_PRIORITY_CLASS)
        } else {
            Ok(())
        };
        if self.restore_boost {
            self.handle.disable_boost(false)?;
            self.restore_boost = false;
        }
        class
    }
}

#[derive(Default)]
struct State {
    time: u64,
    meter: Meter,
    lowered: Option<Lowered>,
    assignment: Option<Assignment>,
    retry_at: u64,
    priority: Option<FixedPriority>,
    priority_retry: u64,
    tuning: Option<Tuned>,
    tune_retry: u64,
    path: Option<String>,
    adjusted_name: Option<String>,
}

impl Drop for State {
    fn drop(&mut self) {
        if let Some(h) = &mut self.lowered {
            let _ = h.restore();
        }
    }
}

impl State {
    fn prioritize(&mut self, p: &Process, target: Option<Priority>, now: u64) -> io::Result<()> {
        let Some(priority) = target else {
            self.priority = None;
            self.priority_retry = 0;
            return Ok(());
        };
        if self
            .priority
            .as_ref()
            .is_some_and(|a| a.priority == priority)
        {
            return Ok(());
        }
        self.priority = None;
        if now < self.priority_retry {
            return Err(io::Error::other("재시도 대기"));
        }
        self.priority_retry = now + 15000;
        let (handle, old) = p.set_priority(priority)?;
        self.priority = Some(FixedPriority {
            handle,
            priority,
            old,
        });
        self.priority_retry = 0;
        Ok(())
    }

    fn tune(&mut self, p: &Process, target: Option<&Tuning>, now: u64) -> io::Result<()> {
        let target = target.filter(|v| **v != Tuning::default());
        if self.tuning.as_ref().map(|v| &v.target) == target {
            return Ok(());
        }
        self.tuning = None;
        if let Some(t) = target {
            if now < self.tune_retry {
                return Err(io::Error::other("재시도 대기"));
            }
            self.tune_retry = now + 15000;
            self.tuning = Some(Tuned::apply(p, t)?);
        }
        self.tune_retry = 0;
        Ok(())
    }
    // Check only assigned handles. Never fight an external owner.
    fn verify(&self) -> io::Result<bool> {
        if let Some(a) = &self.assignment {
            if !a.handle.matches(&a.rule)? {
                return Ok(false);
            }
        }
        if let Some(a) = &self.priority {
            let current = a.handle.priority();
            if current == 0 {
                return Err(io::Error::last_os_error());
            }
            if current != a.priority as u32 {
                return Ok(false);
            }
        }
        if let Some(a) = &self.tuning {
            if !a.matches()? {
                return Ok(false);
            }
        }
        Ok(true)
    }
    fn assign(&mut self, p: &Process, rule: Option<&Rule>, now: u64) -> io::Result<()> {
        if self.assignment.as_ref().map(|a| &a.rule) == rule {
            return Ok(());
        }
        self.assignment = None;
        let Some(rule) = rule else { return Ok(()) };
        if now < self.retry_at {
            return Err(io::Error::other("재시도 대기"));
        }
        self.retry_at = now + 15000;
        let access = if rule.mask == 0 {
            PROCESS_SET_LIMITED_INFORMATION
        } else {
            PROCESS_SET_INFORMATION | PROCESS_SET_LIMITED_INFORMATION
        };
        let handle = p.open(access)?;
        let old = handle.apply(rule)?;
        self.assignment = Some(Assignment {
            handle,
            rule: rule.clone(),
            old,
        });
        self.retry_at = 0;
        Ok(())
    }

    fn act(&mut self, action: Action, p: &Process, now: u64) -> io::Result<()> {
        match action {
            Action::Lower => {
                self.meter.over_ms = 0;
                let h = p.open(PROCESS_SET_INFORMATION)?;
                if h.priority() == NORMAL_PRIORITY_CLASS {
                    let restore_boost = !h.boost_disabled()?;
                    h.priority_to(BELOW_NORMAL_PRIORITY_CLASS)?;
                    self.meter.lowered = Some(now);
                    let lowered = self.lowered.insert(Lowered {
                        handle: h,
                        restore_boost: false,
                    });
                    if restore_boost {
                        lowered.handle.disable_boost(true)?;
                        lowered.restore_boost = true;
                    }
                }
            }
            Action::Restore => {
                if let Some(h) = &mut self.lowered {
                    h.restore()?;
                }
                self.lowered = None;
                self.meter = Meter::default();
            }
            Action::Hold => {}
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Default)]
pub struct Adjustment {
    pub pid: u32,
    pub name: String,
    pub usage: u32,
    pub total: u32,
    pub duration: u64,
    pub reason: u32,
}
pub const TUNED: u32 = 64;
pub const TUNE_FAILED: u32 = 128;
pub const DIFFERENT: u32 = 256;
pub const UNREADABLE: u32 = 512;
pub const MANAGED: u32 = 1 | 2 | 16 | TUNED;
pub const ERRORS: u32 = 4 | 8 | 32 | TUNE_FAILED;
#[derive(Default, Debug)]
pub struct Stats {
    pub events: Vec<Adjustment>,
    pub applied: u32,
    pub reduced: u32,
    pub errors: u32,
    pub foreground: bool,
    // Read-only dashboard snapshot. The UI never infers ownership from a priority class.
    pub managed: Vec<(u32, u64, u32)>,
}

#[derive(Default)]
pub struct Engine {
    states: HashMap<(u32, u64), State>,
    prev: Option<(u64, u64, u64)>,
}

const PROTECTED: &[&str] = &[
    "procdoze.exe",
    "csrss.exe",
    "dwm.exe",
    "audiodg.exe",
    "winlogon.exe",
    "wininit.exe",
    "lsass.exe",
    "services.exe",
    "smss.exe",
    "logonui.exe",
    "runtimebroker.exe",
    "taskhost.exe",
    "fontdrvhost.exe",
    "sihost.exe",
    "msmpeng.exe",
    "wmiprvse.exe",
    "wudfhost.exe",
    "svchost.exe",
    "taskeng.exe",
    "conhost.exe",
    "explorer.exe",
    "devenv.exe",
    "vcpkgsrv.exe",
    "vmware-vmx.exe",
];

impl Engine {
    pub fn finish(&mut self, now: u64, reason: u32) -> Vec<Adjustment> {
        self.states
            .iter()
            .filter_map(|(&(pid, _), s)| {
                let start = s.meter.lowered?;
                Some(Adjustment {
                    pid,
                    name: s.adjusted_name.clone()?,
                    duration: now.saturating_sub(start),
                    reason,
                    ..Default::default()
                })
            })
            .collect()
    }
    pub fn step(
        &mut self,
        cfg: &Config,
        rules: &Rules,
        list: &[Process],
        foreground: u32,
        times: (u64, u64),
        now: u64,
    ) -> Stats {
        let (sum, idle) = times;
        let (old, old_idle, last) = self
            .prev
            .replace((sum, idle, now))
            .unwrap_or((sum, idle, now));
        let dt = sum.saturating_sub(old);
        let elapsed = now.saturating_sub(last);
        let percent = |ticks: u64| 100.0 * ticks as f64 / dt.max(1) as f64;
        let total = percent(dt.saturating_sub(idle.saturating_sub(old_idle)));
        let session = list
            .iter()
            .find(|p| p.pid == foreground)
            .map_or(0, |p| p.session);
        let mut stats = Stats {
            foreground: session != 0,
            ..Stats::default()
        };
        let mut current = HashMap::with_capacity(list.len());
        for p in list {
            let key = (p.pid, p.created);
            let previous = self.states.remove(&key);
            let first = previous.is_none();
            let mut state = previous.unwrap_or_default();
            let name = rules.key(cfg, p, &mut state.path);
            let profile = cfg.profiles.get(name);
            let rule = rules.cpu.get(name);
            let rule_error = state.assign(p, rule, now).is_err();
            if rule_error {
                stats.errors += 1;
            }
            let target = profile.and_then(|r| r.priority);
            let usage = percent(p.time.saturating_sub(state.time));
            state.time = p.time;
            let eligible = cfg.balance
                && target.is_none()
                && state.priority.is_none()
                && !first
                && dt > 0
                && elapsed <= 3500
                && session != 0
                && (p.session == session || (p.session == 0 && p.name == "searchindexer.exe"))
                && p.pid != foreground
                && p.parent != foreground
                && !PROTECTED.contains(&p.name.as_str())
                && !profile.is_some_and(|r| r.excluded || r.tuning.boost.is_some())
                && !state
                    .tuning
                    .as_ref()
                    .is_some_and(|t| t.target.boost.is_some());
            let action = state
                .meter
                .decide(cfg, eligible, total, usage, now, elapsed);
            let start = state.meter.lowered;
            let balance_error = state.act(action, p, now).is_err();
            if start != state.meter.lowered {
                let duration = start.map_or(0, |t| now - t);
                state.adjusted_name = if start.is_none() {
                    Some(p.name.clone())
                } else {
                    None
                };
                let reason = if start.is_none() {
                    0
                } else if p.pid == foreground || p.parent == foreground {
                    1
                } else if session == 0 {
                    2
                } else if !eligible {
                    3
                } else if cfg.max_ms != 0 && duration >= cfg.max_ms as u64 {
                    4
                } else {
                    5
                };
                stats.events.push(Adjustment {
                    pid: p.pid,
                    name: p.name.clone(),
                    usage: (usage * 10.).round() as u32,
                    total: (total * 10.).round() as u32,
                    duration,
                    reason,
                });
            }
            if balance_error {
                stats.errors += 1;
            }
            // Release any AutoDoze adjustment before capturing the original class.
            let priority_error = !balance_error && state.prioritize(p, target, now).is_err();
            stats.errors += priority_error as u32;
            let tune_error =
                !balance_error && state.tune(p, profile.map(|c| &c.tuning), now).is_err();
            stats.errors += tune_error as u32;
            let check = match state.verify() {
                Ok(true) => 0,
                Ok(false) => DIFFERENT,
                Err(_) => UNREADABLE,
            };
            stats.applied +=
                ((state.assignment.is_some() || state.priority.is_some() || state.tuning.is_some())
                    && check == 0) as u32;
            stats.reduced += state.lowered.is_some() as u32;
            let flags = state.assignment.is_some() as u32
                | ((state.lowered.is_some() as u32) << 1)
                | ((rule_error as u32) << 2)
                | ((balance_error as u32) << 3)
                | ((state.priority.is_some() as u32) << 4)
                | ((priority_error as u32) << 5)
                | if state.tuning.is_some() { TUNED } else { 0 }
                | if tune_error { TUNE_FAILED } else { 0 }
                | check;
            if flags != 0 {
                stats.managed.push((p.pid, p.created, flags));
            }
            current.insert(key, state);
        }
        stats.events.extend(self.finish(now, 6));
        self.states = current;
        stats
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Action::*;
    #[test]
    fn thresholds_and_restore() {
        let mut cfg: Config = crate::config::fixture();
        let mut m = Meter::default();
        assert_eq!(m.decide(&cfg, true, 9., 8., 500, 500), Hold);
        assert_eq!(m.decide(&cfg, true, 10., 7., 1000, 500), Hold);
        assert_eq!(m.decide(&cfg, true, 10., 6., 1200, 200), Hold);
        assert_eq!(m.decide(&cfg, true, 10., 7., 2000, 800), Hold);
        assert_eq!(m.decide(&cfg, true, 10., 7., 2100, 100), Lower);
        m.lowered = Some(2100);
        assert_eq!(m.decide(&cfg, true, 10., 0., 6299, 1000), Hold);
        assert_eq!(m.decide(&cfg, true, 10., 3.01, 6300, 1), Hold);
        assert_eq!(m.decide(&cfg, true, 10., 3., 6300, 1), Restore);
        assert_eq!(m.decide(&cfg, true, 10., 2.9, 6300, 1), Restore);
        assert_eq!(m.decide(&cfg, false, 90., 80., 2200, 100), Restore);
        cfg.max_ms = 5000;
        assert_eq!(m.decide(&cfg, true, 90., 80., 7100, 1000), Restore);
    }

    #[test]
    fn only_system_load_is_rounded_up() {
        let c: Config = crate::config::fixture();
        let mut m = Meter::default();
        assert_eq!(m.decide(&c, true, 9., 8., 1000, 1000), Hold);
        assert_eq!(m.decide(&c, true, 9.2, 6.99, 2000, 1000), Hold);
        assert_eq!(m.decide(&c, true, 9.2, 7., 3000, 1000), Lower);
    }

    #[test]
    fn a_delayed_first_poll_does_not_supply_multiple_samples() {
        let mut c: Config = crate::config::fixture();
        c.delay_ms = 2000;
        let mut m = Meter::default();
        assert_eq!(m.decide(&c, true, 20., 10., 2300, 2300), Hold);
        assert_eq!(m.decide(&c, true, 20., 10., 3300, 1000), Lower);
    }

    #[test]
    fn service_exception_still_requires_focus_and_honors_exclusions() {
        let mut cfg: Config = crate::config::fixture();
        cfg.delay_ms = 3000; // Observe eligibility without opening any process.
        let row = |pid, session, name: &str| Process {
            pid,
            session,
            name: name.into(),
            parent: 1,
            created: 123,
            time: 0,
            working_set: 0,
            base: 8,
            threads: 1,
        };
        let mut list = [
            row(10, 1, "active.exe"),
            row(20, 0, "searchindexer.exe"),
            row(30, 0, "other.exe"),
            row(40, 2, "searchindexer.exe"),
        ];
        let mut engine = Engine::default();
        let mut step = |cfg: &Config, focus, tick: u64| {
            for p in &mut list {
                p.time += 80;
            }
            engine.step(
                cfg,
                &Rules::default(),
                &list,
                focus,
                (tick * 1000, tick * 500),
                tick * 1000,
            );
            [10, 20, 30, 40].map(|pid| engine.states[&(pid, 123)].meter.over_ms)
        };
        assert_eq!(step(&cfg, 10, 1), [0; 4]);
        assert_eq!(step(&cfg, 10, 2), [0, 1000, 0, 0]);
        assert_eq!(step(&cfg, 0, 3), [0; 4]);
        cfg.profiles
            .entry("searchindexer.exe".into())
            .or_default()
            .excluded = true;
        assert_eq!(step(&cfg, 10, 4), [0; 4]);
    }
}
