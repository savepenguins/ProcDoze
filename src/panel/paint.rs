use super::*;

// Colors are written as RGB here and converted to COLORREF at the GDI boundary.
const BG: u32 = 0x202020;
const ROW: u32 = 0x191919;
const HEAD_BG: u32 = 0x292929;
const LINE: u32 = 0x3a3a3a;
const TEXT: u32 = 0xe5e5e5;
const DIM: u32 = 0xa9adb0;
const GREEN: u32 = 0x79dbac;
const BLUE: u32 = 0x87c4f8;
const AMBER: u32 = 0xf1bd6f;
const RED: u32 = 0xff9087;
fn color(c: u32) -> u32 {
    c.swap_bytes() >> 8
}

pub(super) fn cpus(list: &[usize]) -> String {
    let mut out = vec![];
    let mut i = 0;
    while i < list.len() {
        let first = list[i];
        while i + 1 < list.len() && list[i] + 1 == list[i + 1] {
            i += 1;
        }
        out.push(if list[i] == first {
            first.to_string()
        } else {
            format!("{first}–{}", list[i])
        });
        i += 1;
    }
    out.join(", ")
}
fn state(row: &Row, saved: Option<&Choice>) -> (&'static str, u32, u32) {
    use crate::engine::{DIFFERENT, ERRORS, TUNED, UNREADABLE};
    if row.flags & ERRORS != 0 {
        return ("적용 실패", RED, 0x492629);
    }
    if row.flags & UNREADABLE != 0 {
        return ("조회 불가", RED, 0x492629);
    }
    if row.flags & DIFFERENT != 0 {
        return ("불일치", AMBER, 0x42331f);
    }
    if row.flags & TUNED != 0 && row.flags & 2 == 0 {
        return ("정책 적용", GREEN, 0x183b31);
    }
    if row.flags & 16 != 0 {
        if let Some(fixed) = saved.and_then(|s| s.priority) {
            if LEVELS
                .iter()
                .any(|&(level, base, _)| level == fixed && base != row.base())
            {
                return ("우선순위 변경", AMBER, 0x42331f);
            }
        }
        return (
            if row.flags & 1 != 0 {
                "CPU + 우선순위"
            } else {
                "우선순위 적용"
            },
            GREEN,
            0x183b31,
        );
    }
    match row.flags & 3 {
        3 => ("CPU + AutoDoze", AMBER, 0x49391d),
        2 => ("AutoDoze", AMBER, 0x42331f),
        1 => ("CPU 적용", GREEN, 0x183b31),
        _ if row.process.is_none() => ("실행 대기", DIM, ROW),
        _ if saved.is_some_and(|c| {
            !c.sets.is_empty() || !c.affinity.is_empty() || c.priority.is_some()
        }) =>
        {
            ("적용 대기", DIM, ROW)
        }
        _ if saved.is_some_and(|c| c.excluded) => ("자동 조정 제외", DIM, ROW),
        _ => ("", DIM, ROW),
    }
}
fn priority(v: i32) -> String {
    if v == 24 {
        return crate::language::tr("실시간 등급").replace(" 등급", "");
    }
    LEVELS
        .iter()
        .find(|l| l.1 == v)
        .map_or_else(|| v.to_string(), |l| l.2.into())
}

struct Canvas {
    dc: HDC,
    w: i32,
    h: i32,
}
impl Canvas {
    unsafe fn rect(&self, x: i32, y: i32, w: i32, h: i32, c: u32) {
        SetDCBrushColor(self.dc, color(c));
        FillRect(
            self.dc,
            &RECT {
                left: x,
                top: y,
                right: x + w,
                bottom: y + h,
            },
            GetStockObject(DC_BRUSH),
        );
    }
    unsafe fn clear(&self, c: u32) {
        self.rect(0, 0, self.w, self.h, c);
    }
    unsafe fn text(&self, area: (i32, i32, i32, i32), s: &str, font: HFONT, c: u32, align: u32) {
        let (x, y, w, h) = area;
        let mut rect = RECT {
            left: x,
            top: y,
            right: x + w,
            bottom: y + h,
        };
        let buf = wide(s);
        SelectObject(self.dc, font);
        SetTextColor(self.dc, color(c));
        DrawTextW(
            self.dc,
            buf.as_ptr(),
            -1,
            &mut rect,
            DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS | align,
        );
    }
    unsafe fn line(&self, x: i32, w: i32, s: &str, font: HFONT, c: u32, align: u32) {
        self.text((x, 0, w, self.h), s, font, c, align);
    }
    unsafe fn center(&self, s: &str, font: HFONT, c: u32) {
        self.line(0, self.w, s, font, c, DT_CENTER);
    }
}
impl Panel {
    unsafe fn app_icon(&self, c: &Canvas, row: &Row, x: i32, y: i32, size: i32) {
        let mut icons = self.icons.borrow_mut();
        let icon = *icons.entry(row.name.clone()).or_insert_with(|| {
            let mut icon = null_mut();
            if let Some(p) = row.process.as_ref().filter(|p| p.name.ends_with(".exe")) {
                if let Some(path) = p.open(0).ok().and_then(|h| h.image_path()) {
                    if path.get(1) == Some(&(b':' as u16)) {
                        ExtractIconExW(path.as_ptr(), 0, null_mut(), &mut icon, 1);
                    }
                }
            }
            icon
        });
        if !icon.is_null() {
            DrawIconEx(c.dc, x, y, icon, size, size, 0, null_mut(), DI_NORMAL);
        } else {
            c.rect(x, y + 2, size, size - 4, 0x89959f);
            c.rect(x + 1, y + scale(5), size - 2, size - scale(5) - 3, 0x2c3540);
        }
    }
    unsafe fn row(&self, c: &Canvas, index: usize, selected: bool) {
        let Some(&i) = self.visible.get(index) else {
            c.clear(ROW);
            return;
        };
        let r = &self.items[i];
        let selected = selected || (!self.marked.is_empty() && self.marked.contains(&r.id()));
        let saved = self.rules.get(&r.name);
        let (state, tint, bg) = state(r, saved);
        let on = r.flags != 0;
        c.clear(if selected && !on { 0x253b50 } else { bg });
        if on || selected {
            c.rect(0, 0, scale(3), c.h, if on { tint } else { BLUE });
        }
        if selected && on {
            c.rect(0, 0, c.w, 1, BLUE);
            c.rect(0, c.h - 1, c.w, 1, BLUE);
        }
        let pad = scale(8);
        let icon = scale(16);
        self.app_icon(c, r, pad, (c.h - icon) / 2, icon);
        let mut x = 0;
        for j in self.view.order {
            let width = self.widths[j];
            if width == 0 {
                continue;
            }
            let numeric = (1..=3).contains(&j);
            let val = match j {
                0 if r.name.contains('\\') => {
                    &format!("{}  ·  {}", config::basename(&r.name), r.name)
                }
                0 => &r.name,
                4 if r.process.is_none() => saved
                    .and_then(|s| s.priority)
                    .map_or("—", |p| priority_name(Some(p))),
                1..=3 if r.process.is_none() => "—",
                1 => &r.pid().to_string(),
                2 => &r
                    .cpu
                    .map_or_else(|| "—".into(), |v| format!("{:.1}", v as f64 / 10.)),
                3 => &format!("{:.0} MB", r.ram() as f64 / 1048576.),
                4 => &priority(r.base()),
                5 => &saved.map_or_else(String::new, |s| cpus(&s.sets)),
                6 => &saved.map_or_else(String::new, |s| cpus(&s.affinity)),
                7 if r.pid() != 0 && r.pid() == self.foreground && state.is_empty() => "포그라운드",
                _ => state,
            };
            let fg = match j {
                0 | 7 if on => tint,
                0 | 7 if r.pid() != 0 && r.pid() == self.foreground => BLUE,
                1 | 7 => DIM,
                4 if r.flags & 2 != 0 => AMBER,
                4 if saved.is_some_and(|s| s.priority.is_some()) => GREEN,
                5 => GREEN,
                6 => BLUE,
                _ => TEXT,
            };
            let inset = if j == 0 { icon + pad * 2 } else { pad };
            let mut end = pad;
            if j == 0 && r.pid() != 0 && !self.sound.live.apps.is_empty() {
                if let Some(s) = self
                    .sound
                    .live
                    .apps
                    .get(&crate::audio::name(&r.name).to_lowercase())
                {
                    end += scale(20);
                    c.line(
                        x + width - end,
                        scale(20),
                        if s.muted { "\u{e74f}" } else { "\u{e767}" },
                        self.symbols,
                        if s.muted { AMBER } else { GREEN },
                        DT_CENTER,
                    );
                }
            }
            c.line(
                x + inset,
                width - inset - end,
                val,
                if on && (j == 0 || j == 7) {
                    self.bold
                } else {
                    self.font
                },
                fg,
                if numeric { DT_RIGHT } else { DT_LEFT },
            );
            x += width;
            if j < 7 {
                c.rect(
                    x - 1,
                    0,
                    1,
                    c.h,
                    if on || selected { 0x394144 } else { 0x282828 },
                );
            }
        }
    }
    unsafe fn audio_header(&self, c: &Canvas) {
        c.clear(HEAD_BG);
        let xs = sound::columns(c.w, &self.view);
        for (i, title) in ["프로세스", "오디오 상태", "음소거 정책", "앱 볼륨", "메모"]
            .iter()
            .enumerate()
        {
            c.line(
                xs[i] + scale(12),
                xs[i + 1] - xs[i] - scale(18),
                title,
                self.font,
                TEXT,
                DT_LEFT,
            );
            c.rect(xs[i + 1] - 1, 0, 1, c.h, 0x414141);
        }
        c.rect(0, c.h - 1, c.w, 1, LINE);
    }
    unsafe fn audio_row(&self, c: &Canvas, row: usize, selected: bool) {
        let table = &self.sound;
        let Some(&i) = table.rows.get(row) else {
            c.clear(ROW);
            return;
        };
        let t = &table.config.targets[i];
        let key = t.name.to_lowercase();
        let live = table.live.apps.get(&key);
        let (status, tint) = match live {
            _ if !table.config.enabled => ("제어 꺼짐", DIM),
            None if table.running.get(&key) == Some(&true) => ("포그라운드", GREEN),
            None if table.running.contains_key(&key) => ("세션 없음", DIM),
            None => ("실행 대기", DIM),
            Some(a) if a.owned => ("음소거", AMBER),
            Some(a) if a.muted => ("수동 음소거", DIM),
            Some(a) if a.manual => ("수동 해제", BLUE),
            Some(a) if a.foreground => ("포그라운드", GREEN),
            _ => ("백그라운드", BLUE),
        };
        c.clear(if selected {
            0x29455d
        } else if live.is_some() {
            0x1e302d
        } else {
            ROW
        });
        if live.is_some() {
            c.rect(0, 0, scale(3), c.h, tint);
        }
        c.rect(0, c.h - 1, c.w, 1, 0x292929);
        let xs = sound::columns(c.w, &self.view);
        let line = |i: usize, title: &str, color| {
            c.line(
                xs[i] + scale(12),
                xs[i + 1] - xs[i] - scale(20),
                title,
                self.font,
                color,
                DT_LEFT,
            )
        };
        line(0, &t.name, TEXT);
        line(1, status, tint);
        line(
            2,
            t.policy.label(),
            if t.policy == crate::audio::Policy::Allow {
                BLUE
            } else {
                TEXT
            },
        );
        c.line(
            xs[3] - scale(32),
            scale(26),
            "\u{e70d}",
            self.symbols,
            DIM,
            DT_CENTER,
        );
        line(4, &t.note, DIM);
        c.line(
            xs[5],
            xs[6] - xs[5],
            "\u{e70f}",
            self.symbols,
            DIM,
            DT_CENTER,
        );
        let (l, r) = sound::slider(xs);
        let center = c.h / 2;
        let desired = table
            .drag
            .filter(|(j, _)| *j == i)
            .map(|(_, v)| v)
            .or(t.volume);
        let value = desired.or(live.map(|v| v.volume));
        c.rect(l, center - scale(2), r - l, scale(4), 0x494949);
        let mut label = "—".into();
        if let Some(n) = value {
            let fg = if desired.is_some() && table.config.enabled {
                BLUE
            } else {
                DIM
            };
            let len = (r - l) * n as i32 / 100;
            c.rect(l, center - scale(2), len, scale(4), fg);
            c.rect(
                l + len - scale(3),
                center - scale(7),
                scale(6),
                scale(14),
                fg,
            );
            label = format!("{n}%");
        }
        c.line(
            r + scale(6),
            scale(44),
            &label,
            self.mono,
            if desired.is_some() && table.config.enabled {
                BLUE
            } else {
                DIM
            },
            DT_RIGHT,
        );
    }
    unsafe fn monitor(&self, c: &Canvas, m: &Dashboard) {
        let pad = scale(13);
        let third = c.w / 3;
        let left = pad + scale(76);
        let width = third - left - pad;
        let top = scale(10);
        let bottom = c.h - top;
        c.rect(0, c.h - 1, c.w, 1, LINE);
        for x in [third, third * 2, c.w - 1] {
            c.rect(x, top, 1, bottom - top, LINE);
        }
        let cpu = m
            .history
            .back()
            .map_or_else(|| "—".into(), |v| format!("{v:.1}%"));
        c.text(
            (pad, top, scale(70), scale(17)),
            "CPU",
            self.font,
            DIM,
            DT_LEFT,
        );
        c.text(
            (pad, top + scale(18), scale(70), scale(18)),
            &cpu,
            self.bold,
            GREEN,
            DT_LEFT,
        );
        c.rect(left, top, width, bottom - top, 0x131b17);
        for i in 1..12 {
            c.rect(left + width * i / 12, top, 1, bottom - top, 0x25342d);
        }
        for i in 1..4 {
            c.rect(left, top + i * (bottom - top) / 4, width, 1, 0x25342d);
        }
        SelectObject(c.dc, GetStockObject(DC_PEN));
        SetDCPenColor(c.dc, color(GREEN));
        for (i, &sample) in m.history.iter().enumerate() {
            let x = left + (width - 1) * (60 - m.history.len() + i) as i32 / 59;
            let y = bottom - 1 - ((bottom - top - 2) as f64 * sample / 100.) as i32;
            if i == 0 {
                MoveToEx(c.dc, x, y, null_mut());
            } else {
                LineTo(c.dc, x, y);
            }
        }
        let span = third - pad * 2;
        for (i, &v) in m.cores.iter().enumerate() {
            let n = m.cores.len() as i32;
            let dx = third + pad + span * i as i32 / n;
            let part = (span * (i as i32 + 1) / n - span * i as i32 / n - 2).max(1);
            let size = if n > 16 { bottom - top } else { scale(20) };
            c.rect(dx, top, part, size, 0x383b3f);
            let bar = size * v as i32 / 100;
            let picked = self.view.side && self.draft.sets.contains(&i);
            c.rect(
                dx,
                top + size - bar,
                part,
                bar,
                if picked { GREEN } else { BLUE },
            );
            if n <= 16 {
                c.text(
                    (dx, top + size, part, scale(18)),
                    &i.to_string(),
                    self.font,
                    if picked { GREEN } else { DIM },
                    DT_CENTER,
                );
            }
        }
        let (used, total) = m.ram;
        let pct = (used * 100 + total / 2) / total.max(1);
        let x = third * 2 + pad;
        c.text(
            (x, top, span, scale(19)),
            &format!("RAM   {pct}%"),
            self.bold,
            BLUE,
            DT_LEFT,
        );
        let values = format!(
            "{:.1} / {:.1} GB",
            used as f64 / 1073741824.,
            total as f64 / 1073741824.
        );
        c.text(
            (x, top, span, scale(19)),
            &values,
            self.font,
            TEXT,
            DT_RIGHT,
        );
        c.rect(x, bottom - scale(10), span, scale(7), 0x393e45);
        c.rect(
            x,
            bottom - scale(10),
            span * pct as i32 / 100,
            scale(7),
            0x73a9d1,
        );
    }
    unsafe fn status(&self, c: &Canvas, m: &Dashboard) {
        let st = m.status.unwrap_or(0);
        let (service, col) = match m.status {
            None => ("코어 대기", AMBER),
            _ if st & PAUSED != 0 => ("CPU 제어 중지", AMBER),
            _ if st & WAIT_LASSO != 0 => ("Lasso 대기", AMBER),
            _ if st & (FAILED | CHANGED) != 0 => ("코어 오류", RED),
            _ if st & NO_FOCUS != 0 => ("활성 창 대기", AMBER),
            _ => ("코어 실행 중", GREEN),
        };
        c.clear(HEAD_BG);
        c.rect(0, 0, c.w, 1, LINE);
        let errors = st >> 16 & 255;
        let mut x = 0;
        for (label, width, fg) in [
            (service.into(), 107, col),
            (
                format!("{}   {}", crate::language::tr("규칙 적용"), st & 255),
                104,
                TEXT,
            ),
            (format!("AutoDoze   {}", st >> 8 & 255), 132, TEXT),
            (
                format!("{}   {errors}", crate::language::tr("실패")),
                75,
                if errors > 0 { RED } else { DIM },
            ),
        ] {
            c.line(
                x + scale(10),
                scale(width - 13),
                &label,
                self.font,
                fg,
                DT_LEFT,
            );
            x += scale(width);
            c.rect(x, scale(5), 1, c.h - scale(10), 0x474747);
        }
        let label = if m.audio.invalid || self.sound.live.error {
            "오디오 오류"
        } else if self.tab == AUDIO {
            if m.audio.config.enabled {
                "오디오 켜짐"
            } else {
                "오디오 꺼짐"
            }
        } else if self.paused {
            "목록 일시 정지"
        } else {
            "실시간"
        };
        c.line(
            x + scale(10),
            c.w - x - scale(20),
            label,
            self.font,
            if m.audio.invalid || self.sound.live.error {
                RED
            } else if self.paused {
                AMBER
            } else {
                DIM
            },
            DT_LEFT,
        );
    }

    pub unsafe fn draw(&self, d: &DRAWITEMSTRUCT, m: &Dashboard) {
        let r = d.rcItem;
        let mut dc = null_mut();
        let buf = BeginBufferedPaint(d.hDC, &r, BPBF_COMPATIBLEBITMAP, null(), &mut dc);
        if buf == 0 {
            dc = d.hDC;
        }
        let saved = SaveDC(dc);
        OffsetViewportOrgEx(dc, r.left, r.top, null_mut());
        SetBkMode(dc, TRANSPARENT as i32);
        let c = Canvas {
            dc,
            w: r.right - r.left,
            h: r.bottom - r.top,
        };
        let id = d.CtlID;
        let pressed = d.itemState & ODS_SELECTED != 0;
        if d.CtlType == ODT_MENU {
            let disabled = d.itemState & (ODS_DISABLED | ODS_GRAYED) != 0;
            c.clear(if pressed && !disabled {
                0x324b60
            } else {
                0x252525
            });
            let action = if d.itemData != 0 {
                d.itemData
            } else {
                d.itemID as usize
            };
            if let Some(label) = input::menu_label(action) {
                if matches!(action, 5 | 25 | 33 | 36 | 43 | 45 | 53 | 55) {
                    c.rect(scale(8), 0, c.w - scale(16), 1, 0x505050);
                }
                c.line(
                    scale(30),
                    c.w - scale(36),
                    label,
                    self.font,
                    if disabled { 0x888888 } else { TEXT },
                    DT_LEFT,
                );
                if d.itemState & ODS_CHECKED != 0 {
                    c.line(0, scale(30), "\u{e73e}", self.symbols, GREEN, DT_CENTER);
                }
            }
        } else if id == MIXER {
            self.audio_row(&c, d.itemID as usize, pressed);
        } else if id == LIST {
            self.row(&c, d.itemID as usize, pressed);
        } else {
            self.widget(&c, id, pressed, m);
            if d.itemState & (ODS_FOCUS | ODS_NOFOCUSRECT) == ODS_FOCUS {
                DrawFocusRect(
                    dc,
                    &RECT {
                        left: 2,
                        top: 2,
                        right: c.w - 2,
                        bottom: c.h - 2,
                    },
                );
            }
        }
        RestoreDC(dc, saved);
        if buf != 0 {
            EndBufferedPaint(buf, 1);
        }
    }
    unsafe fn widget(&self, c: &Canvas, id: u32, pressed: bool, m: &Dashboard) {
        let w = c.w;
        let h = c.h;
        let pad = scale(8);
        let title = || text(self.h(id));
        c.clear(BG);
        match id {
            STATUS => self.status(c, m),
            MONITOR => self.monitor(c, m),
            AUDIO_HEAD => self.audio_header(c),
            POWER => {
                let on = m.audio.config.enabled;
                c.clear(if on { 0x396950 } else { LINE });
                c.rect(
                    1,
                    1,
                    w - 2,
                    h - 2,
                    if pressed {
                        LINE
                    } else if on {
                        0x1d382d
                    } else {
                        HEAD_BG
                    },
                );
                c.center(
                    if on {
                        "오디오 켜짐"
                    } else {
                        "오디오 꺼짐"
                    },
                    self.bold,
                    if on { GREEN } else { DIM },
                );
            }
            ALL..=AUDIO => {
                let active = id == self.tab;
                c.clear(if active || pressed { 0x303030 } else { BG });
                let s = format!(
                    "{}  {}",
                    title(),
                    if id == AUDIO {
                        m.audio.config.targets.len()
                    } else {
                        self.counts[(id - ALL) as usize]
                    }
                );
                c.center(
                    &s,
                    if active { self.bold } else { self.font },
                    if active { TEXT } else { DIM },
                );
                if id == AUDIO && m.audio.config.enabled {
                    c.rect(
                        w - scale(11),
                        h / 2 - scale(2),
                        scale(4),
                        scale(4),
                        if self.sound.live.error { RED } else { GREEN },
                    );
                }
                if active {
                    c.rect(0, h - scale(2), w, scale(2), BLUE);
                }
            }
            COL..=59 => {
                c.clear(if pressed { LINE } else { HEAD_BG });
                c.rect(w - 1, 0, 1, h, 0x414141);
                c.rect(0, h - 1, w, 1, LINE);
                let j = id - COL;
                let sort = if self.desc { " ▼" } else { " ▲" };
                let label = if j == self.sort {
                    title() + sort
                } else {
                    title()
                };
                c.line(
                    pad,
                    w - pad * 2,
                    &label,
                    self.font,
                    if j == self.sort { BLUE } else { TEXT },
                    if (1..=3).contains(&j) {
                        DT_RIGHT
                    } else {
                        DT_LEFT
                    },
                );
            }
            SPLIT => {
                c.clear(0x272727);
                c.rect(0, 0, 1, h, 0x494949);
                c.rect(
                    w / 2,
                    h / 2 - scale(15),
                    scale(1).max(1),
                    scale(30),
                    0x787878,
                );
            }
            RULE => {
                let fg = if self.view.side { BLUE } else { TEXT };
                let bg = if self.view.side {
                    0x29435a
                } else if pressed {
                    LINE
                } else {
                    BG
                };
                c.clear(bg);
                let (dx, dy) = (scale(18), scale(14));
                let (x, y) = ((w - dx) / 2, (h - dy) / 2);
                c.rect(x, y, dx, dy, fg);
                c.rect(x + 2, y + 2, dx - 4, dy - 4, bg);
                c.rect(
                    x + dx - scale(7),
                    y + 1,
                    if self.view.side { scale(6) } else { 2 },
                    dy - 2,
                    fg,
                );
            }
            GEAR | CLOSE_PANEL => {
                if pressed {
                    c.clear(LINE);
                }
                c.center(
                    if id == GEAR { "\u{e713}" } else { "\u{e711}" },
                    self.symbols,
                    TEXT,
                );
            }
            BALANCE => {
                let on = self.config.balance && m.status.is_none_or(|v| v & PAUSED == 0);
                let led = if on { GREEN } else { 0x929292 };
                c.clear(if pressed { LINE } else { BG });
                let half = w / 2;
                let y = h / 2;
                let step = scale(4);
                let x = scale(7);
                SelectObject(c.dc, GetStockObject(DC_PEN));
                SetDCPenColor(c.dc, color(led));
                for dy in 0..2 {
                    MoveToEx(c.dc, x, y + dy, null_mut());
                    for (px, py) in [(1, 0), (2, -2), (3, 2), (4, 0), (5, 0)] {
                        LineTo(c.dc, x + step * px, y + step * py + dy);
                    }
                }
                c.line(
                    scale(34),
                    half + scale(22),
                    "AutoDoze",
                    self.bold,
                    if on { TEXT } else { DIM },
                    DT_LEFT,
                );
                c.rect(w - scale(11), y - scale(3), scale(6), scale(6), led);
            }
            LOG_TITLE => {
                c.clear(HEAD_BG);
                c.rect(0, 0, w, 1, LINE);
                c.line(pad, w - pad, "로그", self.bold, TEXT, DT_LEFT);
                for dy in [-2, 2] {
                    c.rect(w / 2 - scale(17), h / 2 + dy, scale(34), 1, 0x777777);
                }
                c.line(
                    0,
                    w - pad,
                    if self.view.folded { "＋" } else { "−" },
                    self.bold,
                    TEXT,
                    DT_RIGHT,
                );
            }
            EMPTY => {
                c.clear(ROW);
                c.center(
                    if self.tab == AUDIO && m.audio.config.targets.is_empty() {
                        "등록된 앱 없음"
                    } else if self.tab == ACTIVE {
                        "제어 중인 프로세스 없음"
                    } else {
                        "표시할 항목 없음"
                    },
                    self.font,
                    DIM,
                );
            }
            INFO => {
                c.rect(0, h - 1, w, 1, LINE);
                let mut details = "실행 대기".to_string();
                if let Some(r) = self.current() {
                    self.app_icon(c, r, 0, scale(6), scale(18));
                    if r.pid() != 0 {
                        let cpu = r
                            .cpu
                            .map_or_else(|| "—".into(), |v| format!("{:.1}%", v as f64 / 10.));
                        details = format!(
                            "PID {}     CPU {}     {}",
                            r.pid(),
                            cpu,
                            crate::language::tr(&priority(r.base()))
                        );
                    }
                }
                c.text(
                    (scale(25), 0, w - scale(25), h / 2),
                    config::basename(&self.selected.0),
                    self.bold,
                    TEXT,
                    DT_LEFT,
                );
                c.text((0, h / 2 - 2, w, h / 2), &details, self.font, DIM, DT_LEFT);
            }
            SETS_TITLE | AFF_TITLE => c.line(
                0,
                w,
                if self.live == SETS {
                    "CPU Sets · 지금"
                } else if self.live == AFF {
                    "Affinity · 지금"
                } else if id == SETS_TITLE {
                    "CPU Sets"
                } else {
                    "Affinity"
                },
                self.bold,
                TEXT,
                DT_LEFT,
            ),
            SELECT_ALL..=ALLOW_NONE => {
                if pressed {
                    c.clear(LINE);
                }
                c.center(&title(), self.font, if pressed { BLUE } else { DIM });
            }
            PRIORITY => {
                let x = w / 2;
                c.line(0, x, "우선순위 · 항상", self.bold, TEXT, DT_LEFT);
                c.rect(x, 0, w - x, h, if pressed { BLUE } else { 0x494949 });
                c.rect(x + 1, 1, w - x - 2, h - 2, 0x2e2e2e);
                c.line(
                    x + pad,
                    w - x - scale(35),
                    &title(),
                    self.font,
                    if self.draft.priority.is_some() {
                        GREEN
                    } else {
                        TEXT
                    },
                    DT_LEFT,
                );
                c.line(
                    w - scale(25),
                    scale(21),
                    "\u{e70d}",
                    self.symbols,
                    DIM,
                    DT_CENTER,
                );
            }
            EXCLUDE => {
                let checked = self.draft.excluded;
                let size = scale(15);
                let y = (h - size) / 2;
                c.rect(0, y, size, size, if checked { BLUE } else { DIM });
                if !checked {
                    c.rect(1, y + 1, size - 2, size - 2, BG);
                } else {
                    SelectObject(c.dc, GetStockObject(DC_PEN));
                    SetDCPenColor(c.dc, color(BG));
                    for dy in 0..2 {
                        MoveToEx(c.dc, scale(3), y + scale(7) + dy, null_mut());
                        LineTo(c.dc, scale(6), y + scale(10) + dy);
                        LineTo(c.dc, scale(12), y + scale(4) + dy);
                    }
                }
                c.line(
                    size + pad,
                    w - size - pad,
                    &title(),
                    self.font,
                    TEXT,
                    DT_LEFT,
                );
            }
            NOTICE => c.line(0, w, &self.notice, self.font, AMBER, DT_LEFT),
            _ => {
                let disabled = IsWindowEnabled(self.h(id)) == 0;
                let picked = match id {
                    SETS..=163 => self.draft.sets.contains(&((id - SETS) as usize)),
                    AFF..=227 => self.draft.affinity.contains(&((id - AFF) as usize)),
                    PAUSE => self.paused,
                    APPLY => !disabled,
                    _ => false,
                };
                let (edge, fill, fg) = match id {
                    _ if disabled => (0x373737, 0x252525, 0x757575),
                    SETS..=163 if picked => (0x478e70, 0x214b3b, GREEN),
                    PAUSE if picked => (AMBER, 0x48371f, AMBER),
                    _ if picked => (0x639ac7, 0x284c68, 0xd5edff),
                    _ => (0x494949, 0x2e2e2e, TEXT),
                };
                c.clear(edge);
                c.rect(1, 1, w - 2, h - 2, if pressed { 0x464646 } else { fill });
                c.center(&title(), if picked { self.bold } else { self.font }, fg);
                if (SETS..=227).contains(&id) {
                    let i = ((id - SETS) % 64) as usize;
                    if let Some(&core) = self.physical.get(i) {
                        let left = if i > 0 && self.physical[i - 1] == core {
                            0
                        } else {
                            scale(3)
                        };
                        let right = if self.physical.get(i + 1) == Some(&core) {
                            0
                        } else {
                            scale(3)
                        };
                        c.rect(
                            left,
                            h - scale(3),
                            w - left - right,
                            scale(2),
                            if core % 2 == 0 { 0x6f9fca } else { 0x9b88be },
                        );
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn active_rows_are_distinct() {
        let mut row = Row {
            name: "sample.exe".into(),
            process: None,
            cpu: None,
            flags: 0,
        };
        let mut colors = HashSet::new();
        for f in [0, 1, 2, 4] {
            row.flags = f;
            assert!(colors.insert(state(&row, None).2));
        }
        assert_eq!(cpus(&[0, 1, 2, 4, 10, 11]), "0–2, 4, 10–11");
    }
    #[test]
    fn fixed_class_is_distinct_from_autodoze() {
        let mut row = Row {
            name: "sample.exe".into(),
            process: None,
            cpu: None,
            flags: 16,
        };
        assert!(row.managed());
        assert_eq!(state(&row, None).0, "우선순위 적용");
        row.flags = 32;
        assert!(!row.managed());
        assert_eq!(state(&row, None).0, "적용 실패");
        row.flags |= 1;
        assert!(row.managed());
        assert_eq!(state(&row, None).0, "적용 실패");
    }
}
