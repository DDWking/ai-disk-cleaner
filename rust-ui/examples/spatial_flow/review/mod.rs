//! Interactive GPUI Demo pairing the approved frameless circular logo splash
//! with the two-stage warm-white/charcoal/brand-yellow spatial experience:
//! Scene 1 (MFT Spatial Ring + Tree/Largest/Types) -> Scene 2 (6-Batch AI Stage).
mod agent;
mod canvas_art;
mod startup;
mod state;
mod view;

use crate::LOGO;
use gpui_kit::{
    assets::IconName,
    component::{Icon, Sizable, TitleBar},
    prelude::FluentBuilder,
    *,
};
use startup::Startup;
use state::OverviewStage;
use std::{sync::Arc, time::Instant as Clock};
use view::ReviewDemo;

pub(super) const INK: u32 = 0x161615;
pub(super) const MUTED: u32 = 0x6e6d68;
pub(super) const LINE: u32 = 0xebeae6;
pub(super) const WHITE: u32 = 0xffffff;
// Official shipped DashaoHuo brand orange-yellow palette (App.xaml & theme.rs)
pub(super) const GOLD: u32 = 0xff4d00;
pub(super) const GOLD_BRIGHT: u32 = 0xff5000;
pub(super) const GOLD_HOVER: u32 = 0xe64500;
pub(super) const GOLD_SOFT: u32 = 0xfff1eb;
#[allow(dead_code)]
pub(super) const GOLD_TINT: u32 = 0xffede2;
pub(super) const GOLD_BORDER: u32 = 0xffd6c2;
pub(super) const GOLD_TEXT: u32 = 0xc43b08;
pub(super) const GREEN: u32 = 0x229674;
pub(super) const SOFT_GREEN: u32 = 0xebf9f4;
pub(super) const CHARCOAL_PILL: u32 = 0x161615;

pub(super) fn image(bytes: &[u8]) -> Arc<Image> {
    Arc::new(Image::from_bytes(ImageFormat::Png, bytes.to_vec()))
}

pub(super) fn row() -> Div {
    div().flex().flex_row().items_center()
}

pub(super) fn col() -> Div {
    div().flex().flex_col()
}

pub(super) fn label(value: impl Into<SharedString>, size: f32, color: u32) -> Div {
    div()
        .text_size(px(size))
        .line_height(px(size * 1.38))
        .text_color(rgb(color))
        .child(value.into())
}

pub(super) fn bold(value: impl Into<SharedString>, size: f32) -> Div {
    label(value, size, INK).font_weight(FontWeight::BOLD)
}

pub(super) fn semibold(value: impl Into<SharedString>, size: f32, color: u32) -> Div {
    label(value, size, color).font_weight(FontWeight::SEMIBOLD)
}

pub(super) fn mono(value: impl Into<SharedString>, size: f32, color: u32) -> Div {
    label(value, size, color).font_family("Cascadia Mono")
}

pub(super) fn mono_bold(value: impl Into<SharedString>, size: f32, color: u32) -> Div {
    label(value, size, color)
        .font_family("Cascadia Mono")
        .font_weight(FontWeight::BOLD)
}

pub(super) fn icon(name: IconName, side: f32, color: u32) -> Icon {
    Icon::new(name).with_size(px(side)).text_color(rgb(color))
}

pub(super) fn picture(image: &Arc<Image>, side: f32) -> impl IntoElement {
    img(ImageSource::Image(image.clone()))
        .size(px(side))
        .flex_shrink_0()
}

pub(super) fn card_shadow() -> Vec<BoxShadow> {
    vec![
        BoxShadow::new(px(0.), px(8.), rgb(0x1f232b).opacity(0.065).into()).blur_radius(px(22.)),
        BoxShadow::new(px(0.), px(2.), rgb(0x2d2412).opacity(0.035).into()).blur_radius(px(6.)),
    ]
}

pub(super) fn hero_card_shadow() -> Vec<BoxShadow> {
    vec![
        BoxShadow::new(px(0.), px(16.), rgb(0x161615).opacity(0.12).into()).blur_radius(px(32.)),
        BoxShadow::new(px(0.), px(4.), rgb(GOLD).opacity(0.16).into()).blur_radius(px(16.)),
        BoxShadow::new(px(0.), px(2.), rgb(0x161615).opacity(0.06).into()).blur_radius(px(2.)),
    ]
}

pub(super) fn instrument_shadow() -> Vec<BoxShadow> {
    vec![
        BoxShadow::new(px(0.), px(10.), rgb(0x161615).opacity(0.075).into()).blur_radius(px(24.)),
        BoxShadow::new(px(0.), px(2.), rgb(0x161615).opacity(0.05).into()).blur_radius(px(2.)),
    ]
}

pub(super) fn keycap_shadow() -> Vec<BoxShadow> {
    vec![
        BoxShadow::new(px(0.), px(3.), rgb(0x9a2a00).opacity(0.45).into()).blur_radius(px(0.)),
        BoxShadow::new(px(0.), px(12.), rgb(GOLD).opacity(0.32).into()).blur_radius(px(24.)),
    ]
}

pub(super) fn pill_shadow() -> Vec<BoxShadow> {
    vec![
        BoxShadow::new(px(0.), px(6.), rgb(0x1f232b).opacity(0.075).into()).blur_radius(px(18.)),
    ]
}

pub(super) fn gold_button_shadow() -> Vec<BoxShadow> {
    vec![
        BoxShadow::new(px(0.), px(10.), rgb(GOLD).opacity(0.32).into()).blur_radius(px(24.)),
        BoxShadow::new(px(0.), px(3.), rgb(GOLD_TEXT).opacity(0.18).into()).blur_radius(px(8.)),
    ]
}

pub(super) fn main_window_size(cx: &App) -> Size<Pixels> {
    let mut initial = size(px(1448.), px(844.));
    if let Some(display) = cx.primary_display() {
        let available = display.visible_bounds().size;
        // Leave enough desktop breathing room around the window so the 36px
        // Windows 11-matched morph shadow never clips against screen edges.
        initial = initial.min(&size(available.width - px(84.), available.height - px(74.)));
    }
    initial
}

pub(super) fn launch(cx: &mut App) {
    let size = startup::window_size();
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, size, cx))),
        window_min_size: Some(size),
        titlebar: Some(TitlebarOptions {
            title: Some(startup::SPLASH_TITLE.into()),
            appears_transparent: true,
            ..Default::default()
        }),
        focus: true,
        show: true,
        kind: WindowKind::PopUp,
        is_movable: false,
        is_resizable: false,
        is_minimizable: false,
        window_background: WindowBackgroundAppearance::Transparent,
        window_decorations: Some(WindowDecorations::Client),
        ..Default::default()
    };
    cx.open_window(options, |_, cx| {
        startup::configure_splash_window();
        cx.new(|_| Startup::new())
    })
    .detach_and_log_err(cx);
}

pub(super) fn launch_main_direct(cx: &mut App, mode: u8) {
    let stage = if mode == 1 {
        OverviewStage::AiBatches
    } else {
        OverviewStage::MftRing
    };
    let open_list = mode == 2;
    let initial = main_window_size(cx);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, initial, cx))),
        window_min_size: Some(size(px(1100.), px(720.)).min(&initial)),
        titlebar: Some(TitlebarOptions {
            title: Some("大扫货 · AI 磁盘清理".into()),
            appears_transparent: true,
            ..TitleBar::title_bar_options()
        }),
        ..TitleBar::window_options()
    };
    gpui_kit::open_window(options, cx, move |window, cx| {
        cx.new(|cx| {
            let mut demo = ReviewDemo::new(stage, false, cx);
            if open_list {
                demo.open_list_tab();
            }
            window.focus(&demo.focus_handle(cx), cx);
            demo
        })
    })
    .detach_and_log_err(cx);
}

fn open_main_hidden(cx: &mut App) -> Task<Result<(AnyWindowHandle, Entity<ReviewDemo>)>> {
    open_main_with(cx, OverviewStage::MftRing, true, true)
}

const MORPH_SHADOW_PAD: f32 = 36.;

fn open_morph_bridge(
    cx: &mut App,
    splash_window: AnyWindowHandle,
    splash_screen_center: Option<(i32, i32)>,
    main_window: AnyWindowHandle,
    main_entity: Entity<ReviewDemo>,
) {
    let main_size = main_window_size(cx);
    // Give GPUI the exact padded window size up front so GPUI's layout bounds match
    // the real Win32 client area (main_size + 2 * MORPH_SHADOW_PAD), guaranteeing
    // inner_target == main_size to 0.0 pixels!
    let morph_size = size(
        main_size.width + px(MORPH_SHADOW_PAD * 2.),
        main_size.height + px(MORPH_SHADOW_PAD * 2.),
    );
    let main_centered = Bounds::centered(None, main_size, cx);
    let morph_bounds = Bounds::new(
        main_centered.origin - point(px(MORPH_SHADOW_PAD), px(MORPH_SHADOW_PAD)),
        morph_size,
    );
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(morph_bounds)),
        window_min_size: Some(morph_size),
        titlebar: Some(TitlebarOptions {
            title: Some(startup::MORPH_TITLE.into()),
            appears_transparent: true,
            ..Default::default()
        }),
        focus: false,
        show: true,
        kind: WindowKind::PopUp,
        is_movable: false,
        is_resizable: false,
        is_minimizable: false,
        window_background: WindowBackgroundAppearance::Transparent,
        window_decorations: Some(WindowDecorations::Client),
        ..Default::default()
    };
    cx.open_window(options, move |_, cx| {
        let morph_rect = startup::configure_morph_window();
        cx.new(|_| {
            startup::MorphBridge::new(
                splash_window,
                splash_screen_center,
                morph_rect,
                main_size,
                main_window,
                main_entity,
            )
        })
    })
    .detach_and_log_err(cx);
}

fn open_main_with(
    cx: &mut App,
    stage: OverviewStage,
    from_splash: bool,
    hidden: bool,
) -> Task<Result<(AnyWindowHandle, Entity<ReviewDemo>)>> {
    let initial = main_window_size(cx);
    let mut options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, initial, cx))),
        window_min_size: Some(size(px(1100.), px(720.)).min(&initial)),
        titlebar: Some(TitlebarOptions {
            title: Some("大扫货 · AI 磁盘清理".into()),
            appears_transparent: true,
            ..TitleBar::title_bar_options()
        }),
        ..TitleBar::window_options()
    };
    options.show = !hidden;
    options.focus = !hidden;
    gpui_kit::open_window(options, cx, move |window, cx| {
        if hidden {
            startup::disable_main_open_transition();
        }
        cx.new(|cx| {
            let demo = ReviewDemo::new(stage, from_splash, cx);
            if !hidden {
                window.focus(&demo.focus_handle(cx), cx);
            }
            demo
        })
    })
}
