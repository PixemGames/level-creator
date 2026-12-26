//! Free-layout edits use the same world-space coordinates for both source and
//! destination. Never duplicate an entity IID, even temporarily in the project.
use super::*;
use crate::grid_presence::GridPresences;
use serde_json::Value;

#[derive(Clone, Debug)]
pub struct SplitConflict {
    pub name: String,
    /// Local pixels, including the layer offset.
    pub rect: [f32; 4],
    pub path: Vec<[f32; 2]>,
}

#[derive(Clone, Copy)]
struct Bounds {
    start: [i64; 2],
    end: [i64; 2],
}

fn integer(v: &Value) -> Result<i64> {
    v.as_i64()
        .filter(|n| i32::try_from(*n).is_ok())
        .ok_or_else(|| invalid("Invalid level geometry"))
}

impl Bounds {
    fn read(level: &Value) -> Result<Self> {
        let start = [integer(&level["worldX"])?, integer(&level["worldY"])?];
        let size = [integer(&level["pxWid"])?, integer(&level["pxHei"])?];
        if size.iter().any(|&n| n <= 0) {
            return Err(invalid("Invalid level geometry"));
        }
        Ok(Self {
            start,
            end: std::array::from_fn(|i| start[i] + size[i]),
        })
    }
    fn size(self, axis: usize) -> i64 {
        self.end[axis] - self.start[axis]
    }
    fn intersects(self, other: Self) -> bool {
        (0..2).all(|i| self.end[i] > other.start[i] && self.start[i] < other.end[i])
    }
    fn split(self, axis: usize, at: i64) -> Result<[Self; 2]> {
        if at <= 0 || at >= self.size(axis) || self.start[axis] + at > i32::MAX as i64 {
            return Err(invalid("Choose a grid line inside the level"));
        }
        let mut pieces = [self; 2];
        pieces[0].end[axis] = self.start[axis] + at;
        pieces[1].start[axis] = self.start[axis] + at;
        Ok(pieces)
    }
}

fn array(v: &Value) -> Result<&[Value]> {
    v.as_array()
        .map(Vec::as_slice)
        .ok_or_else(|| invalid("Incomplete layer data"))
}
fn grid(layer: &Value) -> Result<i64> {
    integer(&layer["__gridSize"]).and_then(|g| {
        if g > 0 {
            Ok(g)
        } else {
            Err(invalid("Invalid grid size"))
        }
    })
}
fn offset_component(layer: &Value, key: &str) -> Result<i64> {
    match &layer[key] {
        Value::Null => Ok(0),
        value => integer(value),
    }
}
fn offset(layer: &Value) -> Result<[i64; 2]> {
    Ok([
        offset_component(layer, "__pxTotalOffsetX")?,
        offset_component(layer, "__pxTotalOffsetY")?,
    ])
}
fn actor_rect(e: &Value, ofs: [i64; 2]) -> Result<[f64; 4]> {
    let w = integer(&e["width"])? as f64;
    let h = integer(&e["height"])? as f64;
    if w <= 0. || h <= 0. {
        return Err(invalid("Invalid entity size"));
    }
    let x = (integer(&e["px"][0])? + ofs[0]) as f64 - w * e["__pivot"][0].as_f64().unwrap_or(0.);
    let y = (integer(&e["px"][1])? + ofs[1]) as f64 - h * e["__pivot"][1].as_f64().unwrap_or(0.);
    Ok([x, y, w, h])
}
fn points(field: &Value) -> Result<&[Value]> {
    let v = &field["__value"];
    match field["__type"].as_str() {
        Some("Point") if !v.is_null() => Ok(std::slice::from_ref(v)),
        Some("Array<Point>") if !v.is_null() => array(v),
        _ => Ok(&[]),
    }
}
fn coords(p: &Value) -> Result<[i64; 2]> {
    Ok([integer(&p["cx"])?, integer(&p["cy"])?])
}

impl Project {
    fn free_level(&self, key: LevelKey) -> Result<&Value> {
        if container(self, key.world)?["worldLayout"]
            .as_str()
            .unwrap_or("Free")
            != "Free"
        {
            return Err(invalid("Only Free layout supports this operation"));
        }
        self.level_summary(key)
            .ok_or_else(|| invalid("Level not found"))
    }
    fn partition_grid(&self) -> i64 {
        self.json["defaultGridSize"].as_i64().unwrap_or(16).max(1)
    }

    /// at is a local pixel coordinate. A pivot on an edge belongs to the
    /// rectangle it anchors, not the row or column across the cut.
    pub fn split_conflicts(
        &self,
        key: LevelKey,
        vertical: bool,
        at: i64,
    ) -> Result<Vec<SplitConflict>> {
        let level = self.free_level(key)?;
        let axis = usize::from(!vertical);
        Bounds::read(level)?.split(axis, at)?;
        if at % self.partition_grid() != 0 {
            return Err(invalid("Choose a grid line inside the level"));
        }
        let mut found = Vec::new();
        for l in array(&level["layerInstances"])? {
            if l["__type"] != "Entities" {
                continue;
            }
            let g = grid(l)?;
            let ofs = offset(l)?;
            for e in array(&l["entityInstances"])? {
                let r = actor_rect(e, ofs)?;
                let crosses = r[axis] < at as f64 && r[axis] + r[axis + 2] > at as f64;
                let far = r[axis] >= at as f64;
                let mut path = vec![];
                for f in array(&e["fieldInstances"])? {
                    let start = path.len();
                    let mut blocked = false;
                    for p in points(f)?.iter().filter(|p| !p.is_null()) {
                        let xy = coords(p)?;
                        let center: [f64; 2] =
                            std::array::from_fn(|i| (xy[i] * g + ofs[i]) as f64 + g as f64 * 0.5);
                        blocked |= (center[axis] >= at as f64) != far;
                        path.push(center.map(|v| v as f32));
                    }
                    if !blocked {
                        path.truncate(start);
                    }
                }
                if crosses || !path.is_empty() {
                    found.push(SplitConflict {
                        name: e["__identifier"].as_str().unwrap_or("Entity").into(),
                        rect: r.map(|v| v as f32),
                        path,
                    });
                }
            }
        }
        // A coarser painted layer (e.g. parallax art) cannot be clipped
        // between grid lines. Empty layers never constrain a cut. Only
        // resolve tile buffers when a layer actually needs this check.
        if found.is_empty() {
            for (index, layer) in array(&level["layerInstances"])?.iter().enumerate() {
                if !matches!(layer["__type"].as_str(), Some("Tiles" | "IntGrid")) {
                    continue;
                }
                let g = grid(layer)?;
                let offset = offset_component(layer, ["pxOffsetX", "pxOffsetY"][axis])?;
                if (at - offset) % g == 0 {
                    continue;
                }
                let painted = if let Some(packed) =
                    self.world_layers(key).and_then(|ls| ls.get(index))
                {
                    !packed.manual.is_empty()
                        || (layer["__type"] == "IntGrid" && packed.cells.iter().any(|&v| v != 0))
                } else {
                    !array(&layer["gridTiles"])?.is_empty()
                        || (layer["__type"] == "IntGrid"
                            && array(&layer["intGridCsv"])?.iter().any(|v| *v != 0))
                };
                if painted {
                    if offset != 0 {
                        return Err(invalid("Painted grids are not aligned"));
                    }
                    return Err(invalid(&format!("Align cut to grid: {g} px")));
                }
            }
        }
        Ok(found)
    }

    /// Check the entire bounding rectangle, including gaps between disjoint levels.
    pub fn merge_bounds(&self, a: LevelKey, b: LevelKey) -> Result<[i64; 4]> {
        let first = self.free_level(a)?;
        let second = self.free_level(b)?;
        let depth = |level: &Value| level["worldDepth"].as_i64().unwrap_or(0);
        if a == b || a.world != b.world || depth(first) != depth(second) {
            return Err(invalid("Select two levels on the same world depth"));
        }
        let x = Bounds::read(first)?;
        let y = Bounds::read(second)?;
        if x.intersects(y) {
            return Err(invalid("The two levels overlap"));
        }
        let result = Bounds {
            start: std::array::from_fn(|i| x.start[i].min(y.start[i])),
            end: std::array::from_fn(|i| x.end[i].max(y.end[i])),
        };
        for (k, l) in self.level_summaries_in_world(a.world) {
            if k != a && k != b && depth(first) == depth(l) && result.intersects(Bounds::read(l)?) {
                return Err(invalid(&format!(
                    "Another level occupies the merged area: {}",
                    l["identifier"].as_str().unwrap_or("")
                )));
            }
        }
        let w = result.size(0);
        let h = result.size(1);
        if w > i32::MAX as i64 || h > i32::MAX as i64 {
            return Err(invalid("Merged level is too large"));
        }
        for l in array(&first["layerInstances"])? {
            let g = grid(l)?;
            if ((w + g - 1) / g) * ((h + g - 1) / g) > MAX_LAYER_CELLS {
                return Err(invalid("Merged level is too large"));
            }
        }
        Ok([result.start[0], result.start[1], w, h])
    }

    pub fn split_level(
        &mut self,
        key: LevelKey,
        vertical: bool,
        at: i64,
        keep_far: bool,
        name: &str,
    ) -> Result<LevelKey> {
        unique_level(self, name)?;
        if !self.split_conflicts(key, vertical, at)?.is_empty() {
            return Err(invalid("The cut crosses an entity or path"));
        }
        let pieces = Bounds::read(self.free_level(key)?)?.split(usize::from(!vertical), at)?;
        self.edit_document(|p| {
            let uid = alloc_uid(p)?;
            let src = p.level(key).ok_or_else(|| invalid("Level not loaded"))?;
            let mut presence = p.grid_presence.clone();
            let mut fresh = compose(
                &[src],
                pieces[usize::from(!keep_far)],
                Some(uid),
                p.partition_grid(),
                &p.grid_presence,
                &mut presence,
            )?;
            let kept = compose(
                &[src],
                pieces[usize::from(keep_far)],
                None,
                p.partition_grid(),
                &p.grid_presence,
                &mut presence,
            )?;
            fresh["identifier"] = json!(name);
            p.grid_presence = presence;
            *p.level_mut(key).unwrap() = kept;
            let levels = levels_mut(p, key.world)?;
            let new = LevelKey {
                level: levels.len(),
                ..key
            };
            levels.push(fresh);
            p.refresh_derived_data()?;
            p.rebuild_auto_layers(key)?;
            p.rebuild_auto_layers(new)?;
            Ok(new)
        })
    }

    pub fn merge_levels(
        &mut self,
        keep: LevelKey,
        other: LevelKey,
        name: &str,
    ) -> Result<LevelKey> {
        let [x, y, w, h] = self.merge_bounds(keep, other)?;
        if self.free_level(keep)?["identifier"] != name
            && self.free_level(other)?["identifier"] != name
        {
            unique_level(self, name)?;
        }
        let area = Bounds {
            start: [x, y],
            end: [x + w, y + h],
        };
        self.edit_document(|p| {
            let a = p.level(keep).ok_or_else(|| invalid("Level not loaded"))?;
            let b = p.level(other).ok_or_else(|| invalid("Level not loaded"))?;
            let mut presence = p.grid_presence.clone();
            let mut merged = compose(
                &[a, b],
                area,
                None,
                p.partition_grid(),
                &p.grid_presence,
                &mut presence,
            )?;
            merged["identifier"] = json!(name);
            for l in array(&b["layerInstances"])? {
                if let Some(id) = l["iid"].as_str() {
                    presence.remove(id);
                }
            }
            p.grid_presence = presence;
            *p.level_mut(keep).unwrap() = merged;
            let removed = levels_mut(p, other.world)?.remove(other.level);
            if let Some(path) = removed["externalRelPath"].as_str() {
                p.external_levels.discard(path);
            }
            let key = LevelKey {
                level: keep.level - usize::from(other.level < keep.level),
                ..keep
            };
            p.refresh_derived_data()?;
            p.rebuild_auto_layers(key)?;
            Ok(key)
        })
    }
}

// Copy metadata without cloning the original tile buffers for every output.
fn metadata(source: &Value, omit: &[&str]) -> Value {
    Value::Object(
        source
            .as_object()
            .unwrap()
            .iter()
            .filter(|(k, _)| !omit.contains(&k.as_str()))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
    )
}

// Level Points stay only in the piece containing them. Entity points must
// travel together with their owner. Keep the serialized editor wrappers in sync.
fn translate_field(
    f: &mut Value,
    delta: [i64; 2],
    size: [i64; 2],
    g: i64,
    level: bool,
) -> Result<()> {
    if !matches!(f["__type"].as_str(), Some("Point" | "Array<Point>")) || f["__value"].is_null() {
        return Ok(());
    }
    let mut values = vec![];
    let mut wrappers = vec![];
    for (i, p) in points(f)?.iter().enumerate() {
        if p.is_null() {
            values.push(Value::Null);
            wrappers.push(Value::Null);
            continue;
        }
        let mut xy = coords(p)?;
        for a in 0..2 {
            if delta[a] % g != 0 {
                return Err(invalid("Point grids are not aligned"));
            }
            xy[a] += delta[a] / g;
        }
        if level && (0..2).any(|a| xy[a] < 0 || xy[a] * g >= size[a]) {
            continue;
        }
        let mut wrapper = f["realEditorValues"][i].clone();
        if wrapper.is_null() {
            wrapper = json!({"id":"V_String","params":[""]});
        }
        let coordinate = wrapper
            .get_mut("params")
            .and_then(|v| v.get_mut(0))
            .ok_or_else(|| invalid("Invalid point editor value"))?;
        *coordinate = json!(format!("{},{}", xy[0], xy[1]));
        values.push(json!({"cx":xy[0],"cy":xy[1]}));
        wrappers.push(wrapper);
    }
    f["__value"] = if f["__type"] == "Point" {
        values.pop().unwrap_or(Value::Null)
    } else {
        Value::Array(values)
    };
    f["realEditorValues"] = Value::Array(wrappers);
    Ok(())
}

fn compose(
    sources: &[&Value],
    area: Bounds,
    uid: Option<i64>,
    default_grid: i64,
    old: &GridPresences,
    next: &mut GridPresences,
) -> Result<Value> {
    let template = sources[0];
    let mut out = metadata(template, &["layerInstances", "__neighbours"]);
    out["worldX"] = json!(area.start[0]);
    out["worldY"] = json!(area.start[1]);
    let size = [area.size(0), area.size(1)];
    // A split keeps the point only on its own side. On merge, prefer the retained level.
    if let Some((source, point)) = sources
        .iter()
        .find_map(|s| Project::playtest_position(s).map(|pt| (s, pt)))
    {
        let origin = Bounds::read(source)?.start;
        crate::playtest::translate(
            &mut out,
            point,
            [origin[0] - area.start[0], origin[1] - area.start[1]],
            size,
        )?;
    }
    out["pxWid"] = json!(size[0]);
    out["pxHei"] = json!(size[1]);
    out["useAutoIdentifier"] = json!(false);
    if let Some(id) = uid {
        out["uid"] = json!(id);
        out["iid"] = iid();
        out["externalRelPath"] = Value::Null;
    }
    for field in out["fieldInstances"].as_array_mut().into_iter().flatten() {
        // Rejoining a split level must recover its spawn even if it landed
        // in the other piece. An explicit point on the retained side wins.
        let mut owner = template;
        if field["__type"] == "Point"
            && field["__value"].is_null()
            && let Some(other) = sources.get(1)
            && let Some(value) = other["fieldInstances"].as_array().and_then(|fields| {
                fields
                    .iter()
                    .find(|f| f["defUid"] == field["defUid"] && !f["__value"].is_null())
            })
        {
            *field = value.clone();
            owner = other;
        }
        let origin = Bounds::read(owner)?.start;
        translate_field(
            field,
            [origin[0] - area.start[0], origin[1] - area.start[1]],
            size,
            default_grid,
            true,
        )?;
    }
    let layers = array(&template["layerInstances"])?;
    let mut outputs = Vec::with_capacity(layers.len());
    for base in layers {
        let mut dst = metadata(
            base,
            &[
                "intGridCsv",
                "gridTiles",
                "autoLayerTiles",
                "entityInstances",
            ],
        );
        if uid.is_some() {
            dst["iid"] = iid();
        }
        dst["levelId"] = out["uid"].clone();
        let g = grid(base)?;
        // A coarse backdrop may exist on only one side. Preserve its pixel
        // alignment even if the union starts between two backdrop cells.
        if base["__type"] == "Tiles" || (sources.len() == 1 && base["__type"] == "IntGrid") {
            for &source in sources {
                let Some(painted) = array(&source["layerInstances"])?.iter().find(|l| {
                    l["layerDefUid"] == base["layerDefUid"]
                        && (l["__type"] == "IntGrid"
                            || l["gridTiles"]
                                .as_array()
                                .is_some_and(|tiles| !tiles.is_empty()))
                }) else {
                    continue;
                };
                let start = Bounds::read(source)?.start;
                for (axis, (key, total)) in [
                    ("pxOffsetX", "__pxTotalOffsetX"),
                    ("pxOffsetY", "__pxTotalOffsetY"),
                ]
                .into_iter()
                .enumerate()
                {
                    let old = offset_component(painted, key)?;
                    let shift = start[axis] - area.start[axis];
                    let new = if shift == 0 { old } else { (old + shift) % g };
                    dst[key] = json!(new);
                    dst[total] = json!(offset(painted)?[axis] + new - old);
                }
                break;
            }
        }
        let width = layer_cell_extent(size[0], offset_component(&dst, "pxOffsetX")?, g);
        let height = layer_cell_extent(size[1], offset_component(&dst, "pxOffsetY")?, g);
        let count = width
            .checked_mul(height)
            .filter(|n| *n <= MAX_LAYER_CELLS)
            .ok_or_else(|| invalid("Merged level is too large"))?;
        dst["__cWid"] = json!(width);
        dst["__cHei"] = json!(height);
        let mut cells = if base["__type"] == "IntGrid" {
            vec![json!(0); count as usize]
        } else {
            vec![]
        };
        let mut presence = GridPresence::empty();
        let mut tiles = vec![];
        let mut entities = vec![];
        for &source in sources {
            let src_bounds = Bounds::read(source)?;
            let ls = array(&source["layerInstances"])?;
            let src = ls
                .iter()
                .find(|l| l["layerDefUid"] == base["layerDefUid"])
                .ok_or_else(|| invalid("Incompatible layers"))?;
            if ls.len() != layers.len() || src["__type"] != base["__type"] || grid(src)? != g {
                return Err(invalid("Incompatible layers"));
            }
            let ofs = offset(src)?;
            let target_ofs = offset(&dst)?;
            let delta: [i64; 2] = std::array::from_fn(|i| {
                src_bounds.start[i] - area.start[i] + ofs[i] - target_ofs[i]
            });
            let aligned = delta.iter().all(|d| d % g == 0);
            let inside = |x: i64, y: i64| x >= 0 && y >= 0 && x < width && y < height;
            if base["__type"] == "IntGrid" {
                let csv = array(&src["intGridCsv"])?;
                let ow = integer(&src["__cWid"])?;
                let oh = integer(&src["__cHei"])?;
                if ow < 0 || oh < 0 || ow * oh != csv.len() as i64 {
                    return Err(invalid("Incomplete layer data"));
                }
                if !aligned && csv.iter().any(|v| *v != 0) {
                    return Err(invalid("Painted grids are not aligned"));
                }
                let prev = src["iid"].as_str().and_then(|id| old.get(id));
                for (i, value) in csv.iter().enumerate() {
                    let x = i as i64 % ow + delta[0] / g;
                    let y = i as i64 / ow + delta[1] / g;
                    if !inside(x, y) {
                        if sources.len() > 1 && *value != 0 {
                            return Err(invalid("Painted grids are not aligned"));
                        }
                        continue;
                    }
                    let index = (y * width + x) as usize;
                    if *value == 0 {
                        if prev.is_none_or(|state| state.contains(i)) {
                            presence.set(index, true);
                        }
                    } else {
                        cells[index] = value.clone();
                    }
                }
            }
            let painted = array(&src["gridTiles"])?;
            if !painted.is_empty() && src["__tilesetDefUid"] != dst["__tilesetDefUid"] {
                if !tiles.is_empty() {
                    return Err(invalid("Painted layers use different tilesets"));
                }
                for key in ["overrideTilesetUid", "__tilesetDefUid", "__tilesetRelPath"] {
                    dst[key] = src[key].clone();
                }
            }
            for tile in painted {
                if !aligned {
                    return Err(invalid("Painted grids are not aligned"));
                }
                let x = integer(&tile["px"][0])? + delta[0];
                let y = integer(&tile["px"][1])? + delta[1];
                if !inside(x.div_euclid(g), y.div_euclid(g)) {
                    if sources.len() > 1 {
                        return Err(invalid("Painted grids are not aligned"));
                    }
                    continue;
                }
                let mut tile = tile.clone();
                tile["px"] = json!([x, y]);
                tile["d"] = json!([y / g * width + x / g]);
                tiles.push(tile);
            }
            for e in array(&src["entityInstances"])? {
                let r = actor_rect(e, ofs)?;
                // Only a new internal boundary partitions actors. Preserve
                // intentionally out-of-bounds actors at the outside edges.
                if (0..2).any(|i| {
                    let start = r[i] + src_bounds.start[i] as f64;
                    (area.start[i] > src_bounds.start[i] && start < area.start[i] as f64)
                        || (area.end[i] < src_bounds.end[i] && start >= area.end[i] as f64)
                }) {
                    continue;
                }
                let mut e = e.clone();
                e["px"] = json!([
                    integer(&e["px"][0])? + delta[0],
                    integer(&e["px"][1])? + delta[1]
                ]);
                for field in e["fieldInstances"].as_array_mut().into_iter().flatten() {
                    translate_field(field, delta, size, g, false)?;
                }
                entities.push(e);
            }
        }
        if base["__type"] == "IntGrid" {
            let id = dst["iid"]
                .as_str()
                .ok_or_else(|| invalid("Missing layer IID"))?;
            next.insert(id.into(), presence);
        }
        dst["intGridCsv"] = Value::Array(cells);
        dst["gridTiles"] = Value::Array(tiles);
        dst["entityInstances"] = Value::Array(entities);
        dst["autoLayerTiles"] = json!([]);
        outputs.push(dst);
    }
    out["layerInstances"] = Value::Array(outputs);
    Ok(out)
}
