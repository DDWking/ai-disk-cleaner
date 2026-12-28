//! Production frameless 260x260 circular brand-logo MFT startup loader + MorphBridge:
//! 1) During real MFT / startup disk scanning (`scan_all` + `KeepList::load`), ONLY the
//!    compact 260x260 transparent circular logo floats over the desktop, driven directly by
//!    real monotonic MFT/branch progress (`0% -> 100%`).
//! 2) The moment the real primary drive scan finishes, the circular blade glides smoothly
//!    to 100%, creates the real `Browser::with_prepared` window hidden (`show: false`), and
//!    runs a brief hydraulic `MorphBridge` that expands directly into the user's REAL
//!    proportional MFT Spatial Ring before activating the main window with zero blink!
use super::*;
use std::time::{Duration, Instant as Clock};

pub(super) const SPLASH_TITLE: &str = "大扫货 · 启动";
pub(super) const MORPH_TITLE: &str = "大扫货 · 展开";

const WINDOW_SIDE: f32 = 260.;
const MORPH_SHADOW_PAD: f32 = 36.;
const INITIAL_HOLD_SECONDS: f32 = 0.14;
const SAMPLE_SWEEP_SECONDS: f32 = 1.45;
const FINAL_HOLD_SECONDS: f32 = 0.30;
const EXPAND_SECONDS: f32 = 0.82;
const REDUCED_MOTION_SECONDS: f32 = 0.30;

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
const SURFACE_BG: u32 = 0xfcfbf8;
const TOPBAR_WHITE: u32 = 0xffffff;
const TOPBAR_LINE: u32 = 0xe6e3dc;
const TOPBAR_H: f32 = 56.;
const BAND_H: f32 = 0.;

pub(super) fn window_size() -> Size<Pixels> {
    size(px(WINDOW_SIDE), px(WINDOW_SIDE))
}

fn unit(t: f32) -> f32 {
    t.clamp(0., 1.)
}

fn ease(t: f32) -> f32 {
    let t = unit(t);
    t * t * (3. - 2. * t)
}

fn ease_heavy_mecha(t: f32) -> f32 {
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
    /// Convert any monotonic `0.0..=1.0` sweep fraction into exact circular blade & ring angles,
    /// guaranteeing the black ring arc NEVER leads ahead of the orange blade!
    fn from_turn_fraction(turn_frac: f32, ready_to_open: bool) -> Self {
        let reveal_start = ARC_BOTTOM_RIGHT.start_out_deg();
        let reveal_end = ARC_TOP_LEFT.end_out_deg();
        let turn_deg = unit(turn_frac) * 360.0;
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
        Self {
            turn_deg,
            progress,
            reveal_front_deg,
            percent,
            badge_alpha,
            ready_to_open,
        }
    }

    /// Time-driven fallback used only for `--sample` mode (no real disk scan).
    fn at_sample(elapsed: f32, animate: bool) -> Self {
        if !animate {
            return Self::from_turn_fraction(1.0, elapsed >= REDUCED_MOTION_SECONDS);
        }
        let u = unit((elapsed - INITIAL_HOLD_SECONDS) / SAMPLE_SWEEP_SECONDS);
        let turn_frac = if u <= 0. {
            0.
        } else if u >= 1. {
            1.
        } else {
            ease(u.powf(0.75))
        };
        let ready = elapsed >= INITIAL_HOLD_SECONDS + SAMPLE_SWEEP_SECONDS + FINAL_HOLD_SECONDS;
        Self::from_turn_fraction(turn_frac, ready)
    }

    fn blade_angles_deg(self) -> [f32; 2] {
        [
            BLADE_START_DEG + self.turn_deg,
            BLADE_END_DEG + self.turn_deg,
        ]
    }
}

/// Smooth, strictly monotonic real-scan progress tracker for the circular logo splash:
/// - Never reaches 100% until `scan_done == true` (real MFT/branch scan finishes).
/// - Tracks real MFT/branch `fraction()` honestly without backward jumps.
/// - Caps maximum angular velocity so ultra-fast NVMe MFT scans (~0.25s) still sweep
///   gracefully around the full 360° circle (~0.85s) instead of flashing in 1 frame.
#[derive(Default)]
struct ScanSweepTracker {
    displayed: f32,
    completed_at: Option<Clock>,
}

impl ScanSweepTracker {
    fn target_turn_fraction(stage: Stage, real_frac: f32, visited: u64, scan_done: bool) -> f32 {
        if scan_done {
            return 1.0;
        }
        match stage {
            Stage::Listing => {
                // Smooth logarithmic pre-MFT creep capped at 18% while volume handle / root opens
                let creep = 0.18 * (1.0 - (-(visited as f32) / 10_000.0).exp());
                creep.clamp(0.03, 0.18)
            }
            Stage::Mft | Stage::Branches => (0.08 + real_frac.clamp(0.0, 1.0) * 0.89).clamp(0.08, 0.97),
        }
    }

    fn advance(&mut self, dt_secs: f32, target: f32, scan_done: bool, now: Clock) -> SplashFrame {
        let dt = dt_secs.clamp(0.001, 0.06);
        let cap = if scan_done { 1.0 } else { 0.97 };
        let wanted = target.clamp(0.0, cap);
        // Smooth velocity cap: brisk ~1.25 turns/sec when catching up to completed scan,
        // silky exponential chase while scanning live.
        let max_step = if scan_done { 1.35 * dt } else { 0.95 * dt };
        let next = if wanted > self.displayed {
            let gap = wanted - self.displayed;
            let eased = if scan_done {
                self.displayed + gap.min(max_step).max(0.45 * dt).min(gap)
            } else {
                self.displayed + (gap * (1.0 - (-8.5 * dt).exp())).min(max_step)
            };
            eased.min(cap)
        } else {
            self.displayed
        };
        self.displayed = self.displayed.max(next);
        if scan_done && self.displayed >= 0.998 {
            self.displayed = 1.0;
            self.completed_at.get_or_insert(now);
        }
        let ready = scan_done
            && self
                .completed_at
                .is_some_and(|t0| now.duration_since(t0).as_secs_f32() >= FINAL_HOLD_SECONDS);
        SplashFrame::from_turn_fraction(self.displayed, ready)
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

#[cfg(target_os = "windows")]
unsafe fn make_frameless_transparent_popup(
    hwnd: windows_sys::Win32::Foundation::HWND,
) -> Option<(i32, i32, i32, i32)> {
    use std::ffi::c_void;
    use windows_sys::Win32::{
        Foundation::{HWND, POINT, RECT},
        UI::WindowsAndMessaging::{
            GWL_EXSTYLE, GWL_STYLE, GetClientRect, GetWindowLongPtrW, SWP_FRAMECHANGED,
            SWP_NOACTIVATE, SWP_NOZORDER, SetWindowLongPtrW, SetWindowPos, WS_BORDER, WS_CAPTION,
            WS_DLGFRAME, WS_EX_TOOLWINDOW, WS_POPUP, WS_THICKFRAME,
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

    let mut cr = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    let mut origin = POINT { x: 0, y: 0 };
    let measured = if unsafe {
        GetClientRect(hwnd, &raw mut cr) != 0 && ClientToScreen(hwnd, &raw mut origin) != 0
    } && cr.right > 0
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

        if let Some((x, y, w, h)) = measured {
            SetWindowPos(
                hwnd,
                std::ptr::null_mut(),
                x,
                y,
                w,
                h,
                SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
        }
    }

    measured
}

#[cfg(target_os = "windows")]
fn configure_splash_window() {
    let hwnd = find_thread_window_by_title(SPLASH_TITLE);
    if !hwnd.is_null() {
        unsafe {
            let _ = make_frameless_transparent_popup(hwnd);
        }
    }
}

#[cfg(not(target_os = "windows"))]
fn configure_splash_window() {}

#[cfg(target_os = "windows")]
fn configure_morph_window() -> Option<(i32, i32, i32, i32)> {
    let hwnd = find_thread_window_by_title(MORPH_TITLE);
    if hwnd.is_null() {
        return None;
    }
    unsafe { make_frameless_transparent_popup(hwnd) }
}

#[cfg(not(target_os = "windows"))]
fn configure_morph_window() -> Option<(i32, i32, i32, i32)> {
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
fn set_main_transitions_disabled(title: &str, disabled: bool) {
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

    let hwnd = find_thread_window_by_title(title);
    if hwnd.is_null() {
        return;
    }
    const DWMWA_TRANSITIONS_FORCEDISABLED: u32 = 3;
    let val: u32 = u32::from(disabled);
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_TRANSITIONS_FORCEDISABLED,
            (&raw const val).cast(),
            std::mem::size_of::<u32>() as u32,
        );
    }
}

#[cfg(not(target_os = "windows"))]
fn set_main_transitions_disabled(_title: &str, _disabled: bool) {}

#[cfg(target_os = "windows")]
fn reenable_main_transitions_later(title: &'static str) {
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

    let hwnd = find_thread_window_by_title(title);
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
fn reenable_main_transitions_later(_title: &'static str) {}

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

    paint_blade_scaled(window, center, blade_angles, 1., rgb(LOGO_BLADE));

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

fn paint_corner_brackets(window: &mut Window, rect: Bounds<Pixels>, alpha: f32) {
    if alpha <= 0.01 {
        return;
    }
    let o = rect.origin;
    let w = f32::from(rect.size.width);
    let h = f32::from(rect.size.height);
    let len = 18.0;
    let pad = 10.0;
    let col = rgb(0x272a30).opacity(0.28 * alpha);

    let corners = [
        (
            o + point(px(pad), px(pad + len)),
            o + point(px(pad), px(pad)),
            o + point(px(pad + len), px(pad)),
        ),
        (
            o + point(px(w - pad - len), px(pad)),
            o + point(px(w - pad), px(pad)),
            o + point(px(w - pad), px(pad + len)),
        ),
        (
            o + point(px(pad), px(h - pad - len)),
            o + point(px(pad), px(h - pad)),
            o + point(px(pad + len), px(h - pad)),
        ),
        (
            o + point(px(w - pad - len), px(h - pad)),
            o + point(px(w - pad), px(h - pad)),
            o + point(px(w - pad), px(h - pad - len)),
        ),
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
    segments: &[(f32, f32, u32)],
    t: f32,
    maximized: bool,
) {
    let w = f32::from(target_rect.size.width);
    let h = f32::from(target_rect.size.height);
    let end_center = target_rect.center();

    let shell_ease = ease_heavy_mecha(unit((t - 0.06) / 0.92));
    let shell_w = lerp(RING_OUTER * 2.02, w, shell_ease);
    let shell_h = lerp(RING_OUTER * 2.02, h, shell_ease);
    let cur_cx = lerp(f32::from(start_center.x), f32::from(end_center.x), shell_ease);
    let cur_cy = lerp(f32::from(start_center.y), f32::from(end_center.y), shell_ease);
    let end_radius = if maximized { 0.0 } else { 8.0 };
    let radius = lerp(RING_OUTER * 1.01, end_radius, shell_ease);
    let shell_bounds = Bounds::new(
        point(px(cur_cx - shell_w * 0.5), px(cur_cy - shell_h * 0.5)),
        size(px(shell_w), px(shell_h)),
    );

    // Wait 1 frame (`t > 0.05`) before introducing the pearl backdrop so Splash -> MorphBridge
    // frame 0 is 100% identical to the 100% circular logo with ZERO sudden white box pop!
    let shell_alpha = ease(unit((t - 0.05) / 0.22));

    if !maximized && shell_alpha > 0.01 {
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

    if shell_alpha > 0.005 {
        window.paint_quad(
            fill(shell_bounds, rgb(SURFACE_BG).opacity(shell_alpha))
                .corner_radii(px(radius))
                .border_widths(px(1.0))
                .border_color(rgb(TOPBAR_LINE).opacity(0.95 * shell_alpha)),
        );
        let wave_alpha = ease(unit((t - 0.34) / 0.56));
        if wave_alpha > 0.01 {
            let content_shell = Bounds::new(
                shell_bounds.origin + point(px(0.), px(TOPBAR_H * ease(unit((t - 0.44) / 0.36)))),
                size(
                    shell_bounds.size.width,
                    (shell_bounds.size.height - px(TOPBAR_H + BAND_H)).max(px(120.)),
                ),
            );
            crate::ui::spatial_ring::paint_atmosphere_layers(window, content_shell, wave_alpha);
        }
    }

    let bracket_alpha = ease(unit((t - 0.20) / 0.18)) * (1. - ease(unit((t - 0.74) / 0.20)));
    paint_corner_brackets(window, shell_bounds, bracket_alpha);

    let bar_alpha = ease(unit((t - 0.46) / 0.44));
    if bar_alpha > 0.01 {
        let o = shell_bounds.origin;
        let sw = f32::from(shell_bounds.size.width);
        let sh = f32::from(shell_bounds.size.height);
        let bar_h = TOPBAR_H * ease(unit((t - 0.44) / 0.36));
        window.paint_quad(
            fill(
                Bounds::new(o, size(px(sw), px(bar_h))),
                rgb(TOPBAR_WHITE).opacity(bar_alpha),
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
            rgb(TOPBAR_LINE).opacity(bar_alpha),
        ));
        // Subtle 54px bottom status band fading in to match Browser's bottom flow_band seamlessly!
        let foot_h = BAND_H * ease(unit((t - 0.52) / 0.38));
        if foot_h > 1.0 {
            window.paint_quad(
                fill(
                    Bounds::new(o + point(px(0.), px(sh - foot_h)), size(px(sw), px(foot_h))),
                    rgb(TOPBAR_WHITE).opacity(bar_alpha),
                )
                .corner_radii(Corners {
                    top_left: px(0.),
                    top_right: px(0.),
                    bottom_left: px(radius),
                    bottom_right: px(radius),
                }),
            );
            window.paint_quad(fill(
                Bounds::new(o + point(px(0.), px(sh - foot_h)), size(px(sw), px(1.))),
                rgb(TOPBAR_LINE).opacity(bar_alpha),
            ));
        }
    }

    // Morph directly from the circular logo into the REAL proportional MFT Spatial Ring!
    // Uses the exact `height - TOPBAR_H - BAND_H` content rect matching `Browser::render_overview` to 0.0px!
    let content_bounds = Bounds::new(
        target_rect.origin + point(px(0.), px(TOPBAR_H)),
        size(
            target_rect.size.width,
            (target_rect.size.height - px(TOPBAR_H + BAND_H)).max(px(360.)),
        ),
    );
    let (target_center, target_outer, target_inner) =
        crate::ui::spatial_ring::morph_target_ring(content_bounds);
    let ring_t = ease_in_out_quint(unit((t - 0.06) / 0.88));
    let r_cx = lerp(f32::from(start_center.x), f32::from(target_center.x), ring_t);
    let r_cy = lerp(f32::from(start_center.y), f32::from(target_center.y), ring_t);
    let ring_center = point(px(r_cx), px(r_cy));
    let cur_outer = lerp(RING_OUTER, target_outer, ring_t);
    let cur_inner = lerp(RING_INNER, target_inner, ring_t);

    // Bring the MFT ring to full opacity BEFORE dissolving the black logo over it,
    // eliminating the washed-out pale ghost dip during mid-expansion!
    let mft_alpha = ease(unit((t - 0.12) / 0.34));
    let logo_alpha = 1. - ease(unit((t - 0.28) / 0.34));
    let rot_offset = lerp(-34.0, 0.0, ease_heavy_mecha(unit((t - 0.16) / 0.80)));

    if mft_alpha > 0.01 {
        crate::ui::spatial_ring::paint_morph_ring_core(
            window,
            ring_center,
            cur_outer,
            cur_inner,
            segments,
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

enum SplashMode {
    Sample {
        targets: Option<Targets>,
    },
    RealScan {
        stop: Arc<AtomicBool>,
        drives: Vec<PathBuf>,
        first: PathBuf,
        automatic: bool,
        roots: Vec<PathBuf>,
        started: Vec<bool>,
        ready: Prepared,
        at: usize,
        visited: u64,
        progress: DriveProgress,
        scan_done: bool,
        user_stopped: bool,
        tracker: ScanSweepTracker,
    },
}

struct StartupSplash {
    started_at: Option<Clock>,
    last_frame_at: Option<Clock>,
    opening: bool,
    mode: SplashMode,
    focus: FocusHandle,
}

impl Drop for StartupSplash {
    fn drop(&mut self) {
        if let SplashMode::RealScan { stop, .. } = &self.mode {
            stop.store(true, Ordering::Relaxed);
        }
    }
}

impl StartupSplash {
    fn new_sample(targets: Targets, cx: &mut Context<Self>) -> Self {
        Self {
            started_at: None,
            last_frame_at: None,
            opening: false,
            mode: SplashMode::Sample {
                targets: Some(targets),
            },
            focus: cx.focus_handle(),
        }
    }

    fn new_real_scan(targets: Targets, window: &Window, cx: &mut Context<Self>) -> Self {
        let roots: Vec<PathBuf> = std::iter::once(targets.first.clone())
            .chain(targets.pending.iter().cloned())
            .collect();
        let stop = Arc::new(AtomicBool::new(false));
        let cancel = stop.clone();
        let (tx, rx) = mpsc::channel();
        let thread_roots = roots.clone();

        std::thread::spawn(move || {
            let loaded = KeepList::load();
            let keep = loaded.clone().unwrap_or_default();
            if tx.send(LaunchMessage::Keep(loaded)).is_err() {
                return;
            }
            scan_all(&thread_roots, &keep, &cancel, |event| {
                if tx.send(LaunchMessage::Scan(event)).is_err() {
                    cancel.store(true, Ordering::Relaxed);
                }
            });
        });

        // Poll real scan channel at ~30Hz and update live MFT/branch progress into StartupSplash.
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(32))
                    .await;
                let keep_going = this.update_in(cx, |this, _window, cx| {
                    let SplashMode::RealScan {
                        stop,
                        roots,
                        started,
                        ready,
                        at,
                        visited,
                        progress,
                        scan_done,
                        ..
                    } = &mut this.mode
                    else {
                        return false;
                    };
                    let mut changed = false;
                    let mut expand = false;
                    loop {
                        match rx.try_recv() {
                            Ok(LaunchMessage::Keep(Ok(value))) => {
                                ready.keep = Arc::new(value);
                            }
                            Ok(LaunchMessage::Keep(Err(message))) => {
                                ready.keep_error = Some(message);
                            }
                            Ok(LaunchMessage::Scan(StartupEvent::Started(drive))) => {
                                *at = drive;
                                if drive >= started.len() {
                                    started.resize(drive + 1, false);
                                }
                                started[drive] = true;
                                *visited = 0;
                                progress.started();
                            }
                            Ok(LaunchMessage::Scan(StartupEvent::Progress {
                                drive,
                                visited: v,
                                ..
                            })) => {
                                *at = drive;
                                *visited = v;
                            }
                            Ok(LaunchMessage::Scan(StartupEvent::Work {
                                drive,
                                done,
                                total,
                            })) => {
                                *at = drive;
                                progress.mft(done, total);
                            }
                            Ok(LaunchMessage::Scan(StartupEvent::Branches { drive, total })) => {
                                *at = drive;
                                progress.branches(total);
                            }
                            Ok(LaunchMessage::Scan(StartupEvent::BranchDone { drive })) => {
                                *at = drive;
                                progress.branch_done();
                            }
                            Ok(LaunchMessage::Scan(StartupEvent::Ready {
                                drive,
                                page,
                                index,
                            })) => {
                                ready.report.push((
                                    name(&roots[drive]),
                                    format!(
                                        "{} · {}",
                                        page.stats.source.label(),
                                        page.stats.duration_label()
                                    ),
                                ));
                                if let Some(index) = index {
                                    ready.indexes.remember(index);
                                }
                                if page.path.parent().is_none()
                                    && ready.indexes.find_whole(&page.path).is_some()
                                {
                                    ready
                                        .findings
                                        .insert(page.path.clone(), Arc::new(page.finding_rows()));
                                }
                                progress.complete();
                                ready.pages.push_back(*page);
                                // Primary target drive is scanned & ready — transition smoothly
                                // into the workspace and queue remaining drives in background!
                                expand = true;
                            }
                            Ok(LaunchMessage::Scan(StartupEvent::Failed { drive, reason })) => {
                                ready.report.push((name(&roots[drive]), reason));
                            }
                            Ok(LaunchMessage::Scan(StartupEvent::Finished { cancelled })) => {
                                ready.cancelled = cancelled;
                                for root in roots.iter().skip(ready.report.len()) {
                                    ready.report.push((name(root), tr!("已跳过").into()));
                                }
                                expand = true;
                            }
                            Err(mpsc::TryRecvError::Empty) => break,
                            Err(mpsc::TryRecvError::Disconnected) => {
                                if !*scan_done {
                                    ready.report.push((
                                        tr!("启动扫描").into(),
                                        tr!("任务中断").into(),
                                    ));
                                    ready.cancelled = true;
                                    expand = true;
                                }
                                break;
                            }
                        }
                        changed = true;
                        if expand {
                            break;
                        }
                    }
                    if expand {
                        *scan_done = true;
                        stop.store(true, Ordering::Relaxed);
                        cx.notify();
                        return false;
                    }
                    if changed {
                        cx.notify();
                    }
                    !*scan_done
                });
                match keep_going {
                    Ok(true) => continue,
                    _ => break,
                }
            }
        })
        .detach();

        let roots_len = roots.len();
        Self {
            started_at: None,
            last_frame_at: None,
            opening: false,
            mode: SplashMode::RealScan {
                stop,
                drives: targets.drives,
                first: targets.first,
                automatic: targets.automatic,
                roots,
                started: vec![false; roots_len],
                ready: Prepared::default(),
                at: 0,
                visited: 0,
                progress: DriveProgress::default(),
                scan_done: false,
                user_stopped: false,
                tracker: ScanSweepTracker::default(),
            },
            focus: cx.focus_handle(),
        }
    }

    fn begin_handoff(&mut self, window: &Window, animate: bool, cx: &mut Context<Self>) {
        if self.opening {
            return;
        }
        self.opening = true;

        let splash_win = window.window_handle();
        let center_px = splash_screen_center();
        let main_title: &'static str = tr!("大扫货");

        enum Payload {
            Sample(Targets),
            Prepared(Prepared),
        }

        let (payload, morph_segments) = match &mut self.mode {
            SplashMode::Sample { targets } => {
                let Some(t) = targets.take() else {
                    return;
                };
                (Payload::Sample(t), Vec::new())
            }
            SplashMode::RealScan {
                stop,
                drives,
                first,
                automatic,
                roots,
                started,
                ready,
                user_stopped,
                ..
            } => {
                stop.store(true, Ordering::Relaxed);
                ready.drives = drives.clone();
                ready.first = first.clone();
                ready.automatic = *automatic;
                ready.user_stopped = *user_stopped;
                ready.pending = roots
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| !started.get(*i).copied().unwrap_or(false))
                    .map(|(_, root)| root.clone())
                    .collect();
                let segs = ready
                    .pages
                    .front()
                    .map(crate::ui::spatial_ring::morph_ring_segments)
                    .unwrap_or_default();
                (Payload::Prepared(std::mem::take(ready)), segs)
            }
        };

        let shared = Rc::new(RefCell::new(Some(payload)));
        cx.spawn(async move |_, cx| {
            let (target_bounds, maximized, display_id, opened) = cx.update(|cx| {
                let (mut opts, width) = main_options(cx);
                let (bounds, is_max) = resolve_main_target_bounds(&opts, cx);
                let disp = opts.display_id;
                opts.show = false;
                opts.focus = false;
                let shared_for_win = shared.clone();
                let task = gpui_kit::open_window(opts, cx, move |window, cx| {
                    set_main_transitions_disabled(main_title, true);
                    let payload = shared_for_win.borrow_mut().take();
                    cx.new(|cx| match payload {
                        Some(Payload::Prepared(prepared)) => {
                            Browser::with_prepared(window, cx, width, prepared)
                        }
                        Some(Payload::Sample(targets)) => {
                            Browser::new(window, cx, width, targets, false)
                        }
                        None => Browser::new(window, cx, width, Targets::discover(), false),
                    })
                });
                (bounds, is_max, disp, task)
            });

            if let Ok((main_win, main_entity)) = opened.await {
                if !animate {
                    let _ = cx.update(|cx| {
                        let _ = main_entity.update(cx, |b, cx| b.begin_splash_intro(cx));
                        let _ = main_win.update(cx, |_, w, _| w.activate_window());
                        let _ = splash_win.update(cx, |_, w, _| w.remove_window());
                        reenable_main_transitions_later(main_title);
                    });
                } else {
                    let _ = cx.update(|cx| {
                        open_morph_bridge(
                            cx,
                            splash_win,
                            center_px,
                            target_bounds,
                            maximized,
                            display_id,
                            main_win,
                            main_entity,
                            main_title,
                            morph_segments,
                        );
                    });
                }
            }
        })
        .detach();
    }
}

impl Render for StartupSplash {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now = Clock::now();
        let animate = !cx.reduce_motion();
        let elapsed = self
            .started_at
            .get_or_insert(now)
            .elapsed()
            .as_secs_f32();
        let dt = self
            .last_frame_at
            .replace(now)
            .map(|prev| now.duration_since(prev).as_secs_f32())
            .unwrap_or(0.016);

        let frame = match &mut self.mode {
            SplashMode::Sample { .. } => SplashFrame::at_sample(elapsed, animate),
            SplashMode::RealScan {
                visited,
                progress,
                scan_done,
                tracker,
                ..
            } => {
                if !animate {
                    let ready = *scan_done && elapsed >= REDUCED_MOTION_SECONDS;
                    let frac = if *scan_done {
                        1.0
                    } else {
                        ScanSweepTracker::target_turn_fraction(
                            progress.stage,
                            progress.fraction(),
                            *visited,
                            false,
                        )
                    };
                    SplashFrame::from_turn_fraction(frac, ready)
                } else if elapsed < INITIAL_HOLD_SECONDS && !*scan_done {
                    SplashFrame::from_turn_fraction(0.0, false)
                } else {
                    let target = ScanSweepTracker::target_turn_fraction(
                        progress.stage,
                        progress.fraction(),
                        *visited,
                        *scan_done,
                    );
                    tracker.advance(dt, target, *scan_done, now)
                }
            }
        };

        if !frame.ready_to_open {
            window.request_animation_frame();
        } else if !self.opening {
            self.begin_handoff(window, animate, cx);
        }

        div()
            .relative()
            .size_full()
            .font_family("Segoe UI")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key.as_str() == "escape" {
                    if let SplashMode::RealScan {
                        stop,
                        user_stopped,
                        scan_done,
                        ..
                    } = &mut this.mode
                    {
                        *user_stopped = true;
                        *scan_done = true;
                        stop.store(true, Ordering::Relaxed);
                    }
                    this.begin_handoff(window, false, cx);
                }
            }))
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

struct MorphBridge {
    started: Option<Clock>,
    splash_window: Option<AnyWindowHandle>,
    splash_screen_center: Option<(i32, i32)>,
    morph_rect: Option<(i32, i32, i32, i32)>,
    main_size: Size<Pixels>,
    maximized: bool,
    main_window: AnyWindowHandle,
    main_entity: Entity<Browser>,
    main_title: &'static str,
    segments: Vec<(f32, f32, u32)>,
    revealed: bool,
}

impl Render for MorphBridge {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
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

        if t < 0.995 {
            window.request_animation_frame();
        } else if !self.revealed {
            self.revealed = true;
            let morph_win = window.window_handle();
            let main_win = self.main_window;
            let main_entity = self.main_entity.clone();
            let main_title = self.main_title;
            cx.spawn(async move |_, cx| {
                let _ = cx.update(|cx| {
                    let _ = main_entity.update(cx, |b, cx| b.begin_splash_intro(cx));
                    let _ = main_win.update(cx, |_, w, _| w.activate_window());
                });
                // Keep MorphBridge seated underneath for ~85ms (~5 frames) while Browser
                // presents its first live swapchain frame on top -> zero 1-frame desktop flash!
                cx.background_executor()
                    .timer(Duration::from_millis(85))
                    .await;
                let _ = cx.update(|cx| {
                    let _ = morph_win.update(cx, |_, w, _| w.remove_window());
                    reenable_main_transitions_later(main_title);
                });
            })
            .detach();
        }

        let splash_center = self.splash_screen_center;
        let morph_rect = self.morph_rect;
        let main_size = self.main_size;
        let maximized = self.maximized;
        let segments = self.segments.clone();
        let sf = window.scale_factor().max(1.0);
        let viewport = window.viewport_size();
        let vw = f32::from(viewport.width);
        let vh = f32::from(viewport.height);

        let start_logical = match (splash_center, morph_rect) {
            (Some((scx, scy)), Some((mx, my, _, _))) => point(
                px((scx - mx) as f32 / sf),
                px((scy - my) as f32 / sf),
            ),
            _ => point(px(vw * 0.5), px(vh * 0.5)),
        };

        let target_w = f32::from(main_size.width).min(vw);
        let target_h = f32::from(main_size.height).min(vh);
        let pad_x = (vw - target_w) * 0.5;
        let pad_y = (vh - target_h) * 0.5;
        let content_bounds = Bounds::new(
            point(px(pad_x), px(pad_y + TOPBAR_H)),
            size(px(target_w), px((target_h - TOPBAR_H - BAND_H).max(360.))),
        );
        let (target_center, _, _) = crate::ui::spatial_ring::morph_target_ring(content_bounds);

        let badge_out = 1. - ease(unit(t / 0.22));
        let ring_t = ease_in_out_quint(unit((t - 0.06) / 0.88));
        let cur_ring_cx = lerp(f32::from(start_logical.x), f32::from(target_center.x), ring_t);
        let cur_ring_cy = lerp(f32::from(start_logical.y), f32::from(target_center.y), ring_t);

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
                        paint_morph(w, inner_target, start, &segments, t, maximized);
                    },
                )
                .size_full(),
            )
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

fn resolve_main_target_bounds(opts: &WindowOptions, cx: &App) -> (Bounds<Pixels>, bool) {
    let display = opts
        .display_id
        .and_then(|id| cx.displays().into_iter().find(|d| d.id() == id))
        .or_else(|| cx.primary_display());
    match opts.window_bounds {
        Some(WindowBounds::Maximized(b)) => {
            if let Some(d) = display {
                (d.visible_bounds(), true)
            } else {
                (b, true)
            }
        }
        Some(WindowBounds::Windowed(b)) | Some(WindowBounds::Fullscreen(b)) => (b, false),
        None => (
            Bounds::centered(opts.display_id, size(px(1040.), px(640.)), cx),
            false,
        ),
    }
}

#[allow(clippy::too_many_arguments)]
fn open_morph_bridge(
    cx: &mut App,
    splash_window: AnyWindowHandle,
    splash_screen_center: Option<(i32, i32)>,
    target_bounds: Bounds<Pixels>,
    maximized: bool,
    display_id: Option<DisplayId>,
    main_window: AnyWindowHandle,
    main_entity: Entity<Browser>,
    main_title: &'static str,
    segments: Vec<(f32, f32, u32)>,
) {
    let pad = if maximized { 0. } else { MORPH_SHADOW_PAD };
    let morph_size = size(
        target_bounds.size.width + px(pad * 2.),
        target_bounds.size.height + px(pad * 2.),
    );
    let morph_bounds = Bounds::new(
        target_bounds.origin - point(px(pad), px(pad)),
        morph_size,
    );
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(morph_bounds)),
        window_min_size: Some(morph_size),
        display_id,
        titlebar: Some(TitlebarOptions {
            title: Some(MORPH_TITLE.into()),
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
    cx.open_window(options, move |_window, cx| {
        let morph_rect = configure_morph_window();
        cx.new(|_| MorphBridge {
            started: None,
            splash_window: Some(splash_window),
            splash_screen_center,
            morph_rect,
            main_size: target_bounds.size,
            maximized,
            main_window,
            main_entity,
            main_title,
            segments,
            revealed: false,
        })
    })
    .detach_and_log_err(cx);
}

fn splash_window_options(cx: &App) -> WindowOptions {
    let (opts, _) = main_options(cx);
    let display_id = opts.display_id;
    let splash_size = window_size();
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            display_id,
            splash_size,
            cx,
        ))),
        window_min_size: Some(splash_size),
        display_id,
        titlebar: Some(TitlebarOptions {
            title: Some(SPLASH_TITLE.into()),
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
    }
}

/// Launches the frameless 260x260 circular logo loader running a REAL background MFT/startup
/// scan, then morphs seamlessly directly into the populated proportional MFT Spatial Ring!
pub(super) fn open_with_scan(cx: &mut App, targets: Targets) {
    let options = splash_window_options(cx);
    cx.open_window(options, move |window, cx| {
        configure_splash_window();
        cx.new(|cx| {
            let view = StartupSplash::new_real_scan(targets, window, cx);
            window.focus(&view.focus, cx);
            view
        })
    })
    .detach_and_log_err(cx);
}

/// Sample-only circular splash (`--sample`, zero disk I/O).
pub(super) fn open_sample(cx: &mut App, targets: Targets) {
    let options = splash_window_options(cx);
    cx.open_window(options, move |window, cx| {
        configure_splash_window();
        cx.new(|cx| {
            let view = StartupSplash::new_sample(targets, cx);
            window.focus(&view.focus, cx);
            view
        })
    })
    .detach_and_log_err(cx);
}

#[cfg(test)]
mod tests {
    use super::{
        ARC_TOP_LEFT, BLADE_END_DEG, BLADE_START_DEG, FINAL_HOLD_SECONDS, INITIAL_HOLD_SECONDS,
        REDUCED_MOTION_SECONDS, SAMPLE_SWEEP_SECONDS, ScanSweepTracker, SplashFrame, Stage,
        WINDOW_SIDE, window_size,
    };
    use gpui_kit::px;
    use std::time::{Duration, Instant};

    #[core::prelude::v1::test]
    fn splash_window_stays_compact_circular_size() {
        let s = window_size();
        assert_eq!(s.width, px(WINDOW_SIDE));
        assert_eq!(s.height, px(WINDOW_SIDE));
    }

    #[core::prelude::v1::test]
    fn first_frame_shows_only_the_blade_at_home_position() {
        let first = SplashFrame::at_sample(0., true);
        assert_eq!(first.turn_deg, 0.);
        assert_eq!(first.progress, 0.);
        assert_eq!(first.percent, 0);
        assert_eq!(first.badge_alpha, 0.);
        assert_eq!(first.blade_angles_deg(), [BLADE_START_DEG, BLADE_END_DEG]);
        assert!(!first.ready_to_open);
    }

    #[core::prelude::v1::test]
    fn sweep_is_monotonic_and_black_never_leads_the_blade() {
        let mut prev = SplashFrame::at_sample(0., true);
        for step in 1..=220 {
            let t = step as f32 * 0.01;
            let cur = SplashFrame::at_sample(t, true);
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

    #[core::prelude::v1::test]
    fn real_scan_tracker_never_hits_100_before_done_and_completes_smoothly() {
        let mut tracker = ScanSweepTracker::default();
        let mut now = Instant::now();
        let mut prev_turn = 0.0_f32;

        // Simulate real MFT scanning 0% -> 100% while scan_done == false
        for i in 0..=40 {
            now += Duration::from_millis(25);
            let target = ScanSweepTracker::target_turn_fraction(
                Stage::Mft,
                i as f32 / 40.0,
                i * 1000,
                false,
            );
            let f = tracker.advance(0.025, target, false, now);
            assert!(f.turn_deg >= prev_turn);
            assert!(f.percent < 100, "must not claim 100% before scan completes");
            assert!(!f.ready_to_open);
            prev_turn = f.turn_deg;
        }

        // Now real scan finishes: tracker must smoothly reach 100% then open after brief hold
        let mut reached_open = false;
        for _ in 0..80 {
            now += Duration::from_millis(20);
            let f = tracker.advance(0.020, 1.0, true, now);
            assert!(f.turn_deg >= prev_turn);
            prev_turn = f.turn_deg;
            if f.ready_to_open {
                assert_eq!(f.percent, 100);
                assert!((f.reveal_front_deg - ARC_TOP_LEFT.end_out_deg()).abs() < 1e-3);
                reached_open = true;
                break;
            }
        }
        assert!(reached_open, "tracker never reached ready_to_open after scan_done");
    }

    #[core::prelude::v1::test]
    fn sample_completion_and_reduced_motion_work_cleanly() {
        let done = SplashFrame::at_sample(
            INITIAL_HOLD_SECONDS + SAMPLE_SWEEP_SECONDS + FINAL_HOLD_SECONDS,
            true,
        );
        assert_eq!(done.percent, 100);
        assert!(done.ready_to_open);

        let rm_start = SplashFrame::at_sample(0., false);
        assert_eq!(rm_start.percent, 100);
        assert!(!rm_start.ready_to_open);
        let rm_done = SplashFrame::at_sample(REDUCED_MOTION_SECONDS, false);
        assert!(rm_done.ready_to_open);
    }
}
