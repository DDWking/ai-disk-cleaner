//! No filesystem paths or executors. A plan is just a prefix of decisions.
use std::time::Instant;

pub const LEFT_COUNT: usize = 12;

pub struct File {
    pub name: &'static str,
    pub kb: u32,
    pub date: &'static str,
    pub icon: &'static [u8],
}

macro_rules! file {
    ($icon:literal, $name:literal, $kb:literal, $date:literal) => {
        File {
            name: $name,
            kb: $kb,
            date: $date,
            icon: include_bytes!(concat!("icons/", $icon, ".png")),
        }
    };
}

// Visual order, top to bottom, then the second column. The key is independent of sorting.
pub const FILES: [File; 22] = [
    file!("xlsx", "项目报价单.xlsx", 4800, "04/16 14:32"),
    file!("pdf", "品牌手册.pdf", 12600, "04/16 13:50"),
    file!("notion", "NotionSetup.exe", 62100, "04/16 13:20"),
    file!("docx", "会议纪要.docx", 682, "04/16 12:17"),
    file!("vscode", "VSCodeSetup.exe", 187500, "04/16 11:57"),
    file!("zip", "Inter-Fonts.zip", 28400, "04/16 11:45"),
    file!("pptx", "演示文稿.pptx", 9100, "04/16 10:28"),
    file!("city", "Tokyo_04.png", 5700, "04/16 09:33"),
    file!("chrome", "ChromeSetup.exe", 68700, "04/15 20:10"),
    file!("fig", "产品原型.fig", 6300, "04/15 18:22"),
    file!("tower", "DSC_0842.jpg", 4100, "04/15 17:50"),
    file!("wav", "配乐素材.wav", 32700, "04/15 16:12"),
    file!("lake", "旅行风景.jpg", 3900, "04/16 14:20"),
    file!("discord", "DiscordSetup.exe", 54300, "04/16 13:45"),
    file!("xlsx", "数据统计.xlsx", 5100, "04/16 12:59"),
    file!("mp4", "2026-04-16.mp4", 120000, "04/16 12:33"),
    file!("spotify", "SpotifySetup.exe", 46500, "04/16 11:20"),
    file!("md", "README.md", 3, "04/16 11:12"),
    file!("psd", "第 2 版海报.psd", 14500, "04/16 10:50"),
    file!("pdf", "旅行计划.pdf", 6700, "04/16 09:47"),
    file!("figma", "FigmaSetup.exe", 48900, "04/15 19:30"),
    file!("beach", "IMG_4821.jpg", 3200, "04/15 18:20"),
];

pub fn capacity(kb: u32) -> String {
    if kb < 1000 {
        format!("{kb} KB")
    } else if kb.is_multiple_of(1000) {
        format!("{} MB", kb / 1000)
    } else {
        format!("{:.1} MB", kb as f64 / 1000.)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Choice {
    Trash,
    Archive,
    Keep,
}

impl Choice {
    pub fn label(self) -> &'static str {
        match self {
            Self::Trash => "移入回收站",
            Self::Archive => "归档",
            Self::Keep => "保留",
        }
    }
}

#[derive(Clone, Copy)]
pub struct Group {
    pub title: &'static str,
    pub ids: &'static [usize],
    pub cleanable: bool,
}

impl Group {
    pub fn message(self) -> String {
        let n = self.ids.len();
        if self.cleanable {
            format!("这 {n} {}对应的软件都已安装", self.title)
        } else {
            format!("这 {n} {}没有确认备份，是否归档？", self.title)
        }
    }

    pub fn kb(self) -> u32 {
        self.ids.iter().map(|&i| FILES[i].kb).sum()
    }
}

// Only these allow-listed groups have actions. Every other row is protected.
pub const GROUPS: [Group; 3] = [
    Group {
        title: "个安装包",
        ids: &[4, 2, 13, 8, 20, 16],
        cleanable: true,
    },
    Group {
        title: "张照片",
        ids: &[7, 12, 21],
        cleanable: false,
    },
    Group {
        title: "个音视频文件",
        ids: &[11, 15],
        cleanable: false,
    },
];

pub fn group_of(id: usize) -> Option<usize> {
    GROUPS.iter().position(|g| g.ids.contains(&id))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Exit {
    Decide(Choice),
    Undo,
    Replay,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Permission,
    Scan,
    Expand,
    Overview,
    Gather,
    Ready,
    Release(Exit),
    Summary,
}

pub const BEAT: f32 = 0.69;
pub const TAP: f32 = 0.47;
pub const FLIGHT: f32 = 0.82;
pub const DRAW: f32 = 1.25;
pub const RELEASE: f32 = 0.98;
pub const EXPAND: f32 = 0.68;

pub fn circle_start(n: usize) -> f32 {
    (n - 1) as f32 * BEAT + TAP + FLIGHT + 0.1
}

pub struct Flow {
    pub phase: Phase,
    pub mft: bool,
    pub history: Vec<Choice>,
    since: Instant,
    pub paused: Option<f32>,
}

impl Flow {
    pub fn new(phase: Phase) -> Self {
        Self {
            phase,
            mft: true,
            history: Vec::new(),
            since: Instant::now(),
            paused: None,
        }
    }

    pub fn enter(&mut self, phase: Phase) {
        self.phase = phase;
        self.since = Instant::now();
        self.paused = None;
    }

    pub fn start_scan(&mut self, mft: bool) {
        self.history.clear();
        self.mft = mft;
        self.enter(Phase::Scan);
    }

    pub fn group(&self) -> Option<Group> {
        GROUPS.get(self.history.len()).copied()
    }

    pub fn plan(&self) -> (usize, u32) {
        GROUPS
            .iter()
            .zip(&self.history)
            .filter(|(_, choice)| **choice != Choice::Keep)
            .fold((0, 0), |(n, kb), (g, _)| (n + g.ids.len(), kb + g.kb()))
    }

    pub fn begin(&mut self) {
        if self.phase == Phase::Overview {
            self.enter(if self.group().is_some() {
                Phase::Gather
            } else {
                Phase::Summary
            });
        }
    }

    pub fn choose(&mut self, choice: Choice) {
        if self.phase == Phase::Ready
            && self
                .group()
                .is_some_and(|g| g.cleanable || choice != Choice::Trash)
        {
            self.enter(Phase::Release(Exit::Decide(choice)));
        }
    }

    pub fn undo(&mut self) {
        if !self.history.is_empty() {
            match self.phase {
                Phase::Summary | Phase::Overview => {
                    self.history.pop();
                    self.enter(Phase::Gather);
                }
                Phase::Ready => self.enter(Phase::Release(Exit::Undo)),
                _ => {}
            }
        }
    }

    pub fn toggle_pause(&mut self) {
        if self.phase == Phase::Gather {
            if let Some(t) = self.paused.take() {
                self.since = Instant::now() - std::time::Duration::from_secs_f32(t);
            } else {
                self.paused = Some(self.elapsed());
            }
        }
    }

    pub fn elapsed(&self) -> f32 {
        self.paused
            .unwrap_or_else(|| self.since.elapsed().as_secs_f32())
    }

    pub fn duration(&self) -> Option<f32> {
        match self.phase {
            Phase::Scan => Some(if self.mft { 1.55 } else { 2.30 }),
            Phase::Expand => Some(EXPAND),
            Phase::Gather => Some(circle_start(self.group()?.ids.len()) + DRAW + 0.32),
            Phase::Release(_) => Some(RELEASE),
            _ => None,
        }
    }

    pub fn advance(&mut self, t: f32) {
        if self.paused.is_some() || self.duration().is_none_or(|d| t < d) {
            return;
        }
        let next = match self.phase {
            Phase::Scan => Phase::Expand,
            Phase::Expand => Phase::Overview,
            Phase::Gather => Phase::Ready,
            Phase::Release(exit) => {
                match exit {
                    Exit::Decide(choice) => self.history.push(choice),
                    Exit::Undo => {
                        self.history.pop();
                    }
                    Exit::Replay => {}
                }
                if self.group().is_some() {
                    Phase::Gather
                } else {
                    Phase::Summary
                }
            }
            _ => return,
        };
        self.enter(next);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slots_and_protection_are_disjoint() {
        let mut seen = [false; FILES.len()];
        for (n, g) in GROUPS.iter().enumerate() {
            for &id in g.ids {
                assert!(!seen[id]);
                seen[id] = true;
                assert_eq!(group_of(id), Some(n));
                assert_eq!(FILES[id].name.ends_with(".exe"), g.cleanable);
            }
        }
        assert!(!seen[0] && !seen[18]);
        assert_eq!(GROUPS[0].ids.len(), 6);
        assert_eq!(capacity(GROUPS[0].kb()), "468 MB");
    }

    #[test]
    fn scan_stops_until_explicit_analysis_and_choice() {
        for mft in [true, false] {
            let mut f = Flow::new(Phase::Permission);
            f.start_scan(mft);
            f.advance(5.);
            assert_eq!(f.phase, Phase::Expand);
            f.advance(5.);
            f.advance(90.);
            assert_eq!(f.phase, Phase::Overview);
            f.begin();
            f.toggle_pause();
            f.advance(90.);
            assert_eq!(f.phase, Phase::Gather);
            f.toggle_pause();
            f.choose(Choice::Trash);
            f.advance(90.);
            f.advance(90.);
            assert_eq!(f.phase, Phase::Ready);
            assert_eq!(f.duration(), None);
            assert_eq!(f.plan(), (0, 0));
        }
    }

    #[test]
    fn choices_only_record_once_and_undo_restores_previous_group() {
        let mut f = Flow::new(Phase::Ready);
        f.choose(Choice::Trash);
        f.choose(Choice::Archive);
        f.advance(2.);
        assert_eq!(f.plan(), (6, 468000));
        f.advance(9.);
        f.choose(Choice::Trash);
        assert_eq!(f.phase, Phase::Ready);
        f.choose(Choice::Archive);
        f.advance(2.);
        f.advance(9.);
        f.choose(Choice::Keep);
        f.advance(2.);
        assert_eq!(f.phase, Phase::Summary);
        assert_eq!(f.plan(), (9, 480800));
        f.undo();
        f.advance(9.);
        f.undo();
        f.advance(2.);
        assert_eq!(f.plan(), (6, 468000));
        assert_eq!(f.group().unwrap().ids, GROUPS[1].ids);
    }

    #[test]
    fn replay_and_focus_never_create_a_decision() {
        let mut f = Flow::new(Phase::Ready);
        f.enter(Phase::Release(Exit::Replay));
        f.advance(2.);
        f.advance(9.);
        assert_eq!(f.phase, Phase::Ready);
        assert_eq!(f.plan(), (0, 0));
        f.choose(Choice::Keep);
        f.advance(2.);
        assert_eq!(f.history, [Choice::Keep]);
        assert_eq!(f.plan(), (0, 0));
        f.start_scan(false);
        assert!(f.history.is_empty());
    }
}
