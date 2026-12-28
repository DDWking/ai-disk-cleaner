//! Restore the main window in logical pixels relative to its monitor's work area.
use super::*;
use serde_json::{Value, json};
use std::{
    env, fs,
    io::{Read, Write},
    path::Path,
};

const DEFAULT_PANEL: f32 = 342.;
const MAX_STATE: u64 = 2048;

fn state_file() -> Option<PathBuf> {
    let dir = match env::var("DASHAOHUO_CONFIG_DIR") {
        Ok(s) if !s.trim().is_empty() => PathBuf::from(s.trim()),
        Err(env::VarError::NotUnicode(_)) => return None,
        _ => PathBuf::from(env::var_os("APPDATA").filter(|s| !s.is_empty())?).join("DashaoHuo"),
    };
    Some(dir.join("rust-window.json"))
}

struct Placement {
    display: String,
    offset: Point<Pixels>,
    size: Size<Pixels>,
    maximized: bool,
    drawer: f32,
}

impl Placement {
    fn read(file: &Path) -> Option<Self> {
        let mut data = Vec::new();
        fs::File::open(file)
            .ok()?
            .take(MAX_STATE + 1)
            .read_to_end(&mut data)
            .ok()?;
        if data.len() as u64 > MAX_STATE {
            return None;
        }
        let row: Value = serde_json::from_slice(&data).ok()?;
        if row["version"] != 1 {
            return None;
        }
        let number = |key: &str| {
            row[key]
                .as_f64()
                .map(|n| n as f32)
                .filter(|n| n.abs() <= 65536.)
        };
        let width = number("width")?;
        let height = number("height")?;
        if width <= 0. || height <= 0. {
            return None;
        }
        Some(Self {
            display: row["display"].as_str()?.to_owned(),
            offset: point(px(number("x")?), px(number("y")?)),
            size: size(px(width), px(height)),
            maximized: row["maximized"].as_bool()?,
            drawer: number("drawer").unwrap_or(DEFAULT_PANEL).clamp(286., 620.),
        })
    }

    fn write(&self, path: &Path) -> std::io::Result<()> {
        let data = json!({"version":1,"display":self.display,"x":f32::from(self.offset.x),"y":f32::from(self.offset.y),"width":f32::from(self.size.width),"height":f32::from(self.size.height),"maximized":self.maximized,"drawer":self.drawer});
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let temp = path.with_extension(format!("{}.tmp", std::process::id()));
        let mut out = fs::File::create_new(&temp)?;
        let result = out.write_all(data.to_string().as_bytes());
        drop(out);
        let result = result.and_then(|_| fs::rename(&temp, path));
        if result.is_err() {
            let _ = fs::remove_file(temp);
        }
        result
    }

    fn fit(&self, work: Bounds<Pixels>, same_display: bool) -> WindowBounds {
        // GPUI's Windows bounds are the client rectangle; leave room for the title bar.
        let width = self
            .size
            .width
            .max(px(800.))
            .min((work.size.width - px(16.)).max(px(800.)));
        let height = self
            .size
            .height
            .max(px(500.))
            .min((work.size.height - px(44.)).max(px(500.)));
        let gap_x = (work.size.width - width).max(px(0.));
        let gap_y = (work.size.height - height).max(px(0.));
        let offset = if same_display {
            point(
                self.offset.x.max(px(0.)).min(gap_x),
                self.offset.y.max(px(32.)).min(gap_y),
            )
        } else {
            point(gap_x * 0.5, (gap_y * 0.5).max(px(32.)).min(gap_y))
        };
        let bounds = Bounds {
            origin: work.origin + offset,
            size: size(width, height),
        };
        if self.maximized {
            WindowBounds::Maximized(bounds)
        } else {
            WindowBounds::Windowed(bounds)
        }
    }
}

pub fn restore(options: &mut WindowOptions, cx: &App) -> f32 {
    let Some(saved) = state_file().and_then(|path| Placement::read(&path)) else {
        return DEFAULT_PANEL;
    };
    let previous = cx
        .displays()
        .into_iter()
        .find(|d| d.uuid().is_ok_and(|id| id.to_string() == saved.display));
    let same_display = previous.is_some();
    if let Some(display) = previous.or_else(|| cx.primary_display()) {
        options.display_id = Some(display.id());
        options.window_bounds = Some(saved.fit(display.visible_bounds(), same_display));
    }
    saved.drawer
}

pub fn save_on_close(window: &Window, cx: &Context<Browser>) {
    let view = cx.weak_entity();
    window.on_window_should_close(cx, move |window, cx| {
        let Some(browser) = view.upgrade() else {
            return true;
        };
        if let (Some(display), Some(path)) = (window.display(cx), state_file()) {
            // window_bounds() returns the OS restore rectangle, even while maximized.
            let state = window.window_bounds();
            let bounds = state.get_bounds();
            let saved = Placement {
                display: display.uuid().map(|id| id.to_string()).unwrap_or_default(),
                offset: bounds.origin - display.visible_bounds().origin,
                size: bounds.size,
                maximized: matches!(state, WindowBounds::Maximized(_)),
                drawer: browser.read(cx).panel_width,
            };
            let _ = saved.write(&path);
        }
        // A recycle job is moving items through the shell. Closing the process
        // now would abandon it mid-item, so stop between items and keep the
        // window open until the worker has reported its result; the cleanup
        // task closes the window once it is safe.
        if browser.read(cx).cleanup.executing() {
            browser.update(cx, |browser, cx| {
                browser.close_when_idle = true;
                browser.cleanup.stop();
                browser.notify_briefly(tr!("正在停止清理，停止后自动关闭窗口。").into(), cx);
            });
            return false;
        }
        true
    });
}

#[cfg(test)]
mod tests {
    use super::{Bounds, Placement, WindowBounds, env, fs, point, px, size};
    fn saved() -> Placement {
        Placement {
            display: "display".into(),
            offset: point(px(60.), px(80.)),
            size: size(px(960.), px(590.)),
            maximized: true,
            drawer: 413.,
        }
    }
    #[core::prelude::v1::test]
    fn maximized_window_keeps_normal_bounds_but_recenters_on_a_replacement_monitor() {
        let work = Bounds {
            origin: point(px(-1440.), px(0.)),
            size: size(px(1440.), px(900.)),
        };
        let mut state = saved();
        let WindowBounds::Maximized(normal) = state.fit(work, true) else {
            panic!("lost maximization")
        };
        assert_eq!(normal.origin, point(px(-1380.), px(80.)));
        assert_eq!(normal.size, state.size);
        assert_eq!(
            state.fit(work, false).get_bounds().origin,
            point(px(-1200.), px(155.))
        );
        state.offset = point(px(-1000.), px(4000.));
        state.size = size(px(6000.), px(3000.));
        let rect = state.fit(work, true).get_bounds();
        assert!(rect.left() >= work.left() && rect.right() <= work.right());
        assert!(rect.top() >= work.top() + px(32.) && rect.bottom() <= work.bottom());
    }

    #[core::prelude::v1::test]
    fn invalid_state_is_ignored_and_a_new_layout_round_trips() {
        let dir = env::temp_dir().join(format!("layout-test-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("window.json");
        fs::write(&path, b"{\"width\":").unwrap();
        assert!(Placement::read(&path).is_none());
        saved().write(&path).unwrap();
        let layout = Placement::read(&path).unwrap();
        fs::remove_file(path).unwrap();
        fs::remove_dir(dir).unwrap();
        assert_eq!(layout.drawer, 413.);
        assert!(layout.maximized);
        assert_eq!(layout.size, saved().size);
        assert_eq!(layout.offset, saved().offset);
    }
}
