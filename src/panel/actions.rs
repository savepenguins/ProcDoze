use super::*;
use crate::process::Process;
use std::process::Command;
use windows_sys::Win32::System::Threading::*;

impl Panel {
    pub(super) unsafe fn pick(&mut self, n: usize, show: bool, ctrl: bool, shift: bool) -> bool {
        let Some(&i) = self.visible.get(n) else {
            return false;
        };
        let id = self.items[i].id();
        let mut group = self.marked.clone();
        if !show && group.contains(&id) { /* preserve group on right-click */
        } else if shift || ctrl {
            if let Some(row) = self.current() {
                group.insert(row.id());
            }
            if shift {
                let at = SendMessageW(self.h(LIST), LB_GETCURSEL, 0, 0).max(0) as usize;
                for &i in self.visible.iter().take(at.max(n) + 1).skip(at.min(n)) {
                    group.insert(self.items[i].id());
                }
            } else if !group.insert(id.clone()) && group.len() > 1 {
                group.remove(&id);
                let Some(next) = self
                    .visible
                    .iter()
                    .position(|&k| group.contains(&self.items[k].id()))
                else {
                    return false;
                };
                if !self.select(next, show) {
                    return false;
                }
                self.marked = group;
                self.controls();
                return true;
            }
        } else {
            group.clear()
        }
        if !self.select(n, show) {
            return false;
        }
        self.marked = group;
        if self.marked.len() > 1 {
            self.controls();
        }
        true
    }
    pub(super) fn targets(&self) -> Vec<&Row> {
        if self.marked.len() < 2 {
            return self.current().into_iter().collect();
        }
        self.items
            .iter()
            .filter(|r| self.marked.contains(&r.id()))
            .collect()
    }
    pub(super) fn edits(&self) -> Vec<Choice> {
        let mut result = vec![self.draft.clone()];
        let old = self.active_choice();
        let d = &self.draft;
        for (name, _, _) in &self.marked {
            if name == &self.selected.0 {
                continue;
            }
            let mut v = self.rules.get(name).cloned().unwrap_or_default();
            v.name = name.clone();
            if old.sets != d.sets {
                v.sets = d.sets.clone()
            }
            if old.affinity != d.affinity {
                v.affinity = d.affinity.clone()
            }
            if old.priority != d.priority {
                v.priority = d.priority
            }
            if old.excluded != d.excluded {
                v.excluded = d.excluded
            }
            if old.tuning.boost != d.tuning.boost {
                v.tuning.boost = d.tuning.boost
            }
            if old.tuning.eco != d.tuning.eco {
                v.tuning.eco = d.tuning.eco
            }
            if old.tuning.io != d.tuning.io {
                v.tuning.io = d.tuning.io
            }
            result.push(v);
        }
        result
    }
    pub(super) unsafe fn live_editor(&mut self, kind: u32, m: &Dashboard) {
        let values = (|| {
            let h = self.current()?.process.as_ref()?.open(0).ok()?;
            let mut c = Choice {
                name: self.selected.0.clone(),
                ..Default::default()
            };
            if kind == SETS {
                let ids = h.sets().ok()?;
                c.sets = m
                    .ids
                    .iter()
                    .enumerate()
                    .filter_map(|(i, id)| ids.contains(id).then_some(i))
                    .collect();
            } else {
                let mask = h.affinity().ok()?;
                c.affinity = (0..m.ids.len())
                    .filter(|i| mask & (1usize << i) != 0)
                    .collect();
            }
            Some(c)
        })();
        self.edit(RULE);
        if let Some(c) = values {
            self.live = kind;
            self.live_ids = self
                .targets()
                .iter()
                .map(|r| (r.pid(), r.created()))
                .collect();
            self.draft = c;
            self.layout();
            self.controls();
        } else {
            self.message("현재 CPU 설정을 읽지 못했습니다.".into());
            self.resume_auto();
        }
    }
    pub(super) fn apply_now(&self, m: &mut Dashboard) -> Result<(), String> {
        let r = self.draft.cpu(&m.ids)?;
        if self.live == AFF && r.mask == 0 {
            return Err("CPU를 하나 이상 선택하세요.".into());
        }
        let mut failed = 0;
        for &(pid, created) in &self.live_ids {
            let Some(row) = self
                .items
                .iter()
                .find(|r| r.pid() == pid && r.created() == created)
            else {
                failed += 1;
                continue;
            };
            let Some(p) = &row.process else {
                failed += 1;
                continue;
            };
            let result = if self.live == SETS && r.sets.is_empty() {
                p.open(PROCESS_SET_LIMITED_INFORMATION)
                    .and_then(|h| h.clear_sets())
            } else {
                p.cpu_now(&r)
            };
            let msg = match result {
                Ok(()) => "Applied once".to_string(),
                Err(e) => {
                    failed += 1;
                    e.to_string()
                }
            };
            m.record(
                if self.live == AFF {
                    "Affinity"
                } else {
                    "CPU Sets"
                },
                &row.name,
                p.pid,
                &msg,
            );
        }
        if failed > 0 {
            return Err(format!("{failed} failed"));
        }
        Ok(())
    }
    pub(super) fn details(&self, m: &Dashboard) -> String {
        let Some(r) = self.current() else {
            return String::new();
        };
        let mut out = format!("{}\r\n", r.name);
        if let Some(p) = &r.process {
            let parent = self
                .items
                .iter()
                .find(|q| q.pid() == p.parent && q.created() <= p.created)
                .map_or("—", |r| config::basename(&r.name));
            let t = windows_time(p.created);
            out.push_str(&format!("PID   {}       Threads   {}       Started   {t}\r\nParent   {parent}  ({})\r\n{}\r\n\r\n",p.pid,p.threads,p.parent,p.path().unwrap_or_else(||"—".into())));
            if let Ok(h) = p.open(0) {
                let cpus = |numbers: Vec<usize>| {
                    if numbers.is_empty() {
                        "Default".into()
                    } else {
                        super::paint::cpus(&numbers)
                    }
                };
                let sets = h
                    .sets()
                    .ok()
                    .map(|v| {
                        cpus(
                            m.ids
                                .iter()
                                .enumerate()
                                .filter_map(|(i, n)| v.contains(n).then_some(i))
                                .collect(),
                        )
                    })
                    .unwrap_or_else(|| "—".into());
                let aff = h
                    .affinity()
                    .ok()
                    .map(|bits| {
                        cpus(
                            (0..m.ids.len())
                                .filter(|i| bits & (1usize << i) != 0)
                                .collect(),
                        )
                    })
                    .unwrap_or_else(|| "—".into());
                let boost = h
                    .boost_disabled()
                    .map_or("—", |b| if b { "Off" } else { "On" });
                let eco = h.eco().map_or("—", |v| match v {
                    Some(true) => "On",
                    Some(false) => "Off",
                    None => "System",
                });
                let io = h.io_hint().map_or("—", |i| match i {
                    0 => "Very low",
                    1 => "Low",
                    2 => "Normal",
                    3 => "High",
                    _ => "—",
                });
                out.push_str(&format!("CPU Sets   {sets}       Affinity   {aff}\r\nPriority Boost   {boost}       EcoQoS   {eco}       I/O   {io}\r\n"));
            }
        }
        let name = config::basename(&r.name);
        let (count, elapsed) = m.totals.get(name).map_or((0, 0), |s| {
            let now = unsafe { windows_sys::Win32::System::SystemInformation::GetTickCount64() };
            (
                s.count,
                s.elapsed
                    + s.active
                        .values()
                        .map(|t| now.saturating_sub(*t))
                        .sum::<u64>(),
            )
        });
        out.push_str(&format!(
            "\r\nProBalance    × {count}      {:.1} s\r\n",
            elapsed as f64 / 1000.
        ));
        for line in m.log.iter().filter(|s| s.contains(name)) {
            out.push_str(line);
            out.push_str("\r\n")
        }
        out
    }
}
fn windows_time(value: u64) -> String {
    let ft = FILETIME {
        dwLowDateTime: value as u32,
        dwHighDateTime: (value >> 32) as u32,
    };
    let mut local = FILETIME::default();
    let mut st = SYSTEMTIME::default();
    unsafe {
        windows_sys::Win32::Storage::FileSystem::FileTimeToLocalFileTime(&ft, &mut local);
        windows_sys::Win32::System::Time::FileTimeToSystemTime(&local, &mut st);
    }
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute, st.wSecond
    )
}
struct Window {
    pid: u32,
    h: HWND,
}
unsafe extern "system" fn find_window(hwnd: HWND, param: LPARAM) -> i32 {
    let w = &mut *(param as *mut Window);
    let mut pid = 0;
    GetWindowThreadProcessId(hwnd, &mut pid);
    if w.pid == pid && IsWindowVisible(hwnd) != 0 && GetWindow(hwnd, GW_OWNER).is_null() {
        w.h = hwnd;
        return 0;
    }
    1
}
pub(super) unsafe fn close_app(p: &Process, restart: bool) -> Result<(), String> {
    if p.pid == std::process::id() || p.session == 0 || p.name == "explorer.exe" {
        return Err("Protected".into());
    }
    let h = p.open(PROCESS_SYNCHRONIZE).map_err(|e| e.to_string())?;
    let path = p
        .path()
        .filter(|s| {
            std::path::Path::new(s)
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("exe"))
        })
        .ok_or("No executable")?;
    let mut w = Window {
        pid: p.pid,
        h: null_mut(),
    };
    EnumWindows(Some(find_window), &mut w as *mut Window as isize);
    if w.h.is_null() || PostMessageW(w.h, WM_CLOSE, 0, 0) == 0 {
        return Err("No application window".into());
    }
    if restart {
        std::thread::spawn(move || {
            if h.exited(15000) {
                let mut cmd = Command::new(&path);
                if let Some(parent) = std::path::Path::new(&path).parent() {
                    cmd.current_dir(parent);
                }
                let _ = cmd.spawn();
            }
        });
    }
    Ok(())
}
