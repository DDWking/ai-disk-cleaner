use super::*;
use dashao_huo::tr;
use std::path::Path;

pub struct Jump {
    origin: page::View,
    panel: Panel,
    preview_page: usize,
    target: PathBuf,
    pub highlighted: Option<usize>,
    pending: bool,
}

impl Jump {
    pub fn stop_tracking(&mut self) {
        self.pending = false;
        self.highlighted = None;
    }

    pub fn label(&self) -> &'static str {
        match self.panel {
            Panel::Keep => tr!("返回白名单"),
            _ => tr!("返回清理预览"),
        }
    }
}

fn find(page: &Page, path: &Path) -> Option<(usize, usize)> {
    let mut rows = page.visible.iter().copied().enumerate();
    if let Some(found) = rows.clone().find(|&(_, i)| page.entries[i].path == path) {
        return Some(found);
    }
    let folded = path.to_str()?.to_lowercase();
    let mut same = rows.by_ref().filter(|&(_, i)| {
        page.entries[i]
            .path
            .to_str()
            .is_some_and(|s| s.to_lowercase() == folded)
    });
    let first = same.next()?;
    same.next().is_none().then_some(first)
}

impl Browser {
    pub fn locate(&mut self, target: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let Some(panel @ (Panel::Keep | Panel::Preview)) = self.panel else {
            return;
        };
        if !self.panel_target || self.cleanup.executing() || self.keep_busy || !target.is_absolute()
        {
            return;
        }
        let Some(parent) = target.parent().map(Path::to_owned) else {
            return;
        };
        let jump = Jump {
            origin: self.current_view(),
            panel,
            preview_page: self.preview_page,
            target,
            highlighted: None,
            pending: true,
        };
        self.show(None, cx);
        if self.page.path != parent {
            self.navigate(parent, None, window, cx);
        }
        self.panel = None;
        self.page.filter = Filter::All;
        self.duplicate_check.reset();
        self.page.query.clear();
        self.search.update(cx, |s, cx| s.set_value("", window, cx));
        self.page.rebuild();
        self.jump = Some(jump);
        self.apply_jump(cx);
        window.focus(&self.focus, cx);
        cx.notify();
    }

    pub fn apply_jump(&mut self, cx: &mut Context<Self>) {
        let Some(jump) = self.jump.as_mut().filter(|j| j.pending) else {
            return;
        };
        if self.page.status == Status::Loading || (jump.highlighted.is_some() && self.page.busy()) {
            return;
        }
        if let Some((n, i)) = find(&self.page, &jump.target) {
            let Some(n) = self.page.reveal_row(n) else {
                jump.pending = false;
                return;
            };
            // A size sort can move the row again when measurement finishes.
            self.scroll.scroll_to_item_strict(n, ScrollStrategy::Center);
            self.cursor = Some(n);
            jump.highlighted = Some(i);
            jump.pending = self.page.busy();
        } else {
            jump.pending = false;
            self.notify_briefly(tr!("未找到该项目，请检查路径或刷新目录").into(), cx);
        }
    }

    pub(super) fn return_from_jump(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(jump) = self.jump.take() else {
            return;
        };
        self.restore_location(jump.origin, window, cx);
        self.show(Some(jump.panel), cx);
        self.pending_focus = None;
        if jump.panel == Panel::Preview {
            self.preview_page = jump.preview_page;
        }
        window.focus(&self.focus, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::{Advice, Kind, Page, Path, PathBuf, Update, find, model};
    #[core::prelude::v1::test]
    fn reveal_respects_sort_and_avoids_ambiguous_case_fallback() {
        let mut page = Page::new(PathBuf::new());
        let rows = ["Photo", "Other", "PHOTO"]
            .into_iter()
            .map(|name| model::Entry {
                path: PathBuf::from(name),
                name: name.into(),
                size: 1,
                is_dir: true,
                complete: true,
                modified: None,
                kind: Kind::Other,
                advice: Advice::Review,
            })
            .collect();
        page.apply(Update::Listed(rows));
        page.visible = vec![1, 2, 0];
        assert_eq!(find(&page, Path::new("Photo")), Some((2, 0)));
        assert_eq!(find(&page, Path::new("photo")), None);
        assert_eq!(find(&page, Path::new("OTHER")), Some((0, 1)));
        assert_eq!(find(&page, Path::new("missing")), None);
    }
}
