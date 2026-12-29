//! Mixed-layer selections retain stable object identities and original layer-local data.
use crate::workflow::{MAX_LAYER_CELLS, iid, invalid, remap_field_refs};
use crate::{CutLinks, DeferredAutoLayers, Error, LevelKey, Project, Result};
use serde_json::{Value, json};
use std::cell::LazyCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

#[derive(Default)]
pub struct SelectionDragReport {
    /// Captions for removed entities and point fields, used only in the drag notice.
    pub out_of_bounds: Vec<String>,
    pub copy_limits: Vec<(i64, String)>,
}
pub fn selection_group_is_entity_only(group: &Value) -> bool {
    let Some(layers) = group["layers"].as_array() else {
        return false;
    };
    let mut found = false;
    for entry in layers {
        if entry["points"].as_array().is_some_and(|v| !v.is_empty())
            || entry["cellMask"].as_array().is_some_and(|v| !v.is_empty())
            || (group["emptySpace"] == true
                && matches!(
                    entry["clipboard"]["type"].as_str(),
                    Some("IntGrid" | "Tiles")
                ))
            || entry["clipboard"]["gridTiles"]
                .as_array()
                .is_some_and(|v| !v.is_empty())
            || entry["clipboard"]["intGridCsv"]
                .as_array()
                .is_some_and(|v| v.iter().any(|n| n.as_i64().unwrap_or(0) != 0))
        {
            return false;
        }
        found |= entry["clipboard"]["entityInstances"]
            .as_array()
            .is_some_and(|v| !v.is_empty());
    }
    found
}
fn n(v: &Value, k: &str) -> i64 {
    v[k].as_i64().unwrap_or(0)
}
fn pair(v: &Value) -> Result<[i64; 2]> {
    Ok([
        v[0].as_i64()
            .ok_or_else(|| invalid("selection coordinate missing"))?,
        v[1].as_i64()
            .ok_or_else(|| invalid("selection coordinate missing"))?,
    ])
}
fn layer_index(p: &Project, key: LevelKey, entry: &Value) -> Result<usize> {
    p.level(key)
        .and_then(|l| l["layerInstances"].as_array())
        .and_then(|ls| {
            ls.iter()
                .position(|l| l["layerDefUid"] == entry["layerDefUid"])
        })
        .ok_or_else(|| invalid("selected layer no longer exists"))
}
fn grid(layer: &Value) -> Result<i64> {
    layer["__gridSize"]
        .as_i64()
        .filter(|g| *g > 0)
        .ok_or_else(|| invalid("invalid selection layer grid"))
}
fn fields_mut<'a>(
    p: &'a mut Project,
    key: LevelKey,
    index: usize,
    owner: &str,
    owners: Option<&HashMap<String, usize>>,
) -> Result<&'a mut Vec<Value>> {
    p.layer_mut(key, index)
        .and_then(|l| l["entityInstances"].as_array_mut())
        .and_then(|entities| match owners {
            Some(owners) => entities.get_mut(*owners.get(owner)?),
            None => entities.iter_mut().find(|entity| entity["iid"] == owner),
        })
        .and_then(|e| e["fieldInstances"].as_array_mut())
        .ok_or_else(|| invalid("selected point owner no longer exists"))
}

fn point_edits<'a>(
    entry: &'a Value,
    layer: &Value,
) -> (Vec<&'a Value>, Option<HashMap<String, usize>>) {
    let mut points: Vec<_> = entry["points"].as_array().into_iter().flatten().collect();
    points.sort_by_key(|point| std::cmp::Reverse(point["arrayIndex"].as_u64().unwrap_or(0)));
    let owners = (points.len() > 1).then(|| {
        let mut owners = HashMap::new();
        for (index, entity) in layer["entityInstances"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
        {
            if let Some(iid) = entity["iid"].as_str() {
                owners.entry(iid.to_owned()).or_insert(index);
            }
        }
        owners
    });
    (points, owners)
}

fn point_value(field: &Value, index: usize) -> Value {
    if field["__type"] == "Array<Point>" {
        field["__value"][index].clone()
    } else {
        field["__value"].clone()
    }
}
fn put_point(field: &mut Value, index: usize, point: Option<[i64; 2]>, insert: bool) -> Result<()> {
    let array = field["__type"] == "Array<Point>";
    if insert && point.is_none() {
        return Ok(());
    }
    if !field["realEditorValues"].is_array() {
        field["realEditorValues"] = json!([]);
    }
    let values = field["realEditorValues"]
        .as_array_mut()
        .expect("created editor values");
    if let Some([x, y]) = point {
        let wrapper = json!({"id":"V_String","params":[format!("{x},{y}")]});
        if array && insert {
            if index > values.len() {
                return Err(invalid("selected point index changed"));
            }
            values.insert(index, wrapper);
        } else {
            if index >= values.len() {
                if array {
                    return Err(invalid("selected point index changed"));
                }
                values.resize(index + 1, Value::Null);
            }
            values[index] = wrapper;
        }
    } else if index < values.len() {
        values.remove(index);
    }
    Ok(())
}
fn points_in(layer: &Value, rect: [i64; 4], all: bool) -> Vec<Value> {
    let mut out = vec![];
    for entity in layer["entityInstances"].as_array().into_iter().flatten() {
        for field in entity["fieldInstances"].as_array().into_iter().flatten() {
            let kind = field["__type"].as_str().unwrap_or("");
            if kind != "Point" && kind != "Array<Point>" {
                continue;
            }
            let value = &field["__value"];
            let values = if kind == "Array<Point>" {
                value.as_array().map(Vec::as_slice).unwrap_or_default()
            } else {
                std::slice::from_ref(value)
            };
            for (index, value) in values.iter().enumerate() {
                let (Some(x), Some(y)) = (value["cx"].as_i64(), value["cy"].as_i64()) else {
                    continue;
                };
                if all
                    || (x >= rect[0]
                        && y >= rect[1]
                        && x < rect[0] + rect[2]
                        && y < rect[1] + rect[3])
                {
                    out.push(json!({"entityIid":entity["iid"],"fieldDefUid":field["defUid"],"arrayIndex":index,"isArray":kind=="Array<Point>","value":value}));
                }
            }
        }
    }
    out
}
fn capture_layer(
    p: &Project,
    key: LevelKey,
    index: usize,
    rect: [i32; 4],
    all: bool,
) -> Result<Option<Value>> {
    let layer = p
        .layer(key, index)
        .ok_or_else(|| invalid("selection layer not found"))?;
    if !matches!(
        layer["__type"].as_str(),
        Some("IntGrid" | "Tiles" | "Entities")
    ) {
        return Ok(None);
    }
    let g = grid(layer)?;
    let offset = [n(layer, "__pxTotalOffsetX"), n(layer, "__pxTotalOffsetY")];
    let cell = if all {
        [0, 0, n(layer, "__cWid"), n(layer, "__cHei")]
    } else {
        let left = (i64::from(rect[0]) - offset[0]) / g;
        let top = (i64::from(rect[1]) - offset[1]) / g;
        let right = (i64::from(rect[0]) + i64::from(rect[2]) - 1 - offset[0]) / g;
        let bottom = (i64::from(rect[1]) + i64::from(rect[3]) - 1 - offset[1]) / g;
        [left, top, right - left + 1, bottom - top + 1]
    };
    let cell32 = cell.map(|v| {
        i32::try_from(v).map_err(|_| invalid("selection rectangle exceeds integer range"))
    });
    let [a, b, c, d] = cell32;
    let mut clipboard = p.copy_region_contents(key, index, [a?, b?, c?, d?], false)?;
    if layer["__type"] == "Entities" {
        let mut selected = vec![];
        for entity in layer["entityInstances"].as_array().into_iter().flatten() {
            let px = pair(&entity["px"])?;
            let pivot = &entity["__pivot"];
            let cx = (px[0] - i64::from(pivot[0].as_f64() == Some(1.))) / g;
            let cy = (px[1] - i64::from(pivot[1].as_f64() == Some(1.))) / g;
            if all
                || (cx >= cell[0]
                    && cy >= cell[1]
                    && cx < cell[0] + cell[2]
                    && cy < cell[1] + cell[3])
            {
                let mut e = entity.clone();
                e["px"] = json!([px[0] - cell[0] * g, px[1] - cell[1] * g]);
                selected.push(e);
            }
        }
        clipboard["entityInstances"] = Value::Array(selected);
    }
    let mask = clipboard["intGridCsv"]
        .as_array()
        .map(|vs| {
            vs.iter()
                .enumerate()
                .filter_map(|(i, v)| (v.as_i64().unwrap_or(0) != 0).then_some(i))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let points = points_in(layer, cell, all);
    let mut entry = json!({
        "layerDefUid": layer["layerDefUid"], "identifier": layer["__identifier"],
        "layerIndex": index, "origin": [offset[0]+cell[0]*g, offset[1]+cell[1]*g], "rect": cell
    });
    entry["clipboard"] = clipboard;
    entry["cellMask"] = mask.into();
    entry["points"] = Value::Array(points);
    Ok(Some(entry))
}
fn empty_group(p: &Project, key: LevelKey, rect: [i32; 4]) -> Result<Value> {
    crate::selection::rect_valid(rect)?;
    let level = p.level(key).ok_or_else(|| invalid("level not loaded"))?;
    Ok(json!({
        "type":"SelectionGroup", "levelIid":level["iid"], "origin":[rect[0],rect[1]],
        "size":[rect[2],rect[3]], "gridSize":1, "compatibleGrids":true, "emptySpace":false,
        "layers":[], "elementCount":0
    }))
}
fn build(p: &Project, key: LevelKey, layers: &[usize], rect: [i32; 4], all: bool) -> Result<Value> {
    let mut group = empty_group(p, key, rect)?;
    let mut entries = Vec::new();
    let mut unique = BTreeSet::new();
    for &index in layers {
        if unique.insert(index)
            && let Some(entry) = capture_layer(p, key, index, rect, all)?
        {
            entries.push(entry);
        }
    }
    group["layers"] = Value::Array(entries);
    update_group_stats(&mut group);
    Ok(group)
}
fn selected_ids(group: &Value) -> BTreeSet<String> {
    group["layers"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|e| {
            e["clipboard"]["entityInstances"]
                .as_array()
                .into_iter()
                .flatten()
        })
        .filter_map(|e| e["iid"].as_str().map(str::to_owned))
        .collect()
}
fn transform(
    point: [i64; 2],
    origin: [i64; 2],
    size: [i64; 2],
    target: [i64; 2],
    extent: [i64; 2],
    flips: [bool; 2],
) -> [i64; 2] {
    std::array::from_fn(|i| {
        target[i]
            + if flips[i] {
                size[i] - (point[i] - origin[i]) - extent[i]
            } else {
                point[i] - origin[i]
            }
    })
}
fn delete(p: &mut Project, key: LevelKey, group: &Value, delete_objects: bool) -> Result<usize> {
    if group["type"] != "SelectionGroup" {
        return Err(invalid("not a selection group"));
    }
    let ids = selected_ids(group);
    let mut count = 0;
    for entry in group["layers"]
        .as_array()
        .ok_or_else(|| invalid("selection layers missing"))?
    {
        let index = layer_index(p, key, entry)?;
        let layer = p.layer(key, index).expect("selected layer");
        let g = grid(layer)?;
        let cell = pair(&entry["rect"])?;
        let cw = n(&entry["clipboard"], "width");
        let width = n(layer, "__cWid");
        let height = n(layer, "__cHei");
        p.edit_layer_presence(key, index, |layer, presence| {
            if let Some(csv) = layer["intGridCsv"].as_array_mut() {
                for mask in entry["cellMask"].as_array().into_iter().flatten() {
                    let i = mask
                        .as_i64()
                        .ok_or_else(|| invalid("selection cell index invalid"))?;
                    if cw <= 0 {
                        return Err(invalid("selection width invalid"));
                    }
                    let x = cell[0] + i % cw;
                    let y = cell[1] + i / cw;
                    if x >= 0
                        && y >= 0
                        && x < width
                        && y < height
                        && let Some(v) = csv.get_mut((y * width + x) as usize)
                    {
                        presence.write((y * width + x) as usize, v, json!(0));
                        count += 1;
                    }
                }
            }
            Ok(())
        })?;
        let layer = p.layer_mut(key, index).expect("selected layer");
        let tile_cells: BTreeSet<_> = entry["clipboard"]["gridTiles"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|tile| pair(&tile["px"]).map(|px| (px[0] + cell[0] * g, px[1] + cell[1] * g)))
            .collect::<Result<_>>()?;
        if let Some(tiles) = layer["gridTiles"].as_array_mut() {
            let before = tiles.len();
            tiles.retain(|t| {
                !tile_cells.contains(&(
                    t["px"][0].as_i64().unwrap_or(-1),
                    t["px"][1].as_i64().unwrap_or(-1),
                ))
            });
            count += before - tiles.len();
        }
        if delete_objects {
            if let Some(entities) = layer["entityInstances"].as_array_mut() {
                let before = entities.len();
                entities.retain(|e| !e["iid"].as_str().is_some_and(|id| ids.contains(id)));
                count += before - entities.len();
            }
            let (points, owners) = point_edits(entry, layer);
            for point in points {
                let owner = point["entityIid"]
                    .as_str()
                    .ok_or_else(|| invalid("point owner missing"))?;
                if ids.contains(owner) {
                    continue;
                }
                let uid = &point["fieldDefUid"];
                let f = fields_mut(p, key, index, owner, owners.as_ref())?
                    .iter_mut()
                    .find(|f| f["defUid"] == *uid)
                    .ok_or_else(|| invalid("selected point field missing"))?;
                put_point(
                    f,
                    point["arrayIndex"].as_u64().unwrap_or(0) as usize,
                    None,
                    false,
                )?;
                count += 1;
            }
        }
    }
    Ok(count)
}
impl CutLinks {
    /// Restore unchanged incoming fields atomically with the moved instances.
    pub fn paste(
        &self,
        project: &mut Project,
        key: LevelKey,
        group: &Value,
        origin_world: [f64; 2],
        geometries: &Value,
        stack: bool,
    ) -> Result<Value> {
        project.paste_group_geometry(
            key,
            group,
            origin_world,
            geometries,
            [false; 2],
            stack,
            Some(self),
        )
    }
}

impl Project {
    pub fn copy_selection_group(
        &self,
        key: LevelKey,
        layers: &[usize],
        rect_px: [i32; 4],
    ) -> Result<Value> {
        build(self, key, layers, rect_px, false)
    }
    pub fn select_all_group(&self, key: LevelKey, layers: &[usize]) -> Result<Value> {
        let l = self.level(key).ok_or_else(|| invalid("level not loaded"))?;
        let w = i32::try_from(n(l, "pxWid")).map_err(|_| invalid("invalid level width"))?;
        let h = i32::try_from(n(l, "pxHei")).map_err(|_| invalid("invalid level height"))?;
        build(self, key, layers, [0, 0, w, h], true)
    }
    /// Resolve stable selected objects from their current values before copy or movement.
    pub fn refresh_selection_group(&self, key: LevelKey, group: &Value) -> Result<Value> {
        let mut group = group.clone();
        self.refresh_selection_entries(key, &mut group)?;
        update_group_stats(&mut group);
        Ok(group)
    }

    // The caller owns a private working group and chooses raw or scaled grid stats.
    fn refresh_selection_entries(&self, key: LevelKey, group: &mut Value) -> Result<()> {
        let level = self.level(key).ok_or_else(|| invalid("level not loaded"))?;
        if group["levelIid"] != level["iid"] {
            return Err(invalid("selection belongs to a different level"));
        }
        for entry in group["layers"]
            .as_array_mut()
            .ok_or_else(|| invalid("selection layers missing"))?
        {
            let index = layer_index(self, key, entry)?;
            let layer = self.layer(key, index).expect("selected layer");
            let g = grid(layer)?;
            if entry["clipboard"]["gridSize"] != g {
                return Err(invalid("selected layer grid changed; reselect its objects"));
            }
            let cell = pair(&entry["rect"])?;
            let cw = n(&entry["clipboard"], "width");
            let width = n(layer, "__cWid");
            let height = n(layer, "__cHei");
            let mut mask = vec![];
            let mut csv = match entry["clipboard"].get_mut("intGridCsv").map(std::mem::take) {
                Some(Value::Array(cells)) => cells,
                _ => Vec::new(),
            };
            for value in entry["cellMask"].as_array().into_iter().flatten() {
                let i = value
                    .as_i64()
                    .ok_or_else(|| invalid("selection cell index invalid"))?;
                if cw <= 0 {
                    return Err(invalid("selection width invalid"));
                }
                let x = cell[0] + i % cw;
                let y = cell[1] + i / cw;
                if x >= 0
                    && y >= 0
                    && x < width
                    && y < height
                    && let Some(v) = layer["intGridCsv"].get((y * width + x) as usize)
                    && v.as_i64().unwrap_or(0) != 0
                    && let Some(dst) = csv.get_mut(i as usize)
                {
                    *dst = v.clone();
                    mask.push(value.clone());
                }
            }
            let tile_cells: BTreeSet<_> = entry["clipboard"]["gridTiles"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|t| pair(&t["px"]).map(|p| (p[0] + cell[0] * g, p[1] + cell[1] * g)))
                .collect::<Result<_>>()?;
            let mut tiles = vec![];
            for t in layer["gridTiles"].as_array().into_iter().flatten() {
                let px = pair(&t["px"])?;
                if tile_cells.contains(&(px[0], px[1])) {
                    let mut t = t.clone();
                    t["px"] = json!([px[0] - cell[0] * g, px[1] - cell[1] * g]);
                    tiles.push(t);
                }
            }
            let selected = entry["clipboard"]["entityInstances"]
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or_default();
            let selected_points = entry["points"]
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or_default();
            let live = layer["entityInstances"]
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or_default();
            let indexed = (selected.len() + selected_points.len() > 1).then(|| {
                let mut indexed = HashMap::with_capacity(live.len());
                for entity in live {
                    indexed.entry(&entity["iid"]).or_insert(entity);
                }
                indexed
            });
            let find = |iid: &Value| match &indexed {
                Some(indexed) => indexed.get(iid).copied(),
                None => live.iter().find(|entity| entity["iid"] == *iid),
            };
            let mut entities = Vec::with_capacity(selected.len());
            for selected in selected {
                if let Some(current) = find(&selected["iid"]) {
                    let mut e = current.clone();
                    let px = pair(&e["px"])?;
                    e["px"] = json!([px[0] - cell[0] * g, px[1] - cell[1] * g]);
                    entities.push(e);
                }
            }
            let mut points = Vec::with_capacity(selected_points.len());
            for point in selected_points {
                let current = find(&point["entityIid"])
                    .and_then(|e| e["fieldInstances"].as_array())
                    .and_then(|fs| fs.iter().find(|f| f["defUid"] == point["fieldDefUid"]));
                if let Some(f) = current {
                    let value = point_value(f, point["arrayIndex"].as_u64().unwrap_or(0) as usize);
                    if !value.is_null() {
                        let mut point = point.clone();
                        point["value"] = value;
                        points.push(point);
                    }
                }
            }
            entry["cellMask"] = Value::Array(mask);
            entry["points"] = Value::Array(points);
            entry["clipboard"]["intGridCsv"] = Value::Array(csv);
            entry["clipboard"]["gridTiles"] = Value::Array(tiles);
            entry["clipboard"]["entityInstances"] = Value::Array(entities);
        }
        Ok(())
    }
    pub fn cut_selection_group(
        &mut self,
        key: LevelKey,
        layers: &[usize],
        rect_px: [i32; 4],
    ) -> Result<Value> {
        self.edit_document(|p| {
            let group = p.copy_selection_group(key, layers, rect_px)?;
            delete(p, key, &group, true)?;
            refresh_selection_level(p, key, &group, Some(BTreeSet::new()), selected_ids(&group))?;
            Ok(group)
        })
    }
    /// Keep incoming links only for the matching local paste. During a cut
    /// the document remains valid and can be saved without dangling references.
    pub fn cut_group_for_paste(&mut self, key: LevelKey, group: &Value) -> Result<CutLinks> {
        let mut links = CutLinks::capture(self, &selected_ids(group))?;
        self.delete_selection_group(key, group)?;
        links.record_deletion(self);
        Ok(links)
    }

    pub fn delete_selection_group(&mut self, key: LevelKey, group: &Value) -> Result<usize> {
        self.edit_document(|p| {
            let group = p.refresh_selection_group(key, group)?;
            let count = delete(p, key, &group, true)?;
            refresh_selection_level(p, key, &group, Some(BTreeSet::new()), selected_ids(&group))?;
            Ok(count)
        })
    }
    pub fn paste_selection_group(
        &mut self,
        key: LevelKey,
        group: &Value,
        origin_px: [i32; 2],
        flip_x: bool,
        flip_y: bool,
        stack: bool,
    ) -> Result<usize> {
        self.edit_document(|p| {
            apply(
                p,
                key,
                group,
                origin_px.map(i64::from),
                [flip_x, flip_y],
                stack,
                true,
            )
            .map(|(count, _)| count)
        })
    }
    pub fn move_selection_group(
        &mut self,
        key: LevelKey,
        group: &Value,
        delta_px: [i32; 2],
        flip_x: bool,
        flip_y: bool,
    ) -> Result<usize> {
        self.edit_document(|p| {
            let group = p.refresh_selection_group(key, group)?;
            if group["compatibleGrids"] == false {
                return Err(invalid("selection contains incompatible layer grid sizes"));
            }
            let origin = pair(&group["origin"])?;
            let target = [
                origin[0] + i64::from(delta_px[0]),
                origin[1] + i64::from(delta_px[1]),
            ];
            delete(p, key, &group, false)?;
            apply(p, key, &group, target, [flip_x, flip_y], false, false).map(|(count, _)| count)
        })
    }
}
// Only clipped array slots change the indices of later points. Keys use
// destination IIDs, including originals retained by copy limits.
type ClippedPoints = HashMap<String, HashMap<i64, Vec<usize>>>;

#[allow(clippy::too_many_arguments)]
fn move_entity_points(
    entity: &mut Value,
    owner: &str,
    transfer: Transfer,
    clipped: &mut ClippedPoints,
    source_offset: [i64; 2],
    dest_offset: [i64; 2],
    g: i64,
    origin: [i64; 2],
    size: [i64; 2],
    target: [i64; 2],
    flips: [bool; 2],
    bounds: [i64; 2],
) -> Result<()> {
    for field in entity["fieldInstances"]
        .as_array_mut()
        .into_iter()
        .flatten()
    {
        let kind = field["__type"].as_str().unwrap_or("");
        if kind != "Point" && kind != "Array<Point>" {
            continue;
        }
        let array = kind == "Array<Point>";
        let len = if array {
            field["__value"].as_array().map_or(0, Vec::len)
        } else {
            1
        };
        let mut removed = Vec::new();
        for index in 0..len {
            let value = if array {
                &field["__value"][index]
            } else {
                &field["__value"]
            };
            let (Some(x), Some(y)) = (value["cx"].as_i64(), value["cy"].as_i64()) else {
                continue;
            };
            let px = transform(
                [source_offset[0] + x * g, source_offset[1] + y * g],
                origin,
                size,
                target,
                [g, g],
                flips,
            );
            let p = [(px[0] - dest_offset[0]) / g, (px[1] - dest_offset[1]) / g];
            let inside = transfer.point_in_bounds(p, bounds)?;
            if array && !inside {
                removed.push(index);
            } else {
                put_point(field, index, inside.then_some(p), false)?;
            }
        }
        if !removed.is_empty() {
            // Geometry-aware paste resolves selection slots before the deferred
            // field refresh. Keep the two arrays aligned, including null slots.
            for name in ["realEditorValues", "__value"] {
                if let Some(values) = field[name].as_array_mut() {
                    let mut indices = removed.iter().copied().peekable();
                    let mut index = 0;
                    values.retain(|_| {
                        let keep = indices.next_if_eq(&index).is_none();
                        index += 1;
                        keep
                    });
                }
            }
            if let Some(uid) = field["defUid"].as_i64() {
                clipped
                    .entry(owner.to_owned())
                    .or_default()
                    .insert(uid, removed);
            }
        }
    }
    Ok(())
}
#[allow(clippy::too_many_arguments)]
fn apply_deferred(
    p: &mut Project,
    key: LevelKey,
    group: &Value,
    target: [i64; 2],
    flips: [bool; 2],
    stack: bool,
    transfer: Transfer,
    provided_remaps: Option<&BTreeMap<String, Value>>,
    move_originals: &BTreeSet<String>,
    deferred_removals: Option<&mut BTreeSet<String>>,
) -> Result<(usize, Value, Vec<String>)> {
    if group["type"] != "SelectionGroup" {
        return Err(invalid("not a selection group"));
    }
    if selection_is_empty(group) {
        let mut out = group.clone();
        out["origin"] = json!(target);
        out["levelIid"] = p.level(key).ok_or_else(|| invalid("level not loaded"))?["iid"].clone();
        out["elementCount"] = json!(0);
        return Ok((0, out, vec![]));
    }
    let origin = pair(&group["origin"])?;
    let size = pair(&group["size"])?;
    let mut material = group.clone();
    let duplicate = transfer != Transfer::Move;
    let old_ids = selected_ids(group);
    let mut remaps = provided_remaps.cloned().unwrap_or_default();
    if duplicate {
        for entry in material["layers"]
            .as_array_mut()
            .ok_or_else(|| invalid("selection layers missing"))?
        {
            for entity in entry["clipboard"]["entityInstances"]
                .as_array_mut()
                .into_iter()
                .flatten()
            {
                let old = entity["iid"]
                    .as_str()
                    .ok_or_else(|| invalid("entity IID missing"))?
                    .to_owned();
                if move_originals.contains(&old) {
                    continue;
                }
                let new = remaps.get(&old).cloned().unwrap_or_else(iid);
                remaps.insert(old, new.clone());
                entity["iid"] = new;
            }
        }
        for entry in material["layers"].as_array_mut().expect("validated layers") {
            for entity in entry["clipboard"]["entityInstances"]
                .as_array_mut()
                .into_iter()
                .flatten()
            {
                if entity["iid"]
                    .as_str()
                    .is_some_and(|id| move_originals.contains(id))
                {
                    continue;
                }
                for field in entity["fieldInstances"]
                    .as_array_mut()
                    .into_iter()
                    .flatten()
                {
                    remap_field_refs(field, &remaps, false);
                }
            }
        }
    }
    let mut clipped = ClippedPoints::new();
    let mut removed = BTreeSet::new();
    let mut count = 0;
    let mut out_of_bounds = vec![];
    for entry in material["layers"]
        .as_array()
        .ok_or_else(|| invalid("selection layers missing"))?
    {
        let index = layer_index(p, key, entry)?;
        let layer = p.layer(key, index).expect("selected layer");
        let g = grid(layer)?;
        if entry["clipboard"]["gridSize"] != g {
            return Err(invalid("destination layer grid differs from clipboard"));
        }
        let offset = [n(layer, "__pxTotalOffsetX"), n(layer, "__pxTotalOffsetY")];
        let source_origin = pair(&entry["origin"])?;
        let cell = pair(&entry["rect"])?;
        let source_offset = [
            source_origin[0] - cell[0] * g,
            source_origin[1] - cell[1] * g,
        ];
        let width = n(layer, "__cWid");
        let height = n(layer, "__cHei");
        let cw = n(&entry["clipboard"], "width");
        let kind = entry["clipboard"]["type"].as_str().unwrap_or("");
        if kind != layer["__type"].as_str().unwrap_or("") {
            return Err(invalid("destination layer type differs from clipboard"));
        }
        if group["emptySpace"] == true && (kind == "IntGrid" || kind == "Tiles") {
            let left = (target[0] - offset[0]) / g;
            let top = (target[1] - offset[1]) / g;
            let right = (target[0] + size[0] - 1 - offset[0]) / g;
            let bottom = (target[1] + size[1] - 1 - offset[1]) / g;
            if kind == "IntGrid" {
                p.edit_layer_presence(key, index, |layer, presence| {
                    let csv = layer["intGridCsv"]
                        .as_array_mut()
                        .ok_or_else(|| invalid("IntGrid missing"))?;
                    for y in top.max(0)..=bottom.min(height - 1) {
                        for x in left.max(0)..=right.min(width - 1) {
                            if let Some(v) = csv.get_mut((y * width + x) as usize) {
                                presence.write((y * width + x) as usize, v, json!(0));
                            }
                        }
                    }
                    Ok(())
                })?;
            } else if let Some(tiles) =
                p.layer_mut(key, index).expect("selected layer")["gridTiles"].as_array_mut()
            {
                tiles.retain(|t| {
                    let x = t["px"][0].as_i64().unwrap_or(0) / g;
                    let y = t["px"][1].as_i64().unwrap_or(0) / g;
                    x < left || y < top || x > right || y > bottom
                });
            }
        }
        match kind {
            "IntGrid" => {
                let mut cells = vec![];
                for mask in entry["cellMask"].as_array().into_iter().flatten() {
                    let i = mask
                        .as_i64()
                        .ok_or_else(|| invalid("selection cell index invalid"))?;
                    if cw <= 0 {
                        return Err(invalid("selection width invalid"));
                    }
                    let px = transform(
                        [source_origin[0] + i % cw * g, source_origin[1] + i / cw * g],
                        origin,
                        size,
                        target,
                        [g, g],
                        flips,
                    );
                    if (px[0] - offset[0]) % g != 0 || (px[1] - offset[1]) % g != 0 {
                        return Err(invalid(
                            "group destination does not align to all layer grids",
                        ));
                    }
                    let x = (px[0] - offset[0]) / g;
                    let y = (px[1] - offset[1]) / g;
                    let value = entry["clipboard"]["intGridCsv"]
                        .get(i as usize)
                        .cloned()
                        .ok_or_else(|| invalid("selection IntGrid data missing"))?;
                    if x >= 0 && y >= 0 && x < width && y < height {
                        cells.push(((y * width + x) as usize, value));
                    }
                }
                let palette = p
                    .layer_def(entry["layerDefUid"].as_i64().unwrap_or(-1))
                    .and_then(|d| d["intGridValues"].as_array())
                    .ok_or_else(|| invalid("IntGrid palette missing"))?;
                let values = LazyCell::new(|| {
                    palette
                        .iter()
                        .map(|entry| &entry["value"])
                        .collect::<HashSet<_>>()
                });
                if cells.iter().any(|(_, v)| *v != 0 && !values.contains(v)) {
                    return Err(invalid("clipboard contains undefined IntGrid values"));
                }
                p.edit_layer_presence(key, index, |layer, presence| {
                    let csv = layer["intGridCsv"]
                        .as_array_mut()
                        .ok_or_else(|| invalid("IntGrid missing"))?;
                    for (i, v) in cells {
                        let dst = csv
                            .get_mut(i)
                            .ok_or_else(|| invalid("IntGrid dimensions invalid"))?;
                        presence.write(i, dst, v);
                        count += 1;
                    }
                    Ok(())
                })?;
            }
            "Tiles" => {
                if entry["clipboard"]["tilesetUid"]
                    != p.layer(key, index).expect("selected layer")["__tilesetDefUid"]
                {
                    return Err(invalid("clipboard tileset differs from destination"));
                }
                let mut additions = vec![];
                let mut touched = BTreeSet::new();
                for tile in entry["clipboard"]["gridTiles"]
                    .as_array()
                    .into_iter()
                    .flatten()
                {
                    let px = pair(&tile["px"])?;
                    let dst = transform(
                        [source_origin[0] + px[0], source_origin[1] + px[1]],
                        origin,
                        size,
                        target,
                        [g, g],
                        flips,
                    );
                    let dst = [dst[0] - offset[0], dst[1] - offset[1]];
                    if dst[0] % g != 0 || dst[1] % g != 0 {
                        return Err(invalid(
                            "group destination does not align to all layer grids",
                        ));
                    }
                    if dst[0] < 0 || dst[1] < 0 || dst[0] >= width * g || dst[1] >= height * g {
                        continue;
                    }
                    let mut tile = tile.clone();
                    tile["px"] = json!(dst);
                    tile["d"] = json!([dst[1] / g * width + dst[0] / g]);
                    tile["f"] = json!(
                        tile["f"].as_i64().unwrap_or(0)
                            ^ i64::from(flips[0])
                            ^ (i64::from(flips[1]) << 1)
                    );
                    touched.insert((dst[0], dst[1]));
                    additions.push(tile);
                }
                let dst = p.layer_mut(key, index).expect("selected layer")["gridTiles"]
                    .as_array_mut()
                    .ok_or_else(|| invalid("gridTiles missing"))?;
                if !stack {
                    dst.retain(|t| {
                        !touched.contains(&(
                            t["px"][0].as_i64().unwrap_or(0),
                            t["px"][1].as_i64().unwrap_or(0),
                        ))
                    });
                }
                count += additions.len();
                crate::selection::append_stacked_tiles(dst, additions);
            }
            "Entities" => {
                let mut additions = vec![];
                let mut moved = BTreeMap::new();
                for entity in entry["clipboard"]["entityInstances"]
                    .as_array()
                    .into_iter()
                    .flatten()
                {
                    let mut e = entity.clone();
                    let px = pair(&e["px"])?;
                    let w = n(&e, "width");
                    let h = n(&e, "height");
                    let pivot = [
                        e["__pivot"][0].as_f64().unwrap_or(0.),
                        e["__pivot"][1].as_f64().unwrap_or(0.),
                    ];
                    let mut dst = transform(
                        [source_origin[0] + px[0], source_origin[1] + px[1]],
                        origin,
                        size,
                        target,
                        [0, 0],
                        flips,
                    );
                    if flips[0] {
                        dst[0] += ((2. * pivot[0] - 1.) * w as f64) as i64;
                    }
                    if flips[1] {
                        dst[1] += ((2. * pivot[1] - 1.) * h as f64) as i64;
                    }
                    let local = [dst[0] - offset[0], dst[1] - offset[1]];
                    let def = p.json["defs"]["entities"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .find(|d| d["uid"] == e["defUid"])
                        .ok_or_else(|| invalid("clipboard entity definition missing"))?;
                    e["px"] = json!(local);
                    let in_bounds = def["allowOutOfBounds"] == true
                        || !crate::workflow::entity_out_of_layer_bounds(
                            p,
                            p.layer(key, index).expect("selected layer"),
                            &e,
                        );
                    if !in_bounds {
                        let name = crate::display_name(&e)
                            .or_else(|| crate::display_name(def))
                            .or_else(|| def["identifier"].as_str());
                        out_of_bounds.extend(name.map(str::to_owned));
                    }
                    let id = entity["iid"]
                        .as_str()
                        .ok_or_else(|| invalid("entity IID missing"))?;
                    if duplicate && in_bounds {
                        move_entity_points(
                            &mut e,
                            id,
                            transfer,
                            &mut clipped,
                            source_offset,
                            offset,
                            g,
                            origin,
                            size,
                            entry["pointTranslation"].as_array().map_or(target, |_| {
                                [
                                    origin[0] + entry["pointTranslation"][0].as_i64().unwrap_or(0),
                                    origin[1] + entry["pointTranslation"][1].as_i64().unwrap_or(0),
                                ]
                            }),
                            flips,
                            [width, height],
                        )?;
                    }
                    if !duplicate || move_originals.contains(id) {
                        moved.insert(id, in_bounds.then_some(e));
                    } else if in_bounds {
                        additions.push(e);
                    }
                }
                let entities = p.layer_mut(key, index).expect("selected layer")["entityInstances"]
                    .as_array_mut()
                    .ok_or_else(|| invalid("entities missing"))?;
                if !moved.is_empty() {
                    // Instance order is the manual depth order. Apply moves in the original slots.
                    entities.retain_mut(|entity| {
                        match entity["iid"].as_str().and_then(|id| moved.remove(id)) {
                            Some(Some(updated)) => {
                                *entity = updated;
                                count += 1;
                                true
                            }
                            Some(None) => {
                                // Only an original entity dragged out of bounds loses its IID.
                                removed.extend(entity["iid"].as_str().map(str::to_owned));
                                false
                            }
                            None => true,
                        }
                    });
                }
                if duplicate && !additions.is_empty() {
                    crate::selection::validate_entity_clipboard(p, key, index, &additions)?;
                    count += additions.len();
                    p.layer_mut(key, index).expect("selected layer")["entityInstances"]
                        .as_array_mut()
                        .expect("validated entities")
                        .extend(additions);
                }
            }
            _ => return Err(invalid("unsupported selection layer type")),
        }
        // Entity moves may have removed slots, so index owners after applying those moves.
        let (mut points, owners) = point_edits(entry, p.layer(key, index).expect("selected layer"));
        // A cut already removed its slots. Restore low indices first so each
        // subsequent insertion lands at its original position in the path.
        if transfer == Transfer::Cut {
            points.reverse();
        }
        for point in points {
            let owner = point["entityIid"]
                .as_str()
                .ok_or_else(|| invalid("point owner missing"))?;
            if duplicate && old_ids.contains(owner) {
                continue;
            }
            let value = &point["value"];
            let x = n(value, "cx");
            let y = n(value, "cy");
            let px = transform(
                [source_offset[0] + x * g, source_offset[1] + y * g],
                origin,
                size,
                target,
                [g, g],
                flips,
            );
            let pt = [(px[0] - offset[0]) / g, (px[1] - offset[1]) / g];
            let uid = &point["fieldDefUid"];
            let fields = match fields_mut(p, key, index, owner, owners.as_ref()) {
                Ok(fields) => fields,
                Err(_) if old_ids.contains(owner) => continue,
                Err(e) => return Err(e),
            };
            let field = fields
                .iter_mut()
                .find(|f| f["defUid"] == *uid)
                .ok_or_else(|| invalid("selected point field missing"))?;
            let idx = point["arrayIndex"].as_u64().unwrap_or(0) as usize;
            let insert = duplicate && field["__type"] == "Array<Point>";
            let in_bounds = transfer.point_in_bounds(pt, [width, height])?;
            put_point(field, idx, in_bounds.then_some(pt), insert)?;
            if !in_bounds {
                let fallback = field["__identifier"].as_str().map(str::to_owned);
                let name = crate::field_edit::field_definitions(p)
                    .find(|d| d["uid"] == *uid)
                    .and_then(crate::display_name);
                out_of_bounds.extend(name.map(str::to_owned).or(fallback));
            }
            count += 1;
        }
    }
    let refresh_now = deferred_removals.is_none();
    if let Some(batch) = deferred_removals {
        batch.extend(removed);
    } else {
        refresh_selection_level(p, key, group, Some(BTreeSet::new()), removed)?;
    }
    let mut result = selection_result(
        p, key, group, material, target, flips, transfer, &remaps, &clipped,
    )?;
    // Geometry edits refresh all layers together. Until then __value still
    // has the old point indices and would discard newly inserted path points.
    if refresh_now {
        p.refresh_selection_entries(key, &mut result)?;
        update_group_stats(&mut result);
    }
    Ok((count, result, out_of_bounds))
}

// A layer can both generate tiles and block rules on another layer. Use the
// same dependency filter for cut/paste as for interactive drag previews.
fn refresh_selection_level(
    p: &mut Project,
    key: LevelKey,
    group: &Value,
    mut sources: Option<BTreeSet<i64>>,
    targets: BTreeSet<String>,
) -> Result<()> {
    let mut entities = false;
    for entry in group["layers"].as_array().into_iter().flatten() {
        match entry["clipboard"]["type"].as_str() {
            Some("IntGrid" | "Tiles") => {
                if let Some(changed) = sources.as_mut()
                    && let Some(uid) = entry["layerDefUid"].as_i64()
                {
                    changed.insert(uid);
                }
            }
            Some("Entities") => entities |= !selection_layer_is_empty(entry),
            _ => {}
        }
    }
    if let Some(changed) = sources {
        p.update_auto_layers_after_selection(key, &changed, None)?;
    }
    if !targets.is_empty() {
        return p.refresh_entity_edits([key], targets);
    }
    if entities {
        return p.refresh_level_entities(key);
    }
    Ok(())
}

fn selection_layer_is_empty(entry: &Value) -> bool {
    entry["cellMask"].as_array().is_none_or(Vec::is_empty)
        && entry["points"].as_array().is_none_or(Vec::is_empty)
        && ["gridTiles", "entityInstances"].iter().all(|name| {
            entry["clipboard"][*name]
                .as_array()
                .is_none_or(Vec::is_empty)
        })
}

fn selection_is_empty(group: &Value) -> bool {
    group["layers"]
        .as_array()
        .into_iter()
        .flatten()
        .all(selection_layer_is_empty)
}
fn layer_element_count(entry: &Value) -> usize {
    let cells = entry["cellMask"].as_array().map_or(0, Vec::len);
    // A stack counts once regardless of the number or order of its tiles.
    let tiles = entry["clipboard"]["gridTiles"]
        .as_array()
        .map_or(0, |tiles| {
            if tiles.len() <= 1 {
                tiles.len()
            } else {
                tiles.iter().map(|t| &t["px"]).collect::<HashSet<_>>().len()
            }
        });
    cells
        + tiles
        + entry["clipboard"]["entityInstances"]
            .as_array()
            .map_or(0, Vec::len)
        + entry["points"].as_array().map_or(0, Vec::len)
}
#[allow(clippy::too_many_arguments)]
fn selection_result(
    p: &Project,
    key: LevelKey,
    original: &Value,
    mut out: Value,
    target: [i64; 2],
    flips: [bool; 2],
    transfer: Transfer,
    remaps: &BTreeMap<String, Value>,
    clipped: &ClippedPoints,
) -> Result<Value> {
    let origin = pair(&original["origin"])?;
    let size = pair(&original["size"])?;
    let duplicate = transfer != Transfer::Move;
    let selected = selected_ids(original);
    out["levelIid"] = p.level(key).ok_or_else(|| invalid("level not loaded"))?["iid"].clone();
    out["origin"] = json!(target);
    let source_entries = original["layers"]
        .as_array()
        .ok_or_else(|| invalid("selection layers missing"))?;
    for (entry, source) in out["layers"]
        .as_array_mut()
        .ok_or_else(|| invalid("selection layers missing"))?
        .iter_mut()
        .zip(source_entries)
    {
        let index = layer_index(p, key, entry)?;
        let layer = p.layer(key, index).expect("selected layer");
        let g = grid(layer)?;
        let offset = [n(layer, "__pxTotalOffsetX"), n(layer, "__pxTotalOffsetY")];
        let old_cell = pair(&source["rect"])?;
        let source_origin = pair(&source["origin"])?;
        let source_offset = [
            source_origin[0] - old_cell[0] * g,
            source_origin[1] - old_cell[1] * g,
        ];
        let cw = n(&entry["clipboard"], "width");
        let ch = n(&entry["clipboard"], "height");
        let next_origin = transform(source_origin, origin, size, target, [cw * g, ch * g], flips);
        let next_cell = [
            (next_origin[0] - offset[0]) / g,
            (next_origin[1] - offset[1]) / g,
        ];
        entry["origin"] = json!([offset[0] + next_cell[0] * g, offset[1] + next_cell[1] * g]);
        entry["rect"] = json!([next_cell[0], next_cell[1], cw, ch]);
        entry["clipboard"]["origin"] = json!(next_cell);
        entry["layerIndex"] = json!(index);
        if let Some(mask) = entry["cellMask"].as_array_mut() {
            for value in mask {
                let i = value
                    .as_i64()
                    .ok_or_else(|| invalid("selection cell index invalid"))?;
                let x = if flips[0] { cw - 1 - i % cw } else { i % cw };
                let y = if flips[1] { ch - 1 - i / cw } else { i / cw };
                *value = json!(y * cw + x);
            }
        }
        for tile in entry["clipboard"]["gridTiles"]
            .as_array_mut()
            .into_iter()
            .flatten()
        {
            let px = pair(&tile["px"])?;
            tile["px"] = json!([
                if flips[0] {
                    (cw - 1) * g - px[0]
                } else {
                    px[0]
                },
                if flips[1] {
                    (ch - 1) * g - px[1]
                } else {
                    px[1]
                }
            ]);
        }
        let point_target_origin = source["pointTranslation"].as_array().map_or(target, |_| {
            [
                origin[0] + source["pointTranslation"][0].as_i64().unwrap_or(0),
                origin[1] + source["pointTranslation"][1].as_i64().unwrap_or(0),
            ]
        });
        let point_target = |point: &Value| -> Option<[i64; 2]> {
            let v = &point["value"];
            let x = v["cx"].as_i64()?;
            let y = v["cy"].as_i64()?;
            let px = transform(
                [source_offset[0] + x * g, source_offset[1] + y * g],
                origin,
                size,
                point_target_origin,
                [g, g],
                flips,
            );
            let pt = [(px[0] - offset[0]) / g, (px[1] - offset[1]) / g];
            (pt[0] >= 0 && pt[1] >= 0 && pt[0] < n(layer, "__cWid") && pt[1] < n(layer, "__cHei"))
                .then_some(pt)
        };
        let source_points = source["points"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        let changed_indices = LazyCell::new(|| {
            let mut changed = HashMap::<_, Vec<_>>::new();
            for point in source_points {
                if point_target(point).is_some() == duplicate {
                    changed
                        .entry((&point["entityIid"], &point["fieldDefUid"]))
                        .or_default()
                        .push(point["arrayIndex"].as_u64().unwrap_or(0));
                }
            }
            for indices in changed.values_mut() {
                indices.sort_unstable();
            }
            changed
        });
        let mut points = Vec::new();
        for point in source_points {
            let Some(pt) = point_target(point) else {
                continue;
            };
            let owner = point["entityIid"]
                .as_str()
                .ok_or_else(|| invalid("point owner missing"))?;
            let field_uid = &point["fieldDefUid"];
            let old_index = point["arrayIndex"].as_u64().unwrap_or(0) as usize;
            let mut next_index = old_index;
            if duplicate && selected.contains(owner) {
                let destination = remaps.get(owner).and_then(Value::as_str).unwrap_or(owner);
                if let Some(uid) = field_uid.as_i64()
                    && let Some(indices) =
                        clipped.get(destination).and_then(|fields| fields.get(&uid))
                {
                    next_index -= indices.partition_point(|&i| i < old_index);
                }
            } else if transfer != Transfer::Cut {
                let array = point["isArray"].as_bool().unwrap_or_else(|| {
                    layer["entityInstances"]
                        .as_array()
                        .and_then(|es| es.iter().find(|e| e["iid"] == owner))
                        .and_then(|e| e["fieldInstances"].as_array())
                        .and_then(|fs| fs.iter().find(|f| f["defUid"] == *field_uid))
                        .is_some_and(|f| f["__type"] == "Array<Point>")
                });
                if array {
                    let changes = changed_indices
                        .get(&(&point["entityIid"], field_uid))
                        .map_or(0, |indices| {
                            indices.partition_point(|&i| i < old_index as u64)
                        });
                    next_index = if duplicate {
                        old_index + changes
                    } else {
                        old_index.saturating_sub(changes)
                    };
                }
            }
            let mut point = point.clone();
            if let Some(new) = remaps.get(owner) {
                point["entityIid"] = new.clone();
            }
            point["arrayIndex"] = json!(next_index);
            point["value"] = json!({"cx":pt[0],"cy":pt[1]});
            points.push(point);
        }
        entry["points"] = Value::Array(points);
    }
    Ok(out)
}
impl Project {
    pub fn move_selection_group_with_result(
        &mut self,
        key: LevelKey,
        group: &Value,
        delta_px: [i32; 2],
        flip_x: bool,
        flip_y: bool,
    ) -> Result<Value> {
        self.edit_document(|p| {
            let group = p.refresh_selection_group(key, group)?;
            if group["compatibleGrids"] == false {
                return Err(invalid("selection contains incompatible layer grid sizes"));
            }
            let origin = pair(&group["origin"])?;
            let target = [
                origin[0] + i64::from(delta_px[0]),
                origin[1] + i64::from(delta_px[1]),
            ];
            delete(p, key, &group, false)?;
            apply(p, key, &group, target, [flip_x, flip_y], false, false).map(|(_, group)| group)
        })
    }
    pub fn paste_selection_group_with_result(
        &mut self,
        key: LevelKey,
        group: &Value,
        origin_px: [i32; 2],
        flip_x: bool,
        flip_y: bool,
        stack: bool,
    ) -> Result<Value> {
        self.edit_document(|p| {
            apply(
                p,
                key,
                group,
                origin_px.map(i64::from),
                [flip_x, flip_y],
                stack,
                true,
            )
            .map(|(_, group)| group)
        })
    }
}
fn update_group_stats(group: &mut Value) {
    let mut grids = vec![];
    let mut total = 0;
    for entry in group["layers"].as_array().into_iter().flatten() {
        let count = layer_element_count(entry);
        total += count;
        if count > 0
            && let Some(grid) = entry["clipboard"]["gridSize"].as_i64().filter(|g| *g > 0)
        {
            grids.push(grid);
        }
    }
    let largest = grids.iter().copied().max().unwrap_or(1);
    group["gridSize"] = json!(largest);
    group["compatibleGrids"] = json!(grids.iter().all(|g| largest % g == 0));
    group["elementCount"] = total.into();
}
fn apply(
    p: &mut Project,
    key: LevelKey,
    group: &Value,
    target: [i64; 2],
    flips: [bool; 2],
    stack: bool,
    duplicate: bool,
) -> Result<(usize, Value)> {
    apply_deferred(
        p,
        key,
        group,
        target,
        flips,
        stack,
        if duplicate {
            Transfer::Copy
        } else {
            Transfer::Move
        },
        None,
        &BTreeSet::new(),
        None,
    )
    .map(|(count, group, _)| (count, group))
}

fn geometry(entry: &Value) -> Result<([f64; 2], f64)> {
    let v = &entry["geometry"];
    let origin = [
        v["origin"][0]
            .as_f64()
            .ok_or_else(|| invalid("layer geometry origin missing"))?,
        v["origin"][1]
            .as_f64()
            .ok_or_else(|| invalid("layer geometry origin missing"))?,
    ];
    let scale = v["scale"]
        .as_f64()
        .filter(|v| v.is_finite() && *v > 0.)
        .ok_or_else(|| invalid("invalid layer geometry scale"))?;
    if origin.iter().any(|v| !v.is_finite()) {
        return Err(invalid("invalid layer geometry origin"));
    }
    Ok((origin, scale))
}
fn geometry_stats(group: &mut Value) -> Result<()> {
    let mut smart: Option<(f64, i64)> = None;
    let mut grids = vec![];
    let mut total = 0;
    for entry in group["layers"]
        .as_array_mut()
        .ok_or_else(|| invalid("selection layers missing"))?
    {
        let (origin, scale) = geometry(entry)?;
        let raw = n(&entry["clipboard"], "gridSize");
        let cell = pair(&entry["rect"])?;
        entry["worldOrigin"] = json!([
            origin[0] + cell[0] as f64 * raw as f64 * scale,
            origin[1] + cell[1] as f64 * raw as f64 * scale
        ]);
        let count = layer_element_count(entry);
        total += count;
        if count > 0 {
            let scaled = raw as f64 * scale;
            grids.push(raw);
            if smart.is_none_or(|previous| scaled > previous.0) {
                smart = Some((scaled, raw));
            }
        }
    }
    let smart = smart.unwrap_or((1., 1));
    group["geometryAware"] = json!(true);
    group["scaledGridSize"] = json!(smart.0);
    group["gridSize"] = json!(smart.1);
    group["compatibleGrids"] = json!(grids.iter().all(|g| *g >= smart.1 || smart.1 % g == 0));
    group["elementCount"] = total.into();
    Ok(())
}

fn selection_bounds(a: [i64; 4], b: [i64; 4]) -> Result<[i64; 4]> {
    let mut bounds = [0; 4];
    for axis in 0..2 {
        let end = |r: [i64; 4]| {
            r[axis]
                .checked_add(r[axis + 2])
                .filter(|_| r[axis + 2] > 0)
                .ok_or_else(|| invalid("invalid selection dimensions"))
        };
        bounds[axis] = a[axis].min(b[axis]);
        bounds[axis + 2] = end(a)?
            .max(end(b)?)
            .checked_sub(bounds[axis])
            .ok_or_else(|| invalid("selection rectangle exceeds integer range"))?;
    }
    Ok(bounds)
}

// Layer rectangles are integer cells, but a scaled drag can leave the
// enclosing world rectangle between pixels. Use half-open world bounds.
fn world_span(group: &Value, axis: usize) -> Result<(f64, f64)> {
    let start = group["origin"][axis]
        .as_f64()
        .ok_or_else(|| invalid("selection coordinate missing"))?;
    let size = group["size"][axis]
        .as_f64()
        .ok_or_else(|| invalid("selection size missing"))?;
    let end = start + size;
    if !end.is_finite() || end <= start {
        return Err(invalid("invalid selection bounds"));
    }
    Ok((start, end))
}

fn extend_world_bounds(group: &mut Value, added: &Value) -> Result<()> {
    let coordinate = |n: f64| {
        if n.fract() == 0. && n == (n as i64) as f64 {
            Value::from(n as i64)
        } else {
            Value::from(n)
        }
    };
    for axis in 0..2 {
        let (a, a_end) = world_span(group, axis)?;
        let (b, b_end) = world_span(added, axis)?;
        let start = a.min(b);
        let size = a_end.max(b_end) - start;
        if !size.is_finite() || size <= 0. {
            return Err(invalid("invalid selection bounds"));
        }
        group["origin"][axis] = coordinate(start);
        group["size"][axis] = coordinate(size);
    }
    Ok(())
}

fn merge_selection_entries(first: &mut Value, second: Value) -> Result<()> {
    let rect = |entry: &Value| {
        let [x, y] = pair(&entry["rect"])?;
        Ok::<_, Error>([
            x,
            y,
            n(&entry["clipboard"], "width"),
            n(&entry["clipboard"], "height"),
        ])
    };
    let [x, y, width, height] = selection_bounds(rect(first)?, rect(&second)?)?;
    let [old_x, old_y] = pair(&first["rect"])?;
    let [ox, oy] = pair(&first["origin"])?;
    let grid = n(&first["clipboard"], "gridSize");
    let mut csv = if first["clipboard"]["type"] == "IntGrid" {
        let area = width
            .checked_mul(height)
            .filter(|area| *area <= MAX_LAYER_CELLS)
            .ok_or_else(|| invalid("clipboard allocation too large"))?;
        vec![json!(0); area as usize]
    } else {
        Vec::new()
    };
    let mut cells = Vec::new();
    let mut tiles = Vec::new();
    let mut entities = Vec::new();
    let mut points = Vec::new();
    let mut tile_cells = BTreeSet::new();
    let mut entity_ids = BTreeSet::new();
    let mut point_ids = BTreeSet::new();
    for entry in [&*first, &second] {
        let [left, top, old_width, old_height] = rect(entry)?;
        let [dx, dy] = [left - x, top - y];
        let clip = &entry["clipboard"];
        if let Some(mask) = entry["cellMask"].as_array().filter(|mask| !mask.is_empty()) {
            let source = clip["intGridCsv"]
                .as_array()
                .filter(|source| {
                    !csv.is_empty() && source.len() == (old_width * old_height) as usize
                })
                .ok_or_else(|| invalid("selection IntGrid size mismatch"))?;
            cells.reserve(mask.len());
            for cell in mask {
                let i = cell
                    .as_i64()
                    .filter(|&i| (0..source.len() as i64).contains(&i))
                    .ok_or_else(|| invalid("selection cell index invalid"))?;
                let index = ((i / old_width + dy) * width + i % old_width + dx) as usize;
                csv[index] = source[i as usize].clone();
                cells.push(index);
            }
        }
        let mut entry_tiles = BTreeSet::new();
        for tile in clip["gridTiles"].as_array().into_iter().flatten() {
            let [px, py] = pair(&tile["px"])?;
            let absolute = [px + dx * grid, py + dy * grid];
            if !tile_cells.contains(&absolute) {
                entry_tiles.insert(absolute);
                let mut tile = tile.clone();
                tile["px"] = json!(absolute);
                tiles.push(tile);
            }
        }
        tile_cells.extend(entry_tiles);
        for entity in clip["entityInstances"].as_array().into_iter().flatten() {
            if entity_ids.insert(entity["iid"].as_str().unwrap_or_default()) {
                let [px, py] = pair(&entity["px"])?;
                let mut entity = entity.clone();
                entity["px"] = json!([px + dx * grid, py + dy * grid]);
                entities.push(entity);
            }
        }
        for point in entry["points"].as_array().into_iter().flatten() {
            if point_ids.insert((
                point["entityIid"].as_str().unwrap_or_default(),
                n(point, "fieldDefUid"),
                n(point, "arrayIndex"),
            )) {
                points.push(point.clone());
            }
        }
    }
    let clipboard = &mut first["clipboard"];
    clipboard["origin"] = json!([x, y]);
    clipboard["width"] = json!(width);
    clipboard["height"] = json!(height);
    if !csv.is_empty() {
        clipboard["intGridCsv"] = Value::Array(csv);
        cells.sort_unstable();
        cells.dedup();
    }
    clipboard["gridTiles"] = Value::Array(tiles);
    clipboard["entityInstances"] = Value::Array(entities);
    first["origin"] = json!([ox + (x - old_x) * grid, oy + (y - old_y) * grid]);
    first["rect"] = json!([x, y, width, height]);
    first["cellMask"] = cells.into();
    first["points"] = Value::Array(points);
    Ok(())
}

impl Project {
    /// Add freshly captured elements to a selection, keeping cells and object identities unique.
    pub fn append_selection_group(
        &self,
        key: LevelKey,
        previous: &Value,
        mut added: Value,
        geometries: &Value,
    ) -> Result<Value> {
        let mut group = self.refresh_selection_group_geometry(key, previous, geometries)?;
        let entries = group["layers"].as_array_mut().expect("group layers");
        let added_entries = added["layers"]
            .as_array_mut()
            .ok_or_else(|| invalid("selection layers missing"))?;
        for entry in std::mem::take(added_entries) {
            if selection_layer_is_empty(&entry) {
                continue;
            }
            if let Some(first) = entries
                .iter_mut()
                .find(|existing| existing["layerDefUid"] == entry["layerDefUid"])
            {
                merge_selection_entries(first, entry)?;
            } else {
                entries.push(entry);
            }
        }
        extend_world_bounds(&mut group, &added)?;
        let mut rects = group["originalRects"]
            .as_array_mut()
            .map(std::mem::take)
            .unwrap_or_default();
        if let Some(more) = added["originalRects"].as_array_mut() {
            rects.append(more);
        }
        group["originalRects"] = Value::Array(rects);
        group["emptySpace"] = json!(group["emptySpace"] == true || added["emptySpace"] == true);
        geometry_stats(&mut group)?;
        Ok(group)
    }

    /// Capture per-layer cell rectangles computed with the renderer's current camera transform.
    pub fn copy_selection_group_from_regions(
        &self,
        key: LevelKey,
        regions: &Value,
        bounds_px: [i32; 4],
    ) -> Result<Value> {
        let mut group = empty_group(self, key, bounds_px)?;
        let mut entries = vec![];
        let mut seen = BTreeSet::new();
        for region in regions
            .as_array()
            .ok_or_else(|| invalid("selection regions must be an array"))?
        {
            let index = region["layerIndex"]
                .as_u64()
                .ok_or_else(|| invalid("selection layer index missing"))?
                as usize;
            if !seen.insert(index) {
                continue;
            }
            let layer = self
                .layer(key, index)
                .ok_or_else(|| invalid("selection layer missing"))?;
            let g = grid(layer)?;
            let [x, y] = pair(&region["rect"])?;
            let w = region["rect"][2]
                .as_i64()
                .ok_or_else(|| invalid("selection width missing"))?;
            let h = region["rect"][3]
                .as_i64()
                .ok_or_else(|| invalid("selection height missing"))?;
            let rect = [
                x * g + n(layer, "__pxTotalOffsetX"),
                y * g + n(layer, "__pxTotalOffsetY"),
                w * g,
                h * g,
            ];
            let mut r = [0i32; 4];
            for (dst, v) in r.iter_mut().zip(rect) {
                *dst = i32::try_from(v)
                    .map_err(|_| invalid("selection rectangle exceeds integer range"))?;
            }
            crate::selection::rect_valid(r)?;
            if let Some(mut entry) = capture_layer(self, key, index, r, region["all"] == true)? {
                entry["geometry"] = region["geometry"].clone();
                geometry(&entry)?;
                entries.push(entry);
            }
        }
        group["layers"] = Value::Array(entries);
        geometry_stats(&mut group)?;
        let level = self.level(key).ok_or_else(|| invalid("level not loaded"))?;
        group["originalRects"] = if group["elementCount"] == 0 {
            json!([])
        } else {
            json!([{
                "leftPx": bounds_px[0].max(0),
                "rightPx": (i64::from(bounds_px[0]) + i64::from(bounds_px[2]) - 1).min(n(level, "pxWid")),
                "topPx": bounds_px[1].max(0),
                "bottomPx": (i64::from(bounds_px[1]) + i64::from(bounds_px[3]) - 1).min(n(level, "pxHei"))
            }])
        };
        Ok(group)
    }
    pub fn refresh_selection_group_geometry(
        &self,
        key: LevelKey,
        group: &Value,
        geometries: &Value,
    ) -> Result<Value> {
        let mut group = group.clone();
        self.refresh_selection_entries(key, &mut group)?;
        for entry in group["layers"].as_array_mut().expect("group layers") {
            let geo = geometries
                .as_array()
                .and_then(|gs| gs.iter().find(|g| g["layerDefUid"] == entry["layerDefUid"]))
                .ok_or_else(|| invalid("selected layer geometry missing"))?;
            entry["geometry"] = geo.clone();
        }
        geometry_stats(&mut group)?;
        Ok(group)
    }
    pub fn move_entity_selection_freely_with_geometry(
        &mut self,
        key: LevelKey,
        group: &Value,
        delta_world: [f64; 2],
        geometries: &Value,
    ) -> Result<Value> {
        self.edit_document(|p| {
            let group = p.refresh_selection_group_geometry(key, group, geometries)?;
            if !selection_group_is_entity_only(&group) {
                return Err(invalid("free movement requires an entity-only selection"));
            }
            apply_geometry(
                p,
                key,
                &group,
                delta_world,
                geometries,
                [false, false],
                false,
                Transfer::Move,
                true,
                None,
                true,
            )
            .map(|(group, _)| group)
        })
    }

    /// Geometry records cover all destination layers; `visible: false` excludes
    /// a layer from empty-space arrival cleanup, independently of selectability.
    pub fn move_selection_group_with_geometry(
        &mut self,
        key: LevelKey,
        group: &Value,
        delta_world: [f64; 2],
        geometries: &Value,
        flip_x: bool,
        flip_y: bool,
    ) -> Result<Value> {
        self.edit_document(|p| {
            let group = p.refresh_selection_group_geometry(key, group, geometries)?;
            apply_geometry(
                p,
                key,
                &group,
                delta_world,
                geometries,
                [flip_x, flip_y],
                false,
                Transfer::Move,
                false,
                None,
                true,
            )
            .map(|(group, _)| group)
        })
    }
    #[allow(clippy::too_many_arguments)]
    pub fn paste_selection_group_with_geometry(
        &mut self,
        key: LevelKey,
        group: &Value,
        origin_world: [f64; 2],
        geometries: &Value,
        flip_x: bool,
        flip_y: bool,
        stack: bool,
    ) -> Result<Value> {
        self.paste_group_geometry(
            key,
            group,
            origin_world,
            geometries,
            [flip_x, flip_y],
            stack,
            None,
        )
    }

    /// Finish a local cut once, keeping the identities of removed instances.
    /// An ordinary paste always allocates new identities.
    pub fn paste_cut_selection_group_with_geometry(
        &mut self,
        key: LevelKey,
        group: &Value,
        origin_world: [f64; 2],
        geometries: &Value,
        stack: bool,
    ) -> Result<Value> {
        self.paste_group_geometry(
            key,
            group,
            origin_world,
            geometries,
            [false; 2],
            stack,
            Some(&CutLinks::default()),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn paste_group_geometry(
        &mut self,
        key: LevelKey,
        group: &Value,
        origin_world: [f64; 2],
        geometries: &Value,
        flips: [bool; 2],
        stack: bool,
        links: Option<&CutLinks>,
    ) -> Result<Value> {
        self.edit_document(|p| {
            let mut group = paste_geometry(group, geometries)?;
            // The refreshed selection belongs to the destination, even across levels.
            group["levelIid"] =
                p.level(key).ok_or_else(|| invalid("level not loaded"))?["iid"].clone();
            let delta = [
                origin_world[0] - group["origin"][0].as_f64().unwrap_or(0.),
                origin_world[1] - group["origin"][1].as_f64().unwrap_or(0.),
            ];
            let transfer = if links.is_some() {
                Transfer::Cut
            } else {
                Transfer::Copy
            };
            let (mut out, _) = apply_geometry(
                p, key, &group, delta, geometries, flips, stack, transfer, false, None, true,
            )?;
            if let Some(links) = links
                && links.restore(p, key, &selected_ids(&out))?
            {
                p.refresh_selection_entries(key, &mut out)?;
            }
            Ok(out)
        })
    }

    /// Apply a tool drag together with immediate rule updates. The caller settles
    /// the delayed generated layers before publishing the edit's history entry.
    #[allow(clippy::too_many_arguments)]
    pub fn drag_selection_group_with_geometry(
        &mut self,
        key: LevelKey,
        group: &Value,
        delta: [f64; 2],
        geometries: &Value,
        copy: bool,
        free_entities: bool,
        pending: Option<&mut DeferredAutoLayers>,
    ) -> Result<Value> {
        self.drag_selection_group_with_report(
            key,
            group,
            delta,
            geometries,
            copy,
            free_entities,
            pending,
        )
        .map(|(group, _)| group)
    }

    /// Apply a drag and return the selection and its user-facing notices.
    #[allow(clippy::too_many_arguments)]
    pub fn drag_selection_group_with_report(
        &mut self,
        key: LevelKey,
        group: &Value,
        delta: [f64; 2],
        geometries: &Value,
        copy: bool,
        free_entities: bool,
        pending: Option<&mut DeferredAutoLayers>,
    ) -> Result<(Value, SelectionDragReport)> {
        let mut candidate = self.clone();
        let group = if copy {
            paste_geometry(group, geometries)?
        } else {
            candidate.refresh_selection_group_geometry(key, group, geometries)?
        };
        let free_entities = free_entities && !copy;
        if free_entities && !selection_group_is_entity_only(&group) {
            return Err(invalid("free movement requires an entity-only selection"));
        }
        let mut report = SelectionDragReport::default();
        let (next, removed) = apply_geometry(
            &mut candidate,
            key,
            &group,
            delta,
            geometries,
            [false; 2],
            copy,
            if copy { Transfer::Copy } else { Transfer::Move },
            free_entities,
            copy.then_some(&mut report.copy_limits),
            pending.is_none(),
        )?;
        report.out_of_bounds = removed;
        if let Some(pending) = pending {
            let old = self
                .level(key)
                .and_then(|level| level["layerInstances"].as_array())
                .ok_or_else(|| invalid("selection layers missing"))?;
            let new = candidate
                .level(key)
                .and_then(|level| level["layerInstances"].as_array())
                .ok_or_else(|| invalid("selection layers missing"))?;
            let changed = old
                .iter()
                .zip(new)
                .filter_map(|(before, after)| {
                    let uid = after["layerDefUid"].as_i64()?;
                    (before["intGridCsv"] != after["intGridCsv"]
                        || before["gridTiles"] != after["gridTiles"])
                        .then_some(uid)
                })
                .collect();
            candidate.update_auto_layers_after_selection(key, &changed, Some(pending))?;
        }
        *self = candidate;
        Ok((next, report))
    }
}

fn drag_copy_limits(
    p: &Project,
    key: LevelKey,
    group: &Value,
    delta: [f64; 2],
    warnings: &mut Vec<(i64, String)>,
) -> Result<BTreeSet<String>> {
    let mut move_originals = BTreeSet::new();
    let mut counts = BTreeMap::new();
    for entry in group["layers"].as_array().into_iter().flatten() {
        let Some(entities) = entry["clipboard"]["entityInstances"].as_array() else {
            continue;
        };
        if entities.is_empty() {
            continue;
        }
        let index = layer_index(p, key, entry)?;
        let layer = p.layer(key, index).expect("selected layer");
        let origin = pair(&entry["origin"])?;
        let shift = [
            origin[0] - n(layer, "__pxTotalOffsetX") + delta[0].trunc() as i64,
            origin[1] - n(layer, "__pxTotalOffsetY") + delta[1].trunc() as i64,
        ];
        for entity in entities {
            let uid = n(entity, "defUid");
            let def = p
                .definition("entities", uid)
                .ok_or_else(|| invalid("clipboard entity definition missing"))?;
            let maximum = n(def, "maxCount");
            if maximum <= 0 {
                continue;
            }
            let scope = def["limitScope"].as_str().unwrap_or("PerLevel");
            let count = match counts.entry((uid, (scope == "PerLayer").then_some(index))) {
                std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
                std::collections::btree_map::Entry::Vacant(entry) => entry.insert(
                    crate::selection::entity_count_in_limit_scope(p, key, index, uid, scope)?,
                ),
            };
            let [x, y] = pair(&entity["px"])?;
            let mut destination = entity.clone();
            destination["px"] = json!([x + shift[0], y + shift[1]]);
            let in_bounds = def["allowOutOfBounds"] == true
                || !crate::workflow::entity_out_of_layer_bounds(p, layer, &destination);
            if *count >= maximum as usize {
                let id = entity["iid"]
                    .as_str()
                    .ok_or_else(|| invalid("entity IID missing"))?;
                move_originals.insert(id.to_owned());
                warnings.push((
                    maximum,
                    def["identifier"].as_str().unwrap_or_default().to_owned(),
                ));
                if !in_bounds {
                    *count -= 1;
                }
            } else if in_bounds {
                *count += 1;
            }
        }
    }
    Ok(move_originals)
}

fn paste_geometry(group: &Value, geometries: &Value) -> Result<Value> {
    let mut group = group.clone();
    for entry in group["layers"]
        .as_array_mut()
        .ok_or_else(|| invalid("selection layers missing"))?
    {
        if let Some(geo) = geometries
            .as_array()
            .and_then(|gs| gs.iter().find(|g| g["layerDefUid"] == entry["layerDefUid"]))
        {
            entry["geometry"] = geo.clone();
        }
    }
    geometry_stats(&mut group)?;
    Ok(group)
}

fn clear_arrival_tiles(
    tiles: &mut Vec<Value>,
    grid: i64,
    mut bounds: impl Iterator<Item = [i64; 4]>,
) -> bool {
    if tiles.is_empty() {
        return false;
    }
    let Some(first) = bounds.next() else {
        return false;
    };
    let multiple;
    let bounds = if let Some(second) = bounds.next() {
        multiple = [first, second]
            .into_iter()
            .chain(bounds)
            .collect::<Vec<_>>();
        multiple.as_slice()
    } else {
        std::slice::from_ref(&first)
    };
    // A scattered selection can have many tiny rectangles. Index their cells
    // only when visiting them costs at most one pass over the destination.
    // Large or off-layer rectangles must never dictate the allocation size.
    let area = bounds
        .iter()
        .fold(0_i64, |total, &[left, top, right, bottom]| {
            total.saturating_add(
                right
                    .saturating_sub(left)
                    .saturating_mul(bottom.saturating_sub(top)),
            )
        });
    let indexed = (bounds.len() > 1 && area <= tiles.len() as i64).then(|| {
        let mut cells = HashSet::with_capacity(area as usize);
        for &[left, top, right, bottom] in bounds {
            for y in top..bottom {
                for x in left..right {
                    cells.insert((x, y));
                }
            }
        }
        cells
    });
    let before = tiles.len();
    tiles.retain(|tile| {
        let px = &tile["px"];
        let x = px[0].as_i64().unwrap_or(0) / grid;
        let y = px[1].as_i64().unwrap_or(0) / grid;
        match &indexed {
            Some(cells) => !cells.contains(&(x, y)),
            None => !bounds.iter().any(|&[left, top, right, bottom]| {
                x >= left && x < right && y >= top && y < bottom
            }),
        }
    });
    before != tiles.len()
}

/// Source originalRects are level-space pixels, deliberately converted with
/// raw layer offsets/grid (not the layer's parallax render geometry).
fn clear_arrival_rectangles(
    p: &mut Project,
    key: LevelKey,
    group: &mut Value,
    delta: [f64; 2],
    geometries: &Value,
    mut sources: Option<&mut BTreeSet<i64>>,
) -> Result<()> {
    let mut rects = match group.get_mut("originalRects").map(std::mem::take) {
        Some(Value::Array(rects)) => rects,
        Some(_) => return Err(invalid("selection rectangles missing")),
        None => {
            let (left, right) = world_span(group, 0)?;
            let (top, bottom) = world_span(group, 1)?;
            vec![json!({"leftPx":left,"rightPx":right-1.,"topPx":top,"bottomPx":bottom-1.})]
        }
    };
    for rect in &mut rects {
        for (name, axis) in [("leftPx", 0), ("rightPx", 0), ("topPx", 1), ("bottomPx", 1)] {
            let value = rect[name]
                .as_f64()
                .filter(|v| v.is_finite())
                .ok_or_else(|| invalid("invalid selection rectangle"))?;
            rect[name] = json!(value + delta[axis]);
        }
    }
    for geo in geometries
        .as_array()
        .ok_or_else(|| invalid("layer geometries missing"))?
    {
        if geo["visible"] == false {
            continue;
        }
        let index = layer_index(p, key, geo)?;
        let layer = p.layer(key, index).expect("validated layer");
        if layer["visible"] == false
            || !matches!(layer["__type"].as_str(), Some("IntGrid" | "Tiles"))
        {
            continue;
        }
        let raw_grid = grid(layer)?;
        let grid = raw_grid as f64;
        let offset = [
            n(layer, "__pxTotalOffsetX") as f64,
            n(layer, "__pxTotalOffsetY") as f64,
        ];
        let width = n(layer, "__cWid");
        let height = n(layer, "__cHei");
        if rects.is_empty() {
            continue;
        }
        let bounds = rects.iter().filter_map(|rect| {
            let left = ((rect["leftPx"].as_f64().unwrap() - offset[0]) / grid).trunc() as i64;
            let right =
                ((rect["rightPx"].as_f64().unwrap() + 1. - offset[0]) / grid).trunc() as i64;
            let top = ((rect["topPx"].as_f64().unwrap() - offset[1]) / grid).trunc() as i64;
            let bottom =
                ((rect["bottomPx"].as_f64().unwrap() + 1. - offset[1]) / grid).trunc() as i64;
            (left < right && top < bottom).then_some([left, top, right, bottom])
        });
        let cleared = if layer["__type"] == "IntGrid" {
            p.edit_layer_presence(key, index, |layer, presence| {
                let csv = layer["intGridCsv"]
                    .as_array_mut()
                    .ok_or_else(|| invalid("IntGrid missing"))?;
                let mut cleared = false;
                for [left, top, right, bottom] in bounds {
                    for y in top.max(0)..bottom.min(height) {
                        for x in left.max(0)..right.min(width) {
                            if let Some(value) = csv.get_mut((y * width + x) as usize) {
                                cleared |= *value != 0;
                                presence.write((y * width + x) as usize, value, json!(0));
                            }
                        }
                    }
                }
                Ok(cleared)
            })?
        } else {
            p.layer_mut(key, index).expect("validated layer")["gridTiles"]
                .as_array_mut()
                .is_some_and(|tiles| clear_arrival_tiles(tiles, raw_grid, bounds))
        };
        if cleared
            && let Some(sources) = sources.as_deref_mut()
            && let Some(uid) = geo["layerDefUid"].as_i64()
        {
            sources.insert(uid);
        }
    }
    group["originalRects"] = Value::Array(rects);
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Transfer {
    Move,
    Copy,
    Cut,
}

impl Transfer {
    // A cut removes even the selected entity's points outside the marquee.
    // Reject a partial paste so the whole selection can be retried.
    fn point_in_bounds(self, [x, y]: [i64; 2], [width, height]: [i64; 2]) -> Result<bool> {
        let inside = x >= 0 && y >= 0 && x < width && y < height;
        if !inside && self == Self::Cut {
            return Err(invalid("cut points do not fit at this position"));
        }
        Ok(inside)
    }
}

#[allow(clippy::too_many_arguments)]
fn apply_geometry(
    p: &mut Project,
    key: LevelKey,
    group: &Value,
    delta: [f64; 2],
    geometries: &Value,
    flips: [bool; 2],
    stack: bool,
    transfer: Transfer,
    free_entities: bool,
    drag_warnings: Option<&mut Vec<(i64, String)>>,
    immediate: bool,
) -> Result<(Value, Vec<String>)> {
    if delta
        .iter()
        .any(|v| !v.is_finite() || v.abs() > i32::MAX as f64)
    {
        return Err(invalid("invalid selection movement"));
    }
    if selection_is_empty(group) {
        return Ok((group.clone(), vec![]));
    }
    let duplicate = transfer != Transfer::Move;
    if !duplicate && !free_entities && group["compatibleGrids"] == false {
        return Err(invalid("selection contains incompatible layer grid sizes"));
    }
    let smart = group["scaledGridSize"]
        .as_f64()
        .filter(|g| *g > 0.)
        .ok_or_else(|| invalid("selection scaled grid missing"))?;
    let move_originals = match drag_warnings {
        Some(warnings) => drag_copy_limits(p, key, group, delta, warnings)?,
        None => BTreeSet::new(),
    };
    let ids = selected_ids(group);
    if transfer == Transfer::Cut
        && !ids.is_empty()
        && p.iter_entities()
            .any(|m| m.entity["iid"].as_str().is_some_and(|id| ids.contains(id)))
    {
        return Err(invalid("cut entity already exists"));
    }
    let remaps = if duplicate {
        ids.iter()
            .filter(|id| !move_originals.contains(*id))
            .map(|id| {
                (
                    id.clone(),
                    if transfer == Transfer::Cut {
                        json!(id)
                    } else {
                        iid()
                    },
                )
            })
            .collect()
    } else {
        BTreeMap::new()
    };
    if !duplicate {
        delete(p, key, group, false)?;
    }
    let mut out = group.clone();
    let mut sources = immediate.then(BTreeSet::new);
    let mut removed = BTreeSet::new();
    if group["emptySpace"] == true && !free_entities {
        clear_arrival_rectangles(p, key, &mut out, delta, geometries, sources.as_mut())?;
    }
    let mut entries = vec![];
    let mut out_of_bounds = vec![];
    for original in group["layers"]
        .as_array()
        .ok_or_else(|| invalid("selection layers missing"))?
    {
        let raw = n(&original["clipboard"], "gridSize");
        let (_, scale) = geometry(original)?;
        let scaled = raw as f64 * scale;
        let origin = pair(&original["origin"])?;
        let size = [
            n(&original["clipboard"], "width") * raw,
            n(&original["clipboard"], "height") * raw,
        ];
        let index = layer_index(p, key, original)?;
        let is_entity = p.layer(key, index).expect("selected layer")["__type"] == "Entities";
        let point_delta = delta.map(|d| (d / scaled).trunc() as i64 * raw);
        let raw_delta = if is_entity {
            delta.map(|d| d.trunc() as i64)
        } else {
            delta.map(|d| (d / smart).trunc() as i64 * (smart / scaled).trunc() as i64 * raw)
        };
        let mut material = original.clone();
        material["points"] = Value::Array(if duplicate {
            original["points"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|pt| pt["entityIid"].as_str().is_some_and(|id| ids.contains(id)))
                .cloned()
                .collect::<Vec<_>>()
        } else {
            vec![]
        });
        material["pointTranslation"] = json!(point_delta);
        let mut one = json!({"type":"SelectionGroup","levelIid":group["levelIid"],"origin":origin,"size":size,"emptySpace":false});
        one["layers"] = Value::Array(vec![material]);
        let (_, mut result, removed_entities) = apply_deferred(
            p,
            key,
            &one,
            [origin[0] + raw_delta[0], origin[1] + raw_delta[1]],
            flips,
            stack,
            transfer,
            Some(&remaps),
            &move_originals,
            Some(&mut removed),
        )?;
        out_of_bounds.extend(removed_entities);
        let mut entry = result["layers"][0].take();
        entry
            .as_object_mut()
            .expect("group entry")
            .remove("pointTranslation");
        if original["points"].as_array().is_none_or(Vec::is_empty) {
            entries.push(entry);
            continue;
        }
        let mut point_entry = original.clone();
        point_entry["clipboard"]["entityInstances"] = json!([]);
        point_entry["clipboard"]["gridTiles"] = json!([]);
        point_entry["clipboard"]["intGridCsv"] = json!([]);
        point_entry["cellMask"] = json!([]);
        // Copied owners already carried their points. Moved owners that fell
        // outside the level no longer have fields to edit.
        let skip_owners = if duplicate { &ids } else { &removed };
        if !skip_owners.is_empty() {
            point_entry["points"]
                .as_array_mut()
                .expect("selection points")
                .retain(|pt| {
                    !pt["entityIid"]
                        .as_str()
                        .is_some_and(|id| skip_owners.contains(id))
                });
        }
        one["layers"][0] = point_entry;
        let (_, mut result, removed_points) = apply_deferred(
            p,
            key,
            &one,
            [origin[0] + point_delta[0], origin[1] + point_delta[1]],
            flips,
            stack,
            transfer,
            Some(&remaps),
            &move_originals,
            Some(&mut removed),
        )?;
        out_of_bounds.extend(removed_points);
        if let Some(points) = result["layers"][0]["points"].as_array_mut() {
            entry["points"]
                .as_array_mut()
                .expect("selection points")
                .append(points);
        }
        entries.push(entry);
    }
    // Cut/paste preserves IIDs and may change their level or layer.
    let targets = if transfer == Transfer::Cut {
        ids.clone()
    } else {
        removed
    };
    refresh_selection_level(p, key, group, sources, targets)?;
    out["layers"] = Value::Array(entries);
    out["origin"] = json!([
        group["origin"][0].as_f64().unwrap_or(0.) + delta[0],
        group["origin"][1].as_f64().unwrap_or(0.) + delta[1]
    ]);
    p.refresh_selection_entries(key, &mut out)?;
    if transfer == Transfer::Cut && selected_ids(&out) != ids {
        // edit_document will roll back any partial paste and destination clears.
        return Err(invalid("cut entities do not fit at this position"));
    }
    geometry_stats(&mut out)?;
    Ok((out, out_of_bounds))
}
