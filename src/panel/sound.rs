use super::*;
use crate::{
    audio::{self, Policy, Target},
    tray::panel,
};
use windows_sys::Win32::UI::Shell::DefSubclassProc;

#[derive(Default)]
pub(super) struct Table {
    pub config: audio::Config,
    pub live: audio::Live,
    pub rows: Vec<usize>,
    pub running: HashMap<String, bool>,
    pub drag: Option<(usize, u8)>,
    edge: Option<usize>,
}
pub(super) unsafe fn columns(width: i32, view: &View) -> [i32; 7] {
    let mode = width * 27 / 100 + scale(120);
    let mut x = [
        0,
        width * 27 / 100,
        mode,
        mode + scale(184),
        width * 78 / 100,
        width - scale(39),
        width,
    ];
    let min = [0, 140, 94, 142, 155, 95].map(|n| scale(n));
    for i in 1..=4 {
        let desired = view.audio_edges[i - 1];
        let edge = if desired == 0 {
            x[i]
        } else {
            scale(desired.clamp(1, 8192))
        };
        let left = x[i - 1] + min[i];
        x[i] = edge.clamp(left, (x[5] - min[i + 1..].iter().sum::<i32>()).max(left));
    }
    x
}
pub(super) unsafe fn slider(c: [i32; 7]) -> (i32, i32) {
    (c[3] + scale(14), c[4] - scale(63))
}
pub(super) unsafe extern "system" fn header(
    h: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    if !matches!(
        msg,
        WM_SETCURSOR
            | WM_LBUTTONDOWN
            | WM_LBUTTONUP
            | WM_LBUTTONDBLCLK
            | WM_CAPTURECHANGED
            | WM_MOUSEMOVE
    ) {
        return DefSubclassProc(h, msg, wp, lp);
    }
    let mut pt = input::coords(lp);
    let mut r = RECT::default();
    GetClientRect(h, &mut r);
    if msg == WM_SETCURSOR {
        GetCursorPos(&mut pt);
        ScreenToClient(h, &mut pt);
    }
    let mut hit = false;
    panel(|v, _| {
        let x = columns(r.right, &v.view);
        let edge = (1..=4).find(|&i| (pt.x - x[i]).abs() <= scale(6));
        hit = edge.is_some() || v.sound.edge.is_some();
        match msg {
            WM_LBUTTONDOWN if hit => {
                v.sound.edge = edge;
                SetCapture(h);
            }
            WM_LBUTTONUP | WM_CAPTURECHANGED => {
                v.sound.edge = None;
                if GetCapture() == h {
                    ReleaseCapture();
                }
            }
            WM_MOUSEMOVE | WM_LBUTTONDBLCLK => {
                let reset = msg == WM_LBUTTONDBLCLK;
                if let Some(i) = if reset { edge } else { v.sound.edge } {
                    v.view.audio_edges[i - 1] = if reset {
                        0
                    } else {
                        (pt.x * 96 / crate::tray::dpi()).clamp(1, 8192)
                    };
                    v.invalidate(AUDIO_HEAD);
                    v.invalidate(MIXER);
                }
            }
            _ => {}
        }
    });
    if msg == WM_SETCURSOR && hit {
        SetCursor(LoadCursorW(null_mut(), IDC_SIZEWE));
        return 1;
    }
    DefSubclassProc(h, msg, wp, lp)
}
impl Panel {
    pub(super) unsafe fn sound_refresh(&mut self, m: &Dashboard) {
        self.invalidate(AUDIO);
        if self.sound.drag.is_some() || self.menu_open {
            return;
        }
        self.sound.live = m.audio.live();
        if self.tab != AUDIO {
            return;
        }
        self.sound.config = m.audio.config.clone();
        self.invalidate(POWER);
        self.sound_filter(false);
    }
    pub(super) unsafe fn sound_filter(&mut self, reset: bool) {
        let list = self.h(MIXER);
        let top = SendMessageW(list, LB_GETTOPINDEX, 0, 0);
        let selected = SendMessageW(list, LB_GETCURSEL, 0, 0) as usize;
        let query = text(self.h(SEARCH)).trim().to_lowercase();
        let s = &mut self.sound;
        let previous = s.rows.get(selected).copied();
        s.rows = (0..s.config.targets.len())
            .filter(|&i| {
                let t = &s.config.targets[i];
                query.is_empty()
                    || t.name.to_lowercase().contains(&query)
                    || t.note.to_lowercase().contains(&query)
            })
            .collect();
        s.running.clear();
        for r in self.items.iter().filter(|r| r.pid() != 0) {
            let k = audio::name(&r.name).to_lowercase();
            *s.running.entry(k).or_default() |= r.pid() == self.foreground;
        }
        s.rows.sort_by_cached_key(|&i| {
            let key = s.config.targets[i].name.to_lowercase();
            s.running
                .get(&key)
                .copied()
                .or_else(|| s.live.apps.get(&key).map(|a| a.foreground))
                .map_or(2, |f| u8::from(!f))
        });
        if SendMessageW(list, LB_GETCOUNT, 0, 0) != s.rows.len() as isize {
            SendMessageW(list, LB_SETCOUNT, s.rows.len(), 0);
        }
        let idx = s
            .rows
            .iter()
            .position(|&i| Some(i) == previous)
            .unwrap_or(usize::MAX);
        if idx != selected {
            SendMessageW(list, LB_SETCURSEL, idx, 0);
        }
        if reset || idx != selected {
            SendMessageW(
                list,
                LB_SETTOPINDEX,
                if reset { 0 } else { top as usize },
                0,
            );
        }
        if s.rows.is_empty() {
            self.hide(MIXER);
            self.place(EMPTY, 0, scale(120), self.widths.iter().sum(), scale(42));
        } else {
            self.hide(EMPTY);
            ShowWindow(list, SW_SHOWNOACTIVATE);
            self.invalidate(MIXER);
        }
    }
    unsafe fn drag_volume(&mut self, m: &Dashboard, index: usize, x: i32, width: i32) {
        let (l, r) = slider(columns(width, &self.view));
        let value = (((x - l) * 100 + (r - l) / 2) / (r - l).max(1)).clamp(0, 100) as u8;
        self.preview_volume(m, index, value);
    }
    unsafe fn preview_volume(&mut self, m: &Dashboard, index: usize, value: u8) {
        if !m.audio.config.enabled {
            return;
        }
        if self.sound.drag == Some((index, value)) {
            return;
        }
        self.sound.drag = Some((index, value));
        let t = &self.sound.config.targets[index];
        m.audio.preview(Some((t.name.to_lowercase(), value)));
        self.invalidate(MIXER);
    }
}
pub(super) unsafe fn popup(brush: HBRUSH, app: &str) -> HMENU {
    let menu = input::popup_menu(brush);
    let mut current = None;
    panel(|_, m| {
        let cfg = &m.audio.config;
        current = cfg.index(app).map(|i| cfg.targets[i].clone());
    });
    for id in 50..=55 {
        let flags = match current.as_ref() {
            Some(t) if id == 50 + t.policy as usize => MF_CHECKED,
            None if id >= 54 => MF_GRAYED,
            Some(t) if id == 54 && t.volume.is_none() => MF_GRAYED,
            _ => 0,
        };
        AppendMenuW(menu, MF_OWNERDRAW | flags, id, null());
    }
    menu
}
pub(super) unsafe fn action(owner: HWND, app: String, action: i32) {
    if action == 53 {
        dialogs::audio(owner, Some(app));
        return;
    }
    if action == 0 {
        return;
    }
    panel(|v, m| {
        let mut cfg = m.audio.config.clone();
        let index = cfg.index(&app);
        match action {
            50..=52 => {
                let policy =
                    [Policy::Background, Policy::Always, Policy::Allow][(action - 50) as usize];
                if let Some(i) = index {
                    cfg.targets[i].policy = policy;
                } else {
                    if cfg.targets.len() >= cfg.limit {
                        m.record("Audio", &app, 0, "앱 등록 한도에 도달했습니다.");
                        return;
                    }
                    cfg.targets.push(Target {
                        name: app.clone(),
                        policy,
                        volume: None,
                        note: String::new(),
                    });
                }
            }
            54 => {
                if let Some(i) = index {
                    cfg.targets[i].volume = None;
                }
            }
            55 => {
                if let Some(i) = index {
                    cfg.targets.remove(i);
                }
            }
            _ => return,
        }
        if !m.audio.save(cfg) {
            m.record("Audio", &app, 0, "오디오 설정 저장 실패");
        } else {
            m.record(
                "Audio",
                &app,
                0,
                crate::language::tr(input::menu_label(action as usize).unwrap()),
            );
        }
        v.sound_refresh(m);
    });
}
unsafe fn show(list: HWND, row: usize, mut at: POINT, edit: bool) {
    let owner = GetParent(list);
    let mut app = None;
    panel(|v, _| {
        if let Some(&i) = v.sound.rows.get(row) {
            app = Some(v.sound.config.targets[i].name.clone());
            v.menu_open = true;
        }
    });
    let Some(app) = app else { return };
    SendMessageW(list, LB_SETCURSEL, row, 0);
    let choice = if edit {
        53
    } else {
        ClientToScreen(list, &mut at);
        let brush = CreateSolidBrush(0x252525);
        input::track(owner, at, popup(brush, &app), brush)
    };
    panel(|v, _| v.menu_open = false);
    action(owner, app, choice);
}
pub(super) unsafe extern "system" fn subclass(
    list: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    let mut bounds = RECT::default();
    GetClientRect(list, &mut bounds);
    let pt = input::coords(lp);
    let volume_key = matches!(
        wp as u16,
        VK_LEFT | VK_RIGHT | VK_HOME | VK_END | VK_PRIOR | VK_NEXT
    );
    if msg == WM_KEYDOWN && volume_key {
        let row = SendMessageW(list, LB_GETCURSEL, 0, 0) as usize;
        panel(|v, m| {
            if let Some(&i) = v.sound.rows.get(row) {
                let app = &v.sound.config.targets[i];
                let value = v
                    .sound
                    .drag
                    .filter(|(j, _)| *j == i)
                    .map(|(_, v)| v)
                    .or(app.volume)
                    .or_else(|| {
                        v.sound
                            .live
                            .apps
                            .get(&app.name.to_lowercase())
                            .map(|a| a.volume)
                    })
                    .unwrap_or(100) as i32;
                let next = match wp as u16 {
                    VK_LEFT => value - 1,
                    VK_RIGHT => value + 1,
                    VK_HOME => 0,
                    VK_END => 100,
                    VK_PRIOR => value + 10,
                    _ => value - 10,
                };
                v.preview_volume(m, i, next.clamp(0, 100) as u8);
            }
        });
        return 0;
    }
    match msg {
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            let Some(row) = input::hit(list, pt) else {
                return 0;
            };
            SetFocus(list);
            SendMessageW(list, LB_SETCURSEL, row, 0);
            let mut cols = [0; 7];
            panel(|v, _| cols = columns(bounds.right, &v.view));
            let (l, r) = slider(cols);
            if pt.x >= l - scale(6) && pt.x <= r + scale(6) {
                SetCapture(list);
                panel(|v, m| {
                    if let Some(&i) = v.sound.rows.get(row) {
                        v.drag_volume(m, i, pt.x, bounds.right);
                    }
                });
            } else if (cols[2]..cols[3]).contains(&pt.x) {
                show(list, row, pt, false);
            } else if pt.x >= cols[4] || msg == WM_LBUTTONDBLCLK {
                show(list, row, pt, true);
            }
            return 0;
        }
        WM_MOUSEMOVE if GetCapture() == list => {
            panel(|v, m| {
                if let Some((i, _)) = v.sound.drag {
                    v.drag_volume(m, i, pt.x, bounds.right);
                }
            });
            return 0;
        }
        WM_LBUTTONUP | WM_CAPTURECHANGED | WM_CANCELMODE | WM_KILLFOCUS | WM_KEYUP
            if msg != WM_KEYUP || volume_key =>
        {
            panel(|v, m| {
                if let Some((i, value)) = v.sound.drag.take() {
                    let mut cfg = m.audio.config.clone();
                    if let Some(t) = cfg.targets.get_mut(i) {
                        t.volume = Some(value);
                        if !m.audio.save(cfg) {
                            m.record("Audio", "ProcDoze", 0, "오디오 설정 저장 실패");
                        }
                    }
                    m.audio.preview(None);
                    v.sound_refresh(m);
                }
            });
            if GetCapture() == list {
                ReleaseCapture();
            }
            if msg != WM_KILLFOCUS {
                return 0;
            }
        }
        WM_CONTEXTMENU => {
            if lp == -1 {
                let row = SendMessageW(list, LB_GETCURSEL, 0, 0) as usize;
                let mut rect = RECT::default();
                SendMessageW(list, LB_GETITEMRECT, row, &mut rect as *mut _ as isize);
                show(
                    list,
                    row,
                    POINT {
                        x: scale(24),
                        y: rect.bottom,
                    },
                    false,
                );
            } else {
                let mut at = pt;
                ScreenToClient(list, &mut at);
                if let Some(row) = input::hit(list, at) {
                    show(list, row, at, false);
                }
            }
            return 0;
        }
        WM_GETDLGCODE if wp == VK_RETURN as usize => return DLGC_WANTALLKEYS as isize,
        WM_KEYDOWN if wp == VK_RETURN as usize || wp == VK_F2 as usize => {
            show(
                list,
                SendMessageW(list, LB_GETCURSEL, 0, 0) as usize,
                pt,
                true,
            );
            return 0;
        }
        _ => {}
    }
    DefSubclassProc(list, msg, wp, lp)
}
