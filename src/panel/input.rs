use super::*;
use crate::tray::panel;
use windows_sys::Win32::{
    System::{DataExchange::*, Memory::*},
    UI::Shell::DefSubclassProc,
};

// Only the exact selected row is actionable. A right click in blank space is ignored.
pub(super) unsafe fn hit(list: HWND, point: POINT) -> Option<usize> {
    let mut bounds = RECT::default();
    GetClientRect(list, &mut bounds);
    if point.x < 0 || point.x >= bounds.right || point.y < 0 || point.y >= bounds.bottom {
        return None;
    }
    let i = SendMessageW(list, LB_GETTOPINDEX, 0, 0) as usize
        + (point.y / (SendMessageW(list, LB_GETITEMHEIGHT, 0, 0) as i32).max(1)) as usize;
    (i < SendMessageW(list, LB_GETCOUNT, 0, 0) as usize).then_some(i)
}
unsafe fn copy(owner: HWND, s: &str) {
    let value = wide(s);
    let mem = GlobalAlloc(GMEM_MOVEABLE, value.len() * 2);
    if mem.is_null() {
        return;
    }
    let buf = GlobalLock(mem).cast::<u16>();
    if !buf.is_null() {
        std::ptr::copy_nonoverlapping(value.as_ptr(), buf, value.len());
        GlobalUnlock(mem);
        if OpenClipboard(owner) != 0 {
            let copied = EmptyClipboard() != 0 && !SetClipboardData(13, mem).is_null();
            CloseClipboard();
            if copied {
                return;
            }
        }
    }
    GlobalFree(mem);
}
const ACTIONS: [&str; 8] = [
    "CPU Sets · 항상…",
    "Affinity · 항상…",
    "ProBalance 제외",
    "규칙 해제…",
    "이름 복사",
    "PID 복사",
    "우선순위 · 지금",
    "우선순위 · 항상",
];
pub(super) fn menu_label(id: usize) -> Option<&'static str> {
    match id {
        1..=8 => Some(ACTIONS[id - 1]),
        10..=14 | 20..=24 => Some(LEVELS[id % 10].2),
        25 => Some(priority_name(None)),
        30..=39 => Some(POLICIES[id - 30]),
        47 => Some("오디오"),
        50..=55 => Some(
            [
                "백그라운드 음소거",
                "항상 음소거",
                "음소거 예외",
                "앱 설정…",
                "볼륨 지정 해제",
                "등록 해제",
            ][id - 50],
        ),
        40..=46 => Some(
            [
                "CPU Sets · 지금…",
                "Affinity · 지금…",
                "이 경로에만 규칙 추가…",
                "속성 및 기록…",
                "파일 위치 열기",
                "종료…",
                "다시 시작…",
            ][id - 40],
        ),
        _ => None,
    }
}

pub(super) unsafe fn popup_menu(brush: HBRUSH) -> HMENU {
    let menu = CreatePopupMenu();
    let style = MENUINFO {
        cbSize: std::mem::size_of::<MENUINFO>() as u32,
        fMask: MIM_BACKGROUND,
        hbrBack: brush,
        ..Default::default()
    };
    SetMenuInfo(menu, &style);
    menu
}
unsafe fn levels(brush: HBRUSH, always: bool, selected: Option<Priority>) -> HMENU {
    let menu = popup_menu(brush);
    for (i, &(p, _, _)) in LEVELS.iter().enumerate() {
        let flags = if Some(p) == selected { MF_CHECKED } else { 0 };
        AppendMenuW(
            menu,
            MF_OWNERDRAW | flags,
            if always { 20 + i } else { 10 + i },
            null(),
        );
    }
    if always {
        let flags = if selected.is_none() { MF_CHECKED } else { 0 };
        AppendMenuW(menu, MF_OWNERDRAW | flags, 25, null());
    }
    menu
}
pub(super) unsafe fn track(owner: HWND, at: POINT, popup: HMENU, background: HBRUSH) -> i32 {
    let action = TrackPopupMenu(
        popup,
        TPM_RETURNCMD | TPM_RIGHTBUTTON,
        at.x,
        at.y,
        0,
        owner,
        null(),
    );
    DestroyMenu(popup);
    DeleteObject(background);
    action
}
pub unsafe fn priority_picker(owner: HWND) {
    let mut selected = None;
    panel(|v, _| {
        v.menu_open = true;
        v.pause_on_input();
        selected = v.draft.priority;
    });
    let mut r = RECT::default();
    GetWindowRect(GetDlgItem(owner, PRIORITY as i32), &mut r);
    let at = POINT {
        x: r.right - scale(172),
        y: r.bottom,
    };
    let brush = CreateSolidBrush(0x252525);
    let action = track(owner, at, levels(brush, true, selected), brush);
    panel(|v, _| {
        v.menu_open = false;
        if (20..=25).contains(&action) {
            v.draft.priority = LEVELS.get((action - 20) as usize).map(|l| l.0);
            v.controls();
        } else {
            v.resume_auto();
        }
    });
}
unsafe fn menu(list: HWND, mut at: POINT, keyboard: bool) {
    let owner = GetParent(list);
    let index = if keyboard {
        let n = SendMessageW(list, LB_GETCURSEL, 0, 0);
        if n < 0 {
            return;
        }
        let mut r = RECT::default();
        SendMessageW(list, LB_GETITEMRECT, n as usize, &mut r as *mut _ as isize);
        at = POINT {
            x: scale(40),
            y: r.bottom,
        };
        ClientToScreen(list, &mut at);
        n as usize
    } else {
        let mut local = at;
        ScreenToClient(list, &mut local);
        let Some(i) = hit(list, local) else {
            return;
        };
        i
    };
    let mut target = None;
    panel(|v, _| {
        if v.can_leave() && v.pick(index, false, false, false) {
            v.menu_open = true;
            target = Some((
                v.selected.clone(),
                v.draft.excluded,
                v.rules.contains_key(&v.selected.0),
                v.draft.priority,
                v.marked.len() > 1,
                v.current()
                    .and_then(|row| LEVELS.iter().find(|l| l.1 == row.base()).map(|l| l.0)),
            ));
        }
    });
    let Some(((name, pid), excluded, saved, fixed, multi, current)) = target else {
        return;
    };
    let background = CreateSolidBrush(0x252525);
    let popup = popup_menu(background);
    for id in [40usize, 1, 41, 2, 7, 8, 3, 47, 42, 4, 43, 44, 5, 6, 45, 46] {
        let flags = match id {
            3 if excluded => MF_CHECKED,
            4 if !saved || multi => MF_GRAYED,
            43..=47 if multi => MF_GRAYED,
            42 if multi || name.contains('\\') => MF_GRAYED,
            40..=42 | 44..=46 if pid == 0 => MF_GRAYED,
            6 | 7 if pid == 0 => MF_GRAYED,
            _ => 0,
        };
        if id == 47 {
            let sub = sound::popup(background, &crate::audio::name(&name));
            AppendMenuW(
                popup,
                MF_OWNERDRAW | MF_POPUP | flags,
                sub as usize,
                id as *const u16,
            );
        } else if id == 7 || id == 8 {
            let sub = levels(background, id == 8, if id == 8 { fixed } else { current });
            AppendMenuW(
                popup,
                MF_OWNERDRAW | MF_POPUP | flags,
                sub as usize,
                id as *const u16,
            );
        } else {
            AppendMenuW(popup, MF_OWNERDRAW | flags, id, null());
        }
    }
    let action = track(owner, at, popup, background);
    if (50..=55).contains(&action) {
        panel(|v, _| {
            v.menu_open = false;
            v.resume_auto();
        });
        sound::action(owner, crate::audio::name(&name), action);
        return;
    }
    let mut details = None;
    let confirm = if matches!(action, 45 | 46) {
        let msg = if action == 46 {
            "앱을 닫고 실행 파일을 인수 없이 다시 시작할까요?"
        } else {
            "앱에 종료를 요청할까요?"
        };
        MessageBoxW(
            owner,
            wide(msg).as_ptr(),
            wide(&name).as_ptr(),
            MB_OKCANCEL | MB_DEFBUTTON2 | MB_ICONQUESTION,
        ) == IDOK
    } else {
        true
    };
    panel(|v, m| {
        v.menu_open = false;
        if matches!(action, 0 | 5 | 6 | 43..=46) {
            v.resume_auto();
        }
        if v.selected.0 != name || v.selected.1 != pid {
            return;
        }
        match action {
            40 | 41 => v.live_editor(if action == 40 { SETS } else { AFF }, m),
            42 => {
                if let Some(path) = v.current().and_then(|r| r.process.as_ref()?.path()) {
                    v.edit(ADD);
                    set(v.h(NAME), &path);
                    v.draft.name = path.to_lowercase();
                    v.controls();
                } else {
                    v.resume_auto();
                    m.record("Path", &name, pid, "Access denied");
                }
            }
            43 => details = Some(v.details(m)),
            44 => {
                if let Some(path) = v.current().and_then(|r| r.process.as_ref()?.path()) {
                    let _ = std::process::Command::new("explorer.exe")
                        .arg(format!("/select,{path}"))
                        .spawn();
                } else {
                    m.record("Path", &name, pid, "Access denied");
                }
            }
            45 | 46 if confirm => {
                if let Some(p) = v.current().and_then(|r| r.process.as_ref()) {
                    if let Err(e) = super::actions::close_app(p, action == 46) {
                        m.record("Window", &name, pid, &e);
                    }
                }
            }
            1 | 2 | 4 => {
                v.edit(RULE);
                if action == 4 {
                    v.command(RESET, 0, m);
                }
                SendMessageW(
                    owner,
                    WM_CHANGEUISTATE,
                    (UIS_CLEAR | (UISF_HIDEFOCUS << 16)) as usize,
                    0,
                );
                SetFocus(v.h(match action {
                    1 => SETS,
                    2 => AFF,
                    _ => APPLY,
                }));
            }
            10..=14 => {
                v.resume_auto();
                let (priority, base, label) = LEVELS[(action - 10) as usize];
                let targets: Vec<_> = v.targets().iter().map(|r| r.pid()).collect();
                for p in v
                    .items
                    .iter_mut()
                    .filter_map(|r| r.process.as_mut())
                    .filter(|p| targets.contains(&p.pid))
                {
                    match p.set_priority(priority) {
                        Ok(_) => {
                            p.base = base;
                            m.record("Priority", &p.name, p.pid, label);
                        }
                        Err(e) => m.record("Priority", &p.name, p.pid, &format!("변경 실패  {e}")),
                    }
                }
                v.update_log(m);
                v.invalidate(LIST);
                v.invalidate(INFO);
            }
            3 | 20..=25 => {
                let open = v.view.side;
                if action == 3 {
                    v.draft.excluded = !excluded;
                } else {
                    v.draft.priority = LEVELS.get((action - 20) as usize).map(|l| l.0);
                }
                v.controls();
                v.apply(m);
                v.view.side = open || v.dirty;
                v.layout();
            }
            5 => copy(owner, config::basename(&name)),
            6 => copy(owner, &pid.to_string()),
            _ => {}
        }
    });
    if let Some(content) = details {
        super::dialogs::details(owner, &content);
    }
}
pub(super) fn coords(lp: LPARAM) -> POINT {
    POINT {
        x: lp as i16 as i32,
        y: (lp >> 16) as i16 as i32,
    }
}
pub(super) unsafe extern "system" fn subclass(
    h: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    id: usize,
    _: usize,
) -> LRESULT {
    let id = id as u32;
    if matches!(
        id,
        SEARCH | LOG | LOG_TITLE | SPLIT | MONITOR | STATUS | EMPTY
    ) && matches!(
        msg,
        WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_NCLBUTTONDOWN | WM_SETFOCUS
    ) {
        panel(|v, _| v.resume_auto());
    }
    if id == LOG && msg == WM_CONTEXTMENU {
        let mut at = coords(lp);
        if lp == -1 {
            GetCursorPos(&mut at);
        }
        let menu = CreatePopupMenu();
        for (i, s) in ["복사", "전체 복사", "로그 지우기"].iter().enumerate() {
            AppendMenuW(menu, MF_STRING, i + 1, wide(s).as_ptr());
        }
        let action = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            at.x,
            at.y,
            0,
            GetParent(h),
            null(),
        );
        DestroyMenu(menu);
        match action {
            1 => {
                SendMessageW(h, WM_COPY, 0, 0);
            }
            2 => copy(h, &text(h)),
            3 => panel(|v, m| {
                m.log.clear();
                m.serial += 1;
                v.update_log(m);
            }),
            _ => {}
        }
        return 0;
    }
    if id == LIST {
        match msg {
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                if let Some(index) = hit(h, coords(lp)) {
                    SetFocus(h);
                    panel(|v, _| {
                        v.pick(index, true, wp & 8 != 0, wp & 4 != 0);
                    });
                } else {
                    panel(|v, _| v.resume_auto());
                }
                return 0;
            }
            WM_RBUTTONDOWN => {
                if hit(h, coords(lp)).is_some() {
                    panel(|v, _| {
                        v.pause_on_input();
                    });
                } else {
                    panel(|v, _| v.resume_auto());
                }
                return 0;
            }
            WM_RBUTTONUP => {
                let mut pt = coords(lp);
                ClientToScreen(h, &mut pt);
                menu(h, pt, false);
                return 0;
            }
            WM_CONTEXTMENU => {
                menu(h, coords(lp), lp == -1);
                return 0;
            }
            WM_KEYDOWN
                if wp == VK_APPS as usize
                    || wp == VK_F10 as usize && GetKeyState(VK_SHIFT as i32) < 0 =>
            {
                menu(h, POINT::default(), true);
                return 0;
            }
            _ => {}
        }
    } else if matches!(id, SPLIT | LOG_TITLE) {
        let vertical = id == SPLIT;
        let cursor = if vertical { IDC_SIZEWE } else { IDC_SIZENS };
        match msg {
            WM_NCHITTEST => return HTCLIENT as isize,
            WM_SETCURSOR => {
                let mut r = RECT::default();
                let mut at = POINT::default();
                GetWindowRect(h, &mut r);
                GetCursorPos(&mut at);
                SetCursor(LoadCursorW(
                    null_mut(),
                    if vertical || at.x < r.right - scale(39) {
                        cursor
                    } else {
                        IDC_HAND
                    },
                ));
                return 1;
            }
            BM_CLICK if !vertical => {
                panel(|v, m| v.command(LOG_TITLE, 0, m));
                return 0;
            }
            WM_LBUTTONDOWN => {
                SetWindowLongPtrW(h, GWLP_USERDATA, (coords(lp).y + 1) as isize);
                SetCapture(h);
                return 0;
            }
            WM_MOUSEMOVE if GetCapture() == h && wp & 1 != 0 => {
                let mut pt = coords(lp);
                let start = GetWindowLongPtrW(h, GWLP_USERDATA) as i32;
                if !vertical && start > 0 && (pt.y + 1 - start).abs() < scale(3) {
                    return 0;
                }
                SetWindowLongPtrW(h, GWLP_USERDATA, 0);
                ClientToScreen(h, &mut pt);
                ScreenToClient(GetParent(h), &mut pt);
                panel(|v, _| v.resize(id, if vertical { pt.x } else { pt.y }));
                return 0;
            }
            WM_LBUTTONUP if GetCapture() == h => {
                let click = GetWindowLongPtrW(h, GWLP_USERDATA) > 0;
                ReleaseCapture();
                if !vertical && click {
                    panel(|v, m| v.command(LOG_TITLE, 0, m));
                }
                return 0;
            }
            _ => {}
        }
    }
    DefSubclassProc(h, msg, wp, lp)
}

const POLICIES: [&str; 10] = [
    "Boost · 지정 안 함",
    "Boost · 켜기",
    "Boost · 끄기",
    "EcoQoS · 지정 안 함",
    "EcoQoS · 켜기",
    "EcoQoS · 끄기",
    "I/O · 지정 안 함",
    "I/O · 보통",
    "I/O · 낮음",
    "I/O · 매우 낮음",
];
pub unsafe fn options(owner: HWND) {
    let mut t = config::Tuning::default();
    panel(|v, _| {
        v.menu_open = true;
        t = v.draft.tuning.clone()
    });
    let mut rect = RECT::default();
    GetWindowRect(GetDlgItem(owner, MORE as i32), &mut rect);
    let brush = CreateSolidBrush(0x252525);
    let popup = popup_menu(brush);
    let values = [None, Some(true), Some(false)];
    let ios = [None, Some(2), Some(1), Some(0)];
    for id in 30..=39 {
        let checked = match id {
            30..=32 => values[id - 30] == t.boost,
            33..=35 => values[id - 33] == t.eco,
            _ => ios[id - 36] == t.io,
        };
        AppendMenuW(
            popup,
            MF_OWNERDRAW | if checked { MF_CHECKED } else { 0 },
            id,
            null(),
        );
    }
    let id = track(
        owner,
        POINT {
            x: rect.right - scale(172),
            y: rect.bottom,
        },
        popup,
        brush,
    ) as usize;
    panel(|v, _| {
        v.menu_open = false;
        match id {
            30..=32 => v.draft.tuning.boost = values[id - 30],
            33..=35 => v.draft.tuning.eco = values[id - 33],
            36..=39 => v.draft.tuning.io = ios[id - 36],
            _ => {
                v.resume_auto();
                return;
            }
        }
        v.pause_on_input();
        v.controls();
    })
}
pub(super) unsafe extern "system" fn header(
    h: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    id: usize,
    _: usize,
) -> LRESULT {
    let index = id - COL as usize;
    let mut r = RECT::default();
    GetWindowRect(h, &mut r);
    let mut p = coords(lp);
    ClientToScreen(h, &mut p);
    let edge = index != 0 && p.x >= r.right - scale(6);
    match msg {
        WM_SETCURSOR => {
            let mut pt = POINT::default();
            GetCursorPos(&mut pt);
            if index != 0 && pt.x >= r.right - scale(6) {
                SetCursor(LoadCursorW(null_mut(), IDC_SIZEWE));
                return 1;
            }
        }
        WM_LBUTTONDOWN => {
            SetCapture(h);
            panel(|v, _| {
                v.resume_auto();
                v.drag = Some((index, p.x, r.right - r.left, edge))
            });
            return 0;
        }
        WM_MOUSEMOVE if GetCapture() == h => {
            panel(|v, _| {
                if let Some((i, x, width, true)) = v.drag {
                    v.view.custom[i] = ((width + p.x - x) * 96 / crate::tray::dpi()).clamp(52, 480);
                    v.layout();
                }
            });
            return 0;
        }
        WM_LBUTTONUP if GetCapture() == h => {
            ReleaseCapture();
            panel(|v, m| {
                let Some((i, x, _, false)) = v.drag.take() else {
                    return;
                };
                if (x - p.x).abs() < scale(4) {
                    v.command(id as u32, 0, m);
                    return;
                }
                if i == 0 {
                    return;
                }
                let mut bounds = RECT::default();
                for j in 1..8 {
                    GetWindowRect(v.h(COL + j as u32), &mut bounds);
                    if v.widths[j] != 0 && p.x >= bounds.left && p.x < bounds.right {
                        let a = v.view.order.iter().position(|&n| n == i).unwrap();
                        let b = v.view.order.iter().position(|&n| n == j).unwrap();
                        v.view.order.swap(a, b);
                        v.layout();
                        break;
                    }
                }
            });
            return 0;
        }
        WM_CONTEXTMENU => {
            let mut pos = coords(lp);
            if lp == -1 {
                GetCursorPos(&mut pos);
            }
            let menu = CreatePopupMenu();
            panel(|v, _| {
                v.resume_auto();
                for (i, label) in HEAD.iter().enumerate().skip(1) {
                    AppendMenuW(
                        menu,
                        MF_STRING | if v.view.hidden[i] { 0 } else { MF_CHECKED },
                        i,
                        wide(label).as_ptr(),
                    );
                }
            });
            AppendMenuW(menu, MF_SEPARATOR, 0, null());
            AppendMenuW(menu, MF_STRING, 8, wide("열 초기화").as_ptr());
            let choice = TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_RIGHTBUTTON,
                pos.x,
                pos.y,
                0,
                GetParent(h),
                null(),
            ) as usize;
            DestroyMenu(menu);
            panel(|v, _| {
                if choice == 8 {
                    v.view.order = View::default().order;
                    v.view.hidden = [false; 8];
                    v.view.custom = [0; 8];
                } else if choice > 0 {
                    v.view.hidden[choice] = !v.view.hidden[choice]
                }
                v.layout();
            });
            return 0;
        }
        _ => {}
    }
    DefSubclassProc(h, msg, wp, lp)
}
