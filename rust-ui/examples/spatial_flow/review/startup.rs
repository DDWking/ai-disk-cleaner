//! Frameless 260x260 circular brand-logo splash + brief 0.52s exact-rect MorphBridge:
//! 1) During 0% -> 100% + hold, ONLY the compact 260x260 circular window exists on
//!    the desktop so other windows remain 100% clickable and unobstructed.
//! 2) Upon completion, the native Main Window is created hidden (`show: false`) with
//!    DWM open-transition disabled BEFORE ShowWindow, and a brief 0.52s MorphBridge
//!    snaps to the exact physical client rect of the Main Window (0px deviation) to
//!    expand smoothly from the circular logo into the MFT Spatial Ring before
//!    revealing the Main Window seamlessly.
use super::{
    canvas_art::{self, RingGeometry},
    *,
};
use crate::scene::{ease, unit};
use std::time::Duration;

pub(super) const SPLASH_TITLE: &str = "大扫货 · 启动";
pub(super) const MORPH_TITLE: &str = "大扫货 · 展开";

const WINDOW_SIDE: f32 = 260.;
const INITIAL_HOLD_SECONDS: f32 = 0.16;
const SWEEP_SECONDS: f32 = 2.69;
const FINAL_HOLD_SECONDS: f32 = 0.62;
const EXPAND_SECONDS: f32 = 0.92;
const REDUCED_MOTION_SECONDS: f32 = 0.35;

// Proportions measured directly from src/AiDiskCleaner/Assets/logo-256.png.
const RING_OUTER: f32 = 84.;
const RING_INNER: f32 = 31.6;
const BLADE_OUTER: f32 = 101.3;
const BLADE_INNER: f32 = 11.;
const BLADE_START_DEG: f32 = 303.5;
const BLADE_END_DEG: f32 = 334.5;
const WEDGE_GAP_PX: f32 = 7.4;
const SLIT_ANGLE_DEG: f32 = 135.;
const SLIT_HALF_PX: f32 = 4.05;
const PILL_RADIUS: f32 = 25.5;

const LOGO_BLACK: u32 = 0x181817;
const LOGO_BLADE: u32 = 0xf25408;
const PILL_FILL: u32 = 0xfffdf9;
const SHADOW_COLOR: u32 = 0x10141c;

pub(super) fn window_size() -> Size<Pixels> {
    size(px(WINDOW_SIDE), px(WINDOW_SIDE))
}

fn ease_heavy_mecha(t: f32) -> f32 {
    // Deliberate weighted hydraulic acceleration -> authoritative damped lock-in.
    let t = unit(t);
    if t < 0.36 {
        let u = t / 0.36;
        0.24 * u * u * u
    } else {
        let u = (t - 0.36) / 0.64;
        let inv = 1. - u;
        0.24 + 0.76 * (1. - inv * inv * inv * inv)
    }
}

fn ease_in_out_quint(t: f32) -> f32 {
    let t = unit(t);
    if t < 0.5 {
        16. * t * t * t * t * t
    } else {
        1. - (-2. * t + 2.).powi(5) * 0.5
    }
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

#[derive(Clone, Copy, Debug)]
struct RingArc {
    start_line_deg: f32,
    start_offset: f32,
    end_line_deg: f32,
    end_offset: f32,
}

impl RingArc {
    fn start_out_deg(self) -> f32 {
        self.start_line_deg + (self.start_offset / RING_OUTER).asin().to_degrees()
    }

    fn start_in_deg(self) -> f32 {
        self.start_line_deg + (self.start_offset / RING_INNER).asin().to_degrees()
    }

    fn end_out_deg(self) -> f32 {
        self.end_line_deg - (self.end_offset / RING_OUTER).asin().to_degrees()
    }

    fn end_in_deg(self) -> f32 {
        self.end_line_deg - (self.end_offset / RING_INNER).asin().to_degrees()
    }
}

const ARC_BOTTOM_RIGHT: RingArc = RingArc {
    start_line_deg: BLADE_END_DEG,
    start_offset: WEDGE_GAP_PX,
    end_line_deg: SLIT_ANGLE_DEG + 360.,
    end_offset: SLIT_HALF_PX,
};

const ARC_TOP_LEFT: RingArc = RingArc {
    start_line_deg: SLIT_ANGLE_DEG + 360.,
    start_offset: SLIT_HALF_PX,
    end_line_deg: BLADE_START_DEG + 360.,
    end_offset: WEDGE_GAP_PX,
};

#[derive(Clone, Copy, Debug)]
struct SplashFrame {
    turn_deg: f32,
    progress: f32,
    reveal_front_deg: f32,
    percent: u32,
    badge_alpha: f32,
    ready_to_open: bool,
}

impl SplashFrame {
    fn at(elapsed: f32, animate: bool) -> Self {
        let reveal_start = ARC_BOTTOM_RIGHT.start_out_deg();
        let reveal_end = ARC_TOP_LEFT.end_out_deg();
        if !animate {
            return Self {
                turn_deg: 360.,
                progress: 1.,
                reveal_front_deg: reveal_end,
                percent: 100,
                badge_alpha: 1.,
                ready_to_open: elapsed >= REDUCED_MOTION_SECONDS,
            };
        }

        let u = unit((elapsed - INITIAL_HOLD_SECONDS) / SWEEP_SECONDS);
        let turn_deg = if u <= 0. {
            0.
        } else if u >= 1. {
            360.
        } else {
            360. * ease(u.powf(0.72))
        };

        let start_turn = reveal_start - BLADE_START_DEG;
        let progress = if turn_deg <= start_turn {
            0.
        } else if turn_deg >= 360. {
            1.
        } else {
            unit((turn_deg - start_turn) / (360. - start_turn))
        };

        let reveal_front_deg = reveal_start + progress * (reveal_end - reveal_start);
        let percent = if progress >= 1. {
            100
        } else {
            (progress * 100.).floor().min(99.) as u32
        };
        let badge_alpha = if progress <= 0. {
            0.
        } else {
            ease(unit(progress / 0.08))
        };
        let ready_to_open = elapsed >= INITIAL_HOLD_SECONDS + SWEEP_SECONDS + FINAL_HOLD_SECONDS;

        Self {
            turn_deg,
            progress,
            reveal_front_deg,
            percent,
            badge_alpha,
            ready_to_open,
        }
    }

    fn blade_angles_deg(self) -> [f32; 2] {
        [
            BLADE_START_DEG + self.turn_deg,
            BLADE_END_DEG + self.turn_deg,
        ]
    }
}

#[cfg(target_os = "windows")]
fn find_thread_window_by_title(title: &str) -> windows_sys::Win32::Foundation::HWND {
    use windows_sys::Win32::{
        Foundation::{HWND, LPARAM},
        System::Threading::GetCurrentThreadId,
        UI::WindowsAndMessaging::{EnumThreadWindows, GetWindowTextW},
    };

    struct Search {
        target: Vec<u16>,
        found: HWND,
    }

    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> i32 {
        let search = unsafe { &mut *(lparam as *mut Search) };
        let mut buf = [0u16; 128];
        let len = unsafe { GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
        if len > 0 && buf[..len as usize] == search.target[..] {
            search.found = hwnd;
            return 0;
        }
        1
    }

    let mut search = Search {
        target: title.encode_utf16().collect(),
        found: std::ptr::null_mut(),
    };
    unsafe {
        EnumThreadWindows(
            GetCurrentThreadId(),
            Some(enum_proc),
            (&raw mut search) as LPARAM,
        );
    }
    search.found
}

#[cfg(target_os = "windows")]
unsafe fn make_frameless_transparent_popup(
    hwnd: windows_sys::Win32::Foundation::HWND,
    snap_to_pre_strip_client: bool,
    outer_pad_px: i32,
) -> Option<(i32, i32, i32, i32)> {
    use std::ffi::c_void;
    use windows_sys::Win32::{
        Foundation::{HWND, POINT, RECT},
        UI::WindowsAndMessaging::{
            GWL_EXSTYLE, GWL_STYLE, GetClientRect, GetWindowLongPtrW, SWP_FRAMECHANGED,
            SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SetWindowLongPtrW, SetWindowPos,
            WS_BORDER, WS_CAPTION, WS_DLGFRAME, WS_EX_TOOLWINDOW, WS_POPUP, WS_THICKFRAME,
        },
    };

    #[link(name = "user32")]
    unsafe extern "system" {
        fn ClientToScreen(hwnd: HWND, lppoint: *mut POINT) -> i32;
    }

    #[link(name = "dwmapi")]
    unsafe extern "system" {
        fn DwmSetWindowAttribute(
            hwnd: HWND,
            dwattribute: u32,
            pvattribute: *const c_void,
            cbattribute: u32,
        ) -> i32;
    }

    // Measure exact physical client rect BEFORE stripping WS_THICKFRAME so MorphBridge
    // matches the native Main Window's client rect to 0.0 physical pixels!
    let mut cr = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    let mut origin = POINT { x: 0, y: 0 };
    let measured = if unsafe { GetClientRect(hwnd, &raw mut cr) != 0 && ClientToScreen(hwnd, &raw mut origin) != 0 }
        && cr.right > 0
        && cr.bottom > 0
    {
        Some((origin.x, origin.y, cr.right, cr.bottom))
    } else {
        None
    };

    let style = unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) } as u32;
    let strip = WS_CAPTION | WS_THICKFRAME | WS_BORDER | WS_DLGFRAME;
    let next = (style & !strip) | WS_POPUP;
    unsafe {
        SetWindowLongPtrW(hwnd, GWL_STYLE, next as isize);

        let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, (ex_style | WS_EX_TOOLWINDOW) as isize);

        // Disable DWM non-client frame, rounded-square mask, border, drop shadow, and open-zoom animation.
        const DWMWA_NCRENDERING_POLICY: u32 = 2;
        const DWMNCRP_DISABLED: u32 = 1;
        const DWMWA_TRANSITIONS_FORCEDISABLED: u32 = 3;
        const DWMWA_WINDOW_CORNER_PREFERENCE: u32 = 33;
        const DWMWCP_DONOTROUND: u32 = 1;
        const DWMWA_BORDER_COLOR: u32 = 34;
        const DWMWA_COLOR_NONE: u32 = 0xFFFF_FFFE;

        let ncrp = DWMNCRP_DISABLED;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_NCRENDERING_POLICY,
            (&raw const ncrp).cast(),
            std::mem::size_of::<u32>() as u32,
        );
        let no_trans: u32 = 1;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_TRANSITIONS_FORCEDISABLED,
            (&raw const no_trans).cast(),
            std::mem::size_of::<u32>() as u32,
        );
        let corner = DWMWCP_DONOTROUND;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            (&raw const corner).cast(),
            std::mem::size_of::<u32>() as u32,
        );
        let border = DWMWA_COLOR_NONE;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR,
            (&raw const border).cast(),
            std::mem::size_of::<u32>() as u32,
        );

        clear_accent_backdrop(hwnd);

        if snap_to_pre_strip_client && let Some((x, y, w, h)) = measured {
            SetWindowPos(
                hwnd,
                std::ptr::null_mut(),
                x - outer_pad_px,
                y - outer_pad_px,
                w + outer_pad_px * 2,
                h + outer_pad_px * 2,
                SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
        } else {
            SetWindowPos(
                hwnd,
                std::ptr::null_mut(),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
        }
    }

    measured
}

#[cfg(target_os = "windows")]
pub(super) fn configure_splash_window() {
    let hwnd = find_thread_window_by_title(SPLASH_TITLE);
    if !hwnd.is_null() {
        unsafe {
            let _ = make_frameless_transparent_popup(hwnd, true, 0);
        }
    }
}

#[cfg(not(target_os = "windows"))]
pub(super) fn configure_splash_window() {}

#[cfg(target_os = "windows")]
pub(super) fn configure_morph_window() -> Option<(i32, i32, i32, i32)> {
    let hwnd = find_thread_window_by_title(MORPH_TITLE);
    if hwnd.is_null() {
        return None;
    }
    // Snap strictly to pre-strip CLIENT rect (0 extra offset) so GPUI's logical bounds match Win32 1:1.
    unsafe { make_frameless_transparent_popup(hwnd, true, 0) }
}

#[cfg(not(target_os = "windows"))]
pub(super) fn configure_morph_window() -> Option<(i32, i32, i32, i32)> {
    None
}

#[cfg(target_os = "windows")]
fn splash_screen_center() -> Option<(i32, i32)> {
    use windows_sys::Win32::{Foundation::RECT, UI::WindowsAndMessaging::GetWindowRect};
    let hwnd = find_thread_window_by_title(SPLASH_TITLE);
    if hwnd.is_null() {
        return None;
    }
    let mut r = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    if unsafe { GetWindowRect(hwnd, &raw mut r) } != 0 {
        Some(((r.left + r.right) / 2, (r.top + r.bottom) / 2))
    } else {
        None
    }
}

#[cfg(not(target_os = "windows"))]
fn splash_screen_center() -> Option<(i32, i32)> {
    None
}

#[cfg(target_os = "windows")]
pub(super) fn disable_main_open_transition() {
    use std::ffi::c_void;
    use windows_sys::Win32::Foundation::HWND;

    #[link(name = "dwmapi")]
    unsafe extern "system" {
        fn DwmSetWindowAttribute(
            hwnd: HWND,
            dwattribute: u32,
            pvattribute: *const c_void,
            cbattribute: u32,
        ) -> i32;
    }

    let hwnd = find_thread_window_by_title("大扫货 · AI 磁盘清理");
    if hwnd.is_null() {
        return;
    }
    const DWMWA_TRANSITIONS_FORCEDISABLED: u32 = 3;
    let disabled: u32 = 1;
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_TRANSITIONS_FORCEDISABLED,
            (&raw const disabled).cast(),
            std::mem::size_of::<u32>() as u32,
        );
    }
}

#[cfg(not(target_os = "windows"))]
pub(super) fn disable_main_open_transition() {}

#[cfg(target_os = "windows")]
fn reenable_main_transitions_later() {
    use std::ffi::c_void;
    use windows_sys::Win32::Foundation::HWND;

    #[link(name = "dwmapi")]
    unsafe extern "system" {
        fn DwmSetWindowAttribute(
            hwnd: HWND,
            dwattribute: u32,
            pvattribute: *const c_void,
            cbattribute: u32,
        ) -> i32;
    }

    let hwnd = find_thread_window_by_title("大扫货 · AI 磁盘清理");
    if hwnd.is_null() {
        return;
    }
    let raw = hwnd as usize;
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(260));
        const DWMWA_TRANSITIONS_FORCEDISABLED: u32 = 3;
        let enabled: u32 = 0;
        unsafe {
            let _ = DwmSetWindowAttribute(
                raw as HWND,
                DWMWA_TRANSITIONS_FORCEDISABLED,
                (&raw const enabled).cast(),
                std::mem::size_of::<u32>() as u32,
            );
        }
    });
}

#[cfg(not(target_os = "windows"))]
fn reenable_main_transitions_later() {}

#[cfg(target_os = "windows")]
unsafe fn clear_accent_backdrop(hwnd: windows_sys::Win32::Foundation::HWND) {
    use std::ffi::c_void;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetModuleHandleW(lpmodulename: *const u16) -> *mut c_void;
        fn GetProcAddress(hmodule: *mut c_void, lpprocname: *const i8) -> *const c_void;
    }

    #[repr(C)]
    struct AccentPolicy {
        accent_state: u32,
        accent_flags: u32,
        gradient_color: u32,
        animation_id: u32,
    }

    #[repr(C)]
    struct WindowCompositionAttribData {
        attrib: u32,
        pv_data: *mut c_void,
        cb_data: usize,
    }

    type SetWindowCompositionAttributeFn = unsafe extern "system" fn(
        windows_sys::Win32::Foundation::HWND,
        *mut WindowCompositionAttribData,
    ) -> i32;

    let module_name: Vec<u16> = "user32.dll\0".encode_utf16().collect();
    let user32 = unsafe { GetModuleHandleW(module_name.as_ptr()) };
    if user32.is_null() {
        return;
    }
    let proc = unsafe { GetProcAddress(user32, c"SetWindowCompositionAttribute".as_ptr()) };
    if proc.is_null() {
        return;
    }
    let set_attr: SetWindowCompositionAttributeFn = unsafe { std::mem::transmute(proc) };
    let mut accent = AccentPolicy {
        accent_state: 0,
        accent_flags: 0,
        gradient_color: 0,
        animation_id: 0,
    };
    let mut data = WindowCompositionAttribData {
        attrib: 19,
        pv_data: (&raw mut accent).cast(),
        cb_data: std::mem::size_of::<AccentPolicy>(),
    };
    let _ = unsafe { set_attr(hwnd, &raw mut data) };
}

fn polar(center: Point<Pixels>, radius: f32, angle_deg: f32) -> Point<Pixels> {
    let (s, c) = angle_deg.to_radians().sin_cos();
    center + point(px(radius * c), px(radius * s))
}

fn push_arc(
    path: &mut PathBuilder,
    center: Point<Pixels>,
    radius: f32,
    from_deg: f32,
    to_deg: f32,
    move_first: bool,
) {
    let span = (to_deg - from_deg).abs();
    let steps = ((span * 1.35).ceil() as usize).max(2);
    for i in 0..=steps {
        let deg = from_deg + (to_deg - from_deg) * (i as f32 / steps as f32);
        let p = polar(center, radius, deg);
        if i == 0 && move_first {
            path.move_to(p);
        } else {
            path.line_to(p);
        }
    }
}

fn paint_ring_arc_scaled(
    window: &mut Window,
    center: Point<Pixels>,
    arc: RingArc,
    front_deg: f32,
    scale: f32,
    color: Rgba,
) {
    let s_out = arc.start_out_deg();
    if front_deg <= s_out + 0.08 {
        return;
    }
    let s_in = arc.start_in_deg();
    let e_in = arc.end_in_deg();
    let e_out = arc.end_out_deg();

    let r_out = RING_OUTER * scale;
    let r_in = RING_INNER * scale;
    let start_off = arc.start_offset * scale;
    let end_off = arc.end_offset * scale;

    let mut path = PathBuilder::fill();
    if front_deg < s_in {
        push_arc(&mut path, center, r_out, s_out, front_deg, true);
        let denom = (front_deg - arc.start_line_deg)
            .to_radians()
            .sin()
            .max(1e-4);
        let r_hit = (start_off / denom).clamp(r_in, r_out);
        path.line_to(polar(center, r_hit, front_deg));
    } else if front_deg <= e_in {
        push_arc(&mut path, center, r_out, s_out, front_deg, true);
        push_arc(&mut path, center, r_in, front_deg, s_in, false);
    } else if front_deg < e_out {
        push_arc(&mut path, center, r_out, s_out, front_deg, true);
        let denom = (arc.end_line_deg - front_deg).to_radians().sin().max(1e-4);
        let r_hit = (end_off / denom).clamp(r_in, r_out);
        path.line_to(polar(center, r_hit, front_deg));
        push_arc(&mut path, center, r_in, e_in, s_in, false);
    } else {
        push_arc(&mut path, center, r_out, s_out, e_out, true);
        push_arc(&mut path, center, r_in, e_in, s_in, false);
    }
    path.close();

    if let Ok(built) = path.build() {
        window.paint_path(built, color);
    }
}

fn paint_blade_scaled(
    window: &mut Window,
    center: Point<Pixels>,
    angles_deg: [f32; 2],
    scale: f32,
    color: Rgba,
) {
    let mid = (angles_deg[0] + angles_deg[1]) * 0.5;
    let mut path = PathBuilder::fill();
    path.move_to(polar(center, BLADE_INNER * scale, mid));
    push_arc(
        &mut path,
        center,
        BLADE_OUTER * scale,
        angles_deg[0],
        angles_deg[1],
        false,
    );
    path.close();
    if let Ok(built) = path.build() {
        window.paint_path(built, color);
    }
}

fn paint_logo(window: &mut Window, bounds: Bounds<Pixels>, frame: SplashFrame) {
    let center = bounds.center();
    let blade_angles = frame.blade_angles_deg();

    // Subtle floating shadow strictly behind the currently visible logo parts.
    if frame.progress > 0. {
        for (dy, alpha) in [(4.5, 0.11), (2.0, 0.10)] {
            let shadow_center = center + point(px(0.), px(dy));
            let shadow = rgb(SHADOW_COLOR).opacity(alpha);
            paint_ring_arc_scaled(
                window,
                shadow_center,
                ARC_BOTTOM_RIGHT,
                frame.reveal_front_deg,
                1.,
                shadow,
            );
            paint_ring_arc_scaled(
                window,
                shadow_center,
                ARC_TOP_LEFT,
                frame.reveal_front_deg,
                1.,
                shadow,
            );
        }
    }
    for (dy, alpha) in [(4.5, 0.12), (2.0, 0.10)] {
        paint_blade_scaled(
            window,
            center + point(px(0.), px(dy)),
            blade_angles,
            1.,
            rgb(SHADOW_COLOR).opacity(alpha),
        );
    }

    // Black ring progress bar (only revealed where the yellow-orange blade has swept).
    if frame.progress > 0. {
        paint_ring_arc_scaled(
            window,
            center,
            ARC_BOTTOM_RIGHT,
            frame.reveal_front_deg,
            1.,
            rgb(LOGO_BLACK),
        );
        paint_ring_arc_scaled(
            window,
            center,
            ARC_TOP_LEFT,
            frame.reveal_front_deg,
            1.,
            rgb(LOGO_BLACK),
        );
    }

    // Yellow-orange blade always painted above the black ring so it is never occluded.
    paint_blade_scaled(window, center, blade_angles, 1., rgb(LOGO_BLADE));

    // Compact center percentage backing disc, strictly inside the ring hole and hidden at frame 0.
    if frame.badge_alpha > 0.005 {
        let pill = Bounds::new(
            center - point(px(PILL_RADIUS), px(PILL_RADIUS)),
            size(px(PILL_RADIUS * 2.), px(PILL_RADIUS * 2.)),
        );
        window.paint_drop_shadows(
            pill,
            Corners::all(px(PILL_RADIUS)),
            &[BoxShadow::new(
                px(0.),
                px(2.),
                rgb(SHADOW_COLOR).opacity(0.18 * frame.badge_alpha).into(),
            )
            .blur_radius(px(10.))],
        );
        window.paint_quad(
            fill(pill, rgb(PILL_FILL).opacity(frame.badge_alpha)).corner_radii(px(PILL_RADIUS)),
        );
    }
}

/// Computes the exact target MFT ring geometry inside MorphBridge (whose bounds
/// equal the native Main Window's exact client rect; no bottom bar now, full body_h below 54px titlebar).
fn target_mft_ring(bounds: Bounds<Pixels>) -> RingGeometry {
    let w = f32::from(bounds.size.width);
    let h = f32::from(bounds.size.height);
    let body_h = (h - 54.).max(620.);
    let content_bounds = Bounds::new(
        bounds.origin + point(px(0.), px(54.)),
        size(px(w), px(body_h)),
    );
    RingGeometry::for_bounds(content_bounds)
}

fn paint_corner_brackets(window: &mut Window, rect: Bounds<Pixels>, alpha: f32) {
    if alpha <= 0.01 {
        return;
    }
    let o = rect.origin;
    let w = f32::from(rect.size.width);
    let h = f32::from(rect.size.height);
    let len = 18.0;
    let pad = 10.0;
    let col = rgb(0x272a30).opacity(0.32 * alpha);

    let corners = [
        (o + point(px(pad), px(pad + len)), o + point(px(pad), px(pad)), o + point(px(pad + len), px(pad))),
        (o + point(px(w - pad - len), px(pad)), o + point(px(w - pad), px(pad)), o + point(px(w - pad), px(pad + len))),
        (o + point(px(pad), px(h - pad - len)), o + point(px(pad), px(h - pad)), o + point(px(pad + len), px(h - pad))),
        (o + point(px(w - pad - len), px(h - pad)), o + point(px(w - pad), px(h - pad)), o + point(px(w - pad), px(h - pad - len))),
    ];
    for (a, b, c) in corners {
        let mut p = PathBuilder::stroke(px(1.5));
        p.move_to(a);
        p.line_to(b);
        p.line_to(c);
        if let Ok(built) = p.build() {
            window.paint_path(built, col);
        }
    }
}

fn paint_morph(
    window: &mut Window,
    target_rect: Bounds<Pixels>,
    start_center: Point<Pixels>,
    t: f32,
    paint_outer_shadow: bool,
) {
    let w = f32::from(target_rect.size.width);
    let h = f32::from(target_rect.size.height);
    let end_center = target_rect.center();

    // 1. Weighted hydraulic mecha chassis unfold running continuously through t=0.98 (zero dead pause before handoff!)
    let shell_ease = ease_heavy_mecha(unit((t - 0.04) / 0.94));
    let shell_w = lerp(RING_OUTER * 2.02, w, shell_ease);
    let shell_h = lerp(RING_OUTER * 2.02, h, shell_ease);
    let cur_cx = lerp(f32::from(start_center.x), f32::from(end_center.x), shell_ease);
    let cur_cy = lerp(f32::from(start_center.y), f32::from(end_center.y), shell_ease);
    // Land at exact 8.0px corner radius matching Windows 11 native DWM rounded corners (no corner pop!)
    let radius = lerp(RING_OUTER * 1.01, 8.0, shell_ease);
    let shell_bounds = Bounds::new(
        point(px(cur_cx - shell_w * 0.5), px(cur_cy - shell_h * 0.5)),
        size(px(shell_w), px(shell_h)),
    );

    let shell_alpha = ease(unit((t - 0.02) / 0.16));
    let wave_alpha = ease(unit((t - 0.40) / 0.52));

    // Smoothly ramp an unclipped Windows 11-matched active outer drop shadow across the 36px pad
    // so when the native DWM shadow takes over at handoff there is zero brightness jump.
    if paint_outer_shadow && shell_alpha > 0.01 {
        let shadow_strength = ease(unit((t - 0.14) / 0.78));
        window.paint_drop_shadows(
            shell_bounds,
            Corners::all(px(radius)),
            &[
                BoxShadow::new(
                    px(0.),
                    px(lerp(6., 11., shell_ease)),
                    rgb(SHADOW_COLOR)
                        .opacity(0.24 * shell_alpha * shadow_strength)
                        .into(),
                )
                .blur_radius(px(lerp(14., 30., shell_ease))),
                BoxShadow::new(
                    px(0.),
                    px(2.),
                    rgb(SHADOW_COLOR)
                        .opacity(0.11 * shell_alpha * shadow_strength)
                        .into(),
                )
                .blur_radius(px(8.)),
            ],
        );
    }

    // Paint the warm pearl chassis with exact shared atmosphere layers inside shell_bounds / target_rect
    if shell_alpha > 0.005 {
        window.paint_quad(
            fill(shell_bounds, rgb(canvas_art::BG_PEARL).opacity(shell_alpha))
                .corner_radii(px(radius))
                .border_widths(px(1.0))
                .border_color(rgb(0xdcd8ce).opacity(0.95 * shell_alpha)),
        );
        if wave_alpha > 0.01 {
            canvas_art::paint_atmosphere_layers(window, shell_bounds, false, 0.0, wave_alpha);
        }
    }

    // Subtle mechanical precision corner brackets visible during mid-expansion, locking out cleanly near t=0.92
    let bracket_alpha = ease(unit((t - 0.20) / 0.18)) * (1. - ease(unit((t - 0.74) / 0.20)));
    paint_corner_brackets(window, shell_bounds, bracket_alpha);

    // Exact 54px topbar backing fading in cleanly to match ReviewDemo's TitleBar at frame 0
    let bar_alpha = ease(unit((t - 0.50) / 0.44));
    if bar_alpha > 0.01 {
        let o = shell_bounds.origin;
        let sw = f32::from(shell_bounds.size.width);
        let bar_h = 54. * ease(unit((t - 0.48) / 0.36));
        window.paint_quad(
            fill(
                Bounds::new(o, size(px(sw), px(bar_h))),
                rgb(WHITE).opacity(0.92 * bar_alpha),
            )
            .corner_radii(Corners {
                top_left: px(radius),
                top_right: px(radius),
                bottom_left: px(0.),
                bottom_right: px(0.),
            }),
        );
        window.paint_quad(fill(
            Bounds::new(o + point(px(0.), px(bar_h)), size(px(sw), px(1.))),
            rgb(LINE).opacity(bar_alpha),
        ));
    }

    // 2. Heavy geared ring morph: micro-detent -> deliberate -36° -> 0° geared expansion into Scene 1 MFT Ring
    let target = target_mft_ring(target_rect);
    let ring_t = ease_in_out_quint(unit((t - 0.06) / 0.88));
    let r_cx = lerp(f32::from(start_center.x), f32::from(target.center.x), ring_t);
    let r_cy = lerp(f32::from(start_center.y), f32::from(target.center.y), ring_t);
    let ring_center = point(px(r_cx), px(r_cy));
    let cur_outer = lerp(RING_OUTER, target.outer_r, ring_t);
    let cur_inner = lerp(RING_INNER, target.inner_r, ring_t);

    let mft_alpha = ease(unit((t - 0.24) / 0.50));
    let logo_alpha = 1. - ease(unit((t - 0.14) / 0.38));

    // Heavy geared rotation settling firmly to 0.0° right as handoff triggers
    let rot_offset = lerp(-36.0, 0.0, ease_heavy_mecha(unit((t - 0.16) / 0.80)));
    if mft_alpha > 0.01 {
        canvas_art::paint_mft_ring_core(
            window,
            ring_center,
            cur_outer,
            cur_inner,
            0,
            rot_offset,
            mft_alpha,
        );
    }

    if logo_alpha > 0.01 {
        let logo_scale = cur_outer / RING_OUTER;
        let full_reveal = ARC_TOP_LEFT.end_out_deg();
        let detent_deg = lerp(0.0, -8.0, ease(unit(t / 0.22)));
        paint_ring_arc_scaled(
            window,
            ring_center,
            ARC_BOTTOM_RIGHT,
            full_reveal,
            logo_scale,
            rgb(LOGO_BLACK).opacity(logo_alpha),
        );
        paint_ring_arc_scaled(
            window,
            ring_center,
            ARC_TOP_LEFT,
            full_reveal,
            logo_scale,
            rgb(LOGO_BLACK).opacity(logo_alpha),
        );
        paint_blade_scaled(
            window,
            ring_center,
            [
                BLADE_START_DEG + 360. + detent_deg,
                BLADE_END_DEG + 360. + detent_deg,
            ],
            logo_scale,
            rgb(LOGO_BLADE).opacity(logo_alpha),
        );
    }

    // Smoothly fade out the 100% center pill backing from Startup (paired with "100%" text overlay in MorphBridge::render!)
    let badge_out = 1. - ease(unit(t / 0.22));
    if badge_out > 0.01 {
        let pill = Bounds::new(
            ring_center - point(px(PILL_RADIUS), px(PILL_RADIUS)),
            size(px(PILL_RADIUS * 2.), px(PILL_RADIUS * 2.)),
        );
        window.paint_quad(
            fill(pill, rgb(PILL_FILL).opacity(badge_out)).corner_radii(px(PILL_RADIUS)),
        );
    }
}

pub(super) struct Startup {
    started: Option<Clock>,
    opening: bool,
}

impl Startup {
    pub(super) fn new() -> Self {
        Self {
            started: None,
            opening: false,
        }
    }
}

impl Render for Startup {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let animate = !cx.reduce_motion();
        let elapsed = self
            .started
            .get_or_insert_with(Clock::now)
            .elapsed()
            .as_secs_f32();
        let frame = SplashFrame::at(elapsed, animate);

        if !frame.ready_to_open {
            window.request_animation_frame();
        } else if !self.opening {
            self.opening = true;
            let splash_win = window.window_handle();
            let center_px = splash_screen_center();
            cx.spawn(async move |_, cx| {
                let opened = cx.update(open_main_hidden).await;
                if let Ok((main_win, main_entity)) = opened {
                    if !animate {
                        let _ = cx.update(|cx| {
                            let _ = main_entity.update(cx, |demo, cx| demo.begin_intro(cx));
                            let _ = main_win.update(cx, |_, w, _| w.activate_window());
                            let _ = splash_win.update(cx, |_, w, _| w.remove_window());
                            reenable_main_transitions_later();
                        });
                    } else {
                        let _ = cx.update(|cx| {
                            open_morph_bridge(cx, splash_win, center_px, main_win, main_entity);
                        });
                    }
                }
            })
            .detach();
        }

        div()
            .relative()
            .size_full()
            .font_family("Segoe UI")
            .child(canvas(|_, _, _| (), move |b, _, w, _| paint_logo(w, b, frame)).size_full())
            .when(frame.badge_alpha > 0.005, |root| {
                root.child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .opacity(frame.badge_alpha)
                        .child(
                            div()
                                .text_size(px(15.5))
                                .line_height(px(18.))
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(LOGO_BLACK))
                                .whitespace_nowrap()
                                .child(format!("{}%", frame.percent)),
                        ),
                )
            })
    }
}

pub(super) struct MorphBridge {
    started: Option<Clock>,
    splash_window: Option<AnyWindowHandle>,
    splash_screen_center: Option<(i32, i32)>,
    morph_rect: Option<(i32, i32, i32, i32)>,
    main_size: Size<Pixels>,
    main_window: AnyWindowHandle,
    main_entity: Entity<ReviewDemo>,
    revealed: bool,
}

impl MorphBridge {
    pub(super) fn new(
        splash_window: AnyWindowHandle,
        splash_screen_center: Option<(i32, i32)>,
        morph_rect: Option<(i32, i32, i32, i32)>,
        main_size: Size<Pixels>,
        main_window: AnyWindowHandle,
        main_entity: Entity<ReviewDemo>,
    ) -> Self {
        Self {
            started: None,
            splash_window: Some(splash_window),
            splash_screen_center,
            morph_rect,
            main_size,
            main_window,
            main_entity,
            revealed: false,
        }
    }
}

impl Render for MorphBridge {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Close the 260x260 splash 1 frame after MorphBridge starts painting so handoff has zero blink.
        if let Some(splash) = self.splash_window.take() {
            cx.spawn(async move |_, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(24))
                    .await;
                let _ = cx.update(|cx| splash.update(cx, |_, w, _| w.remove_window()));
            })
            .detach();
        }

        let elapsed = self
            .started
            .get_or_insert_with(Clock::now)
            .elapsed()
            .as_secs_f32();
        let t = unit(elapsed / EXPAND_SECONDS);

        if t < 0.98 {
            window.request_animation_frame();
        } else if !self.revealed {
            self.revealed = true;
            let morph_win = window.window_handle();
            let main_win = self.main_window;
            let main_entity = self.main_entity.clone();
            cx.spawn(async move |_, cx| {
                let _ = cx.update(|cx| {
                    let _ = main_entity.update(cx, |demo, cx| demo.begin_intro(cx));
                    let _ = main_win.update(cx, |_, w, _| w.activate_window());
                });
                cx.background_executor()
                    .timer(Duration::from_millis(8))
                    .await;
                let _ = cx.update(|cx| {
                    let _ = morph_win.update(cx, |_, w, _| w.remove_window());
                    reenable_main_transitions_later();
                });
            })
            .detach();
        }

        // Keep painting matched shadow right up to instant removal so there is never a 0-shadow dip frame.
        let paint_outer_shadow = true;
        let splash_center = self.splash_screen_center;
        let morph_rect = self.morph_rect;
        let main_size = self.main_size;
        let sf = window.scale_factor().max(1.0);
        let viewport = window.viewport_size();
        let vw = f32::from(viewport.width);
        let vh = f32::from(viewport.height);

        // Compute exact start center in MorphBridge's own logical coordinates (morph_rect is its exact screen client rect)
        let start_logical = match (splash_center, morph_rect) {
            (Some((scx, scy)), Some((mx, my, _, _))) => point(
                px((scx - mx) as f32 / sf),
                px((scy - my) as f32 / sf),
            ),
            _ => point(px(vw * 0.5), px(vh * 0.5)),
        };

        // Target shell rect inside MorphBridge equals main_size EXACTLY (centered inside the padded MorphBridge bounds)
        let target_w = f32::from(main_size.width).min(vw);
        let target_h = f32::from(main_size.height).min(vh);
        let pad_x = (vw - target_w) * 0.5;
        let pad_y = (vh - target_h) * 0.5;
        let target_logical = Bounds::new(
            point(px(pad_x), px(pad_y)),
            size(px(target_w), px(target_h)),
        );

        let badge_out = 1. - ease(unit(t / 0.22));
        let target_ring = target_mft_ring(target_logical);
        let ring_t = ease_in_out_quint(unit((t - 0.06) / 0.88));
        let cur_ring_cx = lerp(
            f32::from(start_logical.x),
            f32::from(target_ring.center.x),
            ring_t,
        );
        let cur_ring_cy = lerp(
            f32::from(start_logical.y),
            f32::from(target_ring.center.y),
            ring_t,
        );

        div()
            .relative()
            .size_full()
            .font_family("Segoe UI")
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, w, _| {
                        let bw = f32::from(bounds.size.width);
                        let bh = f32::from(bounds.size.height);
                        let tw = f32::from(main_size.width).min(bw);
                        let th = f32::from(main_size.height).min(bh);
                        let inner_target = Bounds::new(
                            bounds.origin + point(px((bw - tw) * 0.5), px((bh - th) * 0.5)),
                            size(px(tw), px(th)),
                        );
                        let start = bounds.origin + start_logical;
                        paint_morph(w, inner_target, start, t, paint_outer_shadow);
                    },
                )
                .size_full(),
            )
            // Keep the exact "100%" label smoothly fading out with its backing disc so handoff from Startup never blinks!
            .when(badge_out > 0.01, |root| {
                root.child(
                    div()
                        .absolute()
                        .left(px(cur_ring_cx - PILL_RADIUS))
                        .top(px(cur_ring_cy - PILL_RADIUS))
                        .w(px(PILL_RADIUS * 2.))
                        .h(px(PILL_RADIUS * 2.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .opacity(badge_out)
                        .child(
                            div()
                                .text_size(px(15.5))
                                .line_height(px(18.))
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(LOGO_BLACK))
                                .whitespace_nowrap()
                                .child("100%"),
                        ),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ARC_TOP_LEFT, BLADE_END_DEG, BLADE_START_DEG, FINAL_HOLD_SECONDS, INITIAL_HOLD_SECONDS,
        REDUCED_MOTION_SECONDS, SWEEP_SECONDS, SplashFrame, WINDOW_SIDE, window_size,
    };
    use gpui_kit::px;

    #[test]
    fn splash_window_stays_compact_circular_size() {
        let s = window_size();
        assert_eq!(s.width, px(WINDOW_SIDE));
        assert_eq!(s.height, px(WINDOW_SIDE));
    }

    #[test]
    fn first_frame_shows_only_the_blade_at_home_position() {
        let first = SplashFrame::at(0., true);
        assert_eq!(first.turn_deg, 0.);
        assert_eq!(first.progress, 0.);
        assert_eq!(first.percent, 0);
        assert_eq!(first.badge_alpha, 0.);
        assert_eq!(first.blade_angles_deg(), [BLADE_START_DEG, BLADE_END_DEG]);
        assert!(!first.ready_to_open);
    }

    #[test]
    fn sweep_is_monotonic_and_black_never_leads_the_blade() {
        let mut prev = SplashFrame::at(0., true);
        for step in 1..=360 {
            let t = step as f32 * 0.01;
            let cur = SplashFrame::at(t, true);
            assert!(cur.turn_deg >= prev.turn_deg, "turn regressed at t={t}");
            assert!(cur.progress >= prev.progress, "progress regressed at t={t}");
            assert!(
                cur.reveal_front_deg >= prev.reveal_front_deg,
                "reveal regressed at t={t}"
            );
            assert!(cur.percent >= prev.percent, "percent regressed at t={t}");
            if cur.progress > 0. {
                let blade_trailing = cur.blade_angles_deg()[0];
                assert!(
                    cur.reveal_front_deg <= blade_trailing + 1e-3,
                    "black led ahead of blade at t={t}: front={}, trailing={}",
                    cur.reveal_front_deg,
                    blade_trailing
                );
            }
            prev = cur;
        }
    }

    #[test]
    fn completion_returns_blade_home_with_full_logo_and_holds_before_opening() {
        let sweep_done = SplashFrame::at(INITIAL_HOLD_SECONDS + SWEEP_SECONDS, true);
        assert_eq!(sweep_done.turn_deg, 360.);
        assert_eq!(sweep_done.progress, 1.);
        assert_eq!(sweep_done.percent, 100);
        assert_eq!(sweep_done.badge_alpha, 1.);
        assert_eq!(
            sweep_done.blade_angles_deg(),
            [BLADE_START_DEG + 360., BLADE_END_DEG + 360.]
        );
        assert!((sweep_done.reveal_front_deg - ARC_TOP_LEFT.end_out_deg()).abs() < 1e-3);
        assert!(!sweep_done.ready_to_open);

        let after_hold = SplashFrame::at(
            INITIAL_HOLD_SECONDS + SWEEP_SECONDS + FINAL_HOLD_SECONDS,
            true,
        );
        assert_eq!(after_hold.percent, 100);
        assert!(after_hold.ready_to_open);
    }

    #[test]
    fn reduced_motion_completes_cleanly() {
        let start = SplashFrame::at(0., false);
        assert_eq!(start.percent, 100);
        assert!(!start.ready_to_open);
        let done = SplashFrame::at(REDUCED_MOTION_SECONDS, false);
        assert!(done.ready_to_open);
    }
}
