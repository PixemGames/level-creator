//! Same-depth rooms are an opt-in convention for free-layout projects.
use super::{
    LevelKey, Project, Scene, free_level_bounds, linear_layout_axis, number, pair, tile_anchor,
    values,
};
use serde_json::Value;
use std::collections::HashSet;

pub(crate) fn supports_rooms(project: &Project, key: LevelKey) -> bool {
    linear_layout_axis(project, key).is_none()
        && values(&project.json["defs"]["levelFields"])
            .iter()
            .any(|f| f["identifier"] == "is_room" && f["__type"] == "Bool")
}

// Projects opt in with a Bool level field. Ordinary overlapping levels
// retain their LDtk document order, even when one encloses the other.
pub(super) fn is_room(level: &Value) -> bool {
    values(&level["fieldInstances"])
        .iter()
        .any(|f| f["__identifier"] == "is_room" && f["__type"] == "Bool" && f["__value"] == true)
}

pub(crate) fn embedded_room(parent: &Value, child: &Value) -> bool {
    if !is_room(child)
        || is_room(parent)
        || number(parent, "worldDepth", 0.) != number(child, "worldDepth", 0.)
    {
        return false;
    }
    let [x, y, right, bottom] = free_level_bounds(parent);
    let [a, b, c, d] = free_level_bounds(child);
    a >= x && b >= y && c <= right && d <= bottom
}

// An automatic rule may draw a solid tile even on an empty IntGrid cell.
// A painted, tile-free cell underneath it belongs to the parent passage.
pub(super) fn room_openings(parent: &Value, room: &Value, layer: &Value) -> HashSet<(i64, i64)> {
    let mut holes = HashSet::new();
    let Some(base) = values(&parent["layerInstances"]).iter().find(|l| {
        l["layerDefUid"] == layer["layerDefUid"] && l["__gridSize"] == layer["__gridSize"]
    }) else {
        return holes;
    };
    let grid = layer["__gridSize"].as_i64().unwrap_or_default();
    let width = layer["__cWid"].as_i64().unwrap_or_default();
    let stride = base["__cWid"].as_i64().unwrap_or_default();
    let [dx, dy] = ["worldX", "worldY"]
        .map(|k| i64::from((number(room, k, 0.) - number(parent, k, 0.)) as i32));
    if grid <= 0
        || width <= 0
        || stride <= 0
        || width > i32::MAX as i64
        || stride > i32::MAX as i64
        || dx % grid != 0
        || dy % grid != 0
    {
        return holes;
    }
    let cells = values(&base["intGridCsv"]);
    for (i, v) in values(&layer["intGridCsv"]).iter().enumerate() {
        if *v != 0 {
            continue;
        }
        let (x, y) = (i as i64 % width, i as i64 / width);
        let index = (dy / grid + y) * stride + dx / grid + x;
        if cells.get(index as usize).is_some_and(|v| *v != 0) {
            holes.insert((x, y));
        }
    }
    for tile in values(&base["autoLayerTiles"]) {
        if holes.is_empty() {
            break;
        }
        let [x, y] = pair(tile_anchor(tile), [0.; 2]);
        holes.remove(&(
            ((x as i32 as i64) - dx) / grid,
            ((y as i32 as i64) - dy) / grid,
        ));
    }
    holes
}

impl Scene<'_> {
    pub(super) fn inherited_openings(&self, level: &Value, layer: &Value) -> HashSet<(i64, i64)> {
        if layer["__type"] != "IntGrid"
            || !is_room(level)
            || values(&layer["autoLayerTiles"]).is_empty()
        {
            return HashSet::new();
        }
        let key = self.options.selected;
        let parent = if self.options.world {
            self.project
                .levels_in_world(key.world)
                .map(|(_, l)| l)
                .find(|p| embedded_room(p, level))
        } else {
            self.project.level(key).filter(|p| embedded_room(p, level))
        };
        parent.map_or_else(HashSet::new, |p| room_openings(p, level, layer))
    }
}
