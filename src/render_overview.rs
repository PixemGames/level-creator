//! Far-zoom previews share the cell renderer with normal world view. A
//! uniform grid can be sampled exactly as one nearest-filtered texel per cell.
//! Icons, labels, backgrounds, depth tint and selection remain live.
use super::{
    Scene, values,
    world_layers::{CellMask, visible_cell_range},
};
use eframe::egui::{self, Color32, ColorImage, Painter, Pos2, Rect, TextureHandle};
use ldtk_core::{LevelKey, LevelRevision, WorldLayer};
use serde_json::Value;
use std::{
    cell::RefCell,
    collections::HashMap,
    hash::{DefaultHasher, Hash, Hasher},
};

// Separate from the atlas budget. Cap both GPU texture count and total area.
const MAX_ENTRIES: usize = 2048;
const MAX_CELLS: usize = 4 * 1024 * 1024;
const MAX_SIDE: usize = 1024;

#[derive(Hash, Eq, PartialEq)]
enum Palette {
    Tileset(i64),
    IntGrid(i64),
}

/// Shared definitions can cover hundreds of levels. Only reuse their colour
/// fingerprints for this draw pass, so edits take effect on the next pass.
#[derive(Default)]
pub(super) struct PaletteHashes(RefCell<HashMap<Palette, u64>>);

impl PaletteHashes {
    fn get(&self, key: Palette, colors: &Value) -> u64 {
        *self.0.borrow_mut().entry(key).or_insert_with(|| {
            let mut hasher = DefaultHasher::new();
            colors.hash(&mut hasher);
            hasher.finish()
        })
    }
}

#[derive(Default)]
pub(super) struct Cache {
    entries: HashMap<String, Entry>,
    cells: usize,
    full_frame: Option<u64>,
}

struct Entry {
    revision: LevelRevision,
    style: u64,
    used: u64,
    texture: TextureHandle,
    size: [usize; 2],
    occupied: CellMask,
    count: usize,
}

pub(super) struct Raster {
    image: ColorImage,
    occupied: CellMask,
    overflow: bool,
}

impl Raster {
    pub(super) fn size(&self) -> [usize; 2] {
        self.image.size
    }

    pub(super) fn paint(&mut self, x: i32, y: i32, color: Color32) {
        let [w, h] = self.image.size;
        let (x, y) = (x as usize, y as usize);
        if x >= w || y >= h {
            // LDtk can place tiles outside a level. Never crop such layers.
            self.overflow = true;
            return;
        }
        self.image[(x, y)] = color;
        self.occupied.insert(x + y * w);
    }
}

impl Cache {
    fn discard(&mut self, iid: &str) {
        if let Some(old) = self.entries.remove(iid) {
            self.cells -= old.size[0] * old.size[1];
        }
    }

    pub(super) fn draw(
        &mut self,
        scene: &mut Scene<'_, '_>,
        painter: &Painter,
        key: LevelKey,
        level: &Value,
        origin: [f32; 2],
        overview: Option<&[WorldLayer]>,
    ) -> Option<usize> {
        let revision = scene.project.level_revision(key)?;
        let iid = level["iid"].as_str()?;
        let mut style = DefaultHasher::new();
        let mut grid = None;
        for layer in values(&level["layerInstances"]) {
            if layer["__type"] == "Entities" {
                continue;
            }
            let uid = layer["layerDefUid"].as_i64()?;
            let def = scene.project.layer_def(uid)?;
            if def["renderInWorldView"] == false {
                continue;
            }
            let step = usize::try_from(layer["__gridSize"].as_u64()?).ok()?;
            if step == 0
                || step as f32 * scene.view.zoom > 6.
                || grid.replace(step).is_some_and(|previous| previous != step)
                || ["__pxTotalOffsetX", "__pxTotalOffsetY"]
                    .iter()
                    .any(|field| layer[*field].as_f64().unwrap_or_default() != 0.)
            {
                return None;
            }
            uid.hash(&mut style);
            if let Some(id) = layer["__tilesetDefUid"].as_i64() {
                let atlas = scene.project.tileset(id)?;
                // Never keep an incomplete preview while atlases are loading.
                // A new texture ID also handles external file reloads.
                scene.texture(atlas)?.id().hash(&mut style);
                atlas["tileGridSize"].hash(&mut style);
                scene
                    .scene_index
                    .palettes
                    .get(
                        Palette::Tileset(id),
                        &atlas["cachedPixelData"]["averageColors"],
                    )
                    .hash(&mut style);
            } else {
                scene
                    .scene_index
                    .palettes
                    .get(Palette::IntGrid(uid), &def["intGridValues"])
                    .hash(&mut style);
            }
        }
        let grid = grid?;
        let dimension = |field: &str| {
            let px = usize::try_from(level[field].as_u64()?).ok()?;
            let size = px / grid;
            (px.is_multiple_of(grid) && (1..=MAX_SIDE).contains(&size)).then_some(size)
        };
        let size = [dimension("pxWid")?, dimension("pxHei")?];
        let style = style.finish();
        let frame = scene.ctx.cumulative_frame_nr();
        let cached = self
            .entries
            .get(iid)
            .is_some_and(|e| e.revision == revision && e.style == style && e.size == size);
        if !cached {
            let cells = size[0] * size[1];
            self.discard(iid);
            while self.cells + cells > MAX_CELLS || self.entries.len() >= MAX_ENTRIES {
                // When the visible world exceeds the budget, keep textures
                // already drawn this frame and render the excess directly.
                if self.full_frame == Some(frame) {
                    return None;
                }
                let (oldest, entry) = self.entries.iter().min_by_key(|(_, e)| e.used)?;
                if entry.used == frame {
                    self.full_frame = Some(frame);
                    return None;
                }
                let oldest = oldest.clone();
                self.discard(&oldest);
            }
            let mut raster = Raster {
                image: ColorImage::filled(size, Color32::TRANSPARENT),
                occupied: CellMask::new(cells),
                overflow: false,
            };
            let count =
                scene.world_cells(painter, level, [0.; 2], None, overview, Some(&mut raster));
            if raster.overflow {
                return None;
            }
            self.cells += cells;
            let texture = scene.ctx.load_texture(
                format!("world-{iid}"),
                raster.image,
                egui::TextureOptions::NEAREST,
            );
            self.entries.insert(
                iid.to_owned(),
                Entry {
                    revision,
                    style,
                    used: frame,
                    texture,
                    size,
                    occupied: raster.occupied,
                    count,
                },
            );
        }
        let entry = self.entries.get_mut(iid)?;
        entry.used = frame;
        let [w, h] = size;
        let grid = grid as f32;
        let rect = scene.screen([
            origin[0],
            origin[1],
            origin[0] + w as f32 * grid,
            origin[1] + h as f32 * grid,
        ]);
        let clip = painter.clip_rect();
        if !clip.intersects(rect) {
            return Some(0);
        }
        painter.image(
            entry.texture.id(),
            rect,
            Rect::from_min_max(Pos2::ZERO, egui::pos2(1., 1.)),
            Color32::WHITE,
        );
        if clip.contains_rect(rect) {
            return Some(entry.count);
        }
        // The status bar counts visible cells, including partial edge cells.
        let visible = |axis: usize| {
            let cells = visible_cell_range(
                0..size[axis] as i64,
                grid,
                |offset| rect.min[axis] + offset * scene.view.zoom,
                clip.min[axis],
                clip.max[axis],
            );
            cells.start as usize..cells.end as usize
        };
        let cols = visible(0);
        Some(
            visible(1)
                .map(|y| entry.occupied.count(y * w + cols.start..y * w + cols.end))
                .sum(),
        )
    }
}
