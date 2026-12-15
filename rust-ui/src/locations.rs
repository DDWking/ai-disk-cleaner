use super::*;
use dashao_huo::shell::{self, BinEntry, BinStats};
use dashao_huo::tr;
use std::path::Path;

#[derive(Default)]
pub struct Locations {
    pub hovered: Option<usize>,
    request: usize,
    pub stats: Option<Result<BinStats, String>>,
    pub bin: Option<BinPreview>,
    pub opening: bool,
}

pub struct BinPreview {
    stop: Arc<AtomicBool>,
    pub rows: Option<Result<Vec<BinEntry>, String>>,
    pub page: usize,
}

impl Drop for BinPreview {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

pub fn bin_root(path: &Path) -> bool {
    path.is_absolute()
        && path.parent().is_some_and(|p| p.parent().is_none())
        && path
            .file_name()
            .is_some_and(|s| s.eq_ignore_ascii_case("$Recycle.Bin"))
}

impl Browser {
    pub fn wants_bin_stats(&self, panel: Option<Panel>) -> bool {
        !self.page.sample()
            && match panel {
                Some(Panel::Scan) => true,
                Some(Panel::Item(i)) => self.page.entries.get(i).is_some_and(|e| bin_root(&e.path)),
                _ => false,
            }
    }
    pub fn refresh_bin(&mut self, cx: &mut Context<Self>) {
        self.locations.bin = None;
        self.locations.request = self.locations.request.wrapping_add(1);
        self.locations.stats = None;
        let request = self.locations.request;
        let path = self.page.path.clone();
        let job = cx
            .background_executor()
            .spawn(async move { shell::bin_stats(&path) });
        cx.spawn(async move |this, cx| {
            let stats = job.await;
            let _ = this.update(cx, |this, cx| {
                if this.locations.request == request {
                    this.locations.stats = Some(stats);
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }
    pub fn toggle_bin_preview(&mut self, cx: &mut Context<Self>) {
        if self.locations.bin.take().is_some() {
            cx.notify();
            return;
        }
        if !self.panel_target
            || !self.wants_bin_stats(self.panel)
            || !matches!(self.locations.stats, Some(Ok(stats)) if stats.count > 0)
        {
            return;
        }
        let stop = Arc::new(AtomicBool::new(false));
        self.locations.bin = Some(BinPreview {
            stop: stop.clone(),
            rows: None,
            page: 0,
        });
        let path = self.page.path.clone();
        let page_id = self.page_id;
        let cancel = stop.clone();
        let job = cx
            .background_executor()
            .spawn(async move { shell::bin_entries(&path, &cancel) });
        cx.spawn(async move |this, cx| {
            let rows = job.await;
            let _ = this.update(cx, |this, cx| {
                if this.page_id == page_id
                    && this.panel_target
                    && this.wants_bin_stats(this.panel)
                    && let Some(preview) = &mut this.locations.bin
                    && Arc::ptr_eq(&preview.stop, &stop)
                {
                    preview.rows = Some(rows);
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }
    pub fn copy_location(&mut self, path: &Path, cx: &mut Context<Self>) {
        if !path.is_absolute() {
            return;
        }
        if let Some(path) = path.to_str() {
            cx.write_to_clipboard(ClipboardItem::new_string(path.to_owned()));
            self.notify_briefly(tr!("已复制完整路径").into(), cx);
        } else {
            self.notify_briefly(tr!("路径包含无法复制的字符").into(), cx);
        }
    }
    pub fn explore(&mut self, path: Option<PathBuf>, cx: &mut Context<Self>) {
        if self.locations.opening || path.as_ref().is_some_and(|p| !p.is_absolute()) {
            return;
        }
        self.locations.opening = true;
        let job = cx.background_executor().spawn(async move {
            match path {
                Some(path) if !bin_root(&path) => shell::reveal(&path),
                _ => shell::open_bin(),
            }
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                this.locations.opening = false;
                if let Err(message) = result {
                    this.notify_briefly(message, cx);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    pub fn notify_briefly(&mut self, message: String, cx: &mut Context<Self>) {
        self.notice_id = self.notice_id.wrapping_add(1);
        let id = self.notice_id;
        self.notice = Some(message);
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(3)).await;
            let _ = this.update(cx, |this, cx| {
                if this.notice_id == id {
                    this.notice = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }
}
