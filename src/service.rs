use crate::{
    config::Config,
    engine::{Adjustment, Engine, Stats},
    process, startup,
};
use std::{
    io,
    mem::size_of,
    ptr::null_mut,
    sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed},
    thread,
    time::Duration,
};
use windows_sys::{
    core::w,
    Win32::{
        Foundation::*,
        Security::{Authorization::*, SECURITY_ATTRIBUTES},
        System::{Memory::*, Services::*, SystemInformation::GetTickCount64},
    },
};

static STOP: AtomicBool = AtomicBool::new(false);
const NAME: *const u16 = w!("ProcDoze");
#[cfg(test)]
const BUS: *const u16 = w!("Local\\ProcDoze.test");
#[cfg(not(test))]
const BUS: *const u16 = w!("Global\\ProcDoze.v3");
#[cfg(test)]
const FOCUS: *const u16 = w!("Local\\ProcDoze.test.focus");
#[cfg(not(test))]
const FOCUS: *const u16 = w!("Global\\ProcDoze.v3.focus");
pub const PAUSED: u32 = 1 << 27;
const BUS_BYTES: u32 = 131072;
const MAX_ROWS: usize = (65536 - 32) / 16;
pub const WAIT_LASSO: u32 = 1 << 31;
pub const FAILED: u32 = 1 << 30;
pub const NO_FOCUS: u32 = 1 << 29;
pub const CHANGED: u32 = 1 << 28;

// The interactive desktop can only write a foreground hint, never service status.
struct Mapping(MEMORY_MAPPED_VIEW_ADDRESS, HANDLE);
impl Mapping {
    fn open(create: bool, name: *const u16, focus: bool) -> io::Result<Self> {
        unsafe {
            let access = if create || focus {
                FILE_MAP_WRITE | FILE_MAP_READ
            } else {
                FILE_MAP_READ
            };
            let size = if focus { 8 } else { BUS_BYTES };
            let handle = if create && cfg!(test) {
                CreateFileMappingW(
                    INVALID_HANDLE_VALUE,
                    null_mut(),
                    PAGE_READWRITE,
                    0,
                    size,
                    name,
                )
            } else if create {
                let mut desc = null_mut();
                if ConvertStringSecurityDescriptorToSecurityDescriptorW(
                    if focus {
                        w!("D:P(A;;GA;;;SY)(A;;GA;;;BA)(A;;GRGW;;;IU)")
                    } else {
                        w!("D:P(A;;GA;;;SY)(A;;GA;;;BA)(A;;GR;;;IU)")
                    },
                    SDDL_REVISION_1,
                    &mut desc,
                    null_mut(),
                ) == 0
                {
                    return Err(io::Error::last_os_error());
                }
                let sa = SECURITY_ATTRIBUTES {
                    nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
                    lpSecurityDescriptor: desc,
                    bInheritHandle: 0,
                };
                let h =
                    CreateFileMappingW(INVALID_HANDLE_VALUE, &sa, PAGE_READWRITE, 0, size, name);
                LocalFree(desc);
                h
            } else {
                OpenFileMappingW(access, 0, name)
            };
            if handle.is_null() {
                return Err(io::Error::last_os_error());
            }
            let view = MapViewOfFile(handle, access, 0, 0, size as usize);
            if view.Value.is_null() {
                let err = io::Error::last_os_error();
                CloseHandle(handle);
                return Err(err);
            }
            Ok(Self(view, handle))
        }
    }
}

pub struct Link {
    status: Mapping,
    focus: Mapping,
}
impl Link {
    pub fn open(create: bool) -> io::Result<Self> {
        if !cfg!(test) && !startup::installed() {
            return Err(io::Error::other("not installed"));
        }
        Ok(Self {
            status: Mapping::open(create, BUS, false)?,
            focus: Mapping::open(create, FOCUS, true)?,
        })
    }
    fn field(&self, index: usize) -> &AtomicU64 {
        let ptr = if index == 0 {
            self.focus.0.Value
        } else {
            self.status.0.Value
        };
        unsafe { &*ptr.cast::<AtomicU64>().add(index) }
    }
    // 128 fixed-size event slots. Publish serial last and validate it after copying.
    fn append(&self, e: &Adjustment) {
        use std::sync::atomic::Ordering::SeqCst;
        let n = self.field(8192).load(SeqCst).wrapping_add(1);
        let k = 8200 + ((n % 128) as usize) * 48;
        self.field(k).store(0, SeqCst);
        self.field(k + 1)
            .store(e.pid as u64 | ((e.reason as u64) << 32), SeqCst);
        self.field(k + 2)
            .store(e.usage as u64 | ((e.total as u64) << 32), SeqCst);
        self.field(k + 3).store(e.duration, SeqCst);
        self.field(k + 4).store(unsafe { GetTickCount64() }, SeqCst);
        let mut name = [0; 43 * 8];
        let len = e.name.len().min(name.len() - 1);
        name[..len].copy_from_slice(&e.name.as_bytes()[..len]);
        for (i, b) in name.as_chunks::<8>().0.iter().enumerate() {
            self.field(k + 5 + i).store(u64::from_le_bytes(*b), SeqCst)
        }
        self.field(k).store(n, SeqCst);
        self.field(8192).store(n, SeqCst);
    }
    pub fn events(&self, cursor: &mut u64) -> Vec<(u64, Adjustment)> {
        use std::sync::atomic::Ordering::SeqCst;
        let last = self.field(8192).load(SeqCst);
        if *cursor > last {
            *cursor = 0
        }
        let mut events = Vec::new();
        for n in (*cursor).max(last.saturating_sub(128)) + 1..=last {
            let k = 8200 + ((n % 128) as usize) * 48;
            if self.field(k).load(SeqCst) != n {
                break;
            }
            let p = self.field(k + 1).load(SeqCst);
            let usage = self.field(k + 2).load(SeqCst);
            let duration = self.field(k + 3).load(SeqCst);
            let when = self.field(k + 4).load(SeqCst);
            let mut name = [0u8; 43 * 8];
            for (i, b) in name.as_chunks_mut::<8>().0.iter_mut().enumerate() {
                b.copy_from_slice(&self.field(k + 5 + i).load(SeqCst).to_le_bytes())
            }
            if self.field(k).load(SeqCst) != n {
                break;
            }
            events.push((
                when,
                Adjustment {
                    pid: p as u32,
                    reason: (p >> 32) as u32,
                    usage: usage as u32,
                    total: (usage >> 32) as u32,
                    duration,
                    name: String::from_utf8_lossy(&name).trim_end_matches('\0').into(),
                },
            ));
            *cursor = n;
        }
        events
    }
    fn send(&self, index: usize, value: u32) {
        self.field(index)
            .store((unsafe { GetTickCount64() } << 32) | value as u64, Relaxed);
    }
    fn read(&self, index: usize, ttl: u32) -> Option<u32> {
        let x = self.field(index).load(Relaxed);
        let age = (unsafe { GetTickCount64() } as u32).wrapping_sub((x >> 32) as u32);
        (x != 0 && age < ttl).then_some(x as u32)
    }
    pub fn focus(&self, pid: u32) {
        // Keep the last valid PID across a brief null HWND, without extending its TTL.
        if pid != 0 || self.read(0, 1500).is_none() {
            self.send(0, pid);
        }
    }
    pub fn status(&self) -> Option<u32> {
        self.read(1, 3500)
    }

    // The service is the sole writer. Ignore a partial snapshot during a poll.
    fn publish(&self, rows: &[(u32, u64, u32)]) {
        use std::sync::atomic::Ordering::SeqCst;
        let version = self.field(2).load(SeqCst) | 1;
        self.field(2).store(version, SeqCst);
        self.field(3).store(rows.len().min(MAX_ROWS) as u64, SeqCst);
        for (i, &(pid, born, flags)) in rows.iter().take(MAX_ROWS).enumerate() {
            self.field(4 + i * 2)
                .store((flags as u64) << 32 | pid as u64, SeqCst);
            self.field(5 + i * 2).store(born, SeqCst);
        }
        self.field(2).store(version.wrapping_add(1), SeqCst);
    }
    pub fn managed(&self) -> Option<Vec<(u32, u64, u32)>> {
        use std::sync::atomic::Ordering::SeqCst;
        let version = self.field(2).load(SeqCst);
        if version & 1 != 0 {
            return None;
        }
        let rows = (0..(self.field(3).load(SeqCst) as usize).min(MAX_ROWS))
            .map(|i| {
                let value = self.field(4 + i * 2).load(SeqCst);
                (
                    value as u32,
                    self.field(5 + i * 2).load(SeqCst),
                    (value >> 32) as u32,
                )
            })
            .collect();
        (version == self.field(2).load(SeqCst)).then_some(rows)
    }
}
impl Drop for Mapping {
    fn drop(&mut self) {
        unsafe {
            UnmapViewOfFile(self.0);
            CloseHandle(self.1);
        }
    }
}

fn encode(s: Stats) -> u32 {
    s.applied.min(255)
        | (s.reduced.min(255) << 8)
        | (s.errors.min(255) << 16)
        | if s.foreground { 0 } else { NO_FOCUS }
}

fn run(link: &Link) -> Result<(), String> {
    let ids = process::topology().map_err(|e| e.to_string())?;
    let mut cfg = startup::read()?;
    let mut rules = cfg.rules(&ids)?;
    let mut engine = Engine::default();
    let mut buffer = Vec::new();
    let mut current = None;
    while !STOP.load(Relaxed) {
        let mut flag = 0;
        match unsafe { startup::data() } {
            Ok(Some(s)) if current.as_ref() != Some(&s) => {
                match Config::parse(&s).and_then(|c| Ok((c.rules(&ids)?, c))) {
                    Ok((r, c)) => {
                        cfg = c;
                        rules = r;
                        current = Some(s);
                    }
                    Err(_) => flag = CHANGED,
                }
            }
            Err(_) | Ok(None) => flag = CHANGED,
            _ => {}
        }
        if cfg.paused {
            for event in engine.finish(unsafe { GetTickCount64() }, 7) {
                link.append(&event);
            }
            engine = Engine::default();
            link.publish(&[]);
            link.send(1, PAUSED | flag);
            thread::sleep(Duration::from_millis(crate::engine::POLL_MS));
            continue;
        }
        let result = process::snapshot(&mut buffer).and_then(|list| {
            if list.iter().any(|p| p.name == "processgovernor.exe") {
                for event in engine.finish(unsafe { GetTickCount64() }, 7) {
                    link.append(&event);
                }
                engine = Engine::default();
                link.publish(&[]);
                return Ok(WAIT_LASSO);
            }
            let stats = engine.step(
                &cfg,
                &rules,
                &list,
                link.read(0, 1500).unwrap_or(0),
                process::times()?,
                unsafe { GetTickCount64() },
            );
            for event in &stats.events {
                link.append(event);
            }
            link.publish(&stats.managed);
            Ok(encode(stats))
        });
        link.send(
            1,
            flag | result.unwrap_or_else(|_| {
                for event in engine.finish(unsafe { GetTickCount64() }, 7) {
                    link.append(&event);
                }
                engine = Engine::default();
                link.publish(&[]);
                FAILED
            }),
        );
        thread::sleep(Duration::from_millis(crate::engine::POLL_MS));
    }
    Ok(())
}

unsafe extern "system" fn control(code: u32) {
    if matches!(code, SERVICE_CONTROL_STOP | SERVICE_CONTROL_SHUTDOWN) {
        STOP.store(true, Relaxed);
    }
}

unsafe extern "system" fn service_main(_: u32, _: *mut *mut u16) {
    let handle = RegisterServiceCtrlHandlerW(NAME, Some(control));
    if handle.is_null() {
        return;
    }
    let report = |state, err| {
        let status = SERVICE_STATUS {
            dwServiceType: SERVICE_WIN32_OWN_PROCESS,
            dwCurrentState: state,
            dwControlsAccepted: if state == SERVICE_RUNNING {
                SERVICE_ACCEPT_STOP | SERVICE_ACCEPT_SHUTDOWN
            } else {
                0
            },
            dwWin32ExitCode: err,
            ..Default::default()
        };
        SetServiceStatus(handle, &status);
    };
    let Ok(link) = Link::open(true) else {
        report(SERVICE_STOPPED, ERROR_OPEN_FAILED);
        return;
    };
    report(SERVICE_RUNNING, 0);
    let result = run(&link);
    link.field(1).store(0, Relaxed);
    report(
        SERVICE_STOPPED,
        if result.is_ok() {
            0
        } else {
            ERROR_INVALID_DATA
        },
    );
}

pub fn dispatch() {
    let table = [
        SERVICE_TABLE_ENTRYW {
            lpServiceName: NAME.cast_mut(),
            lpServiceProc: Some(service_main),
        },
        SERVICE_TABLE_ENTRYW::default(),
    ];
    unsafe {
        StartServiceCtrlDispatcherW(table.as_ptr());
    }
}

pub fn ready() -> bool {
    Link::open(false)
        .ok()
        .and_then(|l| l.status())
        .is_some_and(|v| v & (FAILED | CHANGED) == 0)
}
pub fn check() -> i32 {
    let Ok(link) = Link::open(false) else {
        return 10;
    };
    if link.read(0, 1500).is_none() {
        return 11;
    }
    match link.status() {
        None => 12,
        Some(value) if value & (FAILED | CHANGED) != 0 => 13,
        Some(value) if value & WAIT_LASSO != 0 => 14,
        _ => 0,
    }
}

#[cfg(test)]
#[test]
fn link_round_trip() {
    let server = Link::open(true).unwrap();
    let client = Link::open(false).unwrap();
    let rows = [(17, 0x1_0000_0001, 3), (42, 98765, 4)];
    server.append(&Adjustment {
        name: "worker.exe".into(),
        usage: 341,
        ..Default::default()
    });
    let mut cursor = 0;
    assert_eq!(client.events(&mut cursor)[0].1.usage, 341);
    assert!(client.events(&mut cursor).is_empty());
    server.publish(&rows);
    assert_eq!(client.managed().unwrap(), rows);
    server.publish(&[]);
    assert!(client.managed().unwrap().is_empty());
    client.focus(100);
    assert_eq!(server.read(0, 1500), Some(100));
    client.focus(0); // A transient null HWND must not erase a fresh foreground sample.
    assert_eq!(server.read(0, 1500), Some(100));
    client.focus(200);
    assert_eq!(server.read(0, 1500), Some(200));
    let stale = (unsafe { GetTickCount64() }.wrapping_sub(1600) << 32) | 200;
    client.field(0).store(stale, Relaxed);
    assert_eq!(server.read(0, 1500), None);
    client.focus(0);
    assert_eq!(server.read(0, 1500), Some(0));
    server.send(1, WAIT_LASSO);
    assert_eq!(check(), 14);
    server.send(1, 0);
    assert_eq!(check(), 0);
    assert_eq!(client.status(), Some(0));
    drop(server);
    assert_eq!(check(), 0);
}
