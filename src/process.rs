use crate::config::{Priority, Rule, Tuning};
use std::{io, mem::size_of, ptr::null_mut};
use windows_sys::{
    Wdk::System::SystemInformation::{NtQuerySystemInformation, SystemProcessInformation},
    Win32::{
        Foundation::*,
        System::{SystemInformation::*, Threading::*},
    },
};

fn check(ok: i32) -> io::Result<()> {
    if ok != 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

// CPU Set IDs are not logical processor numbers. This build targets one x64 group.
pub fn topology() -> io::Result<Vec<u32>> {
    layout().map(|v| v.0)
}
pub fn layout() -> io::Result<(Vec<u32>, Vec<u8>)> {
    unsafe {
        let mut len = 0;
        GetSystemCpuSetInformation(null_mut(), 0, &mut len, null_mut(), 0);
        let mut data = vec![0u64; (len as usize).div_ceil(8)];
        check(GetSystemCpuSetInformation(
            data.as_mut_ptr().cast(),
            len,
            &mut len,
            null_mut(),
            0,
        ))?;
        let mut ids = vec![];
        let mut offset = 0;
        while offset + size_of::<SYSTEM_CPU_SET_INFORMATION>() <= len as usize {
            let item = data
                .as_ptr()
                .byte_add(offset)
                .cast::<SYSTEM_CPU_SET_INFORMATION>()
                .read_unaligned();
            if (item.Size as usize) < size_of::<SYSTEM_CPU_SET_INFORMATION>() {
                break;
            }
            offset += item.Size as usize;
            if item.Type == CpuSetInformation {
                let cpu = item.Anonymous.CpuSet;
                if cpu.Group != 0 || cpu.LogicalProcessorIndex >= 64 {
                    return Err(io::Error::other("CPU 그룹 1개만 지원합니다."));
                }
                ids.push((cpu.LogicalProcessorIndex, cpu.Id, cpu.CoreIndex));
            }
        }
        ids.sort_unstable();
        if ids.is_empty() || ids.iter().enumerate().any(|(i, x)| i != x.0 as usize) {
            return Err(io::Error::other("CPU 번호 확인 실패"));
        }
        Ok(ids.into_iter().map(|x| (x.1, x.2)).unzip())
    }
}

fn ticks(t: FILETIME) -> u64 {
    (t.dwHighDateTime as u64) << 32 | t.dwLowDateTime as u64
}

pub fn times() -> io::Result<(u64, u64)> {
    unsafe {
        let mut t = [FILETIME::default(); 3];
        check(GetSystemTimes(&mut t[0], &mut t[1], &mut t[2]))?;
        Ok((ticks(t[1]) + ticks(t[2]), ticks(t[0])))
    }
}

#[derive(Debug)]
pub struct Process {
    pub pid: u32,
    pub parent: u32,
    pub session: u32,
    pub created: u64,
    pub time: u64,
    pub name: String,
    pub working_set: usize,
    pub base: i32,
    pub threads: u32,
}

// Fixed prefix of SYSTEM_PROCESS_INFORMATION on Windows 11 x64.
// A single snapshot avoids opening hundreds of process handles every second.
#[repr(C)]
struct Header {
    next: u32,
    threads: u32,
    reserved: [u64; 3],
    created: u64,
    user: u64,
    kernel: u64,
    name: UNICODE_STRING,
    base: i32,
    pid: usize,
    parent: usize,
    handles: u32,
    session: u32,
    reserved2: [u64; 5],
    working_set: usize,
}

pub fn snapshot(data: &mut Vec<u64>) -> io::Result<Vec<Process>> {
    let mut len = 0;
    loop {
        let status = unsafe {
            NtQuerySystemInformation(
                SystemProcessInformation,
                data.as_mut_ptr().cast(),
                (data.len() * 8) as u32,
                &mut len,
            )
        };
        if status == STATUS_INFO_LENGTH_MISMATCH {
            data.resize(len as usize / 8 + 16384, 0);
        } else if status < 0 {
            return Err(io::Error::other(format!("NTSTATUS {status:x}")));
        } else {
            break;
        }
    }
    let start = data.as_ptr() as usize;
    let end = start + len as usize;
    let mut offset = 0;
    let mut list = Vec::with_capacity(384);
    while offset + size_of::<Header>() <= len as usize {
        let p = unsafe {
            data.as_ptr()
                .byte_add(offset)
                .cast::<Header>()
                .read_unaligned()
        };
        let s = p.name.Buffer as usize;
        if p.pid > 4
            && s >= start
            && s.saturating_add(p.name.Length as usize) <= end
            && s.is_multiple_of(2)
        {
            let name =
                unsafe { std::slice::from_raw_parts(p.name.Buffer, p.name.Length as usize / 2) };
            list.push(Process {
                pid: p.pid as u32,
                parent: p.parent as u32,
                session: p.session,
                created: p.created,
                time: p.user + p.kernel,
                working_set: p.working_set,
                base: p.base,
                threads: p.threads,
                name: String::from_utf16_lossy(name).to_lowercase(),
            });
        }
        if p.next == 0 {
            break;
        }
        offset += p.next as usize;
    }
    Ok(list)
}

pub struct Handle(HANDLE);

pub fn identity(pid: u32) -> Option<(u64, String)> {
    unsafe {
        let raw = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if raw.is_null() {
            return None;
        }
        let h = Handle(raw);
        let [mut start, mut end, mut kernel, mut user] = [FILETIME::default(); 4];
        check(GetProcessTimes(
            h.0,
            &mut start,
            &mut end,
            &mut kernel,
            &mut user,
        ))
        .ok()?;
        let mut path = h.image_path()?;
        path.pop();
        Some((ticks(start), String::from_utf16(&path).ok()?))
    }
}
// An owned process handle is valid across threads. Drop closes it exactly once.
unsafe impl Send for Handle {}
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}

impl Process {
    pub fn path(&self) -> Option<String> {
        let s = self.open(0).ok()?.image_path()?;
        Some(String::from_utf16_lossy(&s[..s.len() - 1]))
    }
    pub fn cpu_now(&self, rule: &Rule) -> io::Result<()> {
        let h = self.open(if rule.mask != 0 {
            PROCESS_SET_INFORMATION | PROCESS_SET_LIMITED_INFORMATION
        } else {
            PROCESS_SET_LIMITED_INFORMATION
        })?;
        h.apply(rule).map(|_| ())
    }
    pub fn set_priority(&self, priority: Priority) -> io::Result<(Handle, u32)> {
        let h = self.open(PROCESS_SET_INFORMATION)?;
        let old = h.priority();
        if old == 0 {
            return Err(io::Error::last_os_error());
        }
        if old != priority as u32 {
            h.priority_to(priority as u32)?;
            if h.priority() != priority as u32 {
                return Err(io::Error::other("우선순위 확인 실패"));
            }
        }
        Ok((h, old))
    }
    pub fn open(&self, access: u32) -> io::Result<Handle> {
        unsafe {
            let raw = OpenProcess(access | PROCESS_QUERY_LIMITED_INFORMATION, 0, self.pid);
            if raw.is_null() {
                return Err(io::Error::last_os_error());
            }
            let h = Handle(raw);
            let mut t = [FILETIME::default(); 4];
            check(GetProcessTimes(
                raw, &mut t[0], &mut t[1], &mut t[2], &mut t[3],
            ))?;
            if ticks(t[0]) != self.created {
                return Err(io::Error::other("PID 재사용"));
            }
            Ok(h)
        }
    }
}

impl Handle {
    pub fn exited(&self, timeout: u32) -> bool {
        unsafe { WaitForSingleObject(self.0, timeout) == WAIT_OBJECT_0 }
    }
    pub fn clear_sets(&self) -> io::Result<()> {
        self.write_sets(&[])?;
        if !self.sets()?.is_empty() {
            return Err(io::Error::other("CPU Sets"));
        }
        Ok(())
    }
    pub fn image_path(&self) -> Option<Vec<u16>> {
        let mut path = vec![0u16; 1024];
        let mut len = path.len() as u32;
        if unsafe { QueryFullProcessImageNameW(self.0, 0, path.as_mut_ptr(), &mut len) } == 0 {
            return None;
        }
        path.truncate(len as usize + 1);
        Some(path)
    }
    pub fn priority(&self) -> u32 {
        unsafe { GetPriorityClass(self.0) }
    }
    pub fn priority_to(&self, value: u32) -> io::Result<()> {
        check(unsafe { SetPriorityClass(self.0, value) })
    }
    pub fn boost_disabled(&self) -> io::Result<bool> {
        let mut disabled = 0;
        check(unsafe { GetProcessPriorityBoost(self.0, &mut disabled) })?;
        Ok(disabled != 0)
    }
    pub fn disable_boost(&self, disabled: bool) -> io::Result<()> {
        check(unsafe { SetProcessPriorityBoost(self.0, disabled.into()) })
    }
    pub fn sets(&self) -> io::Result<Vec<u32>> {
        let mut ids = vec![0; 64];
        let mut n = 0;
        check(unsafe { GetProcessDefaultCpuSets(self.0, ids.as_mut_ptr(), 64, &mut n) })?;
        ids.truncate(n as usize);
        ids.sort_unstable();
        Ok(ids)
    }
    pub fn affinity(&self) -> io::Result<usize> {
        let mut mask = 0;
        check(unsafe { GetProcessAffinityMask(self.0, &mut mask, &mut 0) })?;
        Ok(mask)
    }
    fn write_sets(&self, ids: &[u32]) -> io::Result<()> {
        let ptr = if ids.is_empty() {
            std::ptr::null()
        } else {
            ids.as_ptr()
        };
        check(unsafe { SetProcessDefaultCpuSets(self.0, ptr, ids.len() as u32) })
    }
    fn write_mask(&self, mask: usize) -> io::Result<()> {
        check(unsafe { SetProcessAffinityMask(self.0, mask) })
    }
    pub fn matches(&self, r: &Rule) -> io::Result<bool> {
        Ok((r.mask == 0 || self.affinity()? == r.mask)
            && (r.sets.is_empty() || self.sets()? == r.sets))
    }
    pub fn apply(&self, rule: &Rule) -> io::Result<Rule> {
        let mut old = Rule::default();
        if !rule.sets.is_empty() {
            old.sets = self.sets()?;
        }
        if rule.mask != 0 {
            old.mask = self.affinity()?;
            self.write_mask(rule.mask)?;
        }
        let result = (|| {
            if !rule.sets.is_empty() {
                self.write_sets(&rule.sets)?;
            }
            if (rule.mask != 0 && self.affinity()? != rule.mask)
                || (!rule.sets.is_empty() && self.sets()? != rule.sets)
            {
                return Err(io::Error::other("CPU 규칙 확인 실패"));
            }
            Ok(())
        })();
        if let Err(e) = result {
            let _ = self.undo(rule, &old);
            return Err(e);
        }
        Ok(old)
    }
    pub fn undo(&self, rule: &Rule, old: &Rule) -> io::Result<()> {
        // Leave changes made by another controller or by the application alone.
        if !rule.sets.is_empty() && self.sets()? == rule.sets {
            self.write_sets(&old.sets)?;
        }
        if rule.mask != 0 && self.affinity()? == rule.mask {
            self.write_mask(old.mask)?;
        }
        Ok(())
    }
}

// Power-throttling overrides are tri-state. Restore system-managed policy too.
#[link(name = "ntdll")]
extern "system" {
    fn NtQueryInformationProcess(
        h: HANDLE,
        class: i32,
        out: *mut u32,
        len: u32,
        used: *mut u32,
    ) -> i32;
    fn NtSetInformationProcess(h: HANDLE, class: i32, value: *const u32, len: u32) -> i32;
}
impl Handle {
    fn power(&self) -> io::Result<PROCESS_POWER_THROTTLING_STATE> {
        let mut t = PROCESS_POWER_THROTTLING_STATE {
            Version: 1,
            ..Default::default()
        };
        check(unsafe {
            GetProcessInformation(
                self.0,
                ProcessPowerThrottling,
                (&mut t as *mut PROCESS_POWER_THROTTLING_STATE).cast(),
                size_of::<PROCESS_POWER_THROTTLING_STATE>() as _,
            )
        })?;
        Ok(t)
    }
    pub fn eco(&self) -> io::Result<Option<bool>> {
        let t = self.power()?;
        Ok((t.ControlMask & 1 != 0).then_some(t.StateMask & 1 != 0))
    }
    fn set_eco(&self, mode: Option<bool>) -> io::Result<()> {
        let mut t = self.power()?;
        t.ControlMask = (t.ControlMask & !1) | u32::from(mode.is_some());
        t.StateMask = (t.StateMask & !1) | u32::from(mode == Some(true));
        check(unsafe {
            SetProcessInformation(
                self.0,
                ProcessPowerThrottling,
                (&t as *const PROCESS_POWER_THROTTLING_STATE).cast(),
                size_of::<PROCESS_POWER_THROTTLING_STATE>() as _,
            )
        })
    }
    pub fn io_hint(&self) -> io::Result<u32> {
        let mut hint = 0;
        let status = unsafe { NtQueryInformationProcess(self.0, 33, &mut hint, 4, null_mut()) };
        if status < 0 {
            return Err(io::Error::other(format!("I/O {status:x}")));
        }
        Ok(hint)
    }
    fn set_io(&self, hint: u32) -> io::Result<()> {
        let status = unsafe { NtSetInformationProcess(self.0, 33, &hint, 4) };
        if status < 0 {
            return Err(io::Error::other(format!("I/O {status:x}")));
        }
        Ok(())
    }
}
pub struct Tuned {
    handle: Handle,
    pub target: Tuning,
    old: Tuning,
}
impl Tuned {
    pub fn apply(p: &Process, t: &Tuning) -> io::Result<Self> {
        let h = p.open(PROCESS_SET_INFORMATION)?;
        let old = Tuning {
            boost: t
                .boost
                .map(|_| h.boost_disabled().map(|b| !b))
                .transpose()?,
            eco: if t.eco.is_some() { h.eco()? } else { None },
            io: t.io.map(|_| h.io_hint()).transpose()?,
        };
        let applied = Self {
            handle: h,
            target: t.clone(),
            old,
        };
        let h = &applied.handle;
        if let Some(b) = t.boost {
            h.disable_boost(!b)?
        }
        if let Some(b) = t.eco {
            h.set_eco(Some(b))?
        }
        if let Some(io) = t.io {
            h.set_io(io)?
        }
        if !applied.matches()? {
            return Err(io::Error::other("추가 정책 확인 실패"));
        }
        Ok(applied)
    }
    pub fn matches(&self) -> io::Result<bool> {
        let t = &self.target;
        let h = &self.handle;
        if let Some(b) = t.boost {
            if h.boost_disabled()? == b {
                return Ok(false);
            }
        }
        if let Some(b) = t.eco {
            if h.eco()? != Some(b) {
                return Ok(false);
            }
        }
        if let Some(io) = t.io {
            if h.io_hint()? != io {
                return Ok(false);
            }
        }
        Ok(true)
    }
}
impl Drop for Tuned {
    fn drop(&mut self) {
        let h = &self.handle;
        let t = &self.target;
        if let Some(b) = self.old.boost {
            if h.boost_disabled().ok().map(|b| !b) == t.boost {
                let _ = h.disable_boost(!b);
            }
        }
        if t.eco.is_some() && h.eco().ok() == Some(t.eco) {
            let _ = h.set_eco(self.old.eco);
        }
        if let Some(io) = self.old.io {
            if h.io_hint().ok() == t.io {
                let _ = h.set_io(io);
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{config::Config, engine::Engine};
    use std::{
        os::windows::process::CommandExt,
        process::{Command, Stdio},
    };

    #[test]
    fn live_windows_round_trip() {
        if std::env::var_os("PROCDOZE_CHILD").is_some() {
            std::thread::sleep(std::time::Duration::from_secs(5));
            return;
        }
        let mut child = Command::new(std::env::current_exe().unwrap())
            .env("PROCDOZE_CHILD", "1")
            .arg("live_windows_round_trip")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(0x08000000 | NORMAL_PRIORITY_CLASS)
            .spawn()
            .unwrap();
        let ids = topology().unwrap();
        let mut list = snapshot(&mut vec![]).unwrap();
        list.retain(|p| p.pid == child.id() || p.pid == std::process::id());
        assert_eq!(list.len(), 2);
        let child_index = list.iter().position(|p| p.pid == child.id()).unwrap();
        let p = &list[child_index];
        assert!(p.name.starts_with("procdoze"));
        assert_eq!(p.parent, std::process::id());
        let h = p.open(PROCESS_SET_INFORMATION).unwrap();
        h.disable_boost(false).unwrap();
        let before = (h.sets().unwrap(), h.affinity().unwrap(), h.priority());
        assert_eq!(before.2, NORMAL_PRIORITY_CLASS);
        let mut cfg: Config = crate::config::fixture();
        if ids.len() < 2 {
            let _ = child.kill();
            let _ = child.wait();
            return;
        }
        {
            let tuned = Tuned::apply(
                p,
                &Tuning {
                    boost: Some(false),
                    eco: Some(true),
                    io: Some(1),
                },
            )
            .unwrap();
            assert!(tuned.matches().unwrap());
        }
        assert!(!h.boost_disabled().unwrap());
        let soft = p.open(PROCESS_SET_LIMITED_INFORMATION).unwrap();
        let rule = Rule {
            sets: ids[0..2].to_vec(),
            mask: 0,
        };
        let saved = soft.apply(&rule).unwrap();
        assert_eq!(h.sets().unwrap(), ids[0..2]);
        assert_eq!(h.affinity().unwrap(), before.1);
        soft.undo(&rule, &saved).unwrap();
        assert_eq!(h.sets().unwrap(), before.0);
        cfg.profiles.get_mut("sample.exe").unwrap().affinity = vec![0, 1];
        let rules = cfg.rules(&ids).unwrap();
        list[child_index].name = "sample.exe".into();
        let mut engine = Engine::default();
        let fg = std::process::id();
        let sample = |eng: &mut Engine, rows: &[Process], focus: u32, i: u64| {
            eng.step(&cfg, &rules, rows, focus, (1000 * i, 500 * i), i * 1000)
        };
        assert_eq!(sample(&mut engine, &list, fg, 1).applied, 1);
        assert_eq!(h.sets().unwrap(), ids[0..2]);
        assert_eq!(h.affinity().unwrap(), 3);
        list[child_index].time += 100;
        assert_eq!(sample(&mut engine, &list, fg, 2).reduced, 0); // child of foreground
        list[child_index].parent = 0;
        list[child_index].time += 100;
        assert_eq!(sample(&mut engine, &list, fg, 3).reduced, 1);
        assert_eq!(h.priority(), BELOW_NORMAL_PRIORITY_CLASS);
        assert!(h.boost_disabled().unwrap());
        assert_eq!(sample(&mut engine, &list, child.id(), 4).reduced, 0);
        assert_eq!(h.priority(), NORMAL_PRIORITY_CLASS);
        assert!(!h.boost_disabled().unwrap());
        h.disable_boost(true).unwrap();
        list[child_index].time += 100;
        assert_eq!(sample(&mut engine, &list, fg, 5).reduced, 1);
        assert_eq!(sample(&mut engine, &list, 0, 6).reduced, 0);
        assert!(h.boost_disabled().unwrap());
        h.disable_boost(false).unwrap();
        list[child_index].time += 100;
        assert_eq!(sample(&mut engine, &list, fg, 7).reduced, 1);
        h.priority_to(IDLE_PRIORITY_CLASS).unwrap();
        assert_eq!(sample(&mut engine, &list, child.id(), 8).reduced, 0);
        assert_eq!(h.priority(), IDLE_PRIORITY_CLASS);
        assert!(!h.boost_disabled().unwrap());
        h.priority_to(NORMAL_PRIORITY_CLASS).unwrap();
        list[child_index].time += 100;
        assert_eq!(sample(&mut engine, &list, fg, 9).reduced, 1);
        // A fixed rule supersedes a live ProBalance adjustment. Removing it
        // must restore the original class, not the temporary lowered class.
        let mut fixed = cfg.clone();
        let mut step = |i: u64, target| {
            fixed.profiles.get_mut("sample.exe").unwrap().priority = target;
            list[child_index].time += 100;
            engine.step(&fixed, &rules, &list, fg, (1000 * i, 500 * i), i * 1000)
        };
        let stats = step(10, Some(Priority::Idle));
        assert_eq!((stats.applied, stats.reduced, stats.errors), (1, 0, 0));
        assert_eq!(stats.managed[0].2, 1 | 16);
        assert_eq!(h.priority(), IDLE_PRIORITY_CLASS);
        assert!(!h.boost_disabled().unwrap());
        assert_eq!(h.sets().unwrap(), ids[0..2]);
        assert_eq!(h.affinity().unwrap(), 3);
        assert_eq!(step(11, Some(Priority::Normal)).reduced, 0);
        assert_eq!(h.priority(), NORMAL_PRIORITY_CLASS);
        assert_eq!(step(12, Some(Priority::Normal)).reduced, 0);
        step(13, Some(Priority::BelowNormal));
        assert_eq!(h.priority(), BELOW_NORMAL_PRIORITY_CLASS);
        h.priority_to(IDLE_PRIORITY_CLASS).unwrap();
        step(14, None);
        assert_eq!(h.priority(), IDLE_PRIORITY_CLASS);
        h.priority_to(NORMAL_PRIORITY_CLASS).unwrap();
        step(15, Some(Priority::Idle));
        drop(engine);
        assert!(!h.boost_disabled().unwrap());
        assert_eq!(
            (h.sets().unwrap(), h.affinity().unwrap(), h.priority()),
            before
        );
        assert!(times().unwrap().0 > 0);
        let _ = child.kill();
        let _ = child.wait();
    }
}
