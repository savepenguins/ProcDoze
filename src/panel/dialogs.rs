use super::*;
use crate::{startup, tray::panel};
use windows_sys::Win32::{Graphics::Dwm::*, System::LibraryLoader::GetModuleHandleW};

const START: i32 = 201;
const AUTO: i32 = 202;
const RESET_VIEW: i32 = 203;
const ERROR: i32 = 204;
const ENABLE_AUTO_DOZE: i32 = 205;
const FILE_LOG: i32 = 208;
unsafe fn check(h: HWND, id: i32, on: bool) {
    let item = GetDlgItem(h, id);
    SetWindowLongPtrW(item, GWLP_USERDATA, on as isize);
    InvalidateRect(item, null(), 0);
}
unsafe fn checked(h: HWND, id: i32) -> bool {
    GetWindowLongPtrW(GetDlgItem(h, id), GWLP_USERDATA) != 0
}
unsafe fn error(h: HWND, msg: &str) {
    set(GetDlgItem(h, ERROR), msg);
}
unsafe fn initialize(h: HWND, auto_doze: bool) {
    DwmSetWindowAttribute(
        h,
        DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
        (&1i32 as *const i32).cast(),
        4,
    );
    if auto_doze {
        panel(|v, _| {
            check(h, ENABLE_AUTO_DOZE, v.config.balance);
            for (i, n) in numbers(&v.config).into_iter().enumerate() {
                let id = 40 + i as i32;
                let input = GetDlgItem(h, id);
                SetWindowTheme(input, w!("DarkMode_Explorer"), null());
                SendMessageW(input, EM_SETLIMITTEXT, 10, 0);
                SetDlgItemInt(h, id, n, 0);
            }
        });
    } else {
        SetWindowTheme(GetDlgItem(h, 219), w!("DarkMode_Explorer"), null());
        SendDlgItemMessageW(h, 219, EM_SETLIMITTEXT, 3, 0);
        panel(|v, m| {
            SetDlgItemInt(h, 219, m.audio.config.limit as u32, 0);
            check(h, AUTO, v.view.auto_pause);
            check(h, FILE_LOG, v.view.logging);
        });
        if let Some(on) = startup::enabled(None) {
            SetWindowLongPtrW(h, GWLP_USERDATA, on as isize);
            check(h, START, on);
        } else {
            EnableWindow(GetDlgItem(h, START), 0);
            error(h, "자동 실행 상태를 읽을 수 없습니다.");
        }
    }
}
unsafe fn balance(h: HWND) -> Result<(), String> {
    let mut values = [0u32; 6];
    for (i, v) in values.iter_mut().enumerate() {
        *v = text(GetDlgItem(h, 40 + i as i32))
            .parse()
            .map_err(|_| "숫자를 확인하세요.")?;
    }
    let [total, per_process, delay_ms, restore, min_ms, max_ms] = values;
    if !(1..=100).contains(&total)
        || !(1..=100).contains(&per_process)
        || !(1..=per_process).contains(&restore)
    {
        return Err("사용률은 1~100%, 복원값은 개별 CPU 이하여야 합니다.".into());
    }
    if max_ms != 0 && max_ms < min_ms {
        return Err("최대 유지 시간은 최소 유지 시간 이상이어야 합니다.".into());
    }
    let edit = Edit::Balance {
        enabled: checked(h, ENABLE_AUTO_DOZE),
        total,
        per_process,
        delay_ms,
        restore,
        min_ms,
        max_ms,
    };
    let mut result = Err("설정을 읽을 수 없습니다.".into());
    panel(|v, m| {
        result = m.settings(Some(edit)).map(|(cfg, rules)| {
            v.config = cfg;
            v.rules = rules;
            v.invalidate(BALANCE);
            v.invalidate(STATUS);
        });
    });
    result
}
unsafe fn preferences(h: HWND) -> Result<(), String> {
    let limit = text(GetDlgItem(h, 219))
        .parse::<usize>()
        .ok()
        .filter(|n| (1..=100).contains(n))
        .ok_or("등록 한도 1–100")?;
    let mut next = View::default();
    let mut dirty = false;
    panel(|v, _| {
        next = v.view.clone();
        dirty = v.dirty;
    });
    if checked(h, RESET_VIEW) {
        if dirty {
            return Err("편집 중인 규칙을 먼저 적용하거나 취소하세요.".into());
        }
        next = View::default();
    }
    next.auto_pause = checked(h, AUTO);
    next.logging = checked(h, FILE_LOG);
    let old = GetWindowLongPtrW(h, GWLP_USERDATA) != 0;
    let on = checked(h, START);
    let changed = IsWindowEnabled(GetDlgItem(h, START)) != 0 && on != old;
    if changed && startup::enabled(Some(on)) != Some(on) {
        return Err("자동 실행 설정을 변경하지 못했습니다.".into());
    }
    if next.save().is_err() {
        if changed {
            startup::enabled(Some(old));
        }
        return Err("설정을 저장하지 못했습니다.".into());
    }
    let mut saved = true;
    panel(|v, m| {
        if m.audio.config.limit != limit {
            let mut cfg = m.audio.config.clone();
            cfg.limit = limit;
            saved = m.audio.save(cfg);
        }
        m.logging = next.logging;
        if !next.auto_pause {
            v.resume_auto();
        }
        v.view = next;
        v.loaded = v.view.clone();
        v.layout();
    });
    if !saved {
        return Err("오디오 설정 저장 실패".into());
    }
    Ok(())
}
unsafe fn draw_button(d: &DRAWITEMSTRUCT) {
    let dc = d.hDC;
    let saved = SaveDC(dc);
    SelectObject(dc, SendMessageW(d.hwndItem, WM_GETFONT, 0, 0) as _);
    let mut r = d.rcItem;
    let id = d.CtlID as i32;
    let toggle = matches!(id, START | AUTO | ENABLE_AUTO_DOZE | FILE_LOG);
    let picked = GetWindowLongPtrW(d.hwndItem, GWLP_USERDATA) != 0;
    let bg = if toggle {
        0x202020
    } else if d.itemState & ODS_SELECTED != 0 {
        0x444444
    } else if id == IDOK || picked {
        0x684c28
    } else {
        0x363636
    };
    let brush = GetStockObject(DC_BRUSH);
    SetDCBrushColor(dc, bg);
    FillRect(dc, &r, brush);
    if !toggle {
        SetDCBrushColor(
            dc,
            if id == IDOK || picked {
                0xc79a63
            } else {
                0x515151
            },
        );
        FrameRect(dc, &r, brush);
    } else {
        let size = scale(15);
        let y = (r.bottom - size) / 2;
        let box_rect = RECT {
            left: 0,
            top: y,
            right: size,
            bottom: y + size,
        };
        SetDCBrushColor(dc, if picked { 0xf8c487 } else { 0x9a9a9a });
        FrameRect(dc, &box_rect, brush);
        if picked {
            FillRect(dc, &box_rect, brush);
            SelectObject(dc, GetStockObject(DC_PEN));
            SetDCPenColor(dc, 0x201a16);
            for dy in 0..2 {
                MoveToEx(dc, scale(3), y + scale(7) + dy, null_mut());
                LineTo(dc, scale(6), y + scale(10) + dy);
                LineTo(dc, scale(12), y + scale(4) + dy);
            }
        }
        r.left = size + scale(9);
    }
    SetBkMode(dc, TRANSPARENT as i32);
    SetTextColor(
        dc,
        if IsWindowEnabled(d.hwndItem) == 0 {
            0x909090
        } else {
            0xf0f0f0
        },
    );
    let s = wide(&text(d.hwndItem));
    DrawTextW(
        dc,
        s.as_ptr(),
        -1,
        &mut r,
        DT_VCENTER | DT_SINGLELINE | if toggle { DT_LEFT } else { DT_CENTER },
    );
    if d.itemState & (ODS_FOCUS | ODS_NOFOCUSRECT) == ODS_FOCUS {
        InflateRect(&mut r, -2, -2);
        DrawFocusRect(dc, &r);
    }
    RestoreDC(dc, saved);
}
unsafe extern "system" fn translate(h: HWND, _: LPARAM) -> i32 {
    let title = text(h);
    let label = crate::language::tr(&title);
    if label != title {
        set(h, label)
    }
    1
}
unsafe extern "system" fn dialog(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> isize {
    if msg == WM_INITDIALOG && !crate::language::korean() {
        translate(h, 0);
        EnumChildWindows(h, Some(translate), 0);
    }
    match msg {
        WM_INITDIALOG if !GetDlgItem(h, 212).is_null() => {
            DwmSetWindowAttribute(
                h,
                DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
                (&1i32 as *const i32).cast(),
                4,
            );
            for id in [212, 216, 217] {
                let edit = GetDlgItem(h, id);
                SetWindowTheme(edit, w!("DarkMode_Explorer"), null());
                SendMessageW(edit, EM_SETLIMITTEXT, if id == 216 { 3 } else { 255 }, 0);
            }
            let app = &*(lp as *const Option<String>);
            let mut policy = 0;
            if let Some(name) = app {
                set(GetDlgItem(h, 212), name);
                SendDlgItemMessageW(h, 212, EM_SETREADONLY, 1, 0);
                panel(|_, m| {
                    let cfg = &m.audio.config;
                    if let Some(i) = cfg.index(name) {
                        let t = &cfg.targets[i];
                        policy = t.policy as i32;
                        set(GetDlgItem(h, 217), &t.note);
                        if let Some(v) = t.volume {
                            set(GetDlgItem(h, 216), &v.to_string());
                        }
                    }
                });
            }
            check(h, 213 + policy, true);
        }
        WM_INITDIALOG if !GetDlgItem(h, 211).is_null() => {
            DwmSetWindowAttribute(
                h,
                DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
                (&1i32 as *const i32).cast(),
                4,
            );
            SetWindowTheme(GetDlgItem(h, 211), w!("DarkMode_Explorer"), null());
            SetDlgItemTextW(h, 211, lp as *const u16);
        }
        WM_INITDIALOG => initialize(h, lp != 0),
        WM_DRAWITEM => draw_button(&*(lp as *const DRAWITEMSTRUCT)),
        WM_COMMAND if (wp >> 16) == 0 => {
            let id = wp as i32;
            match id {
                213..=215 => {
                    for i in 213..=215 {
                        check(h, i, id == i);
                    }
                }
                218 => set(GetDlgItem(h, 216), ""),
                209 | 210 => {
                    if let Err(e) = transfer(h, id == 209) {
                        error(h, &e);
                    }
                }
                START | AUTO | RESET_VIEW | ENABLE_AUTO_DOZE | FILE_LOG => {
                    check(h, id, !checked(h, id));
                    if id == RESET_VIEW {
                        error(
                            h,
                            if checked(h, id) {
                                "적용하면 창 구성을 초기화합니다."
                            } else {
                                ""
                            },
                        );
                    }
                }
                IDCANCEL => {
                    EndDialog(h, 0);
                }
                IDOK => {
                    let result = if !GetDlgItem(h, 212).is_null() {
                        save_audio(h)
                    } else if GetDlgItem(h, ENABLE_AUTO_DOZE).is_null() {
                        preferences(h)
                    } else {
                        balance(h)
                    };
                    match result {
                        Ok(()) => {
                            EndDialog(h, 1);
                        }
                        Err(e) => error(h, &e),
                    }
                }
                _ => return 0,
            }
        }
        WM_CTLCOLORDLG | WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT => {
            let color = if msg == WM_CTLCOLOREDIT {
                0x303030
            } else {
                0x202020
            };
            SetDCBrushColor(wp as _, color);
            SetBkColor(wp as _, color);
            let id = if msg == WM_CTLCOLORSTATIC {
                GetDlgCtrlID(lp as HWND)
            } else {
                0
            };
            SetTextColor(
                wp as _,
                match id {
                    ERROR => 0x77bbff,
                    206 | 207 => 0xf8c487,
                    _ => 0xe8e8e8,
                },
            );
            return GetStockObject(DC_BRUSH) as isize;
        }
        WM_CLOSE => {
            EndDialog(h, 0);
        }
        _ => return 0,
    }
    1
}
pub unsafe fn audio(owner: HWND, name: Option<String>) {
    if IsWindowEnabled(owner) != 0 {
        DialogBoxParamW(
            GetModuleHandleW(null()),
            104 as _,
            owner,
            Some(dialog),
            &name as *const _ as isize,
        );
    }
}
unsafe fn save_audio(h: HWND) -> Result<(), String> {
    use crate::audio::{Policy, Target};
    let raw = text(GetDlgItem(h, 212));
    let name = crate::audio::name(&raw);
    if !crate::config::valid_name(&name) || raw.contains('\\') {
        return Err("실행 파일을 확인하세요.".into());
    }
    let v = text(GetDlgItem(h, 216));
    let volume = if v.is_empty() {
        None
    } else {
        Some(
            v.parse::<u8>()
                .ok()
                .filter(|n| *n <= 100)
                .ok_or("볼륨 범위 0–100%")?,
        )
    };
    let policy = if checked(h, 214) {
        Policy::Always
    } else if checked(h, 215) {
        Policy::Allow
    } else {
        Policy::Background
    };
    let t = Target {
        name: name.clone(),
        policy,
        volume,
        note: text(GetDlgItem(h, 217)),
    };
    let mut result = Err("오디오 설정 저장 실패".into());
    panel(|v, m| {
        let mut cfg = m.audio.config.clone();
        if let Some(i) = cfg.index(&name) {
            if GetWindowLongPtrW(GetDlgItem(h, 212), GWL_STYLE) & ES_READONLY as isize == 0 {
                result = Err("이미 등록된 앱입니다.".into());
                return;
            }
            cfg.targets[i] = t;
        } else if cfg.targets.len() >= cfg.limit {
            result = Err("앱 등록 한도에 도달했습니다.".into());
            return;
        } else {
            cfg.targets.push(t);
        }
        if m.audio.save(cfg) {
            result = Ok(());
            v.sound_refresh(m);
            m.record("Audio", &name, 0, "오디오 설정 저장");
        }
    });
    result
}
pub unsafe fn show(owner: HWND, auto_doze: bool) {
    // Never borrow the panel across the nested dialog loop. The tray keeps
    // tracking foreground changes, logging events and publishing heartbeats.
    if IsWindowEnabled(owner) != 0 {
        DialogBoxParamW(
            GetModuleHandleW(null()),
            if auto_doze { 102 as _ } else { 101 as _ },
            owner,
            Some(dialog),
            auto_doze as isize,
        );
    }
}

pub(super) unsafe fn details(owner: HWND, s: &str) {
    let content = wide(s);
    DialogBoxParamW(
        GetModuleHandleW(null()),
        103 as _,
        owner,
        Some(dialog),
        content.as_ptr() as isize,
    );
}
unsafe fn transfer(h: HWND, import: bool) -> Result<(), String> {
    use windows_sys::Win32::UI::Controls::Dialogs::*;
    let mut dirty = false;
    panel(|v, _| dirty = v.dirty);
    if import && dirty {
        return Err("편집 중인 규칙을 먼저 적용하거나 취소하세요.".into());
    }
    let mut file = [0u16; 4096];
    let default = wide("ProcDoze.json");
    if !import {
        file[..default.len()].copy_from_slice(&default);
    }
    let filter = wide("ProcDoze (*.json)\0*.json\0");
    let mut dialog = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: h,
        lpstrFile: file.as_mut_ptr(),
        nMaxFile: file.len() as u32,
        lpstrDefExt: w!("json"),
        lpstrFilter: filter.as_ptr(),
        Flags: OFN_EXPLORER
            | OFN_NOCHANGEDIR
            | OFN_PATHMUSTEXIST
            | if import {
                OFN_FILEMUSTEXIST
            } else {
                OFN_OVERWRITEPROMPT
            },
        ..Default::default()
    };
    if (if import {
        GetOpenFileNameW(&mut dialog)
    } else {
        GetSaveFileNameW(&mut dialog)
    }) == 0
    {
        return Ok(());
    }
    let path = std::path::PathBuf::from(String::from_utf16_lossy(
        &file[..file.iter().position(|&v| v == 0).unwrap_or(file.len())],
    ));
    if !import {
        startup::read()?.save(&path).map_err(|e| e.to_string())?;
        error(h, "내보내기 완료");
        return Ok(());
    }
    let mut cfg = Config::load(&path)?;
    let ids = crate::process::topology().map_err(|e| e.to_string())?;
    let index = cfg.rules(&ids)?;
    let prev = startup::read()?;
    cfg.paused = prev.paused;
    let prompt = format!(
        "{} → {}    AutoDoze  {}\n{}",
        prev.profiles.len(),
        cfg.profiles.len(),
        if cfg.balance { "On" } else { "Off" },
        crate::tray::tr("저장된 규칙을 교체할까요?")
    );
    if MessageBoxW(
        h,
        wide(&prompt).as_ptr(),
        w!("ProcDoze"),
        MB_OKCANCEL | MB_DEFBUTTON2 | MB_ICONQUESTION,
    ) != IDOK
    {
        return Ok(());
    }
    prev.save(&startup::local("before-import.json"))
        .map_err(|e| e.to_string())?;
    startup::save(&cfg)?;
    panel(|v, m| {
        v.rules = cfg.profiles.clone();
        v.config = cfg;
        v.index = index;
        v.selected = Default::default();
        v.marked.clear();
        v.mode = RULE;
        v.live = 0;
        v.resume_auto();
        v.draft = Choice::default();
        v.controls();
        v.refresh(m, true);
        v.layout();
    });
    error(h, "가져오기 완료");
    Ok(())
}
