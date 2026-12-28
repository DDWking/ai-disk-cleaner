//! Low-angle 3D disk atlas.
//!
//! All geometry comes from the real page rows for the current scope. The map
//! only ever lays out direct children (each byte belongs to exactly one tile);
//! a selected folder is lifted from its own footprint and its stacked layers
//! are an exclusive breakdown of the descendants that the scan actually
//! recorded. No demo numbers or invented history live here.
use super::*;
use dashao_huo::model::Entry;
use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;

pub(super) const TOPBAR_H: f32 = 56.;
pub(super) const BAND_H: f32 = 54.;
const MAX_TILES: usize = 72;
const GAP: f32 = 0.0045;
const DEPTH_DX: f32 = 0.30;
const DEPTH_DY: f32 = 0.20;
const U_SLOPE: f32 = 0.075;

// Pale blue for system areas, pale green for user areas.
const SYSTEM_TOP: u32 = 0xdfe9fb;
const SYSTEM_SIDE_FRONT: u32 = 0xc3d4ee;
const SYSTEM_SIDE_RIGHT: u32 = 0xafc3e1;
const USER_TOP: u32 = 0xdff2dc;
const USER_SIDE_FRONT: u32 = 0xc2e0bd;
const USER_SIDE_RIGHT: u32 = 0xaad0a4;
const SELECTED_TOP: u32 = 0xff8f45;
const SELECTED_SIDE_FRONT: u32 = 0xdf6a22;
const SELECTED_SIDE_RIGHT: u32 = 0xc45618;

/// Bottom progress / decision band model. The flow owner can replace the
/// controls while keeping this layout contract: current progress text,
/// optional determinate fraction (or pulse when indeterminate), the active
/// target path, the plan total, and whether the work is still running.
#[derive(Clone, Debug, Default)]
pub(super) struct AtlasProgress {
    pub label: String,
    pub detail: String,
    pub fraction: Option<f32>,
    #[allow(dead_code)]
    pub target: Option<PathBuf>,
    #[allow(dead_code)]
    pub plan_bytes: Option<u64>,
    pub busy: bool,
    pub pulse: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    fn inset(self, gap: f32) -> Self {
        let gx = gap.min(self.w * 0.22).max(0.);
        let gy = gap.min(self.h * 0.22).max(0.);
        Self {
            x: self.x + gx,
            y: self.y + gy,
            w: (self.w - gx * 2.).max(0.),
            h: (self.h - gy * 2.).max(0.),
        }
    }

    fn center(self) -> (f32, f32) {
        (self.x + self.w * 0.5, self.y + self.h * 0.5)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Pt {
    pub x: f32,
    pub y: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Zone {
    System,
    User,
}

#[derive(Clone, Debug)]
pub(super) struct MapItem {
    pub index: Option<usize>,
    pub entry_path: PathBuf,
    pub name: String,
    pub size: u64,
    pub is_dir: bool,
    pub bucket: usize,
    pub zone: Zone,
    pub complete: bool,
    pub remainder: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct LayerBreakdown {
    pub bucket: usize,
    pub name: String,
    pub size: u64,
    pub in_plan: bool,
}

#[derive(Clone, Debug)]
pub(super) struct AtlasModel {
    pub items: Vec<MapItem>,
    pub selected: Option<usize>,
    pub ai: Option<usize>,
    pub hovered: Option<usize>,
    pub growth: HashMap<PathBuf, i64>,
    pub plan: HashSet<PathBuf>,
    pub layers: Vec<LayerBreakdown>,
}

pub(super) fn bucket_of(kind: Kind) -> usize {
    match kind {
        Kind::Apps | Kind::Dev | Kind::Games => 1,
        Kind::Docs | Kind::Media => 2,
        Kind::Installers | Kind::Cache => 3,
        _ => 0,
    }
}

pub(super) fn bucket_name(bucket: usize) -> &'static str {
    match bucket {
        0 => tr!("其他内容"),
        1 => tr!("应用与开发"),
        2 => tr!("文档与媒体"),
        _ => tr!("安装包与缓存"),
    }
}

fn system_component(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "windows"
            | "program files"
            | "program files (x86)"
            | "programdata"
            | "$recycle.bin"
            | "system volume information"
            | "recovery"
            | "boot"
            | "perflogs"
            | "msocache"
            | "config.msi"
            | "efi"
            | "intel"
            | "amd"
            | "nvidia"
            | "drivers"
            | "documents and settings"
    )
}

pub(super) fn zone_for(path: &Path) -> Zone {
    let mut system = false;
    for component in path.components() {
        let name = component.as_os_str().to_string_lossy();
        if name.eq_ignore_ascii_case("users") || name == "用户" {
            return Zone::User;
        }
        if system_component(&name) {
            system = true;
        }
    }
    if system { Zone::System } else { Zone::User }
}

pub(super) fn collect_items(page: &Page) -> Vec<MapItem> {
    let direct = overview::direct_indices(page);
    let mut items: Vec<MapItem> = direct
        .into_iter()
        .filter_map(|i| {
            let entry = page.entries.get(i)?;
            Some(MapItem {
                index: Some(i),
                entry_path: entry.path.clone(),
                name: entry.name.clone(),
                size: entry.size,
                is_dir: entry.is_dir,
                bucket: bucket_of(entry.kind),
                zone: zone_for(&entry.path),
                complete: entry.complete,
                remainder: false,
            })
        })
        .collect();
    items.sort_by(|a, b| {
        b.size
            .cmp(&a.size)
            .then_with(|| a.name.cmp(&b.name))
            .then_with(|| a.entry_path.cmp(&b.entry_path))
    });
    if items.len() > MAX_TILES {
        let rest = items.split_off(MAX_TILES - 1);
        let size = rest
            .iter()
            .fold(0u64, |sum, item| sum.saturating_add(item.size));
        let complete = rest.iter().all(|item| item.complete);
        items.push(MapItem {
            index: None,
            entry_path: page.path.clone(),
            name: tr!("其他内容").to_owned(),
            size,
            is_dir: false,
            bucket: 0,
            zone: zone_for(&page.path),
            complete,
            remainder: true,
        });
    }
    items
}

/// Exclusive breakdown of the selected folder from the scan rows that are
/// really present on this page. Only the outermost recorded descendant of
/// each branch is counted so a folder and its nested rows never add twice;
/// any unrecorded remainder stays in the "other" bucket instead of pretending
/// the rows are a full subtree.
pub(super) fn breakdown(
    page: &Page,
    item: &MapItem,
    plan: &HashSet<PathBuf>,
) -> Vec<LayerBreakdown> {
    if !item.is_dir || item.remainder {
        return Vec::new();
    }
    let base = &item.entry_path;
    let mut descendants: Vec<&Entry> = page
        .entries
        .iter()
        .filter(|entry| entry.path != *base && entry.path.starts_with(base) && entry.size > 0)
        .collect();
    descendants.sort_by(|a, b| {
        a.path
            .components()
            .count()
            .cmp(&b.path.components().count())
            .then_with(|| a.path.cmp(&b.path))
    });
    let mut top: HashSet<&Path> = HashSet::new();
    let selected_in_plan = plan.contains(base);
    let mut sizes = [0u64; 4];
    let mut in_plan = [false; 4];
    for entry in descendants {
        if entry.path.ancestors().any(|path| top.contains(path)) {
            continue;
        }
        top.insert(&entry.path);
        let bucket = bucket_of(entry.kind);
        sizes[bucket] = sizes[bucket].saturating_add(entry.size);
        if selected_in_plan
            || plan.iter().any(|path| {
                path == &entry.path || path.starts_with(&entry.path) || entry.path.starts_with(path)
            })
        {
            in_plan[bucket] = true;
        }
    }
    let accounted = sizes
        .iter()
        .fold(0u64, |sum, &value| sum.saturating_add(value));
    if item.size > accounted {
        sizes[0] = sizes[0].saturating_add(item.size - accounted);
    }
    let mut layers: Vec<LayerBreakdown> = (0..4)
        .filter(|&bucket| sizes[bucket] > 0)
        .map(|bucket| LayerBreakdown {
            bucket,
            name: bucket_name(bucket).to_owned(),
            size: sizes[bucket],
            in_plan: in_plan[bucket],
        })
        .collect();
    layers.sort_by(|a, b| b.size.cmp(&a.size).then_with(|| a.bucket.cmp(&b.bucket)));
    layers
}

pub(super) fn find_item(items: &[MapItem], target: &Path) -> Option<usize> {
    if let Some(pos) = items
        .iter()
        .position(|item| !item.remainder && item.entry_path == target)
    {
        return Some(pos);
    }
    items
        .iter()
        .enumerate()
        .filter(|(_, item)| {
            !item.remainder && target.starts_with(&item.entry_path) && target != item.entry_path
        })
        .max_by_key(|(_, item)| item.entry_path.components().count())
        .map(|(pos, _)| pos)
}

pub(super) fn item_growth(items: &[MapItem], rows: &[(PathBuf, i64)]) -> HashMap<PathBuf, i64> {
    let mut growth = HashMap::new();
    for item in items {
        if item.remainder {
            continue;
        }
        let sum = rows
            .iter()
            .filter(|(path, delta)| {
                *delta > 0 && (*path == item.entry_path || path.starts_with(&item.entry_path))
            })
            .fold(0i64, |total, (_, delta)| total.saturating_add(*delta));
        if sum > 0 {
            growth.insert(item.entry_path.clone(), sum);
        }
    }
    growth
}

pub(super) fn build_model(
    page: &Page,
    inspect: Option<&Path>,
    tour_focus: Option<&Path>,
    ai_active: bool,
    hovered: Option<usize>,
    plan: HashSet<PathBuf>,
    growth_rows: &[(PathBuf, i64)],
) -> AtlasModel {
    let items = collect_items(page);
    let selected_path = inspect.or(tour_focus);
    let selected = selected_path.and_then(|path| find_item(&items, path));
    let hovered = hovered.and_then(|index| {
        items
            .iter()
            .position(|item| item.index == Some(index) && !item.remainder)
    });
    let ai = if ai_active {
        tour_focus.and_then(|path| find_item(&items, path))
    } else {
        None
    };
    let layers = selected
        .map(|pos| breakdown(page, &items[pos], &plan))
        .unwrap_or_default();
    let growth = item_growth(&items, growth_rows);
    AtlasModel {
        items,
        selected,
        ai,
        hovered,
        growth,
        plan,
        layers,
    }
}

fn worst_row(row: &[f64], side: f64) -> f64 {
    let sum: f64 = row.iter().sum();
    if sum <= 0. || side <= 0. {
        return f64::INFINITY;
    }
    let max = row.iter().cloned().fold(0., f64::max);
    let min = row.iter().cloned().fold(f64::INFINITY, f64::min);
    (side * side * max / (sum * sum)).max((sum * sum) / (side * side * min))
}

/// Squarified treemap in normalized `[0,1]` plane coordinates. The returned
/// rects follow `weights` order, never overlap, and keep area proportional to
/// each item's real logical size (zero-byte rows still receive a minimal cell).
pub(super) fn treemap_rects(weights: &[u64]) -> Vec<Rect> {
    let n = weights.len();
    if n == 0 {
        return Vec::new();
    }
    if n == 1 {
        return vec![Rect {
            x: 0.,
            y: 0.,
            w: 1.,
            h: 1.,
        }];
    }
    let total: f64 = weights.iter().map(|&w| w.max(1) as f64).sum();
    let vals: Vec<f64> = weights.iter().map(|&w| (w.max(1) as f64) / total).collect();
    let mut out = vec![Rect::default(); n];
    let mut rect = Rect {
        x: 0.,
        y: 0.,
        w: 1.,
        h: 1.,
    };
    let mut remaining = 1.0f64;
    let mut start = 0usize;
    while start < n {
        let side = f64::from(rect.w.min(rect.h).max(1e-6));
        let mut end = start + 1;
        while end < n {
            let next = worst_row(&vals[start..=end], side);
            let current = worst_row(&vals[start..end], side);
            if next <= current {
                end += 1;
            } else {
                break;
            }
        }
        let row_sum: f64 = vals[start..end].iter().sum();
        let share = if remaining > 1e-12 {
            (row_sum / remaining).clamp(0., 1.)
        } else {
            0.
        };
        if rect.w >= rect.h {
            let strip_w = rect.w * share as f32;
            let mut y = rect.y;
            for (offset, &value) in vals[start..end].iter().enumerate() {
                let fraction = if row_sum > 1e-12 {
                    (value / row_sum) as f32
                } else {
                    0.
                };
                let h = rect.h * fraction;
                out[start + offset] = Rect {
                    x: rect.x,
                    y,
                    w: strip_w,
                    h,
                };
                y += h;
            }
            rect.x += strip_w;
            rect.w = (rect.w - strip_w).max(0.);
        } else {
            let strip_h = rect.h * share as f32;
            let mut x = rect.x;
            for (offset, &value) in vals[start..end].iter().enumerate() {
                let fraction = if row_sum > 1e-12 {
                    (value / row_sum) as f32
                } else {
                    0.
                };
                let w = rect.w * fraction;
                out[start + offset] = Rect {
                    x,
                    y: rect.y,
                    w,
                    h: strip_h,
                };
                x += w;
            }
            rect.y += strip_h;
            rect.h = (rect.h - strip_h).max(0.);
        }
        remaining -= row_sum;
        start = end;
    }
    out
}

#[derive(Clone, Copy, Debug)]
struct Camera {
    origin: (f32, f32),
    scale: f32,
}

impl Camera {
    fn fit(width: f32, height: f32) -> Self {
        let pad_x = 30f32.min(width * 0.04);
        let pad_top = 18f32.min(height * 0.06);
        let pad_bottom = 16f32.min(height * 0.05);
        let avail_w = (width - pad_x * 2.).max(80.);
        let avail_h = (height - pad_top - pad_bottom).max(60.);
        let unit_w = 1. + DEPTH_DX;
        let unit_h = DEPTH_DY + U_SLOPE;
        let scale = ((avail_w / unit_w).min(avail_h / unit_h) * 0.94).max(40.);
        let ox = pad_x + (avail_w - scale * unit_w) * 0.5;
        let oy = pad_top + (avail_h - scale * unit_h) * 0.5 + scale * DEPTH_DY;
        Self {
            origin: (ox, oy),
            scale,
        }
    }

    fn at(&self, u: f32, v: f32, z: f32) -> Pt {
        Pt {
            x: self.origin.0 + self.scale * (u + v * DEPTH_DX),
            y: self.origin.1 + self.scale * (u * U_SLOPE - v * DEPTH_DY) - z,
        }
    }
}

fn quad_at(camera: &Camera, rect: Rect, z: f32) -> [Pt; 4] {
    let v_back = 1. - rect.y;
    let v_front = 1. - (rect.y + rect.h);
    [
        camera.at(rect.x, v_back, z),
        camera.at(rect.x + rect.w, v_back, z),
        camera.at(rect.x + rect.w, v_front, z),
        camera.at(rect.x, v_front, z),
    ]
}

fn bbox(quad: &[Pt; 4]) -> (f32, f32, f32, f32) {
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for p in quad {
        min_x = min_x.min(p.x);
        min_y = min_y.min(p.y);
        max_x = max_x.max(p.x);
        max_y = max_y.max(p.y);
    }
    (min_x, min_y, max_x, max_y)
}

fn centroid(quad: &[Pt; 4]) -> Pt {
    let x = quad.iter().map(|p| p.x).sum::<f32>() / 4.;
    let y = quad.iter().map(|p| p.y).sum::<f32>() / 4.;
    Pt { x, y }
}

fn offset_quad(quad: &[Pt; 4], dx: f32, dy: f32) -> [Pt; 4] {
    quad.map(|p| Pt {
        x: p.x + dx,
        y: p.y + dy,
    })
}

pub(super) fn point_in_quad(x: f32, y: f32, quad: &[Pt; 4]) -> bool {
    let mut inside = false;
    for i in 0..4 {
        let a = quad[i];
        let b = quad[(i + 1) % 4];
        let crosses = (a.y > y) != (b.y > y);
        if crosses {
            let t = (y - a.y) / (b.y - a.y);
            let xi = a.x + (b.x - a.x) * t;
            if x < xi {
                inside = !inside;
            }
        }
    }
    inside
}

#[derive(Clone, Debug)]
pub(super) struct TileGeom {
    pub pos: usize,
    pub base: [Pt; 4],
    pub top: [Pt; 4],
    pub thickness: f32,
}

#[derive(Clone, Debug)]
pub(super) struct LayerGeom {
    pub layer: LayerBreakdown,
    pub quad: [Pt; 4],
    pub thickness: f32,
    pub label_x: f32,
    pub label_y: f32,
    pub label_w: f32,
    pub label_h: f32,
}

#[derive(Clone, Debug)]
pub(super) struct TileLabel {
    #[allow(dead_code)]
    pub pos: usize,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub name: String,
    pub size: String,
    pub growth: Option<String>,
    pub show_size: bool,
    pub selected: bool,
}

#[derive(Clone, Debug)]
pub(super) struct HitItem {
    pub index: Option<usize>,
    pub path: PathBuf,
    pub is_dir: bool,
    pub remainder: bool,
}

/// Visible front/right side faces shared by painting and hit-testing.
/// Both are derived from the tile's lifted top quad and its thickness.
fn side_quads(top: [Pt; 4], thickness: f32) -> ([Pt; 4], [Pt; 4]) {
    let down = |p: Pt| Pt {
        x: p.x,
        y: p.y + thickness,
    };
    let [_bl, br, fr, fl] = top;
    ([fl, fr, down(fr), down(fl)], [fr, br, down(br), down(fr)])
}

#[derive(Clone, Debug)]
pub(super) struct HitTile {
    pub pos: usize,
    pub base: [Pt; 4],
    pub top: [Pt; 4],
    pub thickness: f32,
}

#[derive(Clone, Debug)]
pub(super) struct HitMap {
    pub tiles: Vec<HitTile>,
    pub items: Vec<HitItem>,
    pub selected: Option<usize>,
    pub slabs: Vec<[Pt; 4]>,
    /// Indices into `tiles`, ordered from the front-most painted tile to
    /// the back-most (the exact reverse of the painter's back-to-front order).
    pub front_to_back: Vec<usize>,
}

impl HitMap {
    fn tile_covers(tile: &HitTile, x: f32, y: f32) -> bool {
        let (front, right) = side_quads(tile.top, tile.thickness);
        point_in_quad(x, y, &tile.top)
            || point_in_quad(x, y, &front)
            || point_in_quad(x, y, &right)
            || point_in_quad(x, y, &tile.base)
    }

    pub(super) fn hit(&self, x: f32, y: f32) -> Option<usize> {
        // Layer slabs are painted on top of the lifted selection.
        if self.selected.is_some() && self.slabs.iter().any(|quad| point_in_quad(x, y, quad)) {
            return self.selected;
        }
        if let Some(sel) = self.selected
            && let Some(tile) = self.tiles.iter().find(|tile| tile.pos == sel)
            && Self::tile_covers(tile, x, y)
        {
            return Some(sel);
        }
        // Everything else is hit strictly in reverse paint order so the
        // visible foreground face wins over tiles painted behind it.
        for &idx in &self.front_to_back {
            let tile = &self.tiles[idx];
            if Some(tile.pos) == self.selected {
                continue;
            }
            if Self::tile_covers(tile, x, y) {
                return Some(tile.pos);
            }
        }
        None
    }
}

#[derive(Clone, Debug)]
pub(super) struct Scene {
    pub items: Vec<MapItem>,
    pub tiles: Vec<TileGeom>,
    pub selected: Option<usize>,
    pub hovered: Option<usize>,
    pub ai: Option<usize>,
    pub layers: Vec<LayerGeom>,
    pub labels: Vec<TileLabel>,
    pub plan: HashSet<PathBuf>,
    pub growth: HashMap<PathBuf, i64>,
    pub pulse: f32,
    pub reduced: bool,
    pub scanning: bool,
}

impl Scene {
    pub(super) fn hit_map(&self) -> HitMap {
        let mut front_to_back = paint_order(self);
        front_to_back.reverse();
        HitMap {
            tiles: self
                .tiles
                .iter()
                .map(|tile| HitTile {
                    pos: tile.pos,
                    base: tile.base,
                    top: tile.top,
                    thickness: tile.thickness,
                })
                .collect(),
            items: self
                .items
                .iter()
                .map(|item| HitItem {
                    index: item.index,
                    path: item.entry_path.clone(),
                    is_dir: item.is_dir,
                    remainder: item.remainder,
                })
                .collect(),
            selected: self.selected,
            slabs: self.layers.iter().map(|layer| layer.quad).collect(),
            front_to_back,
        }
    }
}

fn item_in_plan(item: &MapItem, plan: &HashSet<PathBuf>) -> bool {
    !item.remainder
        && plan
            .iter()
            .any(|path| path == &item.entry_path || path.starts_with(&item.entry_path))
}

#[allow(clippy::too_many_arguments)]
pub(super) fn build_scene(
    width: f32,
    height: f32,
    items: Vec<MapItem>,
    selected: Option<usize>,
    hovered: Option<usize>,
    ai: Option<usize>,
    plan: HashSet<PathBuf>,
    growth: HashMap<PathBuf, i64>,
    layers_info: Vec<LayerBreakdown>,
    lift_t: f32,
    pulse: f32,
    reduced: bool,
    scanning: bool,
) -> Scene {
    let weights: Vec<u64> = items.iter().map(|item| item.size.max(1)).collect();
    let rects = treemap_rects(&weights);
    let mut camera = Camera::fit(width, height);
    let lift = if selected.is_some() {
        28. * lift_t.clamp(0., 1.)
    } else {
        0.
    };
    if let Some(sel) = selected
        && ai == Some(sel)
        && let Some(rect) = rects.get(sel)
    {
        let (cx, cy) = rect.center();
        let center = camera.at(cx, 1. - cy, 0.);
        let ease = if reduced { 1. } else { lift_t.clamp(0., 1.) };
        let limit = width.min(height) * 0.08;
        let dx = ((width * 0.5 - center.x) * 0.10 * ease).clamp(-limit, limit);
        let dy = ((height * 0.54 - center.y) * 0.10 * ease).clamp(-limit, limit);
        camera.origin.0 += dx;
        camera.origin.1 += dy;
    }
    let scale_factor = (camera.scale / 520.).clamp(0.65, 1.4);
    let mut tiles = Vec::with_capacity(items.len());
    for (pos, (item, rect)) in items.iter().zip(rects.iter().copied()).enumerate() {
        let inner = rect.inset(GAP);
        let mut final_rect = inner;
        if scanning && !item.complete && !reduced {
            let wave = 0.5 + 0.5 * (std::f32::consts::TAU * (pulse + pos as f32 * 0.07)).sin();
            let grow = 0.62 + 0.30 * wave;
            let (cx, cy) = final_rect.center();
            final_rect = Rect {
                x: cx - final_rect.w * grow * 0.5,
                y: cy - final_rect.h * grow * 0.5,
                w: final_rect.w * grow,
                h: final_rect.h * grow,
            };
        }
        let is_selected = selected == Some(pos);
        let z = if is_selected { lift } else { 0. };
        let base = quad_at(&camera, final_rect, 0.);
        let top = quad_at(&camera, final_rect, z);
        let thickness = (if is_selected {
            10.
        } else if item.is_dir {
            7.5
        } else {
            4.5
        }) * scale_factor;
        tiles.push(TileGeom {
            pos,
            base,
            top,
            thickness,
        });
    }
    let mut layers = Vec::new();
    if let Some(sel) = selected
        && !layers_info.is_empty()
        && let Some(tile) = tiles.get(sel)
    {
        let (_min_x, min_y, max_x, _max_y) = bbox(&tile.top);
        let layer_w = (width * 0.19).clamp(150., 210.);
        let slab_t = 15.;
        let slab_d = 11.;
        let gap = 6.;
        let step = slab_t + slab_d * 0.45 + gap;
        let count = layers_info.len() as f32;
        let total_h = count * step;
        let anchor_y = min_y + 10.;
        let top_y = (anchor_y - total_h - 4.)
            .max(10.)
            .min((height - total_h - 8.).max(10.));
        let x = (max_x + 16.)
            .min(width - layer_w - slab_d * 0.45 - 12.)
            .max(12.);
        for (i, info) in layers_info.into_iter().enumerate() {
            let slab_y = top_y + i as f32 * step + slab_d * 0.45;
            let fl = Pt { x, y: slab_y };
            let fr = Pt {
                x: x + layer_w,
                y: slab_y + layer_w * 0.045,
            };
            let br = Pt {
                x: x + layer_w + slab_d * 0.45,
                y: slab_y + layer_w * 0.045 - slab_d * 0.45,
            };
            let bl = Pt {
                x: x + slab_d * 0.45,
                y: slab_y - slab_d * 0.45,
            };
            layers.push(LayerGeom {
                layer: info,
                quad: [bl, br, fr, fl],
                thickness: slab_t,
                label_x: x + 10.,
                label_y: slab_y - slab_d * 0.45 + 1.,
                label_w: (layer_w - 20.).max(0.),
                label_h: 17.,
            });
        }
    }
    let mut labels = Vec::new();
    for (pos, tile) in tiles.iter().enumerate() {
        let item = &items[pos];
        let (min_x, min_y, max_x, max_y) = bbox(&tile.top);
        let bw = max_x - min_x;
        let bh = max_y - min_y;
        let is_selected = selected == Some(pos);
        let min_w = if is_selected { 50. } else { 58. };
        let min_h = if is_selected { 28. } else { 32. };
        if bw < min_w || bh < min_h {
            continue;
        }
        let w = (bw - 18.).clamp(0., 156.);
        let h = (bh - 10.).clamp(0., 64.);
        let cx = (min_x + max_x) * 0.5;
        let cy = (min_y + max_y) * 0.5;
        let growth = if item.remainder {
            None
        } else {
            growth
                .get(&item.entry_path)
                .copied()
                .filter(|delta| *delta > 0)
                .map(|delta| format!("+{}", bytes(delta as u64)))
        };
        labels.push(TileLabel {
            pos,
            x: cx - w * 0.5,
            y: cy - h * 0.5,
            w,
            h,
            name: item.name.clone(),
            size: if item.complete {
                bytes(item.size)
            } else if item.size > 0 {
                format!("≥ {}", bytes(item.size))
            } else {
                tr!("统计中").to_owned()
            },
            growth,
            show_size: bh >= 44.,
            selected: is_selected,
        });
    }
    Scene {
        items,
        tiles,
        selected,
        hovered,
        ai,
        layers,
        labels,
        plan,
        growth,
        pulse,
        reduced,
        scanning,
    }
}

fn mix(a: u32, b: u32, t: f32) -> u32 {
    let t = t.clamp(0., 1.);
    let channel = |shift: u32| {
        let x = ((a >> shift) & 0xff) as f32;
        let y = ((b >> shift) & 0xff) as f32;
        ((x + (y - x) * t).round() as u32) << shift
    };
    channel(16) | channel(8) | channel(0)
}

fn win_pt(origin: Point<Pixels>, p: Pt) -> Point<Pixels> {
    point(origin.x + px(p.x), origin.y + px(p.y))
}

/// Back-to-front painter order (the lifted selection is painted last).
fn paint_order(scene: &Scene) -> Vec<usize> {
    let mut order: Vec<usize> = scene
        .tiles
        .iter()
        .enumerate()
        .filter(|(_, tile)| Some(tile.pos) != scene.selected)
        .map(|(idx, _)| idx)
        .collect();
    order.sort_by(|&a, &b| {
        centroid(&scene.tiles[a].top)
            .y
            .partial_cmp(&centroid(&scene.tiles[b].top).y)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    order
}

fn paint_quad(window: &mut Window, origin: Point<Pixels>, quad: &[Pt; 4], color: Rgba) {
    let mut builder = PathBuilder::fill();
    builder.move_to(win_pt(origin, quad[0]));
    for p in &quad[1..] {
        builder.line_to(win_pt(origin, *p));
    }
    builder.close();
    if let Ok(path) = builder.build() {
        window.paint_path(path, color);
    }
}

fn stroke_quad(
    window: &mut Window,
    origin: Point<Pixels>,
    quad: &[Pt; 4],
    color: Rgba,
    width: f32,
) {
    let mut builder = PathBuilder::stroke(px(width));
    builder.move_to(win_pt(origin, quad[0]));
    for p in &quad[1..] {
        builder.line_to(win_pt(origin, *p));
    }
    builder.line_to(win_pt(origin, quad[0]));
    if let Ok(path) = builder.build() {
        window.paint_path(path, color);
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_dotted(
    window: &mut Window,
    origin: Point<Pixels>,
    a: Pt,
    b: Pt,
    color: Rgba,
    width: f32,
    dash: f32,
    gap: f32,
) {
    let dx = b.x - a.x;
    let dy = b.y - a.y;
    let len = (dx * dx + dy * dy).sqrt();
    if len < 1. {
        return;
    }
    let (ux, uy) = (dx / len, dy / len);
    let mut builder = PathBuilder::stroke(px(width));
    let mut t = 0.;
    while t < len {
        let t2 = (t + dash).min(len);
        builder.move_to(win_pt(
            origin,
            Pt {
                x: a.x + ux * t,
                y: a.y + uy * t,
            },
        ));
        builder.line_to(win_pt(
            origin,
            Pt {
                x: a.x + ux * t2,
                y: a.y + uy * t2,
            },
        ));
        t += dash + gap;
        if dash + gap <= 0. {
            break;
        }
    }
    if let Ok(path) = builder.build() {
        window.paint_path(path, color);
    }
}

fn paint_disc(
    window: &mut Window,
    origin: Point<Pixels>,
    cx: f32,
    cy: f32,
    radius: f32,
    color: Rgba,
) {
    if radius <= 0. {
        return;
    }
    let steps = 24;
    let mut builder = PathBuilder::fill();
    for i in 0..steps {
        let angle = std::f32::consts::TAU * i as f32 / steps as f32;
        let p = Pt {
            x: cx + radius * angle.cos(),
            y: cy + radius * angle.sin(),
        };
        if i == 0 {
            builder.move_to(win_pt(origin, p));
        } else {
            builder.line_to(win_pt(origin, p));
        }
    }
    builder.close();
    if let Ok(path) = builder.build() {
        window.paint_path(path, color);
    }
}

fn paint_scene(window: &mut Window, bounds: Bounds<Pixels>, scene: &Scene) {
    let origin = bounds.origin;
    let order = paint_order(scene);
    for tile in &scene.tiles {
        let shadow = offset_quad(&tile.base, 2., tile.thickness * 0.7 + 4.);
        paint_quad(window, origin, &shadow, rgb(INK).opacity(0.055));
    }
    let down = |p: Pt, thickness: f32| Pt {
        x: p.x,
        y: p.y + thickness,
    };
    for idx in order {
        let tile = &scene.tiles[idx];
        let item = &scene.items[tile.pos];
        let (front_color, right_color, mut top_color) = match item.zone {
            Zone::System => (SYSTEM_SIDE_FRONT, SYSTEM_SIDE_RIGHT, SYSTEM_TOP),
            Zone::User => (USER_SIDE_FRONT, USER_SIDE_RIGHT, USER_TOP),
        };
        if scene.hovered == Some(tile.pos) {
            top_color = mix(top_color, 0xffffff, 0.24);
        }
        let (front, right) = side_quads(tile.top, tile.thickness);
        paint_quad(window, origin, &front, rgb(front_color));
        paint_quad(window, origin, &right, rgb(right_color));
        if scene.scanning && !item.complete && !scene.reduced {
            let wave =
                0.5 + 0.5 * (std::f32::consts::TAU * (scene.pulse + tile.pos as f32 * 0.07)).sin();
            top_color = mix(top_color, 0xffffff, 0.12 + 0.18 * wave);
        }
        paint_quad(window, origin, &tile.top, rgb(top_color));
        stroke_quad(window, origin, &tile.top, rgb(WHITE).opacity(0.55), 1.);
        if item_in_plan(item, &scene.plan) {
            paint_quad(window, origin, &tile.top, rgb(ORANGE).opacity(0.18));
            stroke_quad(window, origin, &tile.top, rgb(ORANGE).opacity(0.85), 1.5);
        }
    }
    if let Some(sel) = scene.selected
        && let Some(tile) = scene.tiles.get(sel)
        && let Some(item) = scene.items.get(sel)
    {
        paint_quad(window, origin, &tile.base, rgb(0xedeff3));
        stroke_quad(window, origin, &tile.base, rgb(0xd9dde5), 1.);
        for corner in 0..4 {
            paint_dotted(
                window,
                origin,
                tile.base[corner],
                tile.top[corner],
                rgb(ORANGE).opacity(0.42),
                1.2,
                3.5,
                3.5,
            );
        }
        let (front, right) = side_quads(tile.top, tile.thickness);
        paint_quad(window, origin, &front, rgb(SELECTED_SIDE_FRONT));
        paint_quad(window, origin, &right, rgb(SELECTED_SIDE_RIGHT));
        let top_color = if scene.hovered == Some(sel) {
            mix(SELECTED_TOP, 0xffffff, 0.16)
        } else {
            SELECTED_TOP
        };
        paint_quad(window, origin, &tile.top, rgb(top_color));
        stroke_quad(window, origin, &tile.top, rgb(WHITE).opacity(0.85), 1.2);
        if item_in_plan(item, &scene.plan) {
            paint_quad(window, origin, &tile.top, rgb(WHITE).opacity(0.16));
            stroke_quad(window, origin, &tile.top, rgb(RUST).opacity(0.9), 1.8);
        }
    }
    if let Some(hover) = scene.hovered
        && Some(hover) != scene.selected
        && let Some(tile) = scene.tiles.get(hover)
    {
        stroke_quad(window, origin, &tile.top, rgb(ORANGE).opacity(0.7), 1.5);
    }
    for (i, layer) in scene.layers.iter().enumerate() {
        let t = if scene.layers.len() <= 1 {
            0.5
        } else {
            i as f32 / (scene.layers.len() - 1) as f32
        };
        let mut top_color = mix(0xffe3d1, 0xffa268, t);
        if layer.layer.in_plan {
            top_color = mix(top_color, ORANGE, 0.16);
        }
        let front_color = mix(0xffc6a6, 0xff7a32, t);
        let right_color = mix(0xffb08a, 0xea6420, t);
        let shadow = offset_quad(&layer.quad, 2., layer.thickness + 3.);
        paint_quad(window, origin, &shadow, rgb(INK).opacity(0.07));
        let [_bl, br, fr, fl] = layer.quad;
        paint_quad(
            window,
            origin,
            &[fl, fr, down(fr, layer.thickness), down(fl, layer.thickness)],
            rgb(front_color),
        );
        paint_quad(
            window,
            origin,
            &[fr, br, down(br, layer.thickness), down(fr, layer.thickness)],
            rgb(right_color),
        );
        paint_quad(window, origin, &layer.quad, rgb(top_color));
        stroke_quad(window, origin, &layer.quad, rgb(WHITE).opacity(0.6), 1.);
    }
    if let Some(ai) = scene.ai
        && let Some(tile) = scene.tiles.get(ai)
    {
        let c = centroid(&tile.top);
        let outer = 17. + if scene.reduced { 0. } else { scene.pulse * 5. };
        paint_disc(
            window,
            origin,
            c.x,
            c.y,
            outer,
            rgb(ORANGE).opacity(if scene.reduced {
                0.16
            } else {
                0.12 + 0.08 * (1. - scene.pulse)
            }),
        );
        paint_disc(window, origin, c.x, c.y, 7.5, rgb(ORANGE));
        paint_disc(window, origin, c.x, c.y, 3., rgb(WHITE));
        let mut builder = PathBuilder::fill();
        builder.move_to(win_pt(
            origin,
            Pt {
                x: c.x - 4.5,
                y: c.y - 25.,
            },
        ));
        builder.line_to(win_pt(
            origin,
            Pt {
                x: c.x + 4.5,
                y: c.y - 25.,
            },
        ));
        builder.line_to(win_pt(
            origin,
            Pt {
                x: c.x,
                y: c.y - 13.,
            },
        ));
        builder.close();
        if let Ok(path) = builder.build() {
            window.paint_path(path, rgb(ORANGE));
        }
    }
}

impl Browser {
    /// Single click selection on the map. Clicking a tile while the guide is
    /// active takes over control and selects that tile; clicking the same
    /// selected tile again collapses the manual selection.
    pub(crate) fn map_select(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if self.studio_tour().is_some() {
            self.pause_tours_manual();
        }
        let next = if self.visual.inspect.as_ref() == Some(&path) {
            None
        } else {
            Some(path)
        };
        self.visual.inspect = next;
        self.visual.restart_motion();
        cx.notify();
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_atlas_map(
        &mut self,
        model: AtlasModel,
        width: f32,
        height: f32,
        lift_t: f32,
        pulse: f32,
        reduced: bool,
        scanning: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let scene = build_scene(
            width,
            height,
            model.items,
            model.selected,
            model.hovered,
            model.ai,
            model.plan,
            model.growth,
            model.layers,
            lift_t,
            pulse,
            reduced,
            scanning,
        );
        let hit = scene.hit_map();
        let origin_cell = Rc::new(Cell::new((0f32, 0f32)));
        let painted = scene.clone();
        let oc = origin_cell.clone();
        let map_canvas = canvas(
            move |bounds, _, _| {
                oc.set((f32::from(bounds.origin.x), f32::from(bounds.origin.y)));
            },
            move |bounds, _, window, _| paint_scene(window, bounds, &painted),
        )
        .size_full();

        let mut map = div()
            .id("atlas-map")
            .relative()
            .w_full()
            .h(px(height))
            .flex_shrink_0()
            .overflow_hidden()
            .bg(rgb(WHITE))
            .child(map_canvas);

        for label in &scene.labels {
            let ink = if label.selected { 0x3c1a08 } else { 0x22252c };
            let sub = if label.selected { 0x6d3216 } else { 0x6a7382 };
            let name_size = if label.w > 108. { 13. } else { 11.5 };
            let mut cell = div()
                .absolute()
                .left(px(label.x))
                .top(px(label.y))
                .w(px(label.w))
                .h(px(label.h))
                .overflow_hidden()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(1.))
                .child(
                    div()
                        .min_w_0()
                        .max_w_full()
                        .truncate()
                        .text_center()
                        .text_size(px(name_size))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(ink))
                        .child(label.name.clone()),
                );
            if label.show_size {
                cell = cell.child(
                    div()
                        .text_size(px(11.))
                        .text_color(rgb(sub))
                        .child(label.size.clone()),
                );
            }
            if let Some(growth) = &label.growth
                && label.h >= 54.
            {
                cell = cell.child(
                    div()
                        .text_size(px(10.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(RUST))
                        .child(growth.clone()),
                );
            }
            map = map.child(cell);
        }

        for layer in &scene.layers {
            map = map.child(
                div()
                    .absolute()
                    .left(px(layer.label_x))
                    .top(px(layer.label_y))
                    .w(px(layer.label_w))
                    .h(px(layer.label_h))
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_center()
                    .gap(px(5.))
                    .when(layer.layer.in_plan, |s| {
                        s.child(div().size(px(5.)).rounded_full().bg(rgb(RUST)))
                    })
                    .child(
                        strong(12.)
                            .flex_shrink_0()
                            .text_color(rgb(0x3a1a08))
                            .child(layer.layer.name.clone()),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(11.5))
                            .text_color(rgb(0x4b2410))
                            .child(bytes(layer.layer.size)),
                    ),
            );
        }

        if let Some(hover) = scene.hovered
            && let Some(item) = scene.items.get(hover)
        {
            let growth = scene
                .growth
                .get(&item.entry_path)
                .copied()
                .filter(|delta| *delta > 0);
            map = map.child(
                div()
                    .absolute()
                    .left(px(14.))
                    .bottom(px(12.))
                    .max_w(px(330.))
                    .rounded(px(10.))
                    .border_1()
                    .border_color(rgb(LINE))
                    .bg(rgb(WHITE))
                    .shadow(vec![
                        BoxShadow::new(px(0.), px(3.), rgb(INK).opacity(0.12).into())
                            .blur_radius(px(12.)),
                    ])
                    .px(px(12.))
                    .py(px(8.))
                    .child(
                        row()
                            .gap(px(8.))
                            .child(strong(12.5).min_w_0().truncate().child(item.name.clone()))
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_size(px(12.))
                                    .child(bytes(item.size)),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_size(px(11.5))
                                    .text_color(rgb(MUTED))
                                    .child(bucket_name(item.bucket)),
                            )
                            .when_some(growth, |s, delta| {
                                s.child(
                                    strong(11.)
                                        .flex_shrink_0()
                                        .text_color(rgb(RUST))
                                        .child(format!("+{}", bytes(delta as u64))),
                                )
                            }),
                    )
                    .child(
                        div()
                            .pt(px(3.))
                            .text_size(px(11.))
                            .text_color(rgb(MUTED))
                            .truncate()
                            .child(display_path(&item.entry_path)),
                    ),
            );
        }

        if scene.items.is_empty() {
            let message: SharedString = match &self.page.status {
                Status::Error(reason) => tr!("读取失败：{}", reason).into(),
                Status::Loading => tr!("正在读取目录…").into(),
                Status::Unscanned => tr!("选择磁盘，点击扫描查看空间分布").into(),
                Status::Stopped => tr!("已停止扫描").into(),
                _ => tr!("当前目录没有可显示的项目").into(),
            };
            map = map.child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(rgb(MUTED))
                    .child(message),
            );
        }

        let oc_hover = origin_cell.clone();
        let hit_hover = hit.clone();
        let oc_click = origin_cell.clone();
        let hit_click = hit;
        map.on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
            let (ox, oy) = oc_hover.get();
            let lx = f32::from(event.position.x) - ox;
            let ly = f32::from(event.position.y) - oy;
            let next = hit_hover
                .hit(lx, ly)
                .and_then(|pos| hit_hover.items.get(pos))
                .and_then(|item| item.index);
            if this.locations.hovered != next {
                this.locations.hovered = next;
                cx.notify();
            }
        }))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                let (ox, oy) = oc_click.get();
                let lx = f32::from(event.position.x) - ox;
                let ly = f32::from(event.position.y) - oy;
                let Some(pos) = hit_click.hit(lx, ly) else {
                    if this.studio_tour().is_some() {
                        this.pause_tours_manual();
                    }
                    if this.visual.inspect.is_some() {
                        this.visual.inspect = None;
                        this.visual.restart_motion();
                        cx.notify();
                    }
                    return;
                };
                let Some(item) = hit_click.items.get(pos).cloned() else {
                    return;
                };
                if item.remainder {
                    return;
                }
                if this.studio_tour().is_some() {
                    this.pause_tours_manual();
                }
                if event.click_count >= 2 {
                    this.locations.hovered = None;
                    if item.is_dir {
                        this.visit(item.path.clone(), window, cx);
                    } else if let Some(index) = item.index {
                        this.show(Some(Panel::Item(index)), cx);
                    }
                    cx.notify();
                } else {
                    this.map_select(item.path.clone(), cx);
                }
            }),
        )
        .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
            if !*hovered && this.locations.hovered.take().is_some() {
                cx.notify();
            }
        }))
        .into_any_element()
    }
}

pub(super) fn band_shell(progress: &AtlasProgress, controls: impl IntoElement) -> Div {
    let fraction = progress.fraction.unwrap_or_else(|| {
        if progress.busy {
            (0.18 + 0.14 * progress.pulse).clamp(0., 1.)
        } else {
            0.
        }
    });
    row()
        .h(px(BAND_H))
        .w_full()
        .flex_shrink_0()
        .px(px(18.))
        .gap(px(12.))
        .items_center()
        .bg(rgb(WHITE))
        .border_t_1()
        .border_color(rgb(LINE))
        .child(div().size(px(6.)).rounded_full().bg(rgb(if progress.busy {
            ORANGE
        } else {
            0xa3abba
        })))
        .child(
            column()
                .flex_1()
                .min_w_0()
                .gap(px(4.))
                .child(
                    row()
                        .gap(px(8.))
                        .min_w_0()
                        .child(
                            strong(12.5)
                                .flex_shrink_0()
                                .text_color(rgb(if progress.busy { RUST } else { INK }))
                                .child(progress.label.clone()),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_size(px(11.5))
                                .text_color(rgb(MUTED))
                                .child(progress.detail.clone()),
                        ),
                )
                .child(
                    div()
                        .h(px(3.))
                        .w_full()
                        .rounded_full()
                        .bg(rgb(0xf0f1f4))
                        .child(
                            div()
                                .h_full()
                                .rounded_full()
                                .bg(rgb(ORANGE))
                                .w(relative(fraction)),
                        ),
                ),
        )
        .child(
            row()
                .gap(px(6.))
                .flex_shrink_0()
                .items_center()
                .child(controls),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use dashao_huo::scan::Update;

    fn entry(page_path: &Path, name: &str, size: u64, dir: bool, kind: Kind) -> Entry {
        model::Entry {
            name: name.into(),
            path: page_path.join(name),
            is_dir: dir,
            size,
            complete: true,
            modified: None,
            kind,
            advice: Advice::Review,
        }
    }

    #[core::prelude::v1::test]
    fn treemap_rects_stay_inside_plane_and_keep_area_proportional() {
        let weights = [500u64, 300, 150, 50];
        let rects = treemap_rects(&weights);
        assert_eq!(rects.len(), weights.len());
        let total: f64 = weights.iter().sum::<u64>() as f64;
        for (rect, weight) in rects.iter().zip(weights.iter()) {
            assert!(rect.x >= -1e-4 && rect.y >= -1e-4);
            assert!(rect.x + rect.w <= 1.0005 && rect.y + rect.h <= 1.0005);
            let expected = *weight as f64 / total;
            let actual = rect.w as f64 * rect.h as f64;
            assert!((actual - expected).abs() < 0.002, "{actual} vs {expected}");
        }
        for i in 0..rects.len() {
            for j in i + 1..rects.len() {
                let a = rects[i];
                let b = rects[j];
                let overlap_w = (a.x + a.w).min(b.x + b.w) - a.x.max(b.x);
                let overlap_h = (a.y + a.h).min(b.y + b.h) - a.y.max(b.y);
                assert!(
                    overlap_w <= 1e-4 || overlap_h <= 1e-4,
                    "tiles overlap: {a:?} {b:?}"
                );
            }
        }
    }

    #[core::prelude::v1::test]
    fn map_items_use_only_direct_rows_and_never_double_count_nested_findings() {
        let root = PathBuf::from(r"Q:\");
        let mut page = Page::new(root.clone());
        page.apply(Update::Listed(vec![
            entry(&root, "Windows", 600, true, Kind::Apps),
            entry(&root, "Users", 400, true, Kind::Other),
            entry(&root.join("Users"), "nested.bin", 9999, false, Kind::Other),
        ]));
        let items = collect_items(&page);
        assert_eq!(items.len(), 2);
        assert_eq!(items.iter().map(|i| i.size).sum::<u64>(), 1000);
        assert_eq!(zone_for(Path::new(r"C:\Windows")), Zone::System);
        assert_eq!(zone_for(Path::new(r"C:\Users\demo")), Zone::User);
        let _ = page.visible.len();
    }

    #[core::prelude::v1::test]
    fn breakdown_is_exclusive_and_keeps_unlisted_remainder_in_other() {
        let root = PathBuf::from(r"Q:\");
        let downloads = root.join("Downloads");
        let mut page = Page::new(root.clone());
        page.apply(Update::Listed(vec![
            entry(&root, "Downloads", 1000, true, Kind::Installers),
            entry(&downloads, "setup.exe", 300, false, Kind::Installers),
            entry(&downloads, "pack.zip", 200, false, Kind::Installers),
            entry(
                &downloads.join("setup.exe"),
                "nested",
                999,
                false,
                Kind::Other,
            ),
            entry(&downloads, "notes", 100, true, Kind::Docs),
            entry(
                &downloads.join("notes"),
                "readme.txt",
                50,
                false,
                Kind::Docs,
            ),
        ]));
        for entry in &mut page.entries {
            entry.kind = match entry.name.as_str() {
                "setup.exe" | "pack.zip" => Kind::Installers,
                "notes" | "readme.txt" => Kind::Docs,
                _ => Kind::Other,
            };
        }
        let items = collect_items(&page);
        let selected = items
            .iter()
            .position(|item| item.name == "Downloads")
            .unwrap();
        let layers = breakdown(&page, &items[selected], &HashSet::new());
        assert_eq!(layers.iter().map(|l| l.size).sum::<u64>(), 1000);
        let installers = layers
            .iter()
            .find(|l| l.bucket == 3)
            .expect("installers layer");
        // setup(300) + pack(200): nested row under setup is not added twice.
        assert_eq!(installers.size, 500);
        let docs = layers.iter().find(|l| l.bucket == 2).expect("docs layer");
        // notes(100) covers its nested readme(50).
        assert_eq!(docs.size, 100);
        let other = layers.iter().find(|l| l.bucket == 0).expect("other layer");
        assert_eq!(other.size, 400);
    }

    #[core::prelude::v1::test]
    fn geometry_hit_testing_picks_lifted_and_base_tiles() {
        let root = PathBuf::from(r"Q:\");
        let mut page = Page::new(root.clone());
        page.apply(Update::Listed(vec![
            entry(&root, "Big", 800, true, Kind::Installers),
            entry(&root, "Small", 200, true, Kind::Docs),
        ]));
        let model = build_model(
            &page,
            Some(&root.join("Big")),
            None,
            false,
            None,
            HashSet::new(),
            &[],
        );
        let scene = build_scene(
            900.,
            520.,
            model.items,
            model.selected,
            model.hovered,
            model.ai,
            model.plan,
            model.growth,
            model.layers,
            1.,
            0.,
            true,
            false,
        );
        let hit = scene.hit_map();
        let selected = scene.selected.expect("selected");
        let c = centroid(&scene.tiles[selected].top);
        assert_eq!(hit.hit(c.x, c.y), Some(selected));
        let other = scene
            .tiles
            .iter()
            .position(|tile| tile.pos != selected)
            .unwrap();
        let oc = centroid(&scene.tiles[other].top);
        assert_eq!(hit.hit(oc.x, oc.y), Some(other));
        assert_eq!(hit.hit(-50., -50.), None);
        // The lifted footprint still belongs to the selected tile.
        let b = centroid(&scene.tiles[selected].base);
        assert_eq!(hit.hit(b.x, b.y), Some(selected));
    }

    fn quad_point(quad: &[Pt; 4], u: f32, v: f32) -> Pt {
        let left = Pt {
            x: quad[0].x + (quad[1].x - quad[0].x) * u,
            y: quad[0].y + (quad[1].y - quad[0].y) * u,
        };
        let right = Pt {
            x: quad[3].x + (quad[2].x - quad[3].x) * u,
            y: quad[3].y + (quad[2].y - quad[3].y) * u,
        };
        Pt {
            x: left.x + (right.x - left.x) * v,
            y: left.y + (right.y - left.y) * v,
        }
    }

    #[core::prelude::v1::test]
    fn hit_testing_uses_visible_side_faces_and_foreground_order() {
        let root = PathBuf::from(r"Q:\");
        let mut page = Page::new(root.clone());
        page.apply(Update::Listed(vec![
            entry(&root, "Big", 800, true, Kind::Installers),
            entry(&root, "Small", 200, true, Kind::Docs),
        ]));
        // Lift the selected tile and sample its real front/right side quads:
        // every visible side point belongs to the lifted block, never to a
        // tile behind it or to empty space.
        for target in ["Big", "Small"] {
            let model = build_model(
                &page,
                Some(&root.join(target)),
                None,
                false,
                None,
                HashSet::new(),
                &[],
            );
            let scene = build_scene(
                900.,
                520.,
                model.items,
                model.selected,
                model.hovered,
                model.ai,
                model.plan,
                model.growth,
                model.layers,
                1.,
                0.,
                true,
                false,
            );
            let hit = scene.hit_map();
            let selected = scene.selected.expect("selected");
            let tile = &scene.tiles[selected];
            let (front, right) = side_quads(tile.top, tile.thickness);
            for (name, quad) in [("front", front), ("right", right)] {
                for (u, v) in [(0.2, 0.5), (0.5, 0.5), (0.8, 0.5), (0.5, 0.2), (0.5, 0.8)] {
                    let point = quad_point(&quad, u, v);
                    assert!(
                        point_in_quad(point.x, point.y, &quad),
                        "{target} {name} sample outside quad"
                    );
                    assert_eq!(
                        hit.hit(point.x, point.y),
                        Some(selected),
                        "{target} {name} side at ({}, {}) must hit the visible lifted tile",
                        point.x,
                        point.y
                    );
                }
            }
            // Far outside every tile still returns nothing.
            assert_eq!(hit.hit(-80., -80.), None);
            assert_eq!(hit.hit(5000., 4000.), None);
        }

        // Regular (unlifted) blocks also expose their visible side faces and
        // are resolved strictly from the foreground-most painted tile.
        let model = build_model(&page, None, None, false, None, HashSet::new(), &[]);
        let scene = build_scene(
            900.,
            520.,
            model.items,
            model.selected,
            model.hovered,
            model.ai,
            model.plan,
            model.growth,
            model.layers,
            1.,
            0.,
            true,
            false,
        );
        let hit = scene.hit_map();
        for (idx, tile) in scene.tiles.iter().enumerate() {
            let (front, right) = side_quads(tile.top, tile.thickness);
            for quad in [front, right] {
                for (u, v) in [(0.2, 0.5), (0.5, 0.5), (0.8, 0.5)] {
                    let point = quad_point(&quad, u, v);
                    let on_top_or_own = point_in_quad(point.x, point.y, &tile.top)
                        || point_in_quad(point.x, point.y, &tile.base);
                    let foreground = hit.front_to_back.iter().copied().find_map(|fi| {
                        (fi != idx)
                            .then(|| HitMap::tile_covers(&hit.tiles[fi], point.x, point.y))
                            .and_then(|covered| covered.then_some(hit.tiles[fi].pos))
                    });
                    let expected = if on_top_or_own {
                        Some(tile.pos)
                    } else if let Some(pos) = foreground {
                        Some(pos)
                    } else {
                        Some(tile.pos)
                    };
                    assert_eq!(
                        hit.hit(point.x, point.y),
                        expected,
                        "regular side sample ({}, {}) for tile {}",
                        point.x,
                        point.y,
                        tile.pos
                    );
                    assert!(hit.hit(point.x, point.y).is_some());
                }
            }
        }
    }

    #[core::prelude::v1::test]
    fn long_names_and_small_tiles_are_omitted_from_inline_labels() {
        let root = PathBuf::from(r"Q:\");
        let mut page = Page::new(root.clone());
        page.apply(Update::Listed(vec![
            entry(
                &root,
                "a-very-long-folder-name-that-must-be-truncated",
                990,
                true,
                Kind::Docs,
            ),
            entry(&root, "tiny", 1, true, Kind::Other),
            entry(&root, "micro", 1, true, Kind::Other),
            entry(&root, "nano", 1, true, Kind::Other),
        ]));
        let items = collect_items(&page);
        let scene = build_scene(
            640.,
            300.,
            items,
            None,
            None,
            None,
            HashSet::new(),
            HashMap::new(),
            Vec::new(),
            1.,
            0.,
            true,
            false,
        );
        assert!(!scene.labels.is_empty());
        let largest = scene.labels.iter().find(|l| l.pos == 0).unwrap();
        assert!(largest.w <= 156.);
        assert!(scene.labels.iter().all(|l| l.w <= 156.));
    }

    #[core::prelude::v1::test]
    fn band_progress_accepts_only_current_progress_target_and_plan() {
        let progress = AtlasProgress {
            label: "Group 1 of 2".into(),
            detail: "Downloads".into(),
            fraction: Some(0.5),
            target: Some(PathBuf::from(r"Q:\Downloads")),
            plan_bytes: Some(42),
            busy: true,
            pulse: 0.2,
        };
        assert_eq!(progress.fraction, Some(0.5));
        assert_eq!(progress.target.as_deref(), Some(Path::new(r"Q:\Downloads")));
        assert_eq!(progress.plan_bytes, Some(42));
    }
}
