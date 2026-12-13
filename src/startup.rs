use crate::{config::Config, process, tray::wide};
use std::{
    path::PathBuf,
    ptr::{null, null_mut},
};
use windows_sys::{
    core::w,
    Win32::{
        Foundation::*,
        System::{Registry::*, Services::*, Threading::*},
        UI::{Shell::*, WindowsAndMessaging::SW_HIDE},
    },
};

fn folder(id: u32) -> Option<PathBuf> {
    let mut buf = [0u16; 260];
    if unsafe { SHGetFolderPathW(null_mut(), id as i32, null_mut(), 0, buf.as_mut_ptr()) } != 0 {
        return None;
    }
    Some(
        PathBuf::from(String::from_utf16_lossy(
            &buf[..buf.iter().position(|v| *v == 0)?],
        ))
        .join("ProcDoze"),
    )
}
pub fn installed() -> bool {
    static VALUE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *VALUE.get_or_init(|| {
        folder(CSIDL_PROGRAM_FILES)
            .zip(std::env::current_exe().ok())
            .is_some_and(|(a, b)| {
                a.join("bin")
                    .join("ProcDoze.exe")
                    .to_string_lossy()
                    .eq_ignore_ascii_case(&b.to_string_lossy())
            })
    })
}
pub fn local(file: &str) -> PathBuf {
    if !installed() {
        return crate::settings().with_file_name(file);
    }
    let dir = folder(CSIDL_LOCAL_APPDATA).expect("LocalAppData");
    let _ = std::fs::create_dir_all(&dir);
    dir.join(file)
}
const KEY: *const u16 = w!("Software\\ProcDoze");
pub unsafe fn data() -> Result<Option<String>, String> {
    let mut n = 0;
    let get = |buf, n| {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            KEY,
            w!("Config"),
            RRF_RT_REG_BINARY,
            null_mut(),
            buf,
            n,
        )
    };
    match get(null_mut(), &mut n) {
        ERROR_FILE_NOT_FOUND => return Ok(None),
        0 if n <= 1048576 => {}
        _ => return Err("설정 레지스트리 읽기 실패".into()),
    }
    let mut bytes = vec![0; n as usize];
    if get(bytes.as_mut_ptr().cast(), &mut n) != 0 {
        return Err("설정이 변경됐습니다.".into());
    }
    bytes.truncate(n as usize);
    String::from_utf8(bytes)
        .map(Some)
        .map_err(|_| "설정 형식 오류".into())
}
pub fn read() -> Result<Config, String> {
    if !installed() {
        return if crate::settings().exists() {
            Config::load(&crate::settings())
        } else {
            Ok(Config::default())
        };
    }
    match unsafe { data()? } {
        Some(s) => Config::parse(&s),
        None => Ok(Config::default()),
    }
}
fn write(c: &Config) -> bool {
    let Ok(buf) = serde_json::to_vec(c) else {
        return false;
    };
    buf.len() <= 1048576
        && unsafe {
            RegSetKeyValueW(
                HKEY_LOCAL_MACHINE,
                KEY,
                w!("Config"),
                REG_BINARY,
                buf.as_ptr().cast(),
                buf.len() as u32,
            ) == 0
        }
}
fn consent(action: &str) -> bool {
    unsafe {
        let Ok(path) = std::env::current_exe() else {
            return false;
        };
        let file = wide(&path.to_string_lossy());
        let arg = wide(action);
        let mut info = SHELLEXECUTEINFOW {
            cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_FLAG_NO_UI,
            lpVerb: w!("runas"),
            lpFile: file.as_ptr(),
            lpParameters: arg.as_ptr(),
            nShow: SW_HIDE,
            ..Default::default()
        };
        if ShellExecuteExW(&mut info) == 0 {
            return false;
        }
        let mut code = 1;
        WaitForSingleObject(info.hProcess, INFINITE);
        GetExitCodeProcess(info.hProcess, &mut code);
        CloseHandle(info.hProcess);
        code == 0
    }
}
pub fn save(c: &Config) -> Result<(), String> {
    c.rules(&process::topology().map_err(|e| e.to_string())?)?;
    if !installed() {
        return c.save(&crate::settings()).map_err(|e| e.to_string());
    }
    if unsafe { IsUserAnAdmin() } != 0 && write(c) {
        return Ok(());
    }
    let pid = std::process::id();
    let tmp = local(&format!("pending-{pid}.json"));
    c.save(&tmp).map_err(|e| e.to_string())?;
    let ok = consent(&format!("--commit {pid}"));
    let _ = std::fs::remove_file(tmp);
    if ok {
        Ok(())
    } else {
        Err("시스템 규칙이 저장되지 않았습니다.".into())
    }
}
pub fn admin(action: &str) -> bool {
    if !installed() || unsafe { IsUserAnAdmin() } == 0 {
        return false;
    }
    let Ok(ids) = process::topology() else {
        return false;
    };
    match action {
        "--init" => {
            let file = crate::settings()
                .parent()
                .unwrap()
                .parent()
                .unwrap()
                .join("settings.json");
            let cfg = match unsafe { data() } {
                Ok(None) if file.exists() => Config::load(&file),
                _ => read(),
            };
            cfg.is_ok_and(|c| c.rules(&ids).is_ok() && write(&c))
        }
        "--commit" => {
            let Some(pid) = std::env::args().nth(2).and_then(|s| s.parse::<u32>().ok()) else {
                return false;
            };
            Config::load(&local(&format!("pending-{pid}.json")))
                .is_ok_and(|c| c.rules(&ids).is_ok() && write(&c))
        }
        "--enable" | "--disable" | "--start" => unsafe { service(Some(action)).is_some() },
        _ => false,
    }
}
unsafe fn service(change: Option<&str>) -> Option<bool> {
    let scm = OpenSCManagerW(null(), null(), SC_MANAGER_CONNECT);
    if scm.is_null() {
        return None;
    }
    let access = match change {
        Some("--start") => SERVICE_START | SERVICE_QUERY_STATUS,
        Some(_) => SERVICE_CHANGE_CONFIG,
        _ => 0,
    };
    let svc = OpenServiceW(scm, w!("ProcDoze"), SERVICE_QUERY_CONFIG | access);
    CloseServiceHandle(scm);
    if svc.is_null() {
        return None;
    }
    let mut data = [0u64; 1024];
    let conf = data.as_mut_ptr().cast::<QUERY_SERVICE_CONFIGW>();
    let result = if QueryServiceConfigW(svc, conf, 8192, &mut 0) == 0 {
        None
    } else if let Some(cmd) = change {
        let on = cmd == "--enable";
        let ok = if cmd == "--start" {
            StartServiceW(svc, 0, null()) != 0 || GetLastError() == ERROR_SERVICE_ALREADY_RUNNING
        } else {
            ChangeServiceConfigW(
                svc,
                SERVICE_NO_CHANGE,
                if on {
                    SERVICE_AUTO_START
                } else {
                    SERVICE_DEMAND_START
                },
                SERVICE_NO_CHANGE,
                null(),
                null(),
                null_mut(),
                null(),
                null(),
                null(),
                null(),
            ) != 0
        };
        ok.then_some(on)
    } else {
        Some((*conf).dwStartType == SERVICE_AUTO_START)
    };
    CloseServiceHandle(svc);
    result
}
pub fn enabled(change: Option<bool>) -> Option<bool> {
    if !installed() {
        return None;
    }
    match change {
        None => unsafe { service(None) },
        Some(on) => consent(if on { "--enable" } else { "--disable" }).then_some(on),
    }
}
pub fn manual_launch() {
    if installed()
        && crate::service::Link::open(false)
            .ok()
            .and_then(|l| l.status())
            .is_none()
    {
        consent("--start");
    }
}
