use super::{Scene, Transform, number, pair, text, tile_anchor, tile_groups, values};
use eframe::egui::{self, Color32, Painter, Pos2, Rect, vec2};
use serde_json::Value;
use std::{collections::HashSet, ops::Range};

pub(super) fn visible_cell_range(
    cells: Range<i64>,
    grid: f32,
    project: impl Fn(f32) -> f32,
    min: f32,
    max: f32,
) -> Range<i64> {
    let cell_start = |index: i64| index as f32 * grid;
    let first = |predicate: &dyn Fn(i64) -> bool| {
        let (mut lo, mut hi) = (cells.start, cells.end);
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            if predicate(mid) {
                hi = mid;
            } else {
                lo = mid + 1;
            }
        }
        lo
    };
    // Rect::intersects includes cells that touch the viewport boundary.
    first(&|i| project(cell_start(i) + grid) >= min)..first(&|i| project(cell_start(i)) > max)
}

#[derive(Default)]
struct WorldCells {
    visible: Option<VisibleWorldCells>,
    other: HashSet<(i32, i32, i32)>,
}

struct VisibleWorldCells {
    grid: i32,
    columns: Range<i64>,
    rows: Range<i64>,
    bits: CellMask,
}

/// Row-major coverage shared by the live renderer and cached world previews.
pub(super) struct CellMask(Vec<u64>);

impl CellMask {
    pub(super) fn new(len: usize) -> Self {
        Self(vec![0; len.div_ceil(64)])
    }

    fn contains(&self, index: usize) -> bool {
        self.0[index / 64] & (1 << (index % 64)) != 0
    }

    pub(super) fn insert(&mut self, index: usize) -> bool {
        let word = &mut self.0[index / 64];
        let bit = 1 << (index % 64);
        let added = *word & bit == 0;
        *word |= bit;
        added
    }

    pub(super) fn count(&self, range: Range<usize>) -> usize {
        if range.is_empty() {
            return 0;
        }
        let first = range.start / 64;
        let last = (range.end - 1) / 64;
        let head = u64::MAX << (range.start % 64);
        let tail = u64::MAX >> (63 - (range.end - 1) % 64);
        if first == last {
            return (self.0[first] & head & tail).count_ones() as usize;
        }
        let inside = self.0[first + 1..last]
            .iter()
            .map(|w| w.count_ones())
            .sum::<u32>();
        (inside + (self.0[first] & head).count_ones() + (self.0[last] & tail).count_ones()) as usize
    }
}

impl VisibleWorldCells {
    fn slot(&self, (grid, x, y): (i32, i32, i32)) -> Option<usize> {
        let (x, y) = (i64::from(x), i64::from(y));
        if grid != self.grid || !self.columns.contains(&x) || !self.rows.contains(&y) {
            return None;
        }
        let width = self.columns.end - self.columns.start;
        Some(((y - self.rows.start) * width + (x - self.columns.start)) as usize)
    }
}

impl WorldCells {
    fn track_visible(&mut self, grid: i32, columns: Range<i64>, rows: Range<i64>) {
        if self.visible.is_some() || columns.is_empty() || rows.is_empty() {
            return;
        }
        let area = (columns.end - columns.start).saturating_mul(rows.end - rows.start);
        if !(1..=1_048_576).contains(&area) {
            return;
        }
        let mut visible = VisibleWorldCells {
            grid,
            columns,
            rows,
            bits: CellMask::new(area as usize),
        };
        // Textured layers or neighbor edges may already cover cells inside this region.
        self.other.retain(|&cell| {
            let Some(index) = visible.slot(cell) else {
                return true;
            };
            visible.bits.insert(index);
            false
        });
        self.visible = Some(visible);
    }

    fn contains(&self, cell: (i32, i32, i32)) -> bool {
        if let Some(visible) = &self.visible
            && let Some(index) = visible.slot(cell)
        {
            return visible.bits.contains(index);
        }
        self.other.contains(&cell)
    }

    fn insert(&mut self, cell: (i32, i32, i32)) -> bool {
        if let Some(visible) = &mut self.visible
            && let Some(index) = visible.slot(cell)
        {
            return visible.bits.insert(index);
        }
        self.other.insert(cell)
    }
}

// Both paths use the same coverage, clipping and colour rules. Only the
// source of tile data differs when rendering an indexed external level.
enum TileRef<'a> {
    Json(&'a Value),
    Indexed(&'a ldtk_core::WorldTile),
}

impl TileRef<'_> {
    fn anchor(&self) -> [f32; 2] {
        match self {
            Self::Json(tile) => pair(tile_anchor(tile), [0.; 2]),
            Self::Indexed(tile) => tile.px.map(|v| v as f32),
        }
    }
    fn source(&self) -> [i32; 2] {
        match self {
            Self::Json(tile) => pair(&tile["src"], [0.; 2]).map(|v| v as i32),
            Self::Indexed(tile) => tile.src,
        }
    }
    fn id(&self) -> usize {
        match self {
            Self::Json(tile) => tile["t"].as_u64().unwrap_or(u64::MAX) as usize,
            Self::Indexed(tile) => usize::try_from(tile.id).unwrap_or(usize::MAX),
        }
    }
}

impl Scene<'_, '_> {
    pub(super) fn world_layers(
        &mut self,
        painter: &Painter,
        key: ldtk_core::LevelKey,
        level: &Value,
        origin: [f32; 2],
        edge_region: Option<Rect>,
    ) -> usize {
        let overview = if edge_region.is_some() {
            None
        } else {
            self.project.world_layers(key)
        };
        let cached = if self.options.world
            && self.view.zoom <= 0.25
            && let Some(groups) = self.options.tile_groups
        {
            groups
                .overview
                .borrow_mut()
                .draw(self, painter, key, level, origin, overview)
        } else {
            None
        };
        let count = cached.unwrap_or_else(|| {
            self.world_cells(painter, level, origin, edge_region, overview, None)
        });
        self.world_level_icon(painter, level, origin);
        count
    }

    pub(super) fn world_cells(
        &mut self,
        painter: &Painter,
        level: &Value,
        origin: [f32; 2],
        edge_region: Option<Rect>,
        overview: Option<&[ldtk_core::WorldLayer]>,
        mut raster: Option<&mut super::overview::Raster>,
    ) -> usize {
        let mut done = WorldCells::default();
        let (clip, screen_center, center, zoom) = if raster.is_some() {
            (Rect::EVERYTHING, [0.; 2], [0.; 2], 1.)
        } else {
            (
                painter.clip_rect(),
                (Pos2::from(self.projection_origin) + self.canvas.size() * 0.5).into(),
                self.view.center,
                self.view.zoom,
            )
        };
        if let Some(region) = edge_region {
            for layer in values(&level["layerInstances"]) {
                let Some(atlas) = layer["__tilesetDefUid"]
                    .as_i64()
                    .and_then(|uid| self.project.tileset(uid))
                else {
                    continue;
                };
                if self.texture(atlas).is_none() {
                    continue;
                }
                let grid = number(layer, "__gridSize", 16.).max(1.);
                if layer["__type"] == "Tiles" {
                    let width = number(layer, "__cWid", 0.) as i32;
                    let height = number(layer, "__cHei", 0.) as i32;
                    let x0 = (region.left() / grid).ceil().max(0.) as i32;
                    let y0 = (region.top() / grid).ceil().max(0.) as i32;
                    let x1 = (region.right() / grid).ceil().min(width as f32) as i32;
                    let y1 = (region.bottom() / grid).ceil().min(height as f32) as i32;
                    for y in y0..y1 {
                        for x in x0..x1 {
                            done.insert((grid as i32, x, y));
                        }
                    }
                }
                let groups = tile_groups::visible_chunks(
                    self.options.tile_groups,
                    values(&layer["autoLayerTiles"]),
                    |bounds| region.intersects(bounds),
                );
                for tile in groups.flatten() {
                    let px = pair(tile_anchor(tile), [0.; 2]);
                    if px[0] >= region.left()
                        && px[0] < region.right()
                        && px[1] >= region.top()
                        && px[1] < region.bottom()
                    {
                        done.insert((grid as i32, (px[0] / grid) as i32, (px[1] / grid) as i32));
                    }
                }
            }
        }
        let mut count = 0;
        for (index, layer) in values(&level["layerInstances"]).iter().enumerate() {
            let indexed = overview.and_then(|layers| layers.get(index));
            let uid = layer["layerDefUid"].as_i64().unwrap_or(-1);
            let def = self.project.layer_def(uid).unwrap_or(&Value::Null);
            if layer["__type"] == "Entities" || def["renderInWorldView"] == false {
                continue;
            }
            let grid = number(layer, "__gridSize", 16.).max(1.);
            let transform = Transform { origin, scale: 1. }.offset([
                number(layer, "__pxTotalOffsetX", 0.),
                number(layer, "__pxTotalOffsetY", 0.),
            ]);
            let project_axis = |axis: usize, point: f32| {
                let world = transform.origin[axis] + point * transform.scale;
                screen_center[axis] + (world - center[axis]) * zoom
            };
            if layer["__type"] == "IntGrid" && layer["__tilesetDefUid"].is_null() {
                let width = number(layer, "__cWid", 0.) as usize;
                if width == 0 {
                    continue;
                }
                let cells = values(&layer["intGridCsv"]);
                let len = indexed.map_or(cells.len(), |l| l.cells.len());
                let columns = visible_cell_range(
                    0..width.min(len) as i64,
                    grid,
                    |x| project_axis(0, x),
                    clip.left(),
                    clip.right(),
                );
                let rows = visible_cell_range(
                    0..len.div_ceil(width) as i64,
                    grid,
                    |y| project_axis(1, y),
                    clip.top(),
                    clip.bottom(),
                );
                done.track_visible(grid as i32, columns.clone(), rows.clone());
                let visible_cells = rows.flat_map(|y| {
                    let start = y as usize * width;
                    let row_len = width.min(len - start);
                    let py = y as f32 * grid;
                    let top = project_axis(1, py);
                    let bottom = project_axis(1, py + grid);
                    (columns.start..columns.end.min(row_len as i64)).map(move |x| {
                        (
                            x,
                            y,
                            top,
                            bottom,
                            indexed.map_or_else(
                                || cells[start + x as usize].as_i64().unwrap_or(0),
                                |l| i64::from(l.cells[start + x as usize]),
                            ),
                        )
                    })
                });
                let mut color = super::intgrid_cell_colors(def, 1.);
                let shapes = visible_cells.filter_map(|(x, y, top, bottom, value)| {
                    if value == 0 || !done.insert((grid as i32, x as i32, y as i32)) {
                        return None;
                    }
                    if let Some(image) = raster.as_deref_mut() {
                        image.paint(x as i32, y as i32, color(value));
                        count += 1;
                        return None;
                    }
                    let px = x as f32 * grid;
                    let dst = Rect::from_min_max(
                        egui::pos2(project_axis(0, px), top),
                        egui::pos2(project_axis(0, px + grid), bottom),
                    );
                    count += 1;
                    Some(egui::Shape::rect_filled(dst, 0., color(value)))
                });
                // A transparent painter must still consume the iterator for coverage.
                if painter.opacity() == 0. || !painter.is_visible() {
                    for shape in shapes {
                        painter.add(shape);
                    }
                } else {
                    painter.extend(shapes);
                }
                continue;
            }
            let Some(atlas) = layer["__tilesetDefUid"]
                .as_i64()
                .and_then(|uid| self.project.tileset(uid))
            else {
                continue;
            };
            let colors = text(&atlas["cachedPixelData"], "averageColors", "");
            if self.texture(atlas).is_none() {
                continue;
            }
            let atlas_path = atlas["relPath"]
                .as_str()
                .map(|p| super::asset_path(self.project, p))
                .unwrap_or_else(|| std::path::PathBuf::from("@ldtk/embedded-atlas"));
            let atlas_grid = number(atlas, "tileGridSize", 16.) as i32;
            let manual_tiles = layer["__type"] == "Tiles";
            let tiles = if manual_tiles {
                values(&layer["gridTiles"])
            } else {
                values(&layer["autoLayerTiles"])
            };
            let compact = indexed.map(|layer| {
                if manual_tiles {
                    &layer.manual
                } else {
                    &layer.generated
                }
            });
            // Four bounds over the signed cell domain take up to 128 projections.
            let visible =
                (raster.is_none() && compact.map_or(tiles.len(), Vec::len) >= 128).then(|| {
                    // Tile anchors can be negative or outside the nominal layer dimensions.
                    let cell_domain = i64::from(i32::MIN)..i64::from(i32::MAX) + 1;
                    let columns = visible_cell_range(
                        cell_domain.clone(),
                        grid,
                        |x| project_axis(0, x),
                        clip.left(),
                        clip.right(),
                    );
                    let rows = visible_cell_range(
                        cell_domain,
                        grid,
                        |y| project_axis(1, y),
                        clip.top(),
                        clip.bottom(),
                    );
                    (columns, rows)
                });
            let cell = |px: f32| (px / grid) as i32;
            let groups = tile_groups::visible_chunks(
                self.options.tile_groups.filter(|_| visible.is_some()),
                tiles,
                |bounds| {
                    visible.as_ref().is_none_or(|(columns, rows)| {
                        i64::from(cell(bounds.min.x)) < columns.end
                            && i64::from(cell(bounds.max.x)) >= columns.start
                            && i64::from(cell(bounds.min.y)) < rows.end
                            && i64::from(cell(bounds.max.y)) >= rows.start
                    })
                },
            );
            let mut seen = WorldCells::default();
            // A preview has finite storage, but overhanging tiles must still reach
            // Raster::paint so that they trigger the uncached fallback.
            let bounds = raster.as_ref().map(|image| {
                let [w, h] = image.size();
                (0..w as i64, 0..h as i64)
            });
            if let Some((columns, rows)) = visible.as_ref().or(bounds.as_ref()) {
                done.track_visible(grid as i32, columns.clone(), rows.clone());
                if manual_tiles {
                    seen.track_visible(grid as i32, columns.clone(), rows.clone());
                }
            }
            let mut averages = [None; 256];
            let mut emit = |tile: TileRef<'_>| {
                let px = tile.anchor();
                let x = cell(px[0]);
                if visible
                    .as_ref()
                    .is_some_and(|(columns, _)| !columns.contains(&i64::from(x)))
                {
                    return;
                }
                let y = cell(px[1]);
                if visible
                    .as_ref()
                    .is_some_and(|(_, rows)| !rows.contains(&i64::from(y)))
                {
                    return;
                }
                let key = (grid as i32, x, y);
                if manual_tiles && !seen.insert(key) {
                    return;
                }
                if done.contains(key) {
                    return;
                }
                let x = x as f32 * grid;
                let y = y as f32 * grid;
                let dst = Rect::from_min_max(
                    egui::pos2(project_axis(0, x), project_axis(1, y)),
                    egui::pos2(project_axis(0, x + grid), project_axis(1, y + grid)),
                );
                if visible.is_none() && !dst.intersects(clip) {
                    return;
                }
                let color = if colors.is_empty() {
                    self.assets
                        .average_tile_color(&atlas_path, tile.source(), [atlas_grid; 2])
                } else {
                    let id = tile.id();
                    let decode = || super::decode_tile_average(colors, id);
                    if let Some(slot) = averages.get_mut(id) {
                        *slot.get_or_insert_with(decode)
                    } else {
                        decode()
                    }
                };
                let Some(color) = color else {
                    return;
                };
                if color[3] < 153 {
                    return;
                }
                done.insert(key);
                let color = Color32::from_rgb(color[0], color[1], color[2]);
                if let Some(image) = raster.as_deref_mut() {
                    image.paint(key.1, key.2, color);
                } else {
                    painter.rect_filled(dst, 0., color);
                }
                count += 1;
            };
            if let Some(tiles) = compact {
                let tiles = tiles.iter().map(TileRef::Indexed);
                if manual_tiles {
                    tiles.rev().for_each(&mut emit);
                } else {
                    tiles.for_each(&mut emit);
                }
            } else {
                let tiles = groups.flatten().map(TileRef::Json);
                if manual_tiles {
                    tiles.rev().for_each(&mut emit);
                } else {
                    tiles.for_each(&mut emit);
                }
            }
        }
        count
    }

    fn world_level_icon(&mut self, painter: &Painter, level: &Value, origin: [f32; 2]) {
        for fd in values(&self.project.json["defs"]["levelFields"]) {
            if fd["editorDisplayMode"] == "LevelTile" {
                let value = super::fields::field_value(level, fd);
                if let Some(icon) =
                    super::fields::value_icon(&self.scene_index.field_enums, fd, &value)
                    && let Some(atlas) = icon["tilesetUid"]
                        .as_i64()
                        .and_then(|uid| self.project.tileset(uid))
                    && let Some(texture) = self.texture(atlas)
                {
                    let source = Rect::from_min_size(
                        [number(&icon, "x", 0.), number(&icon, "y", 0.)].into(),
                        vec2(number(&icon, "w", 16.), number(&icon, "h", 16.)),
                    );
                    let scale = (number(level, "pxWid", 256.) / source.width())
                        .min(number(level, "pxHei", 256.) / source.height());
                    let dst = self.screen([
                        origin[0],
                        origin[1],
                        origin[0] + source.width() * scale,
                        origin[1] + source.height() * scale,
                    ]);
                    painter.image(
                        texture.id(),
                        dst,
                        Rect::from_min_max(
                            (source.min.to_vec2() / texture.size_vec2()).to_pos2(),
                            (source.max.to_vec2() / texture.size_vec2()).to_pos2(),
                        ),
                        Color32::WHITE,
                    );
                    break;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn clipped_counts_match_individual_cells_across_unaligned_rows() {
        let mut mask = CellMask::new(3 * 67);
        let mut expected = [false; 3 * 67];
        for (i, occupied) in expected.iter_mut().enumerate() {
            if i % 5 != 2 {
                *occupied = true;
                assert!(mask.insert(i));
                assert!(!mask.insert(i));
            }
        }
        for start in 0..=expected.len() {
            for end in start..=expected.len() {
                assert_eq!(
                    mask.count(start..end),
                    expected[start..end].iter().filter(|&&v| v).count()
                );
            }
        }
    }

    #[test]
    fn world_cell_mask_preserves_previous_coverage_and_keeps_other_keys_distinct() {
        let mut cells = WorldCells::default();
        let marked = [(16, 4, 2), (16, 68, 2), (16, -2, 2), (8, 4, 2)];
        for cell in marked {
            assert!(cells.insert(cell));
        }
        cells.track_visible(16, 4..69, 2..4);
        assert!(cells.visible.is_some());
        for cell in marked {
            assert!(cells.contains(cell));
            assert!(!cells.insert(cell));
        }
        assert!(!cells.contains((16, 4, 3)));
        assert!(cells.insert((16, 4, 3)));
        assert!(!cells.insert((16, 4, 3)));
        assert!(!cells.contains((8, 4, 3)));
        assert!(cells.insert((16, 69, 2)));
        assert!(cells.contains((16, 69, 2)));
    }

    #[test]
    fn world_average_cache_is_argb4444() {
        let tileset = json!({"cachedPixelData":{"averageColors":"f1230000"}});
        assert_eq!(
            super::super::cached_tile_average(&tileset, 0),
            Some([17, 34, 51, 255])
        );
        assert_eq!(super::super::cached_tile_average(&tileset, 1), Some([0; 4]));
    }
}
