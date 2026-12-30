//! One palette for the desktop and terminal. ANSI 256-color cube and truecolor
//! are application-provided and are never remapped.
use super::Desk;
use gpui::{prelude::*, *};
use std::{cell::Cell, fs, io, path::PathBuf};
pub type Palette = [u32; 12];
const LABELS: [&str; 12] = [
    "背景", "正文", "强调", "光标", "黑", "红", "绿", "黄", "蓝", "紫", "青", "白",
];
const NAMES: [&str; 8] = ["深海", "暮紫", "松林", "琥珀", "纸白", "晨雾", "深空", "墨黑"];
const DEFAULT: usize = 6;
const CUSTOM: usize = PRESETS.len();
// Keep v1 file IDs stable. Slot 6 remains the user's custom palette.
const WIRE: [usize; 9] = [0, 1, 2, 3, 4, 5, 7, 8, 6];
const ORDER: [usize; 8] = [DEFAULT, 1, 7, 4, 0, 2, 3, 5];
const PRESETS: [Palette; 8] = [
    [
        0x0b1018, 0xd8dfeb, 0x70e1c3, 0x6be6c3, 0x545e70, 0xff7d88, 0x79dfb0, 0xf8cd79, 0x82adff,
        0xd6a5ff, 0x70dbe4, 0xe1e7ef,
    ],
    [
        0x191729, 0xe6def9, 0xc5a2ff, 0xffaccb, 0x766e93, 0xff889f, 0x98e6ce, 0xffd59c, 0x99baff,
        0xd4abff, 0x80dcee, 0xf5eafa,
    ],
    [
        0x101e1b, 0xdee9da, 0xb0db89, 0xe4d789, 0x70837e, 0xf29b87, 0xb3db83, 0xf0cc7d, 0x91bcdf,
        0xd2abe4, 0x76dac4, 0xe5ecdc,
    ],
    [
        0x050505, 0xfff6e6, 0xffbf63, 0xffe2a1, 0x868686, 0xff8686, 0xbbf785, 0xffd26f, 0x88cfff,
        0xf6adfe, 0x79eee4, 0xffffff,
    ],
    [
        0xfffcf4, 0x352f2b, 0xa44221, 0xb73f20, 0x241e18, 0xb12c32, 0x437219, 0x895806, 0x235eae,
        0x873c92, 0x096867, 0x6f665b,
    ],
    [
        0xf2f6fc, 0x1c2b42, 0x195ac3, 0x2355c4, 0x202838, 0xb02243, 0x166a46, 0x8d5200, 0x185cc8,
        0x713bbb, 0x056977, 0x53657c,
    ],
    [
        0x0e1117, 0xe3e8f4, 0x91acff, 0x91acff, 0x79869d, 0xff8f91, 0x65dab4, 0xf6bf7d,
        0x91acff, 0xc3a3fc, 0x75d6e7, 0xe3e8f4,
    ],
    [
        0x090909, 0xebebeb, 0xb9dfa2, 0xdfebb5, 0x858585, 0xf58b8f, 0x94dcca, 0xf2c585,
        0x8db3fe, 0xd1a7ec, 0x7acedd, 0xe9e9e9,
    ],
];
fn neighbor(index: usize, left: bool) -> usize {
    let n = ORDER.len();
    let at = ORDER.iter().position(|&i| i == index).unwrap_or(if left { 0 } else { n - 1 });
    ORDER[(at + if left { n - 1 } else { 1 }) % n]
}
pub fn mix(a: u32, b: u32, p: u32) -> u32 {
    let channel = |s: u32| ((((a >> s) & 255) * (100 - p) + ((b >> s) & 255) * p) / 100) << s;
    channel(16) | channel(8) | channel(0)
}
fn luminance(c: u32) -> f32 {
    let f = |shift: u32| {
        let x = ((c >> shift) & 255) as f32 / 255.;
        if x <= 0.04045 {
            x / 12.92
        } else {
            ((x + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * f(16) + 0.7152 * f(8) + 0.0722 * f(0) + 0.05
}
fn ratio(a: u32, b: u32) -> f32 {
    let (x, y) = (luminance(a), luminance(b));
    x.max(y) / x.min(y)
}
pub fn contrast(c: u32) -> u32 {
    if ratio(c, 0) > ratio(c, 0xffffff) {
        0
    } else {
        0xffffff
    }
}
fn valid(p: Palette) -> bool {
    ratio(p[0], p[1]) >= 4.5 && ratio(p[0], p[2]) >= 3. && ratio(p[0], p[3]) >= 3.
}
// The number straddles the fill edge. Choose one ink that works on both
// backgrounds when the palette changes, without per-frame contrast checks.
#[derive(Clone, Copy)]
pub struct Meter {
    pub track: u32,
    pub fill: u32,
    pub ink: u32,
}
impl Meter {
    fn new(track: u32, tint: u32, fg: u32) -> Self {
        for amount in [44, 38, 32, 26] {
            let fill = mix(track, tint, amount);
            for ink in [fg, contrast(track)] {
                if ratio(ink, track) >= 4.5 && ratio(ink, fill) >= 4.5
                    && ratio(track, fill) >= 1.4
                {
                    return Self { track, fill, ink };
                }
            }
        }
        // A custom palette may use nearly identical mid-tones.
        if contrast(track) == 0 {
            Self { track: 0xe3e8f0, fill: 0x99b0c8, ink: 0x101b29 }
        } else {
            Self { track: 0x252d39, fill: 0x496485, ink: 0xffffff }
        }
    }
}
#[derive(Clone, Copy)]
pub struct Ui {
    pub bg: u32,
    pub fg: u32,
    pub accent: u32,
    pub panel: u32,
    pub bar: u32,
    pub popup: u32,
    pub raised: u32,
    pub hover: u32,
    pub active: u32,
    pub border: u32,
    pub muted: u32,
    pub info: u32,
    pub warning: u32,
    pub danger: u32,
    pub success: u32,
    pub on_accent: u32,
    pub compute: Meter,
    pub memory: Meter,
}
impl Ui {
    fn from_palette(p: Palette) -> Self {
        let [bg, fg, accent, ..] = p;
        let tint = |n| mix(bg, fg, n);
        let space = bg == PRESETS[DEFAULT][0] && fg == PRESETS[DEFAULT][1];
        let [danger, warning, success, info] = if space {
            [0xff8f91, 0xf6bf7d, 0x65dab4, 0xc3a3fc]
        } else if contrast(bg) == 0 {
            [0xb32639, 0x915400, 0x007449, 0x255aac]
        } else {
            [0xff948b, 0xf5ca7d, 0x75e4ad, 0xa8c7ff]
        };
        Self {
            bg,
            fg,
            accent,
            panel: if space { 0x151921 } else { tint(4) },
            bar: if space { 0x151921 } else { tint(5) },
            popup: if space { 0x191e28 } else { tint(6) },
            raised: if space { 0x202632 } else { tint(9) },
            hover: if space { 0x202632 } else { mix(bg, accent, 12) },
            active: mix(tint(4), accent, 12),
            border: if space { 0x292f3b } else { tint(15) },
            muted: if space { 0xa0abc1 } else { tint(72) },
            info,
            warning,
            danger,
            success,
            on_accent: contrast(accent),
            compute: Meter::new(tint(11), success, fg),
            memory: Meter::new(tint(11), accent, fg),
        }
    }
}
// GPUI evaluates hover and drag styles on the window thread. Cache all derived
// values here so no per-glyph color calculations are needed for the chrome.
thread_local! {static UI:Cell<Ui>=Cell::new(Ui::from_palette(PRESETS[DEFAULT]));}
pub fn ui() -> Ui {
    UI.get()
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    index: usize,
    custom: Option<Palette>,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            index: DEFAULT,
            custom: None,
        }
    }
}
fn hex(s: &str) -> Option<u32> {
    let s = s.trim().strip_prefix('#').unwrap_or(s.trim());
    (s.len() == 6 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| u32::from_str_radix(s, 16).unwrap())
}
impl Settings {
    pub fn palette(self) -> Palette {
        PRESETS
            .get(self.index)
            .copied()
            .or(self.custom)
            .unwrap_or(PRESETS[DEFAULT])
    }
    fn path() -> io::Result<PathBuf> {
        Ok(std::env::home_dir()
            .ok_or(io::ErrorKind::NotFound)?
            .join(".fluxterm/theme"))
    }
    fn encode(self) -> String {
        let mut line = format!("v1 {}", WIRE[self.index]);
        if let Some(p) = self.custom {
            for c in p {
                line.push_str(&format!(" {c:06X}"))
            }
        }
        line.push('\n');
        line
    }
    fn parse(s: &str) -> Option<Self> {
        let mut it = s.split_whitespace();
        if it.next()? != "v1" {
            return None;
        }
        let wire = it.next()?.parse::<usize>().ok()?;
        let index = WIRE.iter().position(|&id| id == wire)?;
        let colors = it.map(hex).collect::<Option<Vec<_>>>()?;
        let custom = if colors.is_empty() {
            None
        } else {
            let p = colors.try_into().ok()?;
            if !valid(p) {
                return None;
            }
            Some(p)
        };
        if index == CUSTOM && custom.is_none() {
            return None;
        }
        Some(Self { index, custom })
    }
    pub fn load() -> Self {
        let s = Self::path()
            .ok()
            .and_then(|p| fs::read_to_string(p).ok())
            .and_then(|t| Self::parse(&t))
            .unwrap_or_default();
        UI.set(Ui::from_palette(s.palette()));
        s
    }
    fn save(self) -> io::Result<()> {
        use std::io::Write;
        let path = Self::path()?;
        fs::create_dir_all(path.parent().unwrap())?;
        let temp = path.with_extension(format!("{}.tmp", std::process::id()));
        let mut f = fs::File::create_new(&temp)?;
        let result = f.write_all(self.encode().as_bytes());
        drop(f);
        let result = result.and_then(|_| fs::rename(&temp, &path));
        if result.is_err() {
            let _ = fs::remove_file(temp);
        }
        result
    }
}
pub struct Editor {
    original: Settings,
    original_size: u8,
    field: usize,
    input: String,
    selected: bool,
    error: String,
}
impl Desk {
    pub fn open_theme(&mut self, cx: &mut Context<Self>) {
        self.ime.clear();
        self.editor = Some(Editor {
            original: self.theme,
            original_size: self.font_size,
            field: 0,
            input: format!("{:06X}", self.theme.palette()[0]),
            selected: true,
            error: String::new(),
        });
        cx.notify()
    }
    fn repaint_theme(&mut self) {
        UI.set(Ui::from_palette(self.theme.palette()));
        for t in &mut self.tab_data {
            t.rows.clear()
        }
    }
    fn field(&mut self, i: usize) {
        let e = self.editor.as_mut().unwrap();
        e.field = i;
        e.input = format!("{:06X}", self.theme.palette()[i]);
        e.selected = true;
        e.error.clear()
    }
    fn preset(&mut self, i: usize) {
        if i >= PRESETS.len() && self.theme.custom.is_none() {
            return;
        }
        self.theme.index = i;
        self.field(0);
        self.repaint_theme()
    }
    pub fn edit_hex(&mut self, t: &str) {
        let e = self.editor.as_mut().unwrap();
        let t = t.trim().trim_start_matches('#');
        if t.is_empty() || !t.bytes().all(|b| b.is_ascii_hexdigit()) {
            return;
        }
        if e.selected {
            e.input.clear();
            e.selected = false
        }
        if e.input.len() + t.len() > 6 {
            return;
        }
        e.input.push_str(&t.to_ascii_uppercase());
        let Some(c) = hex(&e.input) else {
            e.error = "请输入 6 位十六进制颜色".into();
            return;
        };
        let mut p = self.theme.palette();
        if e.field == 0 && contrast(c) != contrast(p[0]) {
            // Rebase on a matching light/dark palette to keep the editor legible.
            p = PRESETS[if contrast(c) == 0 { 5 } else { DEFAULT }]
        }
        p[e.field] = c;
        if !valid(p) {
            e.selected = true;
            e.error = "对比度过低，请调整背景、正文、强调色或光标".into();
            return;
        }
        e.error.clear();
        e.selected = true;
        self.theme.custom = Some(p);
        self.theme.index = PRESETS.len();
        self.repaint_theme()
    }
    fn finish_theme(&mut self, save: bool) {
        let e = self.editor.as_mut().unwrap();
        if save {
            if hex(&e.input) != Some(self.theme.palette()[e.field]) {
                return;
            }
            if self.theme.save().is_err() {
                e.error = "无法保存到 ~/.fluxterm/theme，请检查写入权限".into();
                return;
            }
        } else {
            self.theme = e.original;
            self.font_size = e.original_size;
            self.repaint_theme()
        }
        self.editor = None
    }
    pub fn theme_key(&mut self, k: &Keystroke, cx: &mut Context<Self>) {
        let e = self.editor.as_mut().unwrap();
        let cmd = k.modifiers.platform || k.modifiers.control;
        match k.key.as_str() {
            "escape" => self.finish_theme(false),
            "enter" => self.finish_theme(true),
            "a" if cmd => e.selected = true,
            "v" if cmd => {
                if let Some(s) = cx.read_from_clipboard().and_then(|v| v.text()) {
                    self.edit_hex(&s)
                }
            }
            "backspace" | "delete" => {
                if e.selected {
                    e.input.clear()
                } else {
                    e.input.pop();
                }
                e.selected = false;
                e.error = "请输入 6 位十六进制颜色".into()
            }
            "tab" => {
                let i = (e.field + if k.modifiers.shift { 11 } else { 1 }) % 12;
                self.field(i)
            }
            "left" | "right" => {
                self.preset(neighbor(self.theme.index, k.key == "left"))
            }
            _ => {
                if !cmd {
                    self.edit_hex(k.key_char.as_deref().unwrap_or(&k.key))
                }
            }
        }
        cx.stop_propagation();
        cx.notify()
    }
    pub fn theme_panel(&self, width: f32, height: f32, cx: &mut Context<Self>) -> impl IntoElement {
        let e = self.editor.as_ref().unwrap();
        let p = self.theme.palette();
        let u = ui();
        let w = 610f32.min((width - 24.).max(280.));
        let mut panel = div()
            .id("appearance")
            .w(px(w))
            .max_h(px((height - 24.).max(80.)))
            .overflow_y_scroll()
            .p_5()
            .rounded_xl()
            .bg(rgb(u.popup))
            .border_1()
            .border_color(rgb(u.border))
            .shadow_lg()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .mb_3()
                    .child(div().text_size(px(17.)).font_weight(FontWeight::SEMIBOLD).child("外观与字号"))
                    .child(
                        div()
                            .id("dismiss-theme")
                            .cursor_pointer()
                            .px_2()
                            .text_size(px(18.))
                            .rounded_md()
                            .text_color(rgb(u.muted))
                            .hover(|d| d.bg(rgb(ui().hover)).text_color(rgb(ui().fg)))
                            .child("×")
                            .on_click(cx.listener(|s, _, _, cx| {
                                s.finish_theme(false);
                                cx.notify()
                            })),
                    ),
            );
        let cols = if w < 516. { 2 } else { 4 };
        for group in ORDER.chunks(cols) {
            let mut row = div().flex().gap_2().mb_2();
            for &i in group {
                let palette = PRESETS[i];
                let mut sample = div().flex().gap_1().mt_2();
                for k in [2, 6, 9, 7, 5] {
                    sample = sample.child(div().flex_1().h(px(8.)).rounded_sm().bg(rgb(palette[k])))
                }
                row = row.child(
                    div()
                        .id(("scheme", i))
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .cursor_pointer()
                        .px_3()
                        .py_2()
                        .bg(rgb(palette[0]))
                        .rounded_lg()
                        .border_1()
                        .border_color(rgb(if self.theme.index == i {
                            u.accent
                        } else {
                            u.border
                        }))
                        .hover(|d| d.border_color(rgb(ui().accent)))
                        .child(
                            div()
                                .flex()
                                .justify_between()
                                .text_color(rgb(palette[1]))
                                .child(NAMES[i])
                                .child(
                                    div()
                                        .text_color(rgb(palette[2]))
                                        .child(if self.theme.index == i { "✓" } else { ">_" }),
                                ),
                        )
                        .child(sample)
                        .on_click(cx.listener(move |s, _, _, cx| {
                            s.preset(i);
                            cx.notify()
                        })),
                )
            }
            panel = panel.child(row)
        }
        let mut scale = div().flex().items_center().gap_2().mt_2().mb_3()
            .child("终端字号")
            .child(div().flex_1())
            .child(super::small("本次运行"));
        for (i, (symbol, size)) in [
            ("−".to_string(), (self.font_size - 1).max(9)),
            (format!("{} px", self.font_size), 13),
            ("＋".to_string(), (self.font_size + 1).min(32)),
        ].into_iter().enumerate() {
            scale = scale.child(
                div().id(("font-size", i)).flex().justify_center().items_center()
                    .w(px(if i == 1 { 64. } else { 28. })).h(px(28.))
                    .rounded_md().bg(rgb(u.raised)).cursor_pointer()
                    .hover(|d| d.bg(rgb(ui().active)))
                    .child(symbol)
                    .on_click(cx.listener(move |s, _, _, cx| {
                        s.font_size = size;
                        cx.notify()
                    })),
            );
        }
        panel = panel.child(scale).child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .mt_3()
                .mb_2()
                .child("自定义配色")
                .child(
                    div()
                        .id("custom")
                        .cursor_pointer()
                        .text_color(rgb(u.accent))
                        .child(if self.theme.index == CUSTOM {
                            "✓ 自定义"
                        } else if self.theme.custom.is_some() {
                            "使用自定义 →"
                        } else {
                            "点击下方色值编辑"
                        })
                        .on_click(cx.listener(|s, _, _, cx| {
                            s.preset(CUSTOM);
                            cx.notify()
                        })),
                ),
        );
        let columns = if w < 480. { 2 } else { 4 };
        for r in 0..12 / columns {
            let mut row = div().flex().gap_2().mb_2();
            for i in r * columns..(r + 1) * columns {
                let active = e.field == i;
                let value = if active {
                    format!("#{}", e.input)
                } else {
                    format!("#{:06X}", p[i])
                };
                row = row.child(
                    div()
                        .id(("color", i))
                        .flex()
                        .items_center()
                        .gap_1()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .px_2()
                        .py_2()
                        .rounded_md()
                        .bg(rgb(u.bg))
                        .border_1()
                        .border_color(rgb(if active { u.accent } else { u.border }))
                        .cursor_pointer()
                        .hover(|d| d.border_color(rgb(ui().accent)))
                        .child(
                            div()
                                .size(px(12.))
                                .rounded_sm()
                                .bg(rgb(p[i]))
                                .border_1()
                                .border_color(rgb(u.border)),
                        )
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(rgb(u.muted))
                                .child(LABELS[i]),
                        )
                        .child(
                            div()
                                .text_size(px(12.))
                                .when(active && e.selected, |d| d.bg(rgb(u.active)))
                                .child(value),
                        )
                        .on_click(cx.listener(move |s, _, _, cx| {
                            s.field(i);
                            cx.notify()
                        })),
                )
            }
            panel = panel.child(row)
        }
        let mut quick = div()
            .flex()
            .gap_2()
            .items_center()
            .mt_1()
            .child(super::small("快捷色"));
        for (i, c) in [
            0x0e1117, 0x212132, 0x485c78, 0x91acff, 0x65dab4, 0xb0e392, 0xffcb6f, 0xff9284,
            0xd2abff, 0xe1e8f4, 0xfffcf4, 0xffffff,
        ]
        .into_iter()
        .enumerate()
        {
            quick = quick.child(
                div()
                    .id(("swatch", i))
                    .size(px(((w - 187.) / 12.).clamp(9., 19.)))
                    .rounded_full()
                    .bg(rgb(c))
                    .border_1()
                    .border_color(rgb(u.border))
                    .cursor_pointer()
                    .on_click(cx.listener(move |s, _, _, cx| {
                        s.editor.as_mut().unwrap().selected = true;
                        s.edit_hex(&format!("{c:06X}"));
                        cx.notify()
                    })),
            )
        }
        panel = panel
            .child(quick)
            .child(
                div()
                    .mt_3()
                    .text_size(px(12.))
                    .text_color(rgb(if e.error.is_empty() {
                        u.muted
                    } else {
                        u.danger
                    }))
                    .child(if e.error.is_empty() {
                        "输入或粘贴 #RRGGBB    ← → 切换主题    Esc 取消".to_string()
                    } else {
                        e.error.clone()
                    }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .mt_4()
                    .gap_3()
                    .child(
                        div()
                            .id("default-theme")
                            .cursor_pointer()
                            .text_color(rgb(u.muted))
                            .child("恢复默认")
                            .on_click(cx.listener(|s, _, _, cx| {
                                s.preset(DEFAULT);
                                s.font_size = 13;
                                cx.notify()
                            })),
                    )
                    .child(div().flex_1())
                    .child(
                        div()
                            .id("cancel-theme")
                            .cursor_pointer()
                            .px_2()
                            .child("取消")
                            .on_click(cx.listener(|s, _, _, cx| {
                                s.finish_theme(false);
                                cx.notify()
                            })),
                    )
                    .child(
                        div()
                            .id("save-theme")
                            .cursor_pointer()
                            .px_4()
                            .py_2()
                            .rounded_md()
                            .bg(rgb(u.accent))
                            .text_color(rgb(u.on_accent))
                            .child("保存")
                            .on_click(cx.listener(|s, _, _, cx| {
                                s.finish_theme(true);
                                cx.notify()
                            })),
                    ),
            );
        div()
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .justify_center()
            .items_center()
            .child(panel)
    }
}
#[cfg(test)]
mod tests {
    use super::{CUSTOM, DEFAULT, PRESETS, Settings, hex, neighbor, valid};
    #[test]
    fn meter_labels_stay_legible_across_the_fill_boundary() {
        let mut custom = PRESETS[DEFAULT];
        custom[..4].copy_from_slice(&[0x737373, 0xffffff, 0x000000, 0xffffff]);
        assert!(valid(custom));
        for p in PRESETS.into_iter().chain([custom]) {
            let ui = super::Ui::from_palette(p);
            for m in [ui.compute, ui.memory] {
                assert!(super::ratio(m.ink, m.track) >= 4.5);
                assert!(super::ratio(m.ink, m.fill) >= 4.5);
                assert!(super::ratio(m.fill, m.track) >= 1.4);
            }
        }
    }
    #[test]
    fn legacy_ids_and_theme_navigation() {
        for index in 0..6 {
            let line = format!("v1 {index}\n");
            let s = Settings::parse(&line).unwrap();
            assert_eq!(s.palette(), PRESETS[index]);
            assert_eq!(s.encode(), line);
        }
        let saved = Settings { index: CUSTOM, custom: Some(PRESETS[1]) };
        assert!(saved.encode().starts_with("v1 6 191729 E6DEF9 "));
        assert_eq!(Settings::parse(&saved.encode()), Some(saved));
        assert_eq!(Settings::default().palette()[0], 0x0e1117);
        assert_eq!(neighbor(DEFAULT, false), 1);
        assert_eq!(neighbor(CUSTOM, true), 5);
        for i in 0..PRESETS.len() {
            assert_eq!(neighbor(neighbor(i, false), true), i);
        }
    }
    #[test]
    fn ansi_and_truecolor() {
        use super::super::{Color, NamedColor, ink};
        for p in PRESETS {
            assert_eq!(ink(Color::Named(NamedColor::Background), &p), p[0]);
            assert_eq!(ink(Color::Named(NamedColor::Foreground), &p), p[1]);
            assert_eq!(ink(Color::Indexed(9), &p), p[5]);
            assert_eq!(ink(Color::Indexed(196), &p), 0xff0000);
            assert_eq!(
                ink(
                    Color::Spec(alacritty_terminal::vte::ansi::Rgb { r: 1, g: 2, b: 3 }),
                    &p
                ),
                0x010203
            );
        }
    }
    #[test]
    fn all_palettes_roundtrip() {
        for (index, p) in PRESETS.into_iter().enumerate() {
            assert!(valid(p));
            for i in [index, CUSTOM] {
                let s = Settings {
                    index: i,
                    custom: Some(p),
                };
                assert_eq!(Settings::parse(&s.encode()), Some(s));
                assert_eq!(s.palette(), p)
            }
        }
    }
    #[test]
    fn bad_config_falls_back() {
        for s in ["", "v1 6", "v1 99", "v1 0 000000", "v2 1", "v1 2 +FFFFF"] {
            assert!(Settings::parse(s).is_none())
        }
        assert_eq!(hex(" #3acFE0 "), Some(0x3acfe0));
        assert!(!valid([0; 12]))
    }
}
