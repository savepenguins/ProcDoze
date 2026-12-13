use crate::{
    dashboard::Dashboard,
    panel::{self as ui, Panel},
    service::*,
};
use std::{
    cell::{Cell, RefCell},
    mem::size_of,
    ptr::{null, null_mut},
};
use windows_sys::{
    core::w,
    Win32::{
        Foundation::*,
        Graphics::Dwm::*,
        Graphics::Gdi::{
            GetMonitorInfoW, GetStockObject, MonitorFromRect, SetBkColor, SetDCBrushColor,
            SetTextColor, DC_BRUSH, MONITORINFO, MONITOR_DEFAULTTONULL,
        },
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Controls::{DRAWITEMSTRUCT, MEASUREITEMSTRUCT, ODT_MENU},
            Input::KeyboardAndMouse::{GetKeyState, IsWindowEnabled, VK_CONTROL},
        },
        UI::{HiDpi::GetDpiForSystem, Shell::*, WindowsAndMessaging::*},
    },
};

const ICON_MSG: u32 = WM_APP + 1;
const OPEN: u32 = WM_APP + 2;

const SHOW: u32 = WM_APP + 4;
const UPDATE: u32 = WM_APP + 9;
pub unsafe fn close_for_update() -> bool {
    use windows_sys::Win32::System::Threading::*;
    let h = FindWindowW(w!("#32770"), TITLE);
    if h.is_null() {
        return true;
    }
    let mut pid = 0;
    GetWindowThreadProcessId(h, &mut pid);
    let handle = OpenProcess(
        PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION,
        0,
        pid,
    );
    if handle.is_null() {
        return false;
    }
    let mut path = vec![0u16; 32768];
    let mut len = path.len() as u32;
    let ok = QueryFullProcessImageNameW(handle, 0, path.as_mut_ptr(), &mut len) != 0
        && std::env::current_exe().is_ok_and(|p| {
            p.to_string_lossy()
                .eq_ignore_ascii_case(&String::from_utf16_lossy(&path[..len as usize]))
        })
        && PostMessageW(h, UPDATE, 0, 0) != 0
        && WaitForSingleObject(handle, 3000) == WAIT_OBJECT_0;
    CloseHandle(handle);
    ok
}
const TITLE: *const u16 = w!("ProcDoze");
thread_local! {
    static DPI:Cell<u32>=Cell::new(unsafe{GetDpiForSystem()});
    static LINK:RefCell<Option<Link>>=const { RefCell::new(None) };
    static MODEL:RefCell<Dashboard>=RefCell::new(Dashboard::default());
    static VIEW:RefCell<Option<Panel>>=const { RefCell::new(None) };
    static TASKBAR:u32=unsafe {RegisterWindowMessageW(w!("TaskbarCreated"))};
}

pub fn wide(s: &str) -> Vec<u16> {
    tr(s).encode_utf16().chain([0]).collect()
}
fn label() -> String {
    MODEL.with_borrow(|m| match m.status {
        None => "코어 연결 대기".into(),
        Some(v) if v & PAUSED != 0 => "CPU 제어 중지".into(),
        Some(v) if v & WAIT_LASSO != 0 => "Process Lasso 실행 중 · 제어 대기".into(),
        Some(v) if v & (FAILED | CHANGED) != 0 => "코어 상태 확인 필요".into(),
        Some(v) => format!(
            "{} {}  ·  ProBalance {}",
            tr("규칙 적용"),
            v & 255,
            (v >> 8) & 255
        ),
    })
}
unsafe fn icon(hwnd: HWND, op: u32) {
    let mut data = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
        uCallbackMessage: ICON_MSG,
        hIcon: LoadIconW(GetModuleHandleW(null()), 10 as _),
        ..Default::default()
    };
    let text = wide(&format!("ProcDoze\n{}", tr(&label())));
    data.szTip[..text.len()].copy_from_slice(&text);
    Shell_NotifyIconW(op, &data);
}
pub(crate) fn panel(f: impl FnOnce(&mut Panel, &mut Dashboard)) {
    VIEW.with(|slot| {
        if let Ok(mut slot) = slot.try_borrow_mut() {
            if let Some(v) = slot.as_mut() {
                MODEL.with_borrow_mut(|m| f(v, m));
            }
        }
    });
}
unsafe fn open_view(hwnd: HWND) {
    if IsWindowVisible(hwnd) == 0 || VIEW.with_borrow(Option::is_some) {
        return;
    }
    let result = MODEL.with_borrow_mut(|m| Panel::new(hwnd, m));
    match result {
        Ok(view) => {
            VIEW.set(Some(view));
            panel(|v, m| v.refresh(m, true));
        }
        Err(e) => {
            SetWindowTextW(hwnd, wide(&e).as_ptr());
        }
    }
}

unsafe fn tick(hwnd: HWND) {
    let mut pid = 0;
    GetWindowThreadProcessId(GetForegroundWindow(), &mut pid);
    if MODEL.with(|s| s.try_borrow_mut().is_err()) {
        return;
    }
    let changed = LINK.with_borrow_mut(|slot| {
        if slot.is_none() {
            *slot = Link::open(false).ok();
        }
        if let Some(link) = slot {
            link.focus(pid);
        }
        MODEL.with_borrow_mut(|m| {
            if m.foreground != pid {
                m.audio.focus_changed();
            }
            m.foreground = pid;
            let prev = m.status;
            m.monitor(slot.as_ref());
            m.status != prev
        })
    });
    if changed {
        icon(hwnd, NIM_MODIFY);
    }
    if IsIconic(hwnd) == 0 {
        panel(|v, m| v.refresh(m, false));
    }
}
unsafe fn show(hwnd: HWND) {
    ShowWindow(
        hwnd,
        if IsIconic(hwnd) != 0 {
            SW_RESTORE
        } else {
            SW_SHOW
        },
    );
    // The first ShowWindow may honor the launcher's hidden startup flag.
    if IsWindowVisible(hwnd) == 0 {
        ShowWindow(hwnd, SW_SHOW);
    }
    SetForegroundWindow(hwnd);
    PostMessageW(hwnd, OPEN, 0, 0);
}
unsafe fn menu(hwnd: HWND) {
    let m = CreatePopupMenu();
    AppendMenuW(m, MF_GRAYED, 0, wide(&label()).as_ptr());
    AppendMenuW(m, MF_SEPARATOR, 0, null());
    AppendMenuW(m, MF_STRING, 1, wide("프로세스 대시보드 열기").as_ptr());
    let paused = MODEL.with_borrow(|m| m.status.is_some_and(|s| s & PAUSED != 0));
    let audio = MODEL.with_borrow(|d| d.audio.config.enabled);
    AppendMenuW(
        m,
        if audio { MF_CHECKED } else { MF_STRING },
        4,
        wide("오디오 제어").as_ptr(),
    );
    AppendMenuW(
        m,
        MF_STRING,
        2,
        wide(if paused {
            "CPU 제어 재개"
        } else {
            "CPU 제어 일시 중지"
        })
        .as_ptr(),
    );
    AppendMenuW(m, MF_SEPARATOR, 0, null());
    AppendMenuW(m, MF_STRING, 3, wide("트레이 종료").as_ptr());
    let mut pt = POINT::default();
    GetCursorPos(&mut pt);
    SetForegroundWindow(hwnd);
    let id = TrackPopupMenu(
        m,
        TPM_RETURNCMD | TPM_RIGHTBUTTON,
        pt.x,
        pt.y,
        0,
        hwnd,
        null(),
    );
    DestroyMenu(m);
    PostMessageW(hwnd, WM_NULL, 0, 0);
    match id {
        1 => show(hwnd),
        2 => {
            if let Ok(mut c) = crate::startup::read() {
                c.paused = !paused;
                if let Err(e) = crate::startup::save(&c) {
                    MODEL.with_borrow_mut(|m| m.record("Core", "ProcDoze", 0, &e));
                }
            }
        }
        4 => {
            MODEL.with_borrow_mut(|m| {
                if !m.audio.toggle() {
                    m.record("Audio", "ProcDoze", 0, "오디오 설정 저장 실패");
                }
            });
            panel(|v, m| v.refresh(m, true));
        }
        3 => {
            SendMessageW(hwnd, WM_CLOSE, 0, 0);
            DestroyWindow(hwnd);
        }
        _ => {}
    }
}
pub fn dpi() -> i32 {
    DPI.with(Cell::get) as i32
}
pub unsafe fn scale(n: i32) -> i32 {
    n * dpi() / 96
}

unsafe extern "system" fn dialog(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> isize {
    if matches!(
        msg,
        WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_NCLBUTTONDOWN | WM_NCRBUTTONDOWN
    ) || (msg == WM_ACTIVATE && wp & 0xffff == WA_INACTIVE as usize)
        || (msg == WM_ACTIVATEAPP && wp == 0)
    {
        panel(|v, _| v.resume_auto());
    }
    match msg {
        WM_INITDIALOG => {
            DPI.with(|d| d.set(windows_sys::Win32::UI::HiDpi::GetDpiForWindow(hwnd).max(96)));
            let ic = LoadIconW(GetModuleHandleW(null()), 10 as _);
            SendMessageW(hwnd, WM_SETICON, ICON_BIG as usize, ic as isize);
            DwmSetWindowAttribute(
                hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
                (&1i32 as *const i32).cast(),
                4,
            );
            let mut work = RECT::default();
            SystemParametersInfoW(SPI_GETWORKAREA, 0, (&mut work as *mut RECT).cast(), 0);
            let (x, y) = (work.right - work.left, work.bottom - work.top);
            let (width, height) = (scale(1280).min(x - 24), scale(790).min(y - 24));
            SetWindowPos(
                hwnd,
                null_mut(),
                work.left + (x - width) / 2,
                work.top + (y - height) / 2,
                width,
                height,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            let prefs = ui::View::load();
            MODEL.with_borrow_mut(|m| {
                m.logging = prefs.logging;
                m.audio.load();
            });
            if let Some([l, t, w, h]) = prefs.rect {
                let r = RECT {
                    left: l,
                    top: t,
                    right: l.saturating_add(w),
                    bottom: t.saturating_add(h),
                };
                let mon = MonitorFromRect(&r, MONITOR_DEFAULTTONULL);
                let mut info = MONITORINFO {
                    cbSize: size_of::<MONITORINFO>() as u32,
                    ..Default::default()
                };
                if !mon.is_null() && GetMonitorInfoW(mon, &mut info) != 0 {
                    let a = info.rcWork;
                    let w = w.max(scale(975)).min(a.right - a.left);
                    let h = h.max(scale(640)).min(a.bottom - a.top);
                    SetWindowPos(
                        hwnd,
                        null_mut(),
                        l.clamp(a.left, a.right - w),
                        t.clamp(a.top, a.bottom - h),
                        w,
                        h,
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                }
            }
            TASKBAR.with(|&id| {
                ChangeWindowMessageFilterEx(hwnd, id, MSGFLT_ALLOW, null_mut());
            });
            ChangeWindowMessageFilterEx(hwnd, SHOW, MSGFLT_ALLOW, null_mut());
            icon(hwnd, NIM_ADD);
            tick(hwnd);
            SetTimer(hwnd, 1, 400, None);
            SetTimer(hwnd, 2, 1000, None);
        }
        WM_TIMER if wp == 1 => {
            let mut pid = 0;
            GetWindowThreadProcessId(GetForegroundWindow(), &mut pid);
            LINK.with_borrow(|l| {
                if let Some(bus) = l {
                    bus.focus(pid);
                }
            });
        }
        WM_TIMER if wp == 2 => tick(hwnd),
        WM_GETMINMAXINFO => {
            (*(lp as *mut MINMAXINFO)).ptMinTrackSize = POINT {
                x: scale(975),
                y: scale(640),
            };
        }
        WM_DPICHANGED => {
            DPI.with(|d| d.set((wp & 0xffff) as u32));
            let r = *(lp as *const RECT);
            SetWindowPos(
                hwnd,
                null_mut(),
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            panel(|v, _| v.rescale());
        }
        WM_SIZE if wp != SIZE_MINIMIZED as usize => panel(|v, _| v.layout()),
        WM_MEASUREITEM => {
            let item = &mut *(lp as *mut MEASUREITEMSTRUCT);
            if item.CtlType == ODT_MENU {
                item.itemWidth = scale(172) as u32;
                item.itemHeight = scale(27) as u32;
            } else {
                item.itemHeight = scale(24) as u32;
            }
        }
        WM_DRAWITEM => {
            VIEW.with(|slot| {
                if let Ok(slot) = slot.try_borrow() {
                    if let Some(v) = slot.as_ref() {
                        MODEL.with(|m| {
                            if let Ok(m) = m.try_borrow() {
                                v.draw(&*(lp as *const DRAWITEMSTRUCT), &m);
                            }
                        });
                    }
                }
            });
        }
        WM_COMMAND if wp as u32 == ui::ADD_APP => ui::dialogs::audio(hwnd, None),
        WM_COMMAND if wp as u32 == ui::MORE => ui::input::options(hwnd),
        WM_COMMAND if wp as u32 == ui::PRIORITY => ui::input::priority_picker(hwnd),
        WM_COMMAND if matches!(wp as u32, ui::GEAR | ui::BALANCE) => {
            panel(|v, _| v.resume_auto());
            ui::dialogs::show(hwnd, wp as u32 == ui::BALANCE)
        }
        WM_COMMAND => panel(|v, m| v.command((wp & 0xffff) as u32, (wp >> 16) as u32, m)),
        WM_CTLCOLORDLG | WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX => {
            let color = match msg {
                WM_CTLCOLORDLG => 0x202020,
                WM_CTLCOLORLISTBOX => 0x191919,
                WM_CTLCOLOREDIT => 0x30302e,
                _ => 0x101010,
            };
            SetTextColor(wp as _, 0xe4e4e4);
            SetBkColor(wp as _, color);
            SetDCBrushColor(wp as _, color);
            return GetStockObject(DC_BRUSH) as isize;
        }
        SHOW => show(hwnd),
        OPEN => open_view(hwnd),
        ICON_MSG => match lp as u32 {
            WM_LBUTTONUP => show(hwnd),
            WM_RBUTTONUP => menu(hwnd),
            _ => return 0,
        },
        UPDATE if IsWindowEnabled(hwnd) != 0 => {
            let mut busy = false;
            panel(|v, _| busy = v.busy());
            if !busy {
                SendMessageW(hwnd, WM_CLOSE, 0, 0);
                DestroyWindow(hwnd);
            }
        }
        WM_CLOSE => {
            let list = GetDlgItem(hwnd, ui::MIXER as i32);
            if !list.is_null() {
                SendMessageW(list, WM_CANCELMODE, 0, 0);
            }
            panel(|v, _| v.remember());
            MODEL.with_borrow(|m| m.audio.preview(None));
            ShowWindow(hwnd, SW_HIDE);
            VIEW.take();

            MODEL.with_borrow_mut(Dashboard::clear_window);
        }
        WM_ENDSESSION if wp != 0 => {
            panel(|v, _| v.remember());
            VIEW.take();
            MODEL.with_borrow_mut(|m| m.audio.stop());
        }
        WM_DESTROY => {
            MODEL.with_borrow_mut(|m| m.audio.stop());
            icon(hwnd, NIM_DELETE);
            PostQuitMessage(0);
        }
        _ if TASKBAR.with(|id| *id == msg) => icon(hwnd, NIM_ADD),
        _ => return 0,
    }
    1
}

pub fn run(open: bool) {
    unsafe {
        let prev = FindWindowW(w!("#32770"), TITLE);
        if !prev.is_null() {
            if open {
                PostMessageW(prev, SHOW, 0, 0);
            }
            return;
        }
        if open {
            crate::startup::manual_launch();
        }
        let hwnd = CreateDialogParamW(
            GetModuleHandleW(null()),
            100 as _,
            null_mut(),
            Some(dialog),
            0,
        );
        if hwnd.is_null() {
            return;
        }
        if open {
            show(hwnd);
        }
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            if msg.message == WM_KEYDOWN
                && msg.wParam == b'F' as usize
                && GetKeyState(VK_CONTROL as i32) < 0
            {
                panel(|v, _| v.focus_search());
                continue;
            }
            if IsDialogMessageW(hwnd, &msg) != 0 {
                continue;
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

pub use crate::language::tr;
