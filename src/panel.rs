use crate::{
    config::{self, Config, Priority, Rules},
    dashboard::{Choice, Dashboard, Edit, Row},
    service::{CHANGED, FAILED, NO_FOCUS, PAUSED, WAIT_LASSO},
    tray::{scale, wide},
};
use std::{
    cell::RefCell,
    collections::{BTreeMap, HashMap, HashSet},
    ptr::{null, null_mut},
};
use windows_sys::{
    core::w,
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        UI::{
            Controls::*, Input::KeyboardAndMouse::*, Shell::ExtractIconExW, WindowsAndMessaging::*,
        },
    },
};
pub mod dialogs;
pub mod input;
mod paint;
pub mod sound;
const AUDIO: u32 = 13;
pub const MIXER: u32 = 63;
const AUDIO_HEAD: u32 = 64;
const POWER: u32 = 65;
pub const ADD_APP: u32 = 66;
mod actions;
use windows_sys::Win32::UI::Shell::SetWindowSubclass;

const ALL: u32 = 10;
const ACTIVE: u32 = 11;
const SAVED: u32 = 12;
const SEARCH: u32 = 14;
const PAUSE: u32 = 15;
const ADD: u32 = 16;
const RULE: u32 = 17;
pub const BALANCE: u32 = 18;
pub const LIST: u32 = 19;
const LOG: u32 = 20;
const LOG_TITLE: u32 = 21;
const STATUS: u32 = 22;
const INFO: u32 = 23;
const MONITOR: u32 = 24;
const NAME: u32 = 25;
const EXCLUDE: u32 = 26;
pub const PRIORITY: u32 = 27;
const RESET: u32 = 28;
const CANCEL: u32 = 29;
const APPLY: u32 = 30;
const NOTICE: u32 = 31;
const SETS_TITLE: u32 = 32;
const AFF_TITLE: u32 = 33;
const SELECT_ALL: u32 = 34;
const SELECT_NONE: u32 = 35;
const ALLOW_ALL: u32 = 36;
const ALLOW_NONE: u32 = 37;
const EMPTY: u32 = 38;
pub const MORE: u32 = 39;
pub const GEAR: u32 = 60;
const SPLIT: u32 = 61;
const CLOSE_PANEL: u32 = 62;
const COL: u32 = 52;
const HEAD: [&str; 8] = [
    "프로세스",
    "PID",
    "CPU %",
    "메모리",
    "우선순위",
    "CPU Sets",
    "Affinity",
    "제어 상태",
];
const SETS: u32 = 100;
const AFF: u32 = 164;
const BOTTOM: i32 = 25;
const LEVELS: [(Priority, i32, &str); 5] = [
    (Priority::High, 13, "높음"),
    (Priority::AboveNormal, 10, "보통 이상"),
    (Priority::Normal, 8, "보통"),
    (Priority::BelowNormal, 6, "보통 미만"),
    (Priority::Idle, 4, "낮음"),
];
fn priority_name(level: Option<Priority>) -> &'static str {
    LEVELS
        .iter()
        .find(|(p, ..)| Some(*p) == level)
        .map_or("지정 안 함", |v| v.2)
}

#[derive(Clone, Debug, serde::Deserialize, serde::Serialize, PartialEq)]
#[serde(default)]
pub struct View {
    auto_pause: bool,
    side: bool,
    folded: bool,
    width: i32,
    log: i32,
    pub logging: bool,
    pub rect: Option<[i32; 4]>,
    #[serde(skip_serializing_if = "zero_edges")]
    audio_edges: [i32; 4],
    order: [usize; 8],
    hidden: [bool; 8],
    custom: [i32; 8],
}
fn zero_edges(edges: &[i32; 4]) -> bool {
    *edges == [0; 4]
}
impl Default for View {
    fn default() -> Self {
        Self {
            auto_pause: true,
            side: false,
            folded: false,
            width: 314,
            log: 142,
            logging: false,
            rect: None,
            audio_edges: [0; 4],
            order: [0, 1, 2, 3, 4, 5, 6, 7],
            hidden: [false; 8],
            custom: [0; 8],
        }
    }
}
impl View {
    fn path() -> std::path::PathBuf {
        crate::startup::local("view.json")
    }
    pub fn load() -> Self {
        let mut view: Self = std::fs::read(Self::path())
            .or_else(|e| {
                if crate::startup::installed() {
                    std::fs::read(
                        crate::settings()
                            .parent()
                            .unwrap()
                            .parent()
                            .unwrap()
                            .join("view.json"),
                    )
                } else {
                    Err(e)
                }
            })
            .ok()
            .and_then(|s| serde_json::from_slice(&s).ok())
            .unwrap_or_default();
        let mut sorted = view.order;
        sorted.sort_unstable();
        if sorted != Self::default().order || view.order[0] != 0 {
            view.order = Self::default().order;
        }
        view.hidden[0] = false;
        view.custom = view.custom.map(|x| x.clamp(0, 600));
        view.width = view.width.clamp(275, 510);
        view.log = view.log.clamp(62, 4096);
        view
    }
    pub fn save(&self) -> std::io::Result<()> {
        let file = Self::path();
        let tmp = file.with_extension("tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(self)?)?;
        std::fs::rename(tmp, file)
    }
}

pub struct Panel {
    sound: sound::Table,
    parent: HWND,
    children: Vec<HWND>,
    font: HFONT,
    bold: HFONT,
    mono: HFONT,
    icons: RefCell<HashMap<String, HICON>>,
    count: u32,
    config: Config,
    rules: BTreeMap<String, Choice>,
    items: Vec<Row>,
    visible: Vec<usize>,
    counts: [usize; 3],
    tab: u32,
    sort: u32,
    desc: bool,
    paused: bool,
    auto_held: bool,
    pub view: View,
    loaded: View,
    pub menu_open: bool,
    symbols: HFONT,
    selected: (String, u32),
    mode: u32,
    draft: Choice,
    dirty: bool,
    notice: String,
    serial: Option<u64>,
    widths: [i32; 8],
    live: u32,
    live_ids: Vec<(u32, u64)>,
    physical: Vec<u8>,
    index: Rules,
    marked: HashSet<(String, u32, u64)>,
    drag: Option<(usize, i32, i32, bool)>,
    foreground: u32,
}
unsafe fn font(family: *const u16, height: i32, weight: i32) -> HFONT {
    CreateFontW(
        -scale(height),
        0,
        0,
        0,
        weight,
        0,
        0,
        0,
        DEFAULT_CHARSET as u32,
        0,
        0,
        CLEARTYPE_QUALITY as u32,
        0,
        family,
    )
}
unsafe fn text(h: HWND) -> String {
    let mut buf = vec![0u16; GetWindowTextLengthW(h) as usize + 1];
    let n = GetWindowTextW(h, buf.as_mut_ptr(), buf.len() as i32);
    String::from_utf16_lossy(&buf[..n as usize])
}
unsafe fn set(h: HWND, s: &str) {
    SetWindowTextW(h, wide(s).as_ptr());
}
fn numbers(c: &Config) -> [u32; 6] {
    [
        c.total,
        c.per_process,
        c.delay_ms,
        c.restore,
        c.min_ms,
        c.max_ms,
    ]
}

impl Panel {
    pub unsafe fn new(parent: HWND, m: &mut Dashboard) -> Result<Self, String> {
        let (config, rules) = m.settings(None)?;
        BufferedPaintInit();
        let view = View::load();
        let mut p = Self {
            sound: Default::default(),
            live: 0,
            live_ids: vec![],
            marked: HashSet::new(),
            drag: None,
            foreground: 0,
            physical: m.physical.clone(),
            index: config.rules(&m.ids)?,
            parent,
            children: vec![],
            font: font(w!("Segoe UI"), 13, 400),
            bold: font(w!("Segoe UI"), 13, 600),
            mono: font(w!("Consolas"), 14, 400),
            icons: RefCell::default(),
            count: m.ids.len() as u32,
            config,
            rules,
            items: vec![],
            visible: vec![],
            counts: [0; 3],
            tab: ALL,
            sort: 2,
            desc: true,
            paused: false,
            auto_held: false,
            loaded: view.clone(),
            view,
            menu_open: false,
            symbols: font(w!("Segoe Fluent Icons"), 16, 400),
            selected: Default::default(),
            mode: RULE,
            draft: Choice::default(),
            dirty: false,
            notice: String::new(),
            serial: None,
            widths: [0; 8],
        };
        for id in ALL..=SAVED {
            p.button(id, ["전체", "제어 중", "저장 규칙"][(id - ALL) as usize]);
        }
        p.button(AUDIO, "오디오");
        p.button(POWER, "오디오 제어");
        p.button(ADD_APP, "앱 추가");
        let header = p.create(AUDIO_HEAD, w!("STATIC"), "", 13 | 0x0100);
        SetWindowSubclass(header, Some(sound::header), 0, 0);
        let mixer = p.create(
            MIXER,
            w!("LISTBOX"),
            "",
            WS_TABSTOP
                | WS_VSCROLL
                | (LBS_NOTIFY
                    | LBS_NODATA
                    | LBS_OWNERDRAWFIXED
                    | LBS_NOINTEGRALHEIGHT
                    | LBS_DISABLENOSCROLL) as u32,
        );
        SendMessageW(mixer, LB_SETITEMHEIGHT, 0, scale(30) as isize);
        SetWindowSubclass(mixer, Some(sound::subclass), 0, 0);
        p.input(SEARCH, "이름 / PID", 0);
        p.button(PAUSE, "일시 정지");
        p.button(ADD, "규칙 추가");
        for (i, title) in HEAD.iter().enumerate() {
            p.button(COL + i as u32, title);
        }
        let list = p.create(
            LIST,
            w!("LISTBOX"),
            "",
            WS_TABSTOP
                | WS_VSCROLL
                | (LBS_NOTIFY
                    | LBS_NODATA
                    | LBS_OWNERDRAWFIXED
                    | LBS_NOINTEGRALHEIGHT
                    | LBS_DISABLENOSCROLL) as u32,
        );
        SendMessageW(list, LB_SETITEMHEIGHT, 0, scale(24) as isize);
        p.button(LOG_TITLE, "로그");
        let log = p.create(
            LOG,
            w!("EDIT"),
            "",
            WS_TABSTOP
                | WS_VSCROLL
                | (ES_READONLY | ES_MULTILINE | ES_AUTOVSCROLL | ES_NOHIDESEL) as u32,
        );
        SendMessageW(log, WM_SETFONT, p.mono as usize, 0);
        SendMessageW(log, EM_SETMARGINS, 3, scale(8) as isize);
        p.button(RULE, "프로세스 설정 창");
        p.button(GEAR, "설정");
        p.button(CLOSE_PANEL, "닫기");
        p.label(SPLIT, "");
        p.button(BALANCE, "ProBalance");
        p.input(NAME, "실행 파일 이름", 0);
        for (id, title) in [
            (SELECT_ALL, "전체"),
            (SELECT_NONE, "해제"),
            (ALLOW_ALL, "전체"),
            (ALLOW_NONE, "해제"),
            (PRIORITY, "우선순위"),
            (MORE, "추가 정책…"),
            (EXCLUDE, "ProBalance 제외"),
            (RESET, "규칙 해제"),
            (CANCEL, "취소"),
            (APPLY, "적용"),
        ] {
            p.button(id, title);
        }
        for start in [SETS, AFF] {
            for i in 0..p.count {
                p.button(start + i, &i.to_string());
            }
        }
        for id in [STATUS, INFO, MONITOR, NOTICE, SETS_TITLE, AFF_TITLE, EMPTY] {
            p.label(id, "");
        }
        for id in [SPLIT, LOG_TITLE, LIST, SEARCH, LOG, MONITOR, STATUS, EMPTY] {
            SetWindowSubclass(p.h(id), Some(input::subclass), id as usize, 0);
        }
        for id in COL..=59 {
            SetWindowSubclass(p.h(id), Some(input::header), id as usize, 0);
        }
        p.layout();
        Ok(p)
    }
    unsafe fn create(&mut self, id: u32, class: *const u16, s: &str, style: u32) -> HWND {
        let h = CreateWindowExW(
            0,
            class,
            wide(s).as_ptr(),
            WS_CHILD | style,
            0,
            0,
            0,
            0,
            self.parent,
            id as _,
            null_mut(),
            null(),
        );
        SetWindowTheme(h, w!("DarkMode_Explorer"), null());
        SendMessageW(h, WM_SETFONT, self.font as usize, 0);
        self.children.push(h);
        h
    }
    unsafe fn button(&mut self, id: u32, title: &str) {
        self.create(id, w!("BUTTON"), title, WS_TABSTOP | BS_OWNERDRAW as u32);
    }
    unsafe fn label(&mut self, id: u32, title: &str) {
        self.create(id, w!("STATIC"), title, 13); // SS_OWNERDRAW
    }
    unsafe fn input(&mut self, id: u32, placeholder: &str, style: i32) {
        let h = self.create(
            id,
            w!("EDIT"),
            "",
            WS_TABSTOP | (ES_AUTOHSCROLL | style) as u32,
        );
        SendMessageW(h, EM_SETLIMITTEXT, if style != 0 { 10 } else { 255 }, 0);
        SendMessageW(h, EM_SETCUEBANNER, 1, wide(placeholder).as_ptr() as isize);
        SendMessageW(h, EM_SETMARGINS, 3, scale(5) as isize * 65537);
    }
    unsafe fn h(&self, id: u32) -> HWND {
        GetDlgItem(self.parent, id as i32)
    }
    unsafe fn invalidate(&self, id: u32) {
        InvalidateRect(self.h(id), null(), 0);
    }
    unsafe fn place(&self, id: u32, x: i32, y: i32, width: i32, height: i32) {
        let h = self.h(id);
        SetWindowPos(
            h,
            null_mut(),
            x,
            y,
            width.max(1),
            height.max(1),
            SWP_NOZORDER | SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
        InvalidateRect(h, null(), 0);
    }
    unsafe fn hide(&self, id: u32) {
        ShowWindow(self.h(id), SW_HIDE);
    }
    pub unsafe fn focus_search(&mut self) {
        self.resume_auto();
        SetFocus(self.h(SEARCH));
        SendMessageW(self.h(SEARCH), EM_SETSEL, 0, -1);
    }
    pub fn busy(&self) -> bool {
        self.dirty || self.menu_open || self.sound.drag.is_some()
    }
    pub unsafe fn remember(&mut self) {
        let mut r = RECT::default();
        if IsIconic(self.parent) == 0
            && IsZoomed(self.parent) == 0
            && GetWindowRect(self.parent, &mut r) != 0
        {
            self.view.rect = Some([r.left, r.top, r.right - r.left, r.bottom - r.top]);
        }
    }
    pub unsafe fn rescale(&mut self) {
        let old = [self.font, self.bold, self.mono, self.symbols];
        self.font = font(w!("Segoe UI"), 13, 400);
        self.bold = font(w!("Segoe UI"), 13, 600);
        self.mono = font(w!("Consolas"), 14, 400);
        self.symbols = font(w!("Segoe Fluent Icons"), 16, 400);
        for h in &self.children {
            SendMessageW(
                *h,
                WM_SETFONT,
                if *h == self.h(LOG) {
                    self.mono
                } else {
                    self.font
                } as usize,
                0,
            );
        }
        SendMessageW(self.h(LIST), LB_SETITEMHEIGHT, 0, scale(24) as isize);
        SendMessageW(self.h(MIXER), LB_SETITEMHEIGHT, 0, scale(30) as isize);
        for f in old {
            DeleteObject(f);
        }
        self.layout();
    }
    pub unsafe fn layout(&mut self) {
        let mut r = RECT::default();
        GetClientRect(self.parent, &mut r);
        let w = r.right;
        let bottom = r.bottom - scale(BOTTOM);
        let (tools, top, grid) = (scale(56), scale(94), scale(120));
        let side = self.view.side && self.tab != AUDIO;
        let left = if side {
            w - scale(self.view.width)
                .clamp(scale(275), scale(510).min((w - scale(625)).max(scale(275))))
                - scale(6)
        } else {
            w
        };
        self.place(MONITOR, 0, 0, w - scale(186), tools);
        self.place(BALANCE, w - scale(178), scale(11), scale(124), scale(33));
        self.place(GEAR, w - scale(46), scale(11), scale(36), scale(33));
        for (i, (x, width)) in [(0, 94), (94, 100), (194, 110), (304, 106)]
            .into_iter()
            .enumerate()
        {
            self.place(ALL + i as u32, scale(x), tools, scale(width), top - tools);
        }
        let search = (w - scale(540)).clamp(scale(140), scale(255));
        self.place(
            SEARCH,
            w - scale(220) - search,
            tools + scale(9),
            search,
            scale(21),
        );
        self.place(
            PAUSE,
            w - scale(212),
            tools + scale(5),
            scale(77),
            scale(27),
        );
        self.place(ADD, w - scale(129), tools + scale(5), scale(77), scale(27));
        self.place(RULE, w - scale(46), tools + scale(5), scale(36), scale(27));
        let available = left
            - windows_sys::Win32::UI::HiDpi::GetSystemMetricsForDpi(
                SM_CXVSCROLL,
                crate::tray::dpi() as u32,
            );
        let mut widths = if available >= scale(1030) {
            [0, 80, 82, 110, 114, 130, 130, 142]
        } else if available >= scale(825) {
            [0, 64, 68, 94, 98, 102, 92, 121]
        } else {
            [0, 64, 68, 82, 82, 78, 74, 100]
        };
        if available < scale(708) {
            widths[3] = 0;
        }
        for (i, w) in widths.iter_mut().enumerate().skip(1) {
            if self.view.hidden[i] {
                *w = 0
            } else if self.view.custom[i] > 0 {
                *w = self.view.custom[i];
            }
        }
        self.widths = widths.map(|n| scale(n));
        let total = self.widths.iter().sum::<i32>();
        let free = (available - scale(130)).max(1);
        if total > free {
            for w in &mut self.widths {
                *w = *w * free / total;
            }
        }
        self.widths[0] = available - self.widths.iter().sum::<i32>();
        let mut x = 0;
        for i in self.view.order {
            let cx = self.widths[i];
            if cx > 0 {
                self.place(COL + i as u32, x, top, cx, grid - top);
            } else {
                self.hide(COL + i as u32);
            }
            x += cx;
        }
        let max_log = (bottom - grid - scale(26 + 24 * 5)).max(scale(64));
        let log_height = if self.view.folded {
            0
        } else {
            scale(self.view.log).clamp(scale(62), max_log)
        };
        let height = scale(if self.tab == AUDIO { 30 } else { 24 });
        let lines = ((bottom - grid - log_height - scale(26)) / height).max(1);
        let end = grid + lines * height;
        self.place(LIST, 0, grid, left, end - grid);
        if self.visible.is_empty() {
            self.hide(LIST);
            self.place(EMPTY, 0, grid, available, scale(42));
        } else {
            self.hide(EMPTY);
        }
        if self.tab == AUDIO {
            for id in COL..=59 {
                self.hide(id);
            }
            for id in [LIST, PAUSE, ADD, RULE] {
                self.hide(id);
            }
            self.place(
                POWER,
                w - scale(212),
                tools + scale(5),
                scale(113),
                scale(27),
            );
            self.place(
                ADD_APP,
                w - scale(93),
                tools + scale(5),
                scale(83),
                scale(27),
            );
            self.place(AUDIO_HEAD, 0, top, available, grid - top);
            self.place(MIXER, 0, grid, w, end - grid);
            self.sound_filter(false);
        } else {
            for id in [POWER, ADD_APP, AUDIO_HEAD, MIXER] {
                self.hide(id);
            }
        }
        self.place(
            LOG_TITLE,
            0,
            end,
            left,
            if self.view.folded {
                bottom - end
            } else {
                scale(26)
            },
        );
        if self.view.folded {
            self.hide(LOG);
        } else {
            let y = end + scale(26) + 1;
            self.place(LOG, 0, y, left, bottom - y);
        }
        self.place(STATUS, 0, bottom, w, r.bottom - bottom);
        if side {
            self.place(SPLIT, left, top, scale(6), bottom - top);
            let x = left + scale(18);
            let width = w - scale(12) - x;
            let buttons = bottom - scale(45);
            self.place(
                CLOSE_PANEL,
                w - scale(39),
                top + scale(3),
                scale(30),
                scale(26),
            );
            self.place(NOTICE, x, buttons - scale(26), width, scale(23));
            self.place(
                CANCEL,
                x + width - scale(150),
                buttons,
                scale(70),
                scale(29),
            );
            self.place(APPLY, x + width - scale(74), buttons, scale(74), scale(29));
            if self.mode == ADD {
                self.hide(INFO);
                self.place(NAME, x, top + scale(17), width - scale(29), scale(22));
            } else {
                self.hide(NAME);
                self.place(INFO, x, top + scale(4), width - scale(26), scale(56));
            }
            let cols = if self.count > 32 && width >= scale(250) {
                12
            } else if self.count > 12 {
                8
            } else {
                6
            };
            let rows = self.count.div_ceil(cols) as i32;
            let gap = scale(3);
            let mut y = top + scale(69);
            let height =
                ((buttons - y - scale(184)) / (rows.max(1) * 2)).clamp(scale(14), scale(34));
            for (base, label, select) in
                [(SETS, SETS_TITLE, SELECT_ALL), (AFF, AFF_TITLE, ALLOW_ALL)]
            {
                if self.live != 0 && self.live != base {
                    for id in [label, select, select + 1] {
                        self.hide(id);
                    }
                    for i in 0..self.count {
                        self.hide(base + i);
                    }
                    continue;
                }
                self.place(label, x, y, width - scale(85), scale(24));
                self.place(select, x + width - scale(82), y, scale(39), scale(24));
                self.place(select + 1, x + width - scale(41), y, scale(41), scale(24));
                y += scale(29);
                for i in 0..self.count {
                    let col = (i % cols) as i32;
                    let edge = |j| (width + gap) * j / (cols as i32);
                    self.place(
                        base + i,
                        x + edge(col),
                        y + height * (i / cols) as i32,
                        edge(col + 1) - edge(col) - gap,
                        height - gap,
                    );
                }
                y += height * rows + scale(13);
            }
            if self.live == 0 {
                self.place(PRIORITY, x, y, width, scale(29));
                self.place(EXCLUDE, x, y + scale(36), width - scale(104), scale(27));
                self.place(
                    MORE,
                    x + width - scale(100),
                    y + scale(36),
                    scale(100),
                    scale(27),
                );
                self.place(RESET, x, buttons, scale(86), scale(29));
            } else {
                for id in [PRIORITY, EXCLUDE, MORE, RESET] {
                    self.hide(id);
                }
            }
        } else {
            for id in [
                SPLIT,
                CLOSE_PANEL,
                INFO,
                NAME,
                PRIORITY,
                MORE,
                EXCLUDE,
                RESET,
                CANCEL,
                APPLY,
                NOTICE,
                SETS_TITLE,
                AFF_TITLE,
                SELECT_ALL,
                SELECT_NONE,
                ALLOW_ALL,
                ALLOW_NONE,
            ] {
                self.hide(id);
            }
            for i in 0..self.count {
                self.hide(SETS + i);
                self.hide(AFF + i);
            }
        }
        InvalidateRect(self.parent, null(), 1);
    }

    pub unsafe fn resize(&mut self, id: u32, at: i32) {
        let old = self.view.clone();
        let mut r = RECT::default();
        GetClientRect(self.parent, &mut r);
        if id == SPLIT {
            self.view.width = ((r.right - at) * 96 / crate::tray::dpi() - 3).clamp(
                275,
                510.min((r.right * 96 / crate::tray::dpi() - 631).max(275)),
            );
        } else {
            self.view.folded = false;
            self.view.log = ((r.bottom - at) * 96 / crate::tray::dpi() - BOTTOM - 13)
                .clamp(62, (r.bottom * 96 / crate::tray::dpi() - 291).max(62));
        }
        if self.view != old {
            self.layout();
        }
    }

    fn current(&self) -> Option<&Row> {
        self.items
            .iter()
            .find(|r| r.name == self.selected.0 && r.pid() == self.selected.1)
    }
    fn active_choice(&self) -> Choice {
        self.rules
            .get(&self.selected.0)
            .cloned()
            .unwrap_or_else(|| Choice {
                name: self.selected.0.clone(),
                ..Choice::default()
            })
    }
    unsafe fn update_log(&mut self, m: &Dashboard) {
        if self.serial == Some(m.serial) {
            return;
        }
        let h = self.h(LOG);
        let first = SendMessageW(h, EM_GETFIRSTVISIBLELINE, 0, 0);
        let mut a = 0u32;
        let mut b = 0u32;
        SendMessageW(
            h,
            EM_GETSEL,
            &mut a as *mut _ as usize,
            &mut b as *mut _ as isize,
        );
        let mut info = SCROLLINFO {
            cbSize: std::mem::size_of::<SCROLLINFO>() as u32,
            fMask: SIF_ALL,
            ..Default::default()
        };
        GetScrollInfo(h, SB_VERT, &mut info);
        let follow =
            self.serial.is_none() || (a == b && info.nPos + info.nPage as i32 >= info.nMax);
        let log = std::iter::once(&m.start)
            .chain(&m.log)
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join("\r\n");
        set(h, &log);
        if follow {
            let len = GetWindowTextLengthW(h);
            SendMessageW(h, EM_SETSEL, len as usize, len as isize);
            SendMessageW(h, EM_SCROLLCARET, 0, 0);
        } else {
            SendMessageW(h, EM_SETSEL, a as usize, b as isize);
            SendMessageW(
                h,
                EM_LINESCROLL,
                0,
                first - SendMessageW(h, EM_GETFIRSTVISIBLELINE, 0, 0),
            );
        }
        self.serial = Some(m.serial);
    }
    pub unsafe fn refresh(&mut self, m: &mut Dashboard, force: bool) {
        self.sound_refresh(m);
        self.foreground = m.foreground;
        self.update_log(m);
        self.invalidate(STATUS);
        self.invalidate(MONITOR);
        if self.paused || self.menu_open {
            if !force {
                // A selection made before the second sample should not leave
                // the CPU column empty. Fill it once without moving any rows.
                if self.items.iter().all(|r| r.cpu.is_none()) {
                    if let Ok(rows) = m.snapshot() {
                        let usage: HashMap<_, _> = rows
                            .iter()
                            .filter_map(|r| {
                                let p = r.process.as_ref()?;
                                Some(((p.pid, p.created), r.cpu?))
                            })
                            .collect();
                        for r in &mut self.items {
                            if let Some(p) = &r.process {
                                r.cpu = usage.get(&(p.pid, p.created)).copied();
                            }
                        }
                        self.invalidate(LIST);
                        self.invalidate(INFO);
                    }
                } else {
                    m.paused_sample();
                }
                return;
            }
            self.items.retain(|r| r.process.is_some());
        } else {
            self.items = match m.snapshot() {
                Ok(rows) => rows,
                Err(e) => {
                    self.message(e);
                    return;
                }
            };
        }
        if !self.index.paths.is_empty() {
            for r in &mut self.items {
                if let Some(p) = &r.process {
                    let mut path = None;
                    let name = self.index.key(&self.config, p, &mut path);
                    if r.name != name {
                        r.name = name.to_owned();
                    }
                }
            }
        }
        self.marked.retain(|id| {
            self.items
                .iter()
                .any(|r| r.pid() == id.1 && r.name == id.0 && r.created() == id.2)
        });
        let names: HashSet<_> = self.items.iter().map(|r| r.name.as_str()).collect();
        let offline: Vec<_> = self
            .rules
            .keys()
            .filter(|k| !names.contains(k.as_str()))
            .map(|n| Row {
                name: n.clone(),
                process: None,
                cpu: None,
                flags: 0,
            })
            .collect();
        self.items.extend(offline);
        self.counts = [
            self.items.len(),
            self.items.iter().filter(|p| p.managed()).count(),
            self.rules.len(),
        ];
        for id in ALL..=SAVED {
            self.invalidate(id);
        }
        if self.current().is_none() {
            if let Some(row) = self.items.iter().find(|p| p.name == self.selected.0) {
                if self.live == 0 {
                    self.selected.1 = row.pid();
                }
            } else if !self.dirty && self.mode == RULE {
                self.selected = Default::default();
            }
        }
        self.filter(force);
        self.invalidate(INFO);
    }
    unsafe fn filter(&mut self, reset: bool) {
        if self.tab == AUDIO {
            if self.sound.drag.is_none() && !self.menu_open {
                self.sound_filter(reset);
            }
            return;
        }
        let list = self.h(LIST);
        let query = text(self.h(SEARCH)).trim().to_lowercase();
        let mut seen = HashSet::new();
        self.visible = (0..self.items.len())
            .filter(|&i| {
                let r = &self.items[i];
                if !query.is_empty()
                    && !r.name.contains(&query)
                    && !r.pid().to_string().contains(&query)
                {
                    return false;
                }
                match self.tab {
                    ACTIVE => r.managed(),
                    SAVED => self.rules.contains_key(&r.name) && seen.insert(r.name.as_str()),
                    _ => true,
                }
            })
            .collect();
        let priority = |r: &Row| {
            if r.flags != 0 {
                2
            } else if self.rules.contains_key(&r.name) {
                1
            } else {
                0
            }
        };
        self.visible.sort_unstable_by(|a, b| {
            let (x, y) = (&self.items[*a], &self.items[*b]);
            let ord = match self.sort {
                0 => x.name.cmp(&y.name),
                1 => x.pid().cmp(&y.pid()),
                2 if self.desc => (priority(x), x.cpu).cmp(&(priority(y), y.cpu)),
                2 => x.cpu.cmp(&y.cpu),
                3 => x.ram().cmp(&y.ram()),
                4 => x.base().cmp(&y.base()),
                5 => self
                    .rules
                    .get(&x.name)
                    .map(|r| &r.sets)
                    .cmp(&self.rules.get(&y.name).map(|r| &r.sets)),
                6 => self
                    .rules
                    .get(&x.name)
                    .map(|r| &r.affinity)
                    .cmp(&self.rules.get(&y.name).map(|r| &r.affinity)),
                _ => x.flags.cmp(&y.flags),
            };
            (if self.desc { ord.reverse() } else { ord })
                .then(x.name.cmp(&y.name))
                .then(x.pid().cmp(&y.pid()))
        });
        let old_top = SendMessageW(list, LB_GETTOPINDEX, 0, 0);
        let mut index = self.visible.iter().position(|&i| {
            let r = &self.items[i];
            r.name == self.selected.0 && r.pid() == self.selected.1
        });
        if self.mode == RULE
            && !self.dirty
            && index.is_none()
            && (reset || self.selected.0.is_empty())
        {
            if let Some(&i) = self.visible.first() {
                let r = &self.items[i];
                self.selected = (r.name.clone(), r.pid());
                self.draft = self.active_choice();
                self.controls();
                index = Some(0);
            }
        }
        if SendMessageW(list, LB_GETCOUNT, 0, 0) != self.visible.len() as isize {
            SendMessageW(list, LB_SETCOUNT, self.visible.len(), 0);
        }
        let sel = if self.mode != RULE {
            -1
        } else {
            index.map_or(-1, |i| i as isize)
        };
        if SendMessageW(list, LB_GETCURSEL, 0, 0) != sel {
            SendMessageW(list, LB_SETCURSEL, sel as usize, 0);
        }
        SendMessageW(
            list,
            LB_SETTOPINDEX,
            if reset { 0 } else { old_top as usize },
            0,
        );
        if self.visible.is_empty() {
            self.hide(LIST);
            self.place(EMPTY, 0, scale(120), self.widths.iter().sum(), scale(42));
        } else {
            self.hide(EMPTY);
            ShowWindow(list, SW_SHOWNOACTIVATE);
        }
        self.invalidate(LIST);
        self.invalidate(INFO);
    }
    unsafe fn message(&mut self, msg: String) {
        self.notice = msg;
        self.invalidate(NOTICE);
    }
    unsafe fn controls(&mut self) {
        let problem = {
            self.dirty = self.draft
                != if self.mode == ADD {
                    Choice::default()
                } else {
                    self.active_choice()
                };
            if self.mode == ADD && self.dirty && !config::valid_name(&self.draft.name) {
                "실행 파일 이름을 확인하세요."
            } else if self.mode == ADD && self.rules.contains_key(&self.draft.name) {
                "이미 저장된 파일입니다."
            } else if self.mode == ADD && self.dirty && self.draft.empty() {
                "규칙을 선택하세요."
            } else if !self.draft.affinity.is_empty()
                && self
                    .draft
                    .sets
                    .iter()
                    .any(|n| !self.draft.affinity.contains(n))
            {
                "CPU Sets가 Affinity 범위를 벗어납니다."
            } else {
                ""
            }
        };
        if self.live != 0 {
            self.dirty = true;
        }
        let note = if !problem.is_empty() {
            problem.to_owned()
        } else if self.marked.len() > 1 {
            format!("{} selected", self.marked.len())
        } else {
            String::new()
        };
        self.message(note);
        let tune = &self.draft.tuning;
        set(
            self.h(MORE),
            if *tune == config::Tuning::default() {
                "추가 정책…"
            } else {
                "추가 정책 ●"
            },
        );
        let can_edit = self.mode != RULE || !self.selected.0.is_empty();
        for (id, ok) in [
            (APPLY, can_edit && self.dirty && problem.is_empty()),
            (CANCEL, self.dirty || self.mode == ADD),
            (
                RESET,
                self.mode == RULE && self.rules.contains_key(&self.selected.0),
            ),
        ] {
            EnableWindow(self.h(id), ok.into());
            self.invalidate(id);
        }
        set(self.h(PRIORITY), priority_name(self.draft.priority));
        for id in [RULE, BALANCE, EXCLUDE, INFO, MONITOR, PRIORITY, MORE] {
            self.invalidate(id);
        }
        for i in 0..self.count {
            self.invalidate(SETS + i);
            self.invalidate(AFF + i);
        }
    }
    unsafe fn edit(&mut self, mode: u32) {
        self.live = 0;
        self.live_ids.clear();
        self.mode = mode;
        self.view.side = true;
        if mode == ADD {
            self.marked.clear();
            self.draft = Choice::default();
            set(self.h(NAME), "");
        } else {
            self.draft = self.active_choice();
        }
        self.layout();
        self.controls();
        if mode == ADD {
            SetFocus(self.h(NAME));
        }
    }
    unsafe fn apply(&mut self, m: &mut Dashboard) {
        if self.live != 0 {
            match self.apply_now(m) {
                Ok(()) => {
                    self.edit(RULE);
                    self.resume_auto();
                    self.refresh(m, true);
                }
                Err(e) => self.message(e),
            }
            return;
        }
        match m.batch(self.edits()) {
            Err(e) => self.message(e),
            Ok((cfg, rules)) => {
                self.index = cfg.rules(&m.ids).unwrap_or_default();
                self.config = cfg;
                self.rules = rules;
                if self.mode == ADD {
                    self.selected = (self.draft.name.clone(), 0);
                    self.tab = SAVED;
                    set(self.h(SEARCH), "");
                }
                self.edit(RULE);
                self.resume_auto();
                self.refresh(m, true);
            }
        }
    }
    unsafe fn set_pause(&mut self, paused: bool, auto: bool) {
        self.paused = paused;
        self.auto_held = auto;
        set(self.h(PAUSE), if paused { "재개" } else { "일시 정지" });
        self.invalidate(PAUSE);
        self.invalidate(STATUS);
    }
    pub unsafe fn resume_auto(&mut self) {
        if self.auto_held {
            self.set_pause(false, false);
        }
    }
    unsafe fn pause_on_input(&mut self) {
        if self.view.auto_pause && !self.paused {
            self.set_pause(true, true);
        }
    }
    unsafe fn can_leave(&mut self) -> bool {
        if !self.dirty {
            return true;
        }
        self.message("변경 사항을 적용하거나 취소하세요.".into());
        self.filter(false);
        false
    }
    pub unsafe fn select(&mut self, n: usize, show: bool) -> bool {
        let Some(&i) = self.visible.get(n) else {
            return false;
        };
        let row = &self.items[i];
        let same = self.mode == RULE && row.pid() == self.selected.1 && row.name == self.selected.0;
        if self.dirty && !same {
            return self.can_leave();
        }
        self.pause_on_input();
        self.marked.clear();
        let row = &self.items[i];
        self.selected = (row.name.clone(), row.pid());
        if !self.dirty {
            if (show && !self.view.side) || self.mode != RULE {
                self.edit(RULE);
            } else {
                self.mode = RULE;
                self.draft = self.active_choice();
                self.controls();
            }
        }
        let list = self.h(LIST);
        if SendMessageW(list, LB_GETCURSEL, 0, 0) != n as isize {
            SendMessageW(list, LB_SETCURSEL, n, 0);
        }
        self.invalidate(LIST);
        true
    }
    pub unsafe fn command(&mut self, id: u32, code: u32, m: &mut Dashboard) {
        if code == EN_CHANGE {
            if id == SEARCH {
                self.marked.clear();
                self.filter(true);
            }
            if id == NAME {
                self.draft.name = text(self.h(NAME)).trim().to_lowercase();
                self.controls();
            }
            return;
        }
        if id == LIST && code != LBN_SELCHANGE || id != LIST && code != 0 {
            return;
        }
        if matches!(id, ALL..=AUDIO | COL..=59 | LOG_TITLE | CANCEL | CLOSE_PANEL)
            || (id == RULE && self.view.side)
        {
            self.resume_auto();
        }
        if matches!(id, ALL..=AUDIO | ADD | RULE | CLOSE_PANEL) && !self.can_leave() {
            return;
        }
        match id {
            LIST => {
                let n = SendMessageW(self.h(LIST), LB_GETCURSEL, 0, 0);
                self.select(n as usize, true);
            }
            POWER => {
                if !m.audio.toggle() {
                    m.record("Audio", "ProcDoze", 0, "오디오 설정 저장 실패");
                }
                self.sound_refresh(m);
            }
            ALL..=AUDIO => {
                let change = id == AUDIO || self.tab == AUDIO;
                self.marked.clear();
                self.tab = id;
                set(self.h(SEARCH), "");
                SendMessageW(
                    self.h(SEARCH),
                    EM_SETCUEBANNER,
                    1,
                    wide(if id == AUDIO {
                        "앱 / 메모"
                    } else {
                        "이름 / PID"
                    })
                    .as_ptr() as isize,
                );
                if change {
                    self.sound_refresh(m);
                    self.layout();
                }
                for id in ALL..=SAVED {
                    self.invalidate(id);
                }
                self.filter(true);
            }
            PAUSE => {
                self.set_pause(!self.paused, false);
                if !self.paused {
                    self.refresh(m, false);
                }
            }
            LOG_TITLE => {
                self.view.folded = !self.view.folded;
                self.layout();
            }
            COL..=59 => {
                self.desc = if id == COL + self.sort {
                    !self.desc
                } else {
                    id != COL
                };
                self.sort = id - COL;
                for i in 0..8 {
                    self.invalidate(COL + i);
                }
                self.filter(true);
            }
            RULE | CLOSE_PANEL if self.view.side => {
                self.view.side = false;
                self.mode = RULE;
                self.draft = self.active_choice();
                self.layout();
                self.filter(false);
                SetFocus(self.h(LIST));
            }
            ADD | RULE => {
                self.pause_on_input();
                self.edit(id);
                self.filter(false);
            }
            CANCEL => {
                self.edit(RULE);
                self.filter(false);
            }
            APPLY if self.dirty && IsWindowEnabled(self.h(id)) != 0 => self.apply(m),
            _ => {
                match id {
                    RESET => {
                        self.draft = Choice {
                            name: self.selected.0.clone(),
                            ..Choice::default()
                        }
                    }
                    EXCLUDE => self.draft.excluded = !self.draft.excluded,
                    SELECT_ALL => self.draft.sets = (0..self.count as usize).collect(),
                    SELECT_NONE => self.draft.sets.clear(),
                    ALLOW_ALL => self.draft.affinity = (0..self.count as usize).collect(),
                    ALLOW_NONE => self.draft.affinity.clear(),
                    SETS..=227 => {
                        let (values, n) = if id >= AFF {
                            (&mut self.draft.affinity, id - AFF)
                        } else {
                            (&mut self.draft.sets, id - SETS)
                        };
                        match values.binary_search(&(n as usize)) {
                            Ok(i) => {
                                values.remove(i);
                            }
                            Err(i) => values.insert(i, n as usize),
                        }
                    }
                    _ => return,
                }
                self.pause_on_input();
                self.controls();
            }
        }
    }
}
impl Drop for Panel {
    fn drop(&mut self) {
        if self.view != self.loaded {
            let _ = self.view.save();
        }
        unsafe {
            for h in &self.children {
                DestroyWindow(*h);
            }
            for icon in self.icons.get_mut().values() {
                if !icon.is_null() {
                    DestroyIcon(*icon);
                }
            }
            for f in [self.font, self.bold, self.mono, self.symbols] {
                DeleteObject(f);
            }
            BufferedPaintUnInit();
        }
    }
}
#[cfg(test)]
mod tests {
    use super::View;
    #[test]
    fn view_defaults_and_round_trip() {
        let mut prefs: View = serde_json::from_str("{}").unwrap();
        assert!(prefs.auto_pause && !prefs.side && !prefs.folded);
        prefs.side = true;
        prefs.auto_pause = false;
        prefs.width = 385;
        prefs.log = 196;
        assert_eq!(
            serde_json::from_slice::<View>(&serde_json::to_vec(&prefs).unwrap()).unwrap(),
            prefs
        );
    }
}
