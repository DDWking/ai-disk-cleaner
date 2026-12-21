//! Offline GPUI walkthrough. `--classic`, `--scene` and `--ready` keep the original motion study.
#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

#[path = "spatial_flow/flow.rs"]
mod flow;
#[path = "spatial_flow/paint.rs"]
mod paint;
#[path = "spatial_flow/review/mod.rs"]
mod review;
#[path = "spatial_flow/scene.rs"]
mod scene;

use flow::*;
use gpui_kit::{
    assets::IconName,
    component::{
        Icon, Sizable, Theme, ThemeMode, TitleBar,
        input::{Input, InputEvent, InputState},
        tooltip::Tooltip,
    },
    prelude::FluentBuilder,
    *,
};
use scene::{Layout, Scene, Slot, unit};
use std::{cmp::Reverse, sync::Arc};

const INK: u32 = 0x151b25;
const MUTED: u32 = 0x536071;
const LINE: u32 = 0xe1e6ee;
const WHITE: u32 = 0xffffff;
const ORANGE: u32 = 0xff8500;
const BLUE: u32 = 0x127ddd;
const LOGO: &[u8] = include_bytes!("../../src/AiDiskCleaner/Assets/logo-256.png");
const POINTER: &[u8] = include_bytes!("spatial_flow/icons/pointer.png");

fn row() -> Div {
    div().flex().flex_row().items_center()
}

fn col() -> Div {
    div().flex().flex_col().items_center()
}

fn text(label: impl Into<SharedString>, size: f32, color: u32) -> Div {
    div()
        .text_size(px(size))
        .line_height(px(size * 1.36))
        .text_color(rgb(color))
        .whitespace_nowrap()
        .child(label.into())
}

fn strong(label: impl Into<SharedString>, size: f32) -> Div {
    text(label, size, INK).font_weight(FontWeight::SEMIBOLD)
}

fn icon(name: IconName, size: f32, color: u32) -> Icon {
    Icon::new(name).with_size(px(size)).text_color(rgb(color))
}

fn image(bytes: &[u8]) -> Arc<Image> {
    Arc::new(Image::from_bytes(ImageFormat::Png, bytes.to_vec()))
}

fn bitmap(data: &Arc<Image>, side: f32) -> impl IntoElement {
    img(ImageSource::Image(data.clone()))
        .flex_shrink_0()
        .size(px(side))
}

fn separator() -> Div {
    div().w(px(1.)).h(px(19.)).flex_shrink_0().bg(rgb(0xdce2ea))
}

#[derive(Clone, Copy, PartialEq)]
enum Command {
    Reset,
    Scan(bool),
    Analyze,
    Back,
    Replay,
    Pause,
    Undo,
    ClearSearch,
    Sort,
    Density,
    Decide(Choice),
    Inspect(usize),
}

struct SpatialFlowDemo {
    logo: Arc<Image>,
    pointer: Arc<Image>,
    icons: Vec<Arc<Image>>,
    flow: Flow,
    search: Entity<InputState>,
    query: String,
    focus: Option<usize>,
    by_size: bool,
    dense: bool,
}

impl SpatialFlowDemo {
    fn new(phase: Phase, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("搜索下载"));
        cx.subscribe(&search, |this, input, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.query = input.read(cx).value().trim().to_lowercase();
                this.focus = None;
                cx.notify();
            }
        })
        .detach();
        Self {
            logo: image(LOGO),
            pointer: image(POINTER),
            icons: FILES.iter().map(|file| image(file.icon)).collect(),
            flow: Flow::new(phase),
            search,
            query: String::new(),
            focus: None,
            by_size: false,
            dense: false,
        }
    }

    fn enabled(&self, command: Command) -> bool {
        use Command::*;
        let phase = self.flow.phase;
        match command {
            Reset => phase != Phase::Permission,
            Scan(_) => phase == Phase::Permission,
            Analyze => phase == Phase::Overview,
            Back => matches!(phase, Phase::Gather | Phase::Ready | Phase::Summary),
            Replay => matches!(phase, Phase::Ready | Phase::Summary | Phase::Gather),
            Pause => phase == Phase::Gather,
            ClearSearch => !self.query.is_empty(),
            Undo => {
                !self.flow.history.is_empty()
                    && matches!(phase, Phase::Overview | Phase::Ready | Phase::Summary)
            }
            Sort | Density | Inspect(_) => {
                matches!(phase, Phase::Overview | Phase::Ready | Phase::Summary)
            }
            Decide(choice) => {
                phase == Phase::Ready
                    && self.query.is_empty()
                    && self
                        .flow
                        .group()
                        .is_some_and(|g| g.cleanable || choice != Choice::Trash)
            }
        }
    }

    fn run(&mut self, command: Command, window: &mut Window, cx: &mut Context<Self>) {
        use Command::*;
        if !self.enabled(command) {
            return;
        }
        if !matches!(command, Sort | Density | Inspect(_) | Pause) {
            self.focus = None;
            // Programmatic input changes don't emit a user edit event.
            self.query.clear();
            if !self.search.read(cx).value().is_empty() {
                self.search.update(cx, |s, cx| s.set_value("", window, cx));
            }
        }
        match command {
            Reset => {
                self.flow = Flow::new(Phase::Permission);
                self.by_size = false;
                self.dense = false;
            }
            Scan(mft) => self.flow.start_scan(mft),
            Back => self.flow.enter(Phase::Overview),
            Analyze => self.flow.begin(),
            Replay if self.flow.phase == Phase::Summary => {
                self.flow.history.clear();
                self.flow.enter(Phase::Gather);
            }
            Replay if self.flow.phase == Phase::Ready => {
                self.flow.enter(Phase::Release(Exit::Replay))
            }
            Replay => self.flow.enter(Phase::Gather),
            Pause => self.flow.toggle_pause(),
            Undo => self.flow.undo(),
            ClearSearch => {}
            Sort => self.by_size = !self.by_size,
            Density => self.dense = !self.dense,
            Inspect(i) => self.focus = (self.focus != Some(i)).then_some(i),
            Decide(choice) => self.flow.choose(choice),
        }
        cx.notify();
    }

    fn wire(
        &self,
        button: Stateful<Div>,
        command: Command,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        if !self.enabled(command) {
            return button.opacity(0.38);
        }
        button
            .cursor_pointer()
            .on_click(cx.listener(move |this, event: &ClickEvent, w, cx| {
                if event.click_count() == 1 {
                    this.run(command, w, cx);
                }
            }))
    }

    fn tool(
        &self,
        id: &'static str,
        name: IconName,
        tip: &'static str,
        command: Command,
        label: bool,
        l: Layout,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let side = if l.large {
            40.
        } else if l.compact {
            30.
        } else {
            34.
        };
        let active = (command == Command::Sort && self.by_size)
            || (command == Command::Density && self.dense);
        let color = if active { BLUE } else { 0x364357 };
        let button = row()
            .id(id)
            .role(Role::Button)
            .aria_label(tip)
            .accessibility_id(id)
            .justify_center()
            .flex_shrink_0()
            .h(px(side))
            .rounded(px(5.))
            .gap(px(7.))
            .when(label, |b| b.px(px(8.)))
            .when(!label, |b| b.w(px(side)))
            .when(active, |b| b.bg(rgb(0xe7f2fd)))
            .when(self.enabled(command), |b| b.hover(|s| s.bg(rgb(0xe8edf3))))
            .tooltip(move |w, cx| Tooltip::new(tip).build(w, cx))
            .child(icon(name, if l.large { 21. } else { 17. }, color))
            .when(label, |b| {
                b.child(text(
                    tip,
                    if l.large { 16. } else { 14. },
                    if active { BLUE } else { INK },
                ))
            });
        self.wire(button, command, cx)
    }

    fn action(
        &self,
        id: &'static str,
        label: &'static str,
        command: Command,
        glyph: Option<IconName>,
        primary: bool,
        l: Layout,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let color = if primary { WHITE } else { INK };
        let side = if l.large {
            40.
        } else if l.compact {
            34.
        } else {
            37.
        };
        let button = row()
            .id(id)
            .accessibility_id(id)
            .role(Role::Button)
            .aria_label(label)
            .justify_center()
            .flex_shrink_0()
            .gap(px(if l.compact { 5. } else { 8. }))
            .px(px(if l.large {
                19.
            } else if l.compact {
                12.
            } else {
                16.
            }))
            .h(px(side))
            .rounded(px(7.))
            .bg(rgb(if primary { ORANGE } else { 0xeff2f6 }))
            .when(self.enabled(command), |b| {
                b.hover(move |s| s.bg(rgb(if primary { 0xe87700 } else { 0xe3e8ef })))
            })
            .when_some(glyph, |b, g| {
                b.child(icon(g, if l.large { 20. } else { 17. }, color))
            })
            .child(
                text(
                    label,
                    if l.large {
                        17.
                    } else if l.compact {
                        13.
                    } else {
                        15.
                    },
                    color,
                )
                .font_weight(FontWeight::SEMIBOLD),
            );
        self.wire(button, command, cx)
    }

    fn title(&self, l: Layout) -> impl IntoElement {
        let font = if l.large { 18. } else { 16. };
        TitleBar::new()
            .h(px(l.title))
            .pl_0()
            .bg(rgb(0xeef2f7))
            .border_color(rgb(LINE))
            .child(
                row()
                    .h_full()
                    .flex_1()
                    .child(
                        row()
                            .w(px(if l.large { 167. } else { 141. }))
                            .pl(px(l.margin))
                            .gap(px(10.))
                            .child(bitmap(&self.logo, if l.large { 28. } else { 24. }))
                            .child(strong("大扫货", font)),
                    )
                    .child(
                        row()
                            .mt(px(2.))
                            .h(px(l.title - 2.))
                            .w(px(if l.large { 310. } else { 254. }))
                            .px(px(14.))
                            .rounded_t(px(8.))
                            .bg(rgb(0xfbfcfe))
                            .gap(px(12.))
                            .child(icon(IconName::Download, font + 4., BLUE))
                            .child(strong("下载", font))
                            .child(div().flex_1())
                            .child(
                                row()
                                    .occlude()
                                    .id("close-tab")
                                    .size(px(26.))
                                    .rounded(px(4.))
                                    .justify_center()
                                    .hover(|s| s.bg(rgb(LINE)))
                                    .cursor_pointer()
                                    .tooltip(|w, cx| Tooltip::new("关闭窗口").build(w, cx))
                                    .on_click(|_, window, _| window.remove_window())
                                    .child(icon(IconName::X, 17., INK)),
                            ),
                    )
                    .child(
                        row()
                            .id("new-demo")
                            .occlude()
                            .ml(px(11.))
                            .size(px(29.))
                            .justify_center()
                            .rounded(px(5.))
                            .hover(|s| s.bg(rgb(LINE)))
                            .cursor_pointer()
                            .tooltip(|w, cx| Tooltip::new("新建演示窗口").build(w, cx))
                            .on_click(|_, _, cx| open_demo(cx, Phase::Permission))
                            .child(icon(IconName::Plus, font + 1., INK)),
                    ),
            )
    }

    fn nav(&self, l: Layout, cx: &mut Context<Self>) -> Div {
        use Command::*;
        let font = if l.large { 17. } else { 14. };
        let box_h = if l.large { 43. } else { 34. };
        let locked = !self.enabled(Sort);
        row()
            .h(px(l.nav))
            .w_full()
            .flex_shrink_0()
            .px(px(l.margin - 4.))
            .gap(px(if l.large { 17. } else { 10. }))
            .bg(rgb(0xfbfcfe))
            .border_b_1()
            .border_color(rgb(LINE))
            .child(self.tool(
                "back",
                IconName::ArrowLeft,
                "返回文件概览",
                Back,
                false,
                l,
                cx,
            ))
            .child(self.tool(
                "forward",
                IconName::ArrowRight,
                "继续分析",
                Analyze,
                false,
                l,
                cx,
            ))
            .child(self.tool("up", IconName::ArrowUp, "返回扫描方式", Reset, false, l, cx))
            .child(self.tool(
                "refresh",
                IconName::RotateCw,
                "重播分析",
                Replay,
                false,
                l,
                cx,
            ))
            .child(
                row()
                    .h(px(box_h))
                    .gap(px(10.))
                    .px(px(12.))
                    .flex_1()
                    .bg(rgb(WHITE))
                    .rounded(px(6.))
                    .child(icon(IconName::ChevronRight, font - 1., 0x8792a3))
                    .child(text("此电脑", font, INK))
                    .child(icon(IconName::ChevronRight, font - 1., 0x8792a3))
                    .child(text("下载", font, INK)),
            )
            .child(
                row()
                    .w(px((l.w * 0.23).clamp(185., 390.)))
                    .h(px(box_h))
                    .bg(rgb(WHITE))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(rgb(LINE))
                    .px(px(6.))
                    .child(
                        Input::new(&self.search)
                            .appearance(false)
                            .cleanable(true)
                            .disabled(locked)
                            .prefix(icon(IconName::Search, font + 3., 0x455367))
                            .text_size(px(font))
                            .accessibility_id("search-downloads"),
                    ),
            )
    }

    fn toolbar(&self, l: Layout, cx: &mut Context<Self>) -> Div {
        use Command::*;
        let paused = self.flow.paused.is_some();
        let phase = self.flow.phase;
        let playing = phase == Phase::Gather;
        let font = if l.large { 15. } else { 13. };
        row()
            .h(px(l.tools))
            .w_full()
            .flex_shrink_0()
            .px(px(l.margin - 5.))
            .bg(rgb(0xfafbfd))
            .gap(px(if l.large { 15. } else { 7. }))
            .child(self.tool("restart", IconName::ListRestart, "重来", Reset, true, l, cx))
            .child(self.tool("undo", IconName::Undo2, "撤销", Undo, true, l, cx))
            .child(self.tool("replay", IconName::RotateCcw, "重播", Replay, true, l, cx))
            .when(playing, |r| {
                r.child(self.tool(
                    "pause",
                    if paused {
                        IconName::Play
                    } else {
                        IconName::Pause
                    },
                    if paused { "继续" } else { "暂停" },
                    Pause,
                    true,
                    l,
                    cx,
                ))
            })
            .child(separator())
            .child(self.tool(
                "sort",
                IconName::ArrowUpDown,
                if self.by_size {
                    "按时间"
                } else {
                    "按大小"
                },
                Sort,
                true,
                l,
                cx,
            ))
            .child(self.tool(
                "density",
                IconName::List,
                if self.dense {
                    "标准视图"
                } else {
                    "紧凑视图"
                },
                Density,
                true,
                l,
                cx,
            ))
            .child(div().flex_1())
            .when(
                matches!(phase, Phase::Gather | Phase::Ready | Phase::Release(_)),
                |r| {
                    let group = self.flow.group().unwrap();
                    r.pr(px(7.)).child(text(
                        format!(
                            "{}    {} / {}",
                            if group.cleanable {
                                "可清理"
                            } else {
                                "待看"
                            },
                            self.flow.history.len() + 1,
                            GROUPS.len()
                        ),
                        font,
                        MUTED,
                    ))
                },
            )
    }

    fn scan_label(&self) -> &'static str {
        if self.flow.mft {
            "模拟 MFT 扫描"
        } else {
            "模拟普通扫描"
        }
    }

    fn permission(&self, l: Layout, cx: &mut Context<Self>) -> Div {
        col()
            .size_full()
            .justify_center()
            .gap(px(14.))
            .child(icon(IconName::ShieldCheck, 48., BLUE))
            .child(strong("选择扫描方式", 23.))
            .child(text("下载文件夹  ·  内置样本", 14., MUTED))
            .child(
                row()
                    .mt(px(10.))
                    .gap(px(10.))
                    .child(self.action(
                        "mft",
                        "模拟授权并扫描",
                        Command::Scan(true),
                        Some(IconName::ScanLine),
                        true,
                        l,
                        cx,
                    ))
                    .child(self.action(
                        "ordinary",
                        "跳过，普通扫描",
                        Command::Scan(false),
                        None,
                        false,
                        l,
                        cx,
                    )),
            )
            .child(text("模拟授权使用 MFT，不会请求系统提权。", 13., MUTED))
    }

    fn scan(&self, t: f32) -> Div {
        let p = unit(t / self.flow.duration().unwrap());
        let count = (p * FILES.len() as f32) as usize;
        let kb: u32 = FILES[..count].iter().map(|f| f.kb).sum();
        col()
            .size_full()
            .justify_center()
            .gap(px(15.))
            .child(icon(IconName::FolderSearch, 52., BLUE))
            .child(strong(self.scan_label(), 22.))
            .child(
                div()
                    .w(px(290.))
                    .h(px(5.))
                    .rounded_full()
                    .bg(rgb(LINE))
                    .child(div().w(relative(p)).h_full().rounded_full().bg(rgb(ORANGE))),
            )
            .child(text(
                format!("{} / {} 个项目   ·   {}", count, FILES.len(), capacity(kb)),
                14.,
                MUTED,
            ))
    }

    fn overview(&self, l: Layout, cx: &mut Context<Self>) -> Div {
        let total: u32 = FILES.iter().map(|file| file.kb).sum();
        let action = if self.flow.history.is_empty() {
            "AI 分析"
        } else if self.flow.group().is_none() {
            "查看汇总"
        } else {
            "继续分析"
        };
        col()
            .absolute()
            .left(px(l.w * 0.5 - 150.))
            .w(px(300.))
            .top(px(l.body * 0.25))
            .gap(px(12.))
            .child(icon(
                IconName::FolderDown,
                if l.large { 68. } else { 54. },
                BLUE,
            ))
            .child(strong("下载", 23.))
            .child(text(
                format!("{} 个项目   ·   {}", FILES.len(), capacity(total)),
                15.,
                MUTED,
            ))
            .child(row().mt(px(10.)).child(self.action(
                "analyze",
                action,
                Command::Analyze,
                Some(IconName::Sparkles),
                true,
                l,
                cx,
            )))
    }

    fn matches(&self, id: usize) -> bool {
        self.query.is_empty() || FILES[id].name.to_lowercase().contains(&self.query)
    }

    fn slots(&self, l: Layout) -> Vec<Slot> {
        let mut order: Vec<_> = (0..FILES.len()).collect();
        if self.by_size {
            order.sort_by_key(|&id| Reverse(FILES[id].kb));
        }
        let mut slots = vec![l.slot(0, self.dense); FILES.len()];
        for (index, &id) in order.iter().enumerate() {
            slots[id] = l.slot(index, self.dense);
        }
        slots
    }

    fn file_row(
        &self,
        id: usize,
        slot: Slot,
        l: Layout,
        scene: Option<&Scene>,
        t: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let file = &FILES[id];
        let flight = scene.and_then(|scene| scene.cards.iter().find(|card| card.id == id));
        let collecting = matches!(
            self.flow.phase,
            Phase::Release(Exit::Decide(Choice::Trash | Choice::Archive))
        );
        let vacancy = flight.map_or(0., |card| if collecting { card.opacity } else { card.face });
        let tap = scene.is_some_and(|s| s.tap == Some(id));
        let decision = group_of(id).and_then(|group| self.flow.history.get(group).copied());
        let focus = self.focus == Some(id);
        let expandable = self.flow.phase == Phase::Expand;
        let entrance = if expandable {
            unit((t / EXPAND - slot.y / l.body * 0.48) * 1.85)
        } else {
            1.
        };
        let x = slot.x + (if slot.right { 1. } else { -1. }) * (1. - entrance) * 30.;
        let mut root = div()
            .absolute()
            .left(px(x))
            .top(px(slot.y - slot.h * 0.5))
            .w(px(slot.w))
            .h(px(slot.h))
            .opacity(entrance * if self.matches(id) { 1. } else { 0.14 });
        if vacancy > 0. {
            root = root.child(
                div()
                    .absolute()
                    .size_full()
                    .border_1()
                    .border_dashed()
                    .rounded(px(7.))
                    .border_color(rgb(if focus { ORANGE } else { 0xc6d1df }))
                    .opacity(vacancy),
            );
        }
        if vacancy >= 1. {
            return root;
        }
        let name_font = if l.large {
            16.5
        } else if l.compact {
            12.
        } else {
            14.
        };
        let detail_font = if l.large {
            13.5
        } else if l.compact {
            10.
        } else {
            11.5
        };
        let stacked = l.col < 290.;
        let long_name = file.name.ends_with(".exe") && !stacked;
        let name = text(
            file.name,
            if long_name { name_font - 1. } else { name_font },
            INK,
        )
        .when(file.name.is_ascii(), |n| n.font_family("Segoe UI"))
        .when(stacked, |n| {
            n.line_height(px(if l.compact { 14. } else { 17. }))
        })
        .min_w_0()
        .truncate()
        .flex_1();
        let details = row()
            .flex_shrink_0()
            .font_family("Segoe UI")
            .when(stacked, |r| r.h(px(if l.compact { 12. } else { 14. })))
            .gap(px(if stacked {
                8.
            } else if l.large {
                23.
            } else {
                13.
            }))
            .child(text(capacity(file.kb), detail_font, 0x2b3647))
            .child(text(file.date, detail_font, 0x2b3647));
        let content = if stacked {
            div()
                .flex()
                .flex_col()
                .justify_center()
                .min_w_0()
                .flex_1()
                .child(name)
                .child(details)
        } else {
            row()
                .gap(px(3.))
                .min_w_0()
                .flex_1()
                .child(name)
                .child(details)
        };
        let button = row()
            .id(("file", id))
            .size_full()
            .rounded(px(6.))
            .pl(px(4.))
            .pr(px(3.))
            .gap(px(if l.compact { 6. } else { 11. }))
            .opacity(1. - vacancy)
            .when(tap, |r| r.bg(rgb(0xffefdc)))
            .when(focus, |r| r.bg(rgb(0xe6f3ff)))
            .when(!self.query.is_empty() && self.matches(id), |r| {
                r.bg(rgb(0xfff3d9))
            })
            .when(self.enabled(Command::Inspect(id)), |r| {
                r.hover(|s| s.bg(rgb(0xeff6fd)))
            })
            .child(
                div()
                    .relative()
                    .size(px(l.icon))
                    .flex_shrink_0()
                    .when(flight.is_none() || collecting, |d| {
                        d.child(bitmap(&self.icons[id], l.icon))
                    })
                    .when_some(decision, |d, choice| {
                        let glyph = match choice {
                            Choice::Keep => IconName::CornerUpLeft,
                            Choice::Trash => IconName::Trash,
                            Choice::Archive => IconName::Folder,
                        };
                        d.child(
                            row()
                                .absolute()
                                .bottom(px(-2.))
                                .right(px(-3.))
                                .rounded_full()
                                .justify_center()
                                .size(px(detail_font + 4.))
                                .bg(rgb(if choice == Choice::Keep { MUTED } else { BLUE }))
                                .child(icon(glyph, detail_font, WHITE)),
                        )
                    }),
            )
            .child(content);
        // Keep labels at full contrast during automatic movement, when no row is interactive.
        root.child(if self.enabled(Command::Inspect(id)) {
            self.wire(button, Command::Inspect(id), cx)
        } else {
            button
        })
    }

    fn cards(&self, l: Layout, scene: std::rc::Rc<Scene>, cx: &mut Context<Self>) -> Div {
        let mut stage = div().absolute().size_full();
        for &card in &scene.cards {
            if card.opacity == 0. {
                continue;
            }
            let id = card.id;
            let focused = self.focus == Some(id);
            let pose = card.pose;
            let alpha = if self.matches(id) { 1. } else { 0.23 };
            stage = stage.child(
                div()
                    .absolute()
                    .size_full()
                    .opacity(card.opacity * alpha)
                    .when(card.face > 0., |d| {
                        d.child(
                            div().absolute().size_full().opacity(card.face).child(
                                canvas(
                                    |_, _, _| (),
                                    move |b, _, w, _| paint::face(w, b.origin, card, focused),
                                )
                                .size_full(),
                            ),
                        )
                    })
                    .child(
                        div()
                            .absolute()
                            .left(px(card.icon.x - card.icon_size * 0.5))
                            .top(px(card.icon.y - card.icon_size * 0.5))
                            .child(bitmap(&self.icons[id], card.icon_size)),
                    ),
            );
            if self.enabled(Command::Inspect(id)) {
                let hit = div()
                    .id(("card", id))
                    .absolute()
                    .left(px(pose.pos.x - pose.w * 0.48))
                    .top(px(pose.pos.y - pose.h * 0.47))
                    .w(px(pose.w * 0.96))
                    .h(px(pose.h * 0.94))
                    .aria_label(FILES[id].name)
                    .tooltip(move |w, cx| {
                        Tooltip::new(format!(
                            "下载  ›  {}   ·   {}",
                            FILES[id].name,
                            capacity(FILES[id].kb)
                        ))
                        .build(w, cx)
                    });
                stage = stage.child(self.wire(hit, Command::Inspect(id), cx));
            }
        }
        let s = l.scale.max(0.67) * (1. - scene.pulse * 0.16);
        stage
            .child(
                div()
                    .absolute()
                    .left(px(scene.tip.x - 25. * s))
                    .top(px(scene.tip.y - 22. * s))
                    .opacity(scene.cursor_alpha)
                    .child(
                        img(ImageSource::Image(self.pointer.clone()))
                            .w(px(94. * s))
                            .h(px(112. * s)),
                    ),
            )
            .child(
                canvas(
                    |_, _, _| (),
                    move |b, _, w, _| paint::cursor(w, b.origin, &scene, s),
                )
                .absolute()
                .size_full(),
            )
    }

    fn decisions(&self, l: Layout, group: Group, t: f32, cx: &mut Context<Self>) -> Div {
        if !self.query.is_empty() {
            return row()
                .absolute()
                .w_full()
                .justify_center()
                .top(px(l.actions_top()))
                .child(self.action(
                    "clear-search",
                    "返回整组",
                    Command::ClearSearch,
                    Some(IconName::ArrowLeft),
                    false,
                    l,
                    cx,
                ));
        }
        let alpha = if matches!(self.flow.phase, Phase::Release(_)) {
            1. - unit((t - 0.39) / 0.52)
        } else {
            1.
        };
        let font = if l.large {
            21.
        } else if l.compact {
            15.
        } else {
            18.
        };
        let buttons = row()
            .h(px(l.action_height()))
            .justify_center()
            .gap(px(if l.compact { 7. } else { 13. }))
            .px(px(if l.compact { 8. } else { 14. }))
            .rounded(px(8.))
            .bg(rgb(0xf6f8fb))
            .border_1()
            .border_color(rgb(0xeef1f5))
            .when(group.cleanable, |r| {
                r.child(self.action(
                    "trash",
                    Choice::Trash.label(),
                    Command::Decide(Choice::Trash),
                    Some(IconName::Trash),
                    true,
                    l,
                    cx,
                ))
            })
            .child(self.action(
                "archive",
                Choice::Archive.label(),
                Command::Decide(Choice::Archive),
                Some(IconName::FolderClosed),
                !group.cleanable,
                l,
                cx,
            ))
            .child(separator())
            .child(self.action(
                "keep",
                Choice::Keep.label(),
                Command::Decide(Choice::Keep),
                None,
                false,
                l,
                cx,
            ));
        col()
            .absolute()
            .w_full()
            .top(px(l.caption_top()))
            .opacity(alpha)
            .child(
                row()
                    .gap(px(9.))
                    .child(icon(IconName::Sparkles, font + 1., ORANGE))
                    .child(strong(group.message(), font).font_weight(FontWeight::BOLD)),
            )
            .child(
                row()
                    .absolute()
                    .top(px(l.actions_top() - l.caption_top()))
                    .child(buttons),
            )
    }

    fn summary(&self, l: Layout, cx: &mut Context<Self>) -> Div {
        let (count, kb) = self.flow.plan();
        let width = (l.w - 2. * (l.col + l.margin) - 36.).min(428.);
        let font = if l.compact { 13. } else { 15. };
        col()
            .absolute()
            .left(px((l.w - width) * 0.5))
            .w(px(width))
            .h_full()
            .justify_center()
            .gap(px(if l.compact { 11. } else { 16. }))
            .child(icon(IconName::FileCheck, 40., BLUE))
            .child(strong("模拟方案汇总", 21.))
            .child(text(
                format!("纳入方案 {count} 个项目   ·   {}", capacity(kb)),
                font,
                MUTED,
            ))
            .children(GROUPS.iter().zip(&self.flow.history).map(|(g, choice)| {
                row()
                    .w_full()
                    .h(px(35.))
                    .border_b_1()
                    .border_color(rgb(LINE))
                    .child(text(format!("{} {}", g.ids.len(), g.title), font, INK).flex_1())
                    .child(text(capacity(g.kb()), font, MUTED))
                    .child(
                        text(
                            choice.label(),
                            font,
                            if *choice == Choice::Keep {
                                MUTED
                            } else {
                                0x1568b3
                            },
                        )
                        .w(px(98.))
                        .text_right(),
                    )
            }))
            .child(text("仅记录本次选择，未修改真实文件。", 13., MUTED))
            .child(
                row()
                    .gap(px(10.))
                    .child(self.action(
                        "summary-undo",
                        "撤销上一步",
                        Command::Undo,
                        Some(IconName::Undo2),
                        false,
                        l,
                        cx,
                    ))
                    .child(self.action(
                        "summary-reset",
                        "重来",
                        Command::Reset,
                        Some(IconName::RotateCcw),
                        true,
                        l,
                        cx,
                    )),
            )
    }

    fn workspace(&self, l: Layout, t: f32, cx: &mut Context<Self>) -> Div {
        let mut body = div()
            .relative()
            .w_full()
            .h(px(l.body))
            .flex_shrink_0()
            .overflow_hidden()
            .bg(rgb(WHITE));
        match self.flow.phase {
            Phase::Permission => return body.child(self.permission(l, cx)),
            Phase::Scan => return body.child(self.scan(t)),
            _ => {}
        }
        let slots = self.slots(l);
        let scene = Scene::frame(l, &slots, &self.flow, t);
        for (id, &slot) in slots.iter().enumerate() {
            body = body.child(self.file_row(id, slot, l, scene.as_ref(), t, cx));
        }
        if let Some(scene) = scene {
            let scene = std::rc::Rc::new(scene);
            let ink = scene.clone();
            body = body.child(
                canvas(
                    |_, _, _| (),
                    move |b, _, w, _| paint::trails(w, b.origin, &ink, l),
                )
                .absolute()
                .size_full(),
            );
            if matches!(self.flow.phase, Phase::Ready | Phase::Release(_)) {
                body = body.child(self.decisions(l, self.flow.group().unwrap(), t, cx));
            }
            body = body.child(self.cards(l, scene, cx));
        } else {
            body = match self.flow.phase {
                Phase::Overview => body.child(self.overview(l, cx)),
                Phase::Summary => body.child(self.summary(l, cx)),
                _ => body,
            };
        }
        body
    }

    fn footer(&self, l: Layout, t: f32) -> Div {
        let font = if l.large {
            16.
        } else if l.compact {
            11.5
        } else {
            13.
        };
        let (count, kb) = self.flow.plan();
        let status = if let Some(i) = self.focus {
            let state = match group_of(i) {
                None => "保护项",
                Some(group) => self.flow.history.get(group).map_or("仅查看", |c| c.label()),
            };
            format!(
                "{}   ·   {}   ·   {}",
                FILES[i].name,
                capacity(FILES[i].kb),
                state
            )
        } else if !self.query.is_empty() {
            format!(
                "找到 {} 个匹配项",
                (0..FILES.len()).filter(|&id| self.matches(id)).count()
            )
        } else {
            match self.flow.phase {
                Phase::Permission => "等待选择扫描方式".to_owned(),
                Phase::Scan => format!(
                    "{}   {:.0}%",
                    self.scan_label(),
                    unit(t / self.flow.duration().unwrap()) * 100.
                ),
                Phase::Expand | Phase::Overview => format!("{}完成", self.scan_label()),
                Phase::Gather if self.flow.paused.is_some() => "已暂停".to_owned(),
                Phase::Gather => "AI 正在核对文件".to_owned(),
                Phase::Ready | Phase::Release(_) => {
                    let g = self.flow.group().unwrap();
                    format!("正在查看 {} 项   {}", g.ids.len(), capacity(g.kb()))
                }
                Phase::Summary => "已完成".to_owned(),
            }
        };
        row()
            .h(px(l.foot))
            .w_full()
            .px(px(l.margin))
            .border_t_1()
            .border_color(rgb(LINE))
            .bg(rgb(0xfcfdff))
            .gap(px(if l.compact { 9. } else { 16. }))
            .when(
                !matches!(self.flow.phase, Phase::Permission | Phase::Scan),
                |r| {
                    r.child(text(format!("{} 个项目", FILES.len()), font, MUTED))
                        .child(separator())
                },
            )
            .child(text(status, font, MUTED).min_w_0().truncate())
            .when(
                matches!(
                    self.flow.phase,
                    Phase::Gather | Phase::Ready | Phase::Release(_) | Phase::Summary
                ) || !self.flow.history.is_empty(),
                |r| {
                    r.child(separator()).child(text(
                        format!("方案 {} 项   {}", count, capacity(kb)),
                        font,
                        MUTED,
                    ))
                },
            )
            .child(div().flex_1())
            .child(icon(IconName::ShieldCheck, font + 3., 0x56728d))
            .child(text("离线模拟 · 可撤销 · 不改动文件", font, MUTED))
    }
}

impl Render for SpatialFlowDemo {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let size = window.viewport_size();
        let l = Layout::new(size.width.into(), size.height.into());
        self.flow.advance(self.flow.elapsed());
        let t = self.flow.elapsed();
        if self.flow.duration().is_some() && self.flow.paused.is_none() {
            window.request_animation_frame();
        }
        col()
            .size_full()
            .overflow_hidden()
            .font_family("Microsoft YaHei UI")
            .text_color(rgb(INK))
            .bg(rgb(WHITE))
            .child(div().w_full().flex_shrink_0().child(self.title(l)))
            .child(self.nav(l, cx))
            .child(self.toolbar(l, cx))
            .child(self.workspace(l, t, cx))
            .child(self.footer(l, t))
    }
}

fn open_demo(cx: &mut App, phase: Phase) {
    let mut initial = size(px(1586.), px(992.));
    if let Some(display) = cx.primary_display() {
        let available = display.visible_bounds().size;
        initial = initial.min(&size(available.width - px(44.), available.height - px(54.)));
    }
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, initial, cx))),
        window_min_size: Some(size(px(860.), px(550.)).min(&initial)),
        titlebar: Some(TitlebarOptions {
            title: Some("大扫货 · 下载 · 离线演示".into()),
            ..TitleBar::title_bar_options()
        }),
        ..TitleBar::window_options()
    };
    gpui_kit::open_window(options, cx, move |window, cx| {
        cx.new(|cx| SpatialFlowDemo::new(phase, window, cx))
    })
    .detach_and_log_err(cx);
}

fn main() {
    let arg = std::env::args().nth(1);
    let phase = match arg.as_deref() {
        Some("--scene") => Some(Phase::Gather),
        Some("--ready") => Some(Phase::Ready),
        Some("--classic") => Some(Phase::Permission),
        _ => None,
    };
    let direct_review = match arg.as_deref() {
        Some("--mft") => Some(0u8),
        Some("--ai") => Some(1u8),
        Some("--list") => Some(2u8),
        _ => None,
    };
    gpui_kit::application()
        .with_assets(gpui_kit::assets::AllAssets)
        .run(move |cx| {
            gpui_kit::init(cx);
            Theme::change(ThemeMode::Light, None, cx);
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();
            if let Some(phase) = phase {
                open_demo(cx, phase);
            } else if let Some(mode) = direct_review {
                review::launch_main_direct(cx, mode);
            } else {
                review::launch(cx);
            }
        });
}
