//! Transactional document workflows. Unknown JSON members remain authoritative.
use crate::grid_presence::{GridPresence, GridPresences, update_presence};
use crate::{Error, LevelKey, Project, Result};
use serde_json::{Value, json};
use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::ops::Range;

pub(crate) const MAX_LAYER_CELLS: i64 = 16_777_216;

#[derive(Default)]
pub(crate) struct EntityReferences {
    // Entities in a layer share its layer, level, and world IIDs.
    locations: Vec<[Value; 3]>,
    by_iid: HashMap<String, (usize, OnceCell<Value>)>,
}

enum RefreshScope {
    All,
    Local(LevelKey),
    Removal(Option<LevelKey>),
    Entities {
        edited: HashSet<LevelKey>,
        targets: BTreeSet<String>,
    },
}

// Both editor wrappers and exported fields can hold an incoming link. Index
// level fields as well as entity fields, including arrays and nullable values.
pub(crate) fn reference_targets(level: &Value) -> BTreeSet<String> {
    reference_fields(level)
        .flat_map(|(_, field)| field_targets(field))
        .map(str::to_owned)
        .collect()
}

pub(crate) fn reference_fields(level: &Value) -> impl Iterator<Item = (&Value, &Value)> {
    let entities = level["layerInstances"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|l| l["entityInstances"].as_array().into_iter().flatten());
    std::iter::once(level).chain(entities).flat_map(|owner| {
        owner["fieldInstances"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|field| entity_ref_array(field).is_some())
            .map(move |field| (owner, field))
    })
}

pub(crate) fn field_targets(field: &Value) -> impl Iterator<Item = &str> {
    let value = &field["__value"];
    let values = value
        .as_array()
        .map_or(std::slice::from_ref(value), Vec::as_slice);
    let wrappers = field["realEditorValues"]
        .as_array()
        .into_iter()
        .flatten()
        .chain(field.get("realEditorValue"))
        .map(|v| &v["params"][0]);
    values.iter().chain(wrappers).filter_map(ref_iid)
}

impl EntityReferences {
    pub(crate) fn get(&self, iid: &str) -> Option<&Value> {
        let (location, reference) = self.by_iid.get(iid)?;
        Some(reference.get_or_init(|| {
            let [layer, level, world] = &self.locations[*location];
            json!({"entityIid":iid, "layerIid":layer, "levelIid":level, "worldIid":world})
        }))
    }

    fn contains_key(&self, iid: &str) -> bool {
        self.by_iid.contains_key(iid)
    }
}

pub(crate) fn invalid(message: &str) -> Error {
    Error::Invalid(message.into())
}
pub(crate) fn iid() -> Value {
    json!(uuid::Uuid::new_v4().to_string())
}
pub(crate) fn layer_cell_extent(pixels: i64, offset: i64, grid: i64) -> i64 {
    let span = pixels.saturating_sub(offset).max(0);
    span / grid + i64::from(span % grid != 0)
}
/// Fill the final JSON array directly. Passing a large Vec through json!
/// would serialize a second copy of every cell.
pub(crate) fn empty_int_grid(cells: usize) -> Result<Value> {
    let mut csv = Vec::new();
    csv.try_reserve_exact(cells)
        .map_err(|_| invalid("not enough memory for IntGrid layer"))?;
    csv.resize(cells, json!(0));
    Ok(Value::Array(csv))
}

/// Both callers check the destination allocation before moving any cells.
/// Grid-size changes discard the sparse zero mask, ordinary resizes translate it.
fn reflow_int_grid(
    layer: &mut Value,
    width: i64,
    count: i64,
    [dx, dy]: [i64; 2],
    presences: &mut GridPresences,
    reset_presence: bool,
) -> Result<()> {
    let old_width = layer["__cWid"].as_i64().unwrap_or(0);
    let iid = layer["iid"].as_str().map(str::to_owned);
    let old = layer["intGridCsv"]
        .as_array_mut()
        .ok_or_else(|| invalid("IntGrid missing"))?;
    let mut presence = GridPresence::empty();
    if old_width != width || old.len() != count as usize || dx != 0 || dy != 0 {
        let prev = iid.as_ref().and_then(|id| presences.get(id));
        let keep_zeros = !reset_presence && prev != Some(&presence);
        let mut cells = vec![json!(0); count as usize];
        let left = dx.saturating_neg().max(0);
        let dest = dx.max(0);
        let span = old_width.saturating_sub(left).min(width - dest);
        if span > 0 {
            for (row, source) in old.chunks_mut(old_width as usize).enumerate() {
                let y = row as i64 + dy;
                if y < 0 || y >= count / width || left >= source.len() as i64 {
                    continue;
                }
                let n = (span as usize).min(source.len() - left as usize);
                let start = (y * width + dest) as usize;
                let target = &mut cells[start..start + n];
                target.swap_with_slice(&mut source[left as usize..left as usize + n]);
                if keep_zeros {
                    let offset = row * old_width as usize + left as usize;
                    for (i, v) in target.iter().enumerate() {
                        if *v == 0 && prev.is_none_or(|state| state.contains(offset + i)) {
                            presence.set(start + i, true);
                        }
                    }
                }
            }
        }
        *old = cells;
    } else if !reset_presence {
        return Ok(());
    }
    if let Some(id) = iid {
        presences.insert(id, presence);
    }
    Ok(())
}

pub fn display_name(def: &Value) -> Option<&str> {
    def["levelEditor"]["displayName"]
        .as_str()
        .map(str::trim)
        .filter(|name| !name.is_empty())
}

pub fn set_display_name(def: &mut Value, name: &str) -> Result<()> {
    if !def.is_object() || def.get("levelEditor").is_some_and(|meta| !meta.is_object()) {
        return Err(Error::Invalid("Invalid level editor metadata".into()));
    }
    let name = name.trim();
    if !name.is_empty() {
        def["levelEditor"]["displayName"] = name.into();
    } else if let Some(meta) = def.get_mut("levelEditor").and_then(Value::as_object_mut)
        && meta.remove("displayName").is_some()
        && meta.is_empty()
    {
        def.as_object_mut().unwrap().remove("levelEditor");
    }
    Ok(())
}

pub fn valid_identifier(s: &str) -> bool {
    !s.is_empty()
        && s.chars()
            .enumerate()
            .all(|(i, c)| c == '_' || c.is_ascii_alphabetic() || (i > 0 && c.is_ascii_digit()))
}
pub fn check_identifier(input: &str) -> Result<()> {
    if valid_identifier(input) {
        Ok(())
    } else {
        Err(invalid(
            "Use only English letters, digits and underscores. Start with a letter or underscore. For other text, use Display name.",
        ))
    }
}
pub(crate) fn validate_grid_names(layer: &Value) -> Result<()> {
    for key in ["intGridValues", "intGridValuesGroups"] {
        for item in layer[key].as_array().into_iter().flatten() {
            if !item["identifier"].is_null() {
                check_identifier(item["identifier"].as_str().unwrap_or_default())?;
            }
        }
    }
    Ok(())
}
pub(crate) fn invalid_enum_identifier() -> Error {
    invalid(
        "Enum identifiers must use A-Z, a-z, 0-9 or _ and cannot start with a digit. Use Display name for other text.",
    )
}

pub(crate) fn first_available_uid(project: &Project) -> Result<i64> {
    fn max_uid(value: &Value) -> i64 {
        match value {
            Value::Object(map) => map
                .values()
                .map(max_uid)
                .max()
                .unwrap_or(-1)
                .max(map.get("uid").and_then(Value::as_i64).unwrap_or(-1)),
            Value::Array(values) => values.iter().map(max_uid).max().unwrap_or(-1),
            _ => -1,
        }
    }
    Ok(project
        .json
        .get("nextUid")
        .and_then(Value::as_i64)
        .unwrap_or(0)
        .max(
            project
                .native_root_values()
                .map(max_uid)
                .max()
                .unwrap_or(-1)
                .checked_add(1)
                .ok_or_else(|| invalid("UID overflow"))?,
        ))
}

pub(crate) fn alloc_uid(p: &mut Project) -> Result<i64> {
    Ok(alloc_uids(p, 1)?.start)
}

pub(crate) fn alloc_uids(p: &mut Project, count: usize) -> Result<Range<i64>> {
    if count == 0 {
        return Ok(0..0);
    }
    let first = first_available_uid(p)?;
    let end = i64::try_from(count)
        .ok()
        .and_then(|count| first.checked_add(count))
        .filter(|&end| end <= i64::from(i32::MAX))
        .ok_or_else(|| invalid("UID overflow"))?;
    p.json["nextUid"] = json!(end);
    Ok(first..end)
}

pub(crate) fn assign_rule_uids(p: &mut Project, layer: &mut Value) -> Result<()> {
    let Some(groups) = layer["autoRuleGroups"].as_array_mut() else {
        return Ok(());
    };
    let count = groups
        .iter()
        .map(|group| 1 + group["rules"].as_array().map_or(0, Vec::len))
        .sum();
    let mut uids = alloc_uids(p, count)?;
    for group in groups {
        group["uid"] = json!(uids.next().expect("reserved group UID"));
        for rule in group["rules"].as_array_mut().into_iter().flatten() {
            rule["uid"] = json!(uids.next().expect("reserved rule UID"));
        }
    }
    Ok(())
}
fn container(p: &Project, world: Option<usize>) -> Result<&Value> {
    match world {
        Some(w) => p.json["worlds"]
            .get(w)
            .ok_or_else(|| invalid("world not found")),
        None => Ok(&p.json),
    }
}
fn world_mut(p: &mut Project, world: Option<usize>) -> Result<&mut Value> {
    match world {
        Some(w) => p.json["worlds"]
            .get_mut(w)
            .ok_or_else(|| invalid("world not found")),
        None => Ok(&mut p.json),
    }
}
fn levels_mut(p: &mut Project, world: Option<usize>) -> Result<&mut Vec<Value>> {
    world_mut(p, world)?["levels"]
        .as_array_mut()
        .ok_or_else(|| invalid("levels must be an array"))
}
pub(crate) fn tidy_gridvania_defaults(world: &mut Value) {
    if world["worldLayout"] != "GridVania" {
        return;
    }
    for (dimension, grid) in [
        ("defaultLevelWidth", "worldGridWidth"),
        ("defaultLevelHeight", "worldGridHeight"),
    ] {
        if let Some(grid) = world[grid].as_f64().filter(|value| *value > 0.) {
            let size = world[dimension].as_f64().unwrap_or(256.);
            world[dimension] = json!(((size / grid).round().max(1.) * grid) as i64);
        }
    }
}
fn unique_level(p: &Project, name: &str) -> Result<()> {
    if !valid_identifier(name) {
        return Err(invalid("invalid level identifier"));
    }
    if p.level_keys()
        .iter()
        .any(|k| p.level_summary(*k).is_some_and(|l| l["identifier"] == name))
    {
        return Err(invalid("level identifier already exists"));
    }
    Ok(())
}
pub(crate) fn visit_fields_mut(level: &mut Value, mut f: impl FnMut(&mut Value)) {
    visit_field_groups_mut(level, |fields| fields.iter_mut().for_each(&mut f));
}

pub(crate) fn visit_field_groups_mut(level: &mut Value, mut f: impl FnMut(&mut Vec<Value>)) {
    if let Some(fields) = level["fieldInstances"].as_array_mut() {
        f(fields);
    }
    visit_entity_field_groups_mut(level, f);
}

fn visit_entity_field_groups_mut(level: &mut Value, mut f: impl FnMut(&mut Vec<Value>)) {
    for layer in level["layerInstances"].as_array_mut().into_iter().flatten() {
        for entity in layer["entityInstances"]
            .as_array_mut()
            .into_iter()
            .flatten()
        {
            if let Some(fields) = entity["fieldInstances"].as_array_mut() {
                f(fields);
            }
        }
    }
}
fn ref_iid(v: &Value) -> Option<&str> {
    v.as_str().or_else(|| v["entityIid"].as_str())
}
fn entity_ref_array(field: &Value) -> Option<bool> {
    match field["__type"].as_str()? {
        "Array<EntityRef>" => Some(true),
        "EntityRef" => Some(false),
        _ => None,
    }
}
pub(crate) fn remap_refs(level: &mut Value, remaps: &BTreeMap<String, Value>, clear_outside: bool) {
    visit_fields_mut(level, |field| {
        remap_field_refs(field, remaps, clear_outside)
    });
}
pub(crate) fn remap_field_refs(
    field: &mut Value,
    remaps: &BTreeMap<String, Value>,
    clear_outside: bool,
) {
    let Some(array) = entity_ref_array(field) else {
        return;
    };
    if let Some(values) = field["realEditorValues"].as_array_mut() {
        values.retain_mut(|value| {
            let Some(old) = value["params"][0].as_str() else {
                return true;
            };
            if let Some(new) = remaps.get(old) {
                value["params"][0] = new.clone();
                true
            } else {
                !clear_outside
            }
        });
    }
    let remap_value = |value: &mut Value| {
        let Some(old) = ref_iid(value) else {
            return true;
        };
        if let Some(new) = remaps.get(old) {
            if value.is_string() {
                *value = new.clone();
            } else {
                value["entityIid"] = new.clone();
            }
        } else if clear_outside {
            if array {
                return false;
            }
            *value = Value::Null;
        }
        true
    };
    if array {
        if let Some(values) = field["__value"].as_array_mut() {
            values.retain_mut(remap_value);
        }
    } else {
        remap_value(&mut field["__value"]);
    }
}
// A single world lives at the project root. Only move its caption, leaving
// project-level extensions (including tile animations) in place.
fn move_world_caption(source: &mut Value, target: &mut Value) {
    if let Some(meta) = source.get_mut("levelEditor").and_then(Value::as_object_mut)
        && let Some(name) = meta.remove("displayName")
    {
        target["levelEditor"]["displayName"] = name;
        if meta.is_empty() {
            source.as_object_mut().unwrap().remove("levelEditor");
        }
    }
}

impl Project {
    // Tags are user-facing strings, independent of the project's identifier style.
    pub fn valid_tag(input: &str) -> bool {
        static TAG: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
            regex::Regex::new(r"\A_*[\p{L}\p{Nd}][\p{L}\p{M}\p{Nd}_]*\z").unwrap()
        });
        TAG.is_match(input)
    }

    pub fn cleanup_tag(input: &str) -> Option<String> {
        Self::valid_tag(input).then(|| input.to_owned())
    }

    pub(crate) fn validate_tag_patch(patch: &Value, fields: &[&str]) -> Result<()> {
        for key in fields {
            if let Some(tags) = patch.get(*key)
                && !tags.as_array().is_some_and(|tags| {
                    tags.iter().all(|t| t.as_str().is_some_and(Self::valid_tag))
                })
            {
                return Err(invalid(
                    "Tags must contain only letters, numbers and underscores.",
                ));
            }
        }
        Ok(())
    }

    pub fn cleanup_int_grid_identifier(input: &str) -> Option<String> {
        let tag = crate::naming::cleanup(input, "Free");
        (!tag.is_empty() && tag != "_").then_some(tag)
    }

    pub fn edit_document<T>(&mut self, edit: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        let (candidate, result) = self.edited_document(edit)?;
        *self = candidate;
        Ok(result)
    }

    /// Stage an edit so history can compare the finished documents before committing.
    pub(crate) fn edited_document<T>(
        &self,
        edit: impl FnOnce(&mut Self) -> Result<T>,
    ) -> Result<(Self, T)> {
        let mut candidate = self.clone();
        let result = edit(&mut candidate)?;
        candidate
            .external_levels
            .reuse_equal_documents(&self.external_levels);
        Ok((candidate, result))
    }
    fn multiworlds_enabled(&self) -> Result<bool> {
        let flags = self.json["flags"]
            .as_array()
            .ok_or_else(|| invalid("flags must be an array"))?;
        Ok(flags.iter().any(|flag| flag == "MultiWorlds"))
    }

    /// Enable original MultiWorlds serialization. Legacy keys move to world index zero.
    pub fn enable_multiworlds(&mut self) -> Result<bool> {
        if self.multiworlds_enabled()? {
            return Ok(false);
        }
        self.edit_document(|p| {
            p.move_root_to_world()?;
            Ok(true)
        })
    }

    // The caller owns the transaction. Move the levels from that private copy
    // instead of serializing all of their layer data into another JSON tree.
    fn move_root_to_world(&mut self) -> Result<()> {
        let mut world =
            json!({"iid":self.json["dummyWorldIid"],"identifier":"World_0","levels":[]});
        world["levels"] = std::mem::replace(&mut self.json["levels"], json!([]));
        move_world_caption(&mut self.json, &mut world);
        if world["iid"].is_null() {
            world["iid"] = iid();
            self.json["dummyWorldIid"] = world["iid"].clone();
        }
        for (field, default) in [
            ("worldLayout", json!("Free")),
            ("worldGridWidth", json!(256)),
            ("worldGridHeight", json!(256)),
            ("defaultLevelWidth", json!(256)),
            ("defaultLevelHeight", json!(256)),
        ] {
            let value = self.json[field].take();
            world[field] = if value.is_null() { default } else { value };
        }
        let worlds = self.json["worlds"]
            .as_array_mut()
            .ok_or_else(|| invalid("worlds must be an array"))?;
        let mut suffix = 0;
        while worlds
            .iter()
            .any(|w| w["identifier"] == world["identifier"])
        {
            suffix += 1;
            world["identifier"] = json!(format!("World_{suffix}"));
        }
        worlds.insert(0, world);
        self.json["flags"]
            .as_array_mut()
            .ok_or_else(|| invalid("flags must be an array"))?
            .push(json!("MultiWorlds"));
        self.refresh_derived_data()
    }

    /// Move the only world back to the root, keeping its IID for references.
    pub fn disable_multiworlds(&mut self) -> Result<bool> {
        if !self.multiworlds_enabled()? {
            return Ok(false);
        }
        self.edit_document(|p| {
            let flags = p.json["flags"]
                .as_array_mut()
                .ok_or_else(|| invalid("flags must be an array"))?;
            flags.retain(|flag| flag != "MultiWorlds");
            if p.json["levels"]
                .as_array()
                .is_some_and(|levels| !levels.is_empty())
            {
                return Err(invalid("project already contains levels at the root"));
            }
            let worlds = p.json["worlds"]
                .as_array_mut()
                .ok_or_else(|| invalid("worlds must be an array"))?;
            if worlds.len() != 1 {
                return Err(invalid(
                    "exactly one world is required to disable MultiWorlds",
                ));
            }
            let mut world = worlds.pop().expect("one remaining world");
            move_world_caption(&mut world, &mut p.json);
            if world["iid"].is_string() {
                p.json["dummyWorldIid"] = std::mem::take(&mut world["iid"]);
            }
            for field in [
                "levels",
                "worldLayout",
                "worldGridWidth",
                "worldGridHeight",
                "defaultLevelWidth",
                "defaultLevelHeight",
            ] {
                p.json[field] = std::mem::take(&mut world[field]);
            }
            Ok(true)
        })
    }
    pub fn add_world(&mut self, name: &str) -> Result<usize> {
        if !valid_identifier(name) {
            return Err(invalid("invalid world identifier"));
        }
        self.edit_document(|p| {
            if !p.multiworlds_enabled()? {
                p.move_root_to_world()?;
            }
            let worlds = p.json["worlds"]
                .as_array_mut()
                .ok_or_else(|| invalid("worlds must be an array"))?;
            if worlds.iter().any(|w| w["identifier"] == name) {
                return Err(invalid("world identifier already exists"));
            }
            let index = worlds.len();
            worlds.push(json!({
                "iid":iid(), "identifier":name, "levels":[],
                "defaultLevelWidth":256, "defaultLevelHeight":256,
                "worldGridWidth":256, "worldGridHeight":256, "worldLayout":"Free"
            }));
            Ok(index)
        })
    }
    pub fn remove_world(&mut self, index: usize) -> Result<()> {
        self.edit_document(|p| {
            let count = container(p, Some(index))?["levels"]
                .as_array()
                .ok_or_else(|| invalid("levels missing"))?
                .len();
            // All these levels leave together. Rebuild links and neighbours
            // once, after the remaining worlds have their final indices.
            for level in (0..count).rev() {
                p.detach_level(LevelKey {
                    world: Some(index),
                    level,
                })?;
            }
            p.json["worlds"]
                .as_array_mut()
                .ok_or_else(|| invalid("worlds missing"))?
                .remove(index);
            p.refresh_derived_data()
        })
    }
    fn new_level_layer(&self, def: &Value, uid: i64, [width, height]: [i32; 2]) -> Result<Value> {
        let grid = def["gridSize"]
            .as_i64()
            .filter(|&g| g > 0)
            .ok_or_else(|| invalid("invalid layer grid"))?;
        let columns = layer_cell_extent(i64::from(width), 0, grid);
        let rows = layer_cell_extent(i64::from(height), 0, grid);
        let count = columns
            .checked_mul(rows)
            .filter(|&n| n <= MAX_LAYER_CELLS)
            .ok_or_else(|| invalid("level IntGrid allocation too large"))?;
        let tileset = self.tileset(def["tilesetDefUid"].as_i64().unwrap_or(-1));
        let mut layer = json!({
            "__identifier":def["identifier"], "__type":def["type"], "__gridSize":grid,
            "__cWid":columns, "__cHei":rows, "__opacity":def["displayOpacity"],
            "__pxTotalOffsetX":def["pxOffsetX"].as_i64().unwrap_or(0),
            "__pxTotalOffsetY":def["pxOffsetY"].as_i64().unwrap_or(0),
            "__tilesetDefUid":def["tilesetDefUid"], "__tilesetRelPath":tileset.map(|t| &t["relPath"]),
            "iid":iid(), "levelId":uid, "layerDefUid":def["uid"],
            "pxOffsetX":0, "pxOffsetY":0, "visible":true, "optionalRules":[],
            "intGridCsv":[], "autoLayerTiles":[], "seed":0, "overrideTilesetUid":null,
            "gridTiles":[], "entityInstances":[]
        });
        if def["type"] == "IntGrid" {
            layer["intGridCsv"] = empty_int_grid(count as usize)?;
        }
        Ok(layer)
    }

    pub fn add_level(
        &mut self,
        world: Option<usize>,
        name: &str,
        width: i32,
        height: i32,
    ) -> Result<LevelKey> {
        self.edit_document(|p| {
            unique_level(p, name)?;
            if width <= 0 || height <= 0 {
                return Err(invalid("level dimensions must be positive"));
            }
            container(p, world)?;
            let uid = alloc_uid(p)?;
            let mut level = crate::project::project_template()["levels"][0].clone();
            level["identifier"] = json!(name);
            level["useAutoIdentifier"] = json!(false);
            level["iid"] = iid();
            level["uid"] = json!(uid);
            level["pxWid"] = json!(width);
            level["pxHei"] = json!(height);
            level["__bgColor"] = p.json["defaultLevelBgColor"].clone();

            let defs = &p.json["defs"];
            let mut layers = Vec::new();
            for def in defs["layers"].as_array().into_iter().flatten() {
                let layer = p.new_level_layer(def, uid, [width, height])?;
                if layer["__type"] == "IntGrid" {
                    let id = layer["iid"].as_str().expect("new layer IID");
                    p.grid_presence.insert(id.into(), GridPresence::empty());
                }
                layers.push(layer);
            }
            level["layerInstances"] = Value::Array(layers);
            level["fieldInstances"] = defs["levelFields"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|d| p.make_field_instance(d))
                .collect::<Result<Value>>()?;

            let levels = levels_mut(p, world)?;
            let key = LevelKey {
                world,
                level: levels.len(),
            };
            levels.push(level);
            tidy_gridvania_defaults(world_mut(p, world)?);
            p.refresh_placed_level(key)?;
            p.rebuild_auto_layers(key)?;
            Ok(key)
        })
    }
    // All incoming references still target the same IIDs. Only the placed
    // document needs field resolution. Names, neighbours and TOC are global.
    pub(crate) fn refresh_placed_level(&mut self, key: LevelKey) -> Result<()> {
        if self.external_levels.is_empty() || self.json["jsonVersion"] != "1.5.4" {
            return self.refresh_derived_data();
        }
        self.refresh_level_names()?;
        self.refresh_level_entities(key)?;
        self.refresh_level_neighbours()
    }
    fn assign_copy_ids(
        &mut self,
        copy: &mut Value,
        uid: i64,
        remaps: &mut BTreeMap<String, Value>,
    ) -> Result<()> {
        copy["iid"] = iid();
        copy["uid"] = json!(uid);
        copy["externalRelPath"] = Value::Null;
        copy["useAutoIdentifier"] = json!(false);
        for layer in copy["layerInstances"].as_array_mut().into_iter().flatten() {
            let new_iid = iid();
            // Sparse IntGrid exports distinguish erased cells from explicit zeroes.
            if let Some(state) = layer["iid"]
                .as_str()
                .and_then(|id| self.grid_presence.get(id))
            {
                self.grid_presence
                    .insert(new_iid.as_str().unwrap().into(), state.clone());
            }
            layer["iid"] = new_iid;
            layer["levelId"] = json!(uid);
            for entity in layer["entityInstances"]
                .as_array_mut()
                .into_iter()
                .flatten()
            {
                let old = entity["iid"]
                    .as_str()
                    .ok_or_else(|| invalid("entity IID missing"))?
                    .to_owned();
                let new = iid();
                remaps.insert(old, new.clone());
                entity["iid"] = new;
            }
        }
        Ok(())
    }
    pub fn duplicate_level(&mut self, key: LevelKey, name: &str) -> Result<LevelKey> {
        self.edit_document(|p| {
            unique_level(p, name)?;
            let mut copy = p
                .clone_level_data(key)
                .ok_or_else(|| invalid("level not loaded"))?;
            let uid = alloc_uid(p)?;
            copy["identifier"] = json!(name);
            let mut remaps = BTreeMap::new();
            p.assign_copy_ids(&mut copy, uid, &mut remaps)?;
            // A level duplicate retargets entity fields. Its level fields keep their links.
            visit_entity_field_groups_mut(&mut copy, |fields| {
                for field in fields {
                    remap_field_refs(field, &remaps, true);
                }
            });
            let new = LevelKey {
                world: key.world,
                level: key.level + 1,
            };
            levels_mut(p, key.world)?.insert(new.level, copy);
            tidy_gridvania_defaults(world_mut(p, key.world)?);
            p.refresh_placed_level(new)?;
            Ok(new)
        })
    }
    pub fn remove_level(&mut self, key: LevelKey) -> Result<()> {
        self.edit_document(|p| {
            p.detach_level(key)?;
            p.refresh_after_removal(None)
        })
    }

    fn detach_level(&mut self, key: LevelKey) -> Result<()> {
        let level = self
            .level_summary(key)
            .ok_or_else(|| invalid("level not loaded"))?;
        let layer_iids: Vec<_> = level["layerInstances"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|layer| layer["iid"].as_str().map(str::to_owned))
            .collect();
        for iid in layer_iids {
            self.grid_presence.remove(&iid);
        }
        let level = levels_mut(self, key.world)?.remove(key.level);
        if let Some(path) = level["externalRelPath"].as_str() {
            self.external_levels.discard(path);
        }
        Ok(())
    }
    pub fn move_level(&mut self, key: LevelKey, x: i32, y: i32, depth: i32) -> Result<()> {
        self.edit_document(|p| {
            p.preview_level_position(key, [x, y], Some(depth))?;
            p.finish_level_placement(&[key])
        })
    }

    /// Change only the placement during a drag. The caller owns the history
    /// transaction and calls finish_level_placement on release.
    pub fn preview_level_position(
        &mut self,
        key: LevelKey,
        [x, y]: [i32; 2],
        depth: Option<i32>,
    ) -> Result<()> {
        let level = self
            .level_summary_mut(key)
            .ok_or_else(|| invalid("level not loaded"))?;
        level["worldX"] = json!(x);
        level["worldY"] = json!(y);
        if let Some(depth) = depth {
            level["worldDepth"] = json!(depth);
        }
        Ok(())
    }

    /// A move keeps layer contents and all reference targets intact. Recompute
    /// absolute positions only for the moved levels, but check all neighbours.
    pub fn finish_level_placement(&mut self, moved: &[LevelKey]) -> Result<()> {
        if self.external_levels.is_empty()
            || self.json["jsonVersion"] != "1.5.4"
            || moved.iter().any(|key| {
                container(self, key.world).is_ok_and(|world| {
                    world["worldLayout"]
                        .as_str()
                        .is_some_and(|layout| !matches!(layout, "Free" | "GridVania"))
                })
            })
        {
            return self.refresh_derived_data();
        }
        self.refresh_level_names()?;
        let default_bg = self.json["defaultLevelBgColor"]
            .as_str()
            .or_else(|| self.json["bgColor"].as_str())
            .map(str::to_owned);
        for &key in moved {
            let level = self
                .level_summary_mut(key)
                .ok_or_else(|| invalid("level not loaded"))?;
            if let Some(bg) = level["bgColor"].as_str().or(default_bg.as_deref()) {
                level["__bgColor"] = json!(bg);
            }
            let (x, y) = (
                level["worldX"].as_i64().unwrap_or(0),
                level["worldY"].as_i64().unwrap_or(0),
            );
            for layer in level["layerInstances"].as_array_mut().into_iter().flatten() {
                for e in layer["entityInstances"]
                    .as_array_mut()
                    .into_iter()
                    .flatten()
                {
                    e["__worldX"] = json!(x + e["px"][0].as_i64().unwrap_or(0));
                    e["__worldY"] = json!(y + e["px"][1].as_i64().unwrap_or(0));
                }
            }
            self.refresh_external_summary(key);
        }
        self.refresh_level_neighbours()?;
        self.refresh_table_of_contents()
    }

    /// Resize and translate existing layer contents by pixel offsets. Cells outside the result are cropped.
    pub fn resize_level(
        &mut self,
        key: LevelKey,
        width: i32,
        height: i32,
        offset_x: i32,
        offset_y: i32,
    ) -> Result<()> {
        self.resize_level_counting_removed_entities(key, width, height, offset_x, offset_y)
            .map(|_| ())
    }

    /// Resize the level and return the number of entities cropped from it.
    pub fn resize_level_counting_removed_entities(
        &mut self,
        key: LevelKey,
        width: i32,
        height: i32,
        offset_x: i32,
        offset_y: i32,
    ) -> Result<usize> {
        self.edit_document(|p| {
            if width <= 0 || height <= 0 {
                return Err(invalid("level dimensions must be positive"));
            }
            let point_grid = p.level_point_grid();
            let entity_bounds: HashMap<_, _> = p.json["defs"]["entities"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|d| {
                    Some((
                        d["uid"].as_i64()?,
                        (
                            d["allowOutOfBounds"] == true,
                            d["pivotX"].as_f64() == Some(1.0),
                            d["pivotY"].as_f64() == Some(1.0),
                        ),
                    ))
                })
                .collect();
            let mut grid_presence = std::mem::take(&mut p.grid_presence);
            let level = p
                .level_mut(key)
                .ok_or_else(|| invalid("level not loaded"))?;
            let delta = [offset_x.into(), offset_y.into()];
            let size = [width.into(), height.into()];
            if let Some(point) = Project::playtest_position(level) {
                crate::playtest::translate(level, point, delta, size)?;
            }
            level_partition::resize_level_points(level, delta, size, point_grid)?;
            level["pxWid"] = json!(width);
            level["pxHei"] = json!(height);
            let mut removed = 0;
            if let Some(layers) = level["layerInstances"].as_array_mut() {
                for layer in layers {
                    let g = layer["__gridSize"]
                        .as_i64()
                        .filter(|g| *g > 0)
                        .ok_or_else(|| invalid("invalid grid size"))?;
                    let total_x = layer["pxOffsetX"].as_i64().unwrap_or(0) + i64::from(offset_x);
                    let total_y = layer["pxOffsetY"].as_i64().unwrap_or(0) + i64::from(offset_y);
                    let cell_dx = total_x / g;
                    let cell_dy = total_y / g;
                    let remainder_x = total_x % g;
                    let remainder_y = total_y % g;
                    let nw = layer_cell_extent(i64::from(width), remainder_x, g);
                    let nh = layer_cell_extent(i64::from(height), remainder_y, g);
                    let count = nw
                        .checked_mul(nh)
                        .filter(|n| *n <= MAX_LAYER_CELLS)
                        .ok_or_else(|| invalid("resized grid too large"))?;
                    if layer["__type"] == "IntGrid" {
                        reflow_int_grid(
                            layer,
                            nw,
                            count,
                            [cell_dx, cell_dy],
                            &mut grid_presence,
                            false,
                        )?;
                    }
                    layer["__cWid"] = json!(nw);
                    layer["__cHei"] = json!(nh);
                    for name in ["gridTiles", "autoLayerTiles"] {
                        if let Some(tiles) = layer[name].as_array_mut() {
                            tiles.retain_mut(|tile| {
                                let x = tile["px"][0].as_i64().unwrap_or(0) + cell_dx * g;
                                let y = tile["px"][1].as_i64().unwrap_or(0) + cell_dy * g;
                                tile["px"] = json!([x, y]);
                                let in_bounds = if name == "gridTiles" {
                                    // Cropping follows the layer's grid, which includes its remainder offset.
                                    let (cx, cy) = (x / g, y / g);
                                    tile["d"] = json!([cy * nw + cx]);
                                    cx < nw && cy < nh
                                } else {
                                    x < i64::from(width) && y < i64::from(height)
                                };
                                x >= 0 && y >= 0 && in_bounds
                            });
                        }
                    }
                    if let Some(entities) = layer["entityInstances"].as_array_mut() {
                        let before = entities.len();
                        entities.retain_mut(|entity| {
                            let x = entity["px"][0].as_i64().unwrap_or(0) + cell_dx * g;
                            let y = entity["px"][1].as_i64().unwrap_or(0) + cell_dy * g;
                            entity["px"] = json!([x, y]);
                            // The fractional shift stays on the layer, but the crop
                            // rectangle is in level pixels. Right/bottom pivots
                            // still belong to the preceding pixel.
                            let (allowed, right, bottom) = entity["defUid"]
                                .as_i64()
                                .and_then(|id| entity_bounds.get(&id).copied())
                                .unwrap_or_default();
                            let x = x
                                .saturating_add(remainder_x)
                                .saturating_sub(i64::from(right));
                            let y = y
                                .saturating_add(remainder_y)
                                .saturating_sub(i64::from(bottom));
                            allowed
                                || (x >= 0
                                    && y >= 0
                                    && x < i64::from(width)
                                    && y < i64::from(height))
                        });
                        removed += before - entities.len();
                    }
                    crate::field_edit::offset_point_fields(layer, cell_dx, cell_dy, nw, nh)?;
                    layer["pxOffsetX"] = json!(remainder_x);
                    layer["pxOffsetY"] = json!(remainder_y);
                }
            }
            p.grid_presence = grid_presence;
            // Only cropping an entity can invalidate incoming references.
            // Automatic layers read sources within their own level.
            if removed == 0 {
                p.refresh_placed_level(key)?;
            } else {
                p.refresh_after_removal(Some(key))?;
            }
            p.rebuild_auto_layers(key)?;
            Ok(removed)
        })
    }
    // Moving a marker changes neither its identity nor any incoming reference.
    // Only its exported coordinates and (when enabled) the TOC depend on position.
    pub fn move_entity(
        &mut self,
        key: LevelKey,
        layer: usize,
        index: usize,
        x: i32,
        y: i32,
    ) -> Result<()> {
        self.edit_document(|p| {
            let entity = p
                .layer_summary_mut(key, layer)
                .and_then(|l| l["entityInstances"].get_mut(index))
                .ok_or_else(|| invalid("entity not found"))?;
            entity["px"] = json!([x, y]);
            p.refresh_level_entities(key)
        })
    }
    pub fn resize_entity(
        &mut self,
        key: LevelKey,
        layer: usize,
        index: usize,
        width: i32,
        height: i32,
    ) -> Result<()> {
        self.edit_document(|p| {
            let entity = p
                .layer_summary(key, layer)
                .and_then(|l| l["entityInstances"].get(index))
                .ok_or_else(|| invalid("entity not found"))?;
            let d = p
                .definition("entities", entity["defUid"].as_i64().unwrap_or(-1))
                .ok_or_else(|| invalid("entity definition missing"))?;
            let initial = [
                entity["width"].as_i64().unwrap_or(1) as i32,
                entity["height"].as_i64().unwrap_or(1) as i32,
            ];
            for (axis, value, current) in [
                ("resizableX", width, initial[0]),
                ("resizableY", height, initial[1]),
            ] {
                if d[axis] != true && value != current {
                    return Err(invalid("entity dimension is not resizable"));
                }
            }
            let [width, height] = constrained_entity_size(d, [width, height], initial, None);
            let e =
                &mut p.layer_summary_mut(key, layer).expect("validated layer")["entityInstances"][index];
            e["width"] = json!(width);
            e["height"] = json!(height);
            p.refresh_level_entities(key)
        })
    }
    pub fn remove_entity_with_references(
        &mut self,
        key: LevelKey,
        layer: usize,
        index: usize,
    ) -> Result<bool> {
        self.edit_document(|p| p.remove_and_refresh(key, layer, index))
    }

    fn remove_and_refresh(&mut self, key: LevelKey, layer: usize, index: usize) -> Result<bool> {
        let entities = self
            .layer_summary_mut(key, layer)
            .and_then(|l| l["entityInstances"].as_array_mut())
            .ok_or_else(|| invalid("entity layer not found"))?;
        if index >= entities.len() {
            return Ok(false);
        }
        let removed = entities.remove(index);
        self.refresh_entity_edits(
            [key],
            removed["iid"]
                .as_str()
                .map(str::to_owned)
                .into_iter()
                .collect(),
        )?;
        Ok(true)
    }
    pub fn rename_definition(&mut self, kind: &str, uid: i64, name: &str) -> Result<()> {
        if !valid_identifier(name) {
            return Err(if matches!(kind, "enums" | "externalEnums") {
                invalid_enum_identifier()
            } else {
                invalid("invalid definition identifier")
            });
        }
        self.edit_document(|p| {
            if p.definition_name_scope(kind)
                .any(|d| d["uid"] != uid && d["identifier"] == name)
            {
                return Err(invalid("definition identifier already exists"));
            }
            let d = p.json["defs"][kind]
                .as_array_mut()
                .ok_or_else(|| invalid("definition kind not found"))?
                .iter_mut()
                .find(|d| d["uid"] == uid)
                .ok_or_else(|| invalid("definition not found"))?;
            let old = d["identifier"].as_str().unwrap_or("").to_owned();
            d["identifier"] = json!(name);
            if kind == "enums" || kind == "externalEnums" {
                p.rename_enum_type_cache(kind, &old, name)?;
            }
            p.refresh_derived_data()
        })
    }
    pub fn reorder_layer(&mut self, uid: i64, index: usize) -> Result<()> {
        self.edit_document(|p| {
            let defs = p.json["defs"]["layers"]
                .as_array_mut()
                .ok_or_else(|| invalid("layer definitions missing"))?;
            let old = defs
                .iter()
                .position(|d| d["uid"] == uid)
                .ok_or_else(|| invalid("layer definition not found"))?;
            if index >= defs.len() {
                return Err(invalid("layer index outside definition list"));
            }
            let d = defs.remove(old);
            defs.insert(index, d);
            let order: Vec<_> = defs.iter().map(|d| d["uid"].clone()).collect();
            for key in p.level_keys() {
                let layers = p
                    .level_mut(key)
                    .and_then(|l| l["layerInstances"].as_array_mut())
                    .ok_or_else(|| invalid("level layers not loaded"))?;
                layers.sort_by_key(|l| {
                    order
                        .iter()
                        .position(|uid| *uid == l["layerDefUid"])
                        .unwrap_or(usize::MAX)
                });
            }
            p.refresh_derived_data()
        })
    }
    pub(crate) fn auto_source_grid(&self, source: &Value) -> Result<i32> {
        let layer = source
            .as_i64()
            .and_then(|id| self.layer_def(id))
            .filter(|layer| layer["type"] == "IntGrid")
            .ok_or_else(|| invalid("auto-layer source must be an IntGrid layer"))?;
        layer["gridSize"]
            .as_i64()
            .and_then(|n| i32::try_from(n).ok())
            .filter(|n| *n > 0)
            .ok_or_else(|| invalid("invalid source grid size"))
    }

    pub fn update_layer_properties(&mut self, uid: i64, patch: &Value) -> Result<()> {
        self.update_layer_properties_with_preview(uid, patch, None)
    }

    /// A palette removal clears painted cells everywhere. The editor refreshes
    /// dependent layers only in the preview level. Batch edits have no active
    /// preview and must refresh dependencies in every affected level.
    pub fn update_layer_properties_with_preview(
        &mut self,
        uid: i64,
        patch: &Value,
        preview: Option<LevelKey>,
    ) -> Result<()> {
        Self::validate_tag_patch(patch, &["uiFilterTags", "requiredTags", "excludedTags"])?;
        self.edit_document(|p| {
            let fields = patch
                .as_object()
                .ok_or_else(|| invalid("property patch must be an object"))?;
            if fields
                .keys()
                .any(|k| ["uid", "type", "gridSize"].contains(&k.as_str()))
            {
                return Err(invalid("UID, type and grid size need explicit conversion"));
            }
            let target = p
                .layer_def(uid)
                .ok_or_else(|| invalid("layer definition not found"))?;
            let new_source_grid = if target["type"] == "AutoLayer"
                && let Some(source) = fields.get("autoSourceLayerDefUid").filter(|v| !v.is_null())
            {
                let grid = p.auto_source_grid(source)?;
                (target["gridSize"] != grid).then_some(grid)
            } else {
                None
            };
            if let Some(blockers) = fields.get("layerUidsPreventingAutoTilingHere") {
                let blockers = blockers
                    .as_array()
                    .ok_or_else(|| invalid("blocker layers must be an array"))?;
                let mut seen = std::collections::BTreeSet::new();
                for blocker in blockers {
                    let blocker = blocker
                        .as_i64()
                        .ok_or_else(|| invalid("invalid blocker layer UID"))?;
                    let target = p
                        .layer_def(blocker)
                        .ok_or_else(|| invalid("blocker layer not found"))?;
                    if blocker == uid
                        || !seen.insert(blocker)
                        || !matches!(target["type"].as_str(), Some("Tiles" | "IntGrid"))
                    {
                        return Err(invalid("invalid blocker layer"));
                    }
                }
            }
            if let Some(id) = patch.get("identifier") {
                let name = id.as_str().unwrap_or_default();
                p.rename_definition("layers", uid, name)?;
            }
            let defs = p.json["defs"]["layers"]
                .as_array_mut()
                .ok_or_else(|| invalid("layer definitions missing"))?;
            let d = defs
                .iter_mut()
                .find(|d| d["uid"] == uid)
                .ok_or_else(|| invalid("layer definition not found"))?;
            for (k, v) in fields {
                d[k] = v.clone();
            }
            let palette_edit = d["type"] == "IntGrid"
                && (fields.contains_key("intGridValues")
                    || fields.contains_key("intGridValuesGroups"));
            let palette_only = palette_edit
                && fields
                    .keys()
                    .all(|k| matches!(k.as_str(), "intGridValues" | "intGridValuesGroups"));
            let mut palette_invalidated = Vec::new();
            if palette_edit {
                validate_grid_names(d)?;
                let mut group_ids = std::collections::BTreeSet::from([0]);
                for group in d["intGridValuesGroups"]
                    .as_array()
                    .ok_or_else(|| invalid("IntGrid groups must be an array"))?
                {
                    let id = group["uid"]
                        .as_i64()
                        .filter(|id| *id > 0)
                        .ok_or_else(|| invalid("IntGrid group UID must be positive"))?;
                    if !group_ids.insert(id) {
                        return Err(invalid("duplicate IntGrid group UID"));
                    }
                }
                let mut palette = std::collections::BTreeSet::from([0]);
                for value in d["intGridValues"]
                    .as_array_mut()
                    .ok_or_else(|| invalid("IntGrid values must be an array"))?
                {
                    let id = value["value"]
                        .as_i64()
                        .filter(|id| *id > 0 && *id <= i64::from(i32::MAX))
                        .ok_or_else(|| invalid("IntGrid value must be positive"))?;
                    if !palette.insert(id) {
                        return Err(invalid("duplicate IntGrid value"));
                    }
                    if !group_ids.contains(&value["groupUid"].as_i64().unwrap_or(0)) {
                        value["groupUid"] = json!(0);
                    }
                }
                let mut grid_presence = std::mem::take(&mut p.grid_presence);
                for key in p.level_keys() {
                    // A palette edit only changes cells whose value was removed.
                    if let Some(packed) = p.world_layers(key)
                        && packed.iter().enumerate().all(|(index, layer)| {
                            p.layer_summary(key, index).is_some_and(|metadata| {
                                metadata["layerDefUid"] != uid
                                    || layer
                                        .cells
                                        .iter()
                                        .all(|&cell| palette.contains(&i64::from(cell)))
                            })
                        })
                    {
                        continue;
                    }
                    let mut removed = false;
                    let layers = p
                        .level_mut(key)
                        .and_then(|l| l["layerInstances"].as_array_mut())
                        .ok_or_else(|| invalid("level layers not loaded"))?;
                    for layer in layers {
                        let iid = layer["iid"].as_str().map(str::to_owned);
                        if layer["layerDefUid"] == uid
                            && let Some(csv) = layer["intGridCsv"].as_array_mut()
                        {
                            update_presence(&mut grid_presence, iid.as_deref(), |presence| {
                                for (index, value) in csv.iter_mut().enumerate() {
                                    if value.as_i64().is_none_or(|id| !palette.contains(&id)) {
                                        presence.write(index, value, json!(0));
                                        removed = true;
                                    }
                                }
                            });
                        }
                    }
                    if removed && palette_only {
                        palette_invalidated.push(key);
                    }
                }
                p.grid_presence = grid_presence;
            }
            if let Some(grid) = new_source_grid {
                p.change_layer_grid_size(uid, grid)
            } else if palette_only {
                let changed = BTreeSet::from([uid]);
                if let Some(key) = preview {
                    for other in palette_invalidated.into_iter().filter(|&k| k != key) {
                        p.rebuild_auto_layer(other, uid)?;
                    }
                    // Removing a group changes rules even when all cells survive.
                    p.update_auto_layers_after_selection(key, &changed, None)?;
                } else {
                    for key in palette_invalidated {
                        p.update_auto_layers_after_selection(key, &changed, None)?;
                    }
                }
                p.refresh_derived_data()
            } else {
                p.refresh_auto_and_derived()
            }
        })
    }
    pub fn remove_definition(&mut self, kind: &str, uid: i64) -> Result<()> {
        self.remove_definition_with_animation_loss(kind, uid, false)
    }
    pub fn remove_definition_with_animation_loss(
        &mut self,
        kind: &str,
        uid: i64,
        allow_loss: bool,
    ) -> Result<()> {
        self.edit_document(|p| {
            if kind == "tilesets" {
                let animations = p.tile_animations();
                if !allow_loss && animations.has_unknown_references(uid) {
                    return Err(invalid(
                        "continuing may invalidate preserved animation references",
                    ));
                }
                p.remap_animation_tiles(animations, uid, true, |_| None)?;
            }
            let defs = p.json["defs"][kind]
                .as_array_mut()
                .ok_or_else(|| invalid("definition kind missing"))?;
            let index = defs
                .iter()
                .position(|d| d["uid"] == uid)
                .ok_or_else(|| invalid("definition not found"))?;
            let removed = defs.remove(index);
            if kind == "enums" || kind == "externalEnums" {
                p.remove_enum_field_definitions(
                    removed["identifier"].as_str().unwrap_or(""),
                    kind,
                )?;
                if let Some(tilesets) = p.json["defs"]["tilesets"].as_array_mut() {
                    for tileset in tilesets {
                        if tileset["tagsSourceEnumUid"] == uid {
                            tileset["tagsSourceEnumUid"] = Value::Null;
                            tileset["enumTags"] = json!([]);
                        }
                    }
                }
            }
            let mut grid_presence = std::mem::take(&mut p.grid_presence);
            for key in p.level_keys() {
                let level = if matches!(kind, "layers" | "tilesets") {
                    p.level_mut(key)
                } else {
                    p.level_summary_mut(key)
                }
                .ok_or_else(|| invalid("level not loaded"))?;
                if let Some(layers) = level["layerInstances"].as_array_mut() {
                    if kind == "layers" {
                        layers.retain(|layer| {
                            if layer["layerDefUid"] != uid {
                                return true;
                            }
                            if let Some(iid) = layer["iid"].as_str() {
                                grid_presence.remove(iid);
                            }
                            false
                        });
                    }
                    for layer in layers {
                        if kind == "entities"
                            && let Some(entities) = layer["entityInstances"].as_array_mut()
                        {
                            entities.retain(|e| e["defUid"] != uid);
                        }
                        if kind == "tilesets" && layer["__tilesetDefUid"] == uid {
                            layer["__tilesetDefUid"] = Value::Null;
                            layer["__tilesetRelPath"] = Value::Null;
                            layer["overrideTilesetUid"] = Value::Null;
                            layer["gridTiles"] = json!([]);
                            layer["autoLayerTiles"] = json!([]);
                        }
                    }
                }
            }
            p.grid_presence = grid_presence;
            if kind == "layers"
                && let Some(defs) = p.json["defs"]["layers"].as_array_mut()
            {
                for d in defs {
                    detach_layer_links(d, uid, None);
                }
            }
            if kind == "tilesets" {
                for field in p.native_root_values_mut() {
                    clear_tileset_references(field, uid);
                }
                for l in p.external_levels.values_mut() {
                    clear_tileset_references(l, uid);
                }
            }
            // Removing an entity cannot affect tile rules. Enum removal has
            // already refreshed any layers that lost their biome field.
            if matches!(kind, "entities" | "enums" | "externalEnums") {
                p.refresh_derived_data()
            } else {
                p.refresh_auto_and_derived()
            }
        })
    }
    fn entity_reference_index(&self, keys: &[LevelKey]) -> Result<EntityReferences> {
        let mut refs = EntityReferences::default();
        for &key in keys {
            let level = self
                .level_summary(key)
                .ok_or_else(|| invalid("all external levels must be loaded"))?;
            let world_iid = match key.world {
                Some(world) => &self.json["worlds"][world]["iid"],
                None => &self.json["dummyWorldIid"],
            };
            for layer in level["layerInstances"].as_array().into_iter().flatten() {
                let Some(entities) = layer["entityInstances"]
                    .as_array()
                    .filter(|entities| !entities.is_empty())
                else {
                    continue;
                };
                let location = refs.locations.len();
                refs.locations.push([
                    layer["iid"].clone(),
                    level["iid"].clone(),
                    world_iid.clone(),
                ]);
                for entity in entities {
                    let Some(iid) = entity["iid"].as_str() else {
                        continue;
                    };
                    if refs
                        .by_iid
                        .insert(iid.to_owned(), (location, OnceCell::new()))
                        .is_some()
                    {
                        return Err(invalid("duplicate entity IID"));
                    }
                }
            }
        }
        Ok(refs)
    }

    /// Check links before editing. An unavailable external document must not
    /// be mistaken for an empty level when cutting or restoring an entity.
    pub(crate) fn level_referencing(
        &self,
        key: LevelKey,
        targets: &BTreeSet<String>,
    ) -> Result<Option<&Value>> {
        let level = self
            .level_summary(key)
            .ok_or_else(|| invalid("all external levels must be loaded"))?;
        let linked = if self.level_revision(key).is_some() {
            !self.reference_targets(key).is_disjoint(targets)
        } else {
            // Inline levels have no cached index. Stop at the first match.
            reference_fields(level)
                .any(|(_, field)| field_targets(field).any(|id| targets.contains(id)))
        };
        Ok(linked.then_some(level))
    }

    /// Refresh exported values after structural edits, including references in other external documents.
    pub fn refresh_derived_data(&mut self) -> Result<()> {
        self.refresh_derived_levels(RefreshScope::All)
    }

    /// Local additions and translations keep incoming reference locations intact.
    pub fn refresh_level_entities(&mut self, key: LevelKey) -> Result<()> {
        self.refresh_derived_levels(RefreshScope::Local(key))
    }

    /// Removing or relocating an IID also invalidates its incoming links,
    /// but entity edits never change world layout or adjacency.
    pub(crate) fn refresh_entity_edits(
        &mut self,
        edited: impl IntoIterator<Item = LevelKey>,
        targets: BTreeSet<String>,
    ) -> Result<()> {
        self.refresh_derived_levels(RefreshScope::Entities {
            edited: edited.into_iter().collect(),
            targets,
        })
    }

    fn refresh_after_removal(&mut self, resized: Option<LevelKey>) -> Result<()> {
        self.refresh_derived_levels(RefreshScope::Removal(resized))
    }

    fn refresh_derived_levels(&mut self, scope: RefreshScope) -> Result<()> {
        let scope = if self.external_levels.is_empty() || self.json["jsonVersion"] != "1.5.4" {
            RefreshScope::All
        } else {
            scope
        };
        let layout_changed = matches!(scope, RefreshScope::All | RefreshScope::Removal(_));
        if layout_changed {
            self.refresh_level_names()?;
        }
        let mut keys = self.level_keys();
        let refs = self.entity_reference_index(&keys)?;
        match scope {
            RefreshScope::All => {}
            RefreshScope::Local(key) => keys = vec![key],
            RefreshScope::Removal(resized) => keys.retain(|&key| {
                Some(key) == resized
                    || self
                        .reference_targets(key)
                        .iter()
                        .any(|iid| !refs.contains_key(iid))
            }),
            RefreshScope::Entities { edited, targets } => keys.retain(|&key| {
                edited.contains(&key)
                    || (!targets.is_empty() && !self.reference_targets(key).is_disjoint(&targets))
            }),
        }
        crate::field_edit::refresh_field_values(self, &refs, &keys)?;
        let identifier_style = self.json["identifierStyle"]
            .as_str()
            .unwrap_or("Capitalize")
            .to_owned();
        let default_bg = self.json["defaultLevelBgColor"]
            .as_str()
            .or_else(|| self.json["bgColor"].as_str())
            .map(str::to_owned);
        let (defs, mut levels) = self.definitions_and_summaries_mut();
        let index_definitions = |kind| {
            let mut index = HashMap::new();
            for definition in defs[kind].as_array().into_iter().flatten() {
                index.entry(&definition["uid"]).or_insert(definition);
            }
            index
        };
        let layer_defs = index_definitions("layers");
        let entity_defs = index_definitions("entities");
        let mut tileset_paths = HashMap::new();
        for tileset in defs["tilesets"].as_array().into_iter().flatten() {
            tileset_paths
                .entry(tileset["uid"].as_i64())
                .or_insert(&tileset["relPath"]);
        }
        let enums = crate::FieldEnumLookup::from_defs(defs, &identifier_style);
        for key in &keys {
            let free = levels
                .layout(key.world)
                .is_none_or(|l| l == "Free" || l == "GridVania");
            let level = levels
                .get_mut(*key)
                .ok_or_else(|| invalid("level not found"))?;
            if let Some(bg) = level["bgColor"].as_str().or(default_bg.as_deref()) {
                level["__bgColor"] = json!(bg);
            }
            let uid = level["uid"].clone();
            let wx = level["worldX"].as_i64().unwrap_or(0);
            let wy = level["worldY"].as_i64().unwrap_or(0);
            if let Some(layers) = level["layerInstances"].as_array_mut() {
                for layer in layers {
                    let d = layer_defs.get(&layer["layerDefUid"]);
                    if let Some(d) = d {
                        layer["__identifier"] = d["identifier"].clone();
                        layer["__opacity"] = d.get("displayOpacity").cloned().unwrap_or(json!(1));
                        layer["__pxTotalOffsetX"] = json!(
                            d["pxOffsetX"].as_i64().unwrap_or(0)
                                + layer["pxOffsetX"].as_i64().unwrap_or(0)
                        );
                        layer["__pxTotalOffsetY"] = json!(
                            d["pxOffsetY"].as_i64().unwrap_or(0)
                                + layer["pxOffsetY"].as_i64().unwrap_or(0)
                        );
                        let ts_uid = layer["overrideTilesetUid"]
                            .as_i64()
                            .or_else(|| d["tilesetDefUid"].as_i64());
                        layer["__tilesetDefUid"] = json!(ts_uid);
                        layer["__tilesetRelPath"] = tileset_paths
                            .get(&ts_uid)
                            .copied()
                            .cloned()
                            .unwrap_or(Value::Null);
                    }
                    layer["levelId"] = uid.clone();
                    let g = layer["__gridSize"].as_i64().unwrap_or(1).max(1);
                    if let Some(entities) = layer["entityInstances"].as_array_mut() {
                        for e in entities {
                            let x = e["px"][0].as_i64().unwrap_or(0);
                            let y = e["px"][1].as_i64().unwrap_or(0);
                            if let Some(d) = entity_defs.get(&e["defUid"]) {
                                e["__identifier"] = d["identifier"].clone();
                                e["__smartColor"] = smart_color(
                                    d["fieldDefs"].as_array(),
                                    e["fieldInstances"].as_array(),
                                    &enums,
                                )
                                .unwrap_or_else(|| d["color"].clone());
                                e["__tile"] = e["fieldInstances"]
                                    .as_array()
                                    .and_then(|fs| {
                                        fs.iter().find_map(|f| {
                                            (!f["__tile"].is_null()).then(|| f["__tile"].clone())
                                        })
                                    })
                                    .unwrap_or_else(|| d["tileRect"].clone());
                                e["__tags"] = d.get("tags").cloned().unwrap_or(json!([]));
                                e["__pivot"] = json!([
                                    canonical_number(d["pivotX"].as_f64().unwrap_or(0.)),
                                    canonical_number(d["pivotY"].as_f64().unwrap_or(0.))
                                ]);
                                e["__grid"] = json!([
                                    (x - i64::from(d["pivotX"].as_f64() == Some(1.))) / g,
                                    (y - i64::from(d["pivotY"].as_f64() == Some(1.))) / g
                                ]);
                            }
                            if free {
                                e["__worldX"] = json!(wx + x);
                                e["__worldY"] = json!(wy + y);
                            } else if let Some(e) = e.as_object_mut() {
                                e.remove("__worldX");
                                e.remove("__worldY");
                            }
                        }
                    }
                }
            }
            visit_fields_mut(level, |f| refresh_refs(f, &refs));
        }
        self.refresh_table_of_contents()?;
        if layout_changed {
            self.refresh_level_neighbours()?;
        }
        for key in keys {
            self.refresh_external_summary(key);
        }
        Ok(())
    }
}
fn convert_layer_instance(
    layer: &mut Value,
    kind: &str,
    allow_loss: bool,
    presence: &mut GridPresences,
) -> Result<()> {
    if !allow_loss {
        let loses_grid = kind != "IntGrid"
            && layer["intGridCsv"]
                .as_array()
                .is_some_and(|vs| vs.iter().any(|v| *v != 0));
        let loses_entities = kind != "Entities"
            && layer["entityInstances"]
                .as_array()
                .is_some_and(|vs| !vs.is_empty());
        let loses_tiles = kind != "Tiles"
            && layer["gridTiles"]
                .as_array()
                .is_some_and(|vs| !vs.is_empty());
        if loses_grid || loses_entities || loses_tiles {
            return Err(invalid(
                "layer conversion would discard content; explicit allow_loss is required",
            ));
        }
    }
    // The transaction already owns these tiles. Move them into the manual
    // layer and rewrite only the grid coordinates and selection indices.
    let mut tiles = match layer["autoLayerTiles"].take() {
        Value::Array(tiles) if kind == "Tiles" => tiles,
        _ => Vec::new(),
    };
    let width = layer["__cWid"].as_i64().unwrap_or(1).max(1);
    let grid = layer["__gridSize"].as_i64().unwrap_or(1).max(1);
    for tile in &mut tiles {
        if !tile.is_object() {
            return Err(invalid("invalid auto-layer tile"));
        }
        let x = tile["px"][0].as_i64().unwrap_or(0) / grid;
        let y = tile["px"][1].as_i64().unwrap_or(0) / grid;
        let index = y
            .checked_mul(width)
            .and_then(|row| row.checked_add(x))
            .ok_or_else(|| invalid("tile index out of range"))?;
        tile["px"] = json!([x * grid, y * grid]);
        tile["d"] = json!([index]);
    }
    layer["gridTiles"] = Value::Array(tiles);
    layer["autoLayerTiles"] = json!([]);
    if kind != "Entities" {
        layer["entityInstances"] = json!([]);
    }
    if let Some(iid) = layer["iid"].as_str() {
        if kind == "IntGrid" {
            presence.insert(iid.into(), GridPresence::empty());
        } else {
            presence.remove(iid);
        }
    }
    let count = if kind == "IntGrid" {
        layer["__cWid"]
            .as_u64()
            .unwrap_or(0)
            .checked_mul(layer["__cHei"].as_u64().unwrap_or(0))
            .filter(|n| *n <= MAX_LAYER_CELLS as u64)
            .ok_or_else(|| invalid("IntGrid allocation too large"))?
    } else {
        0
    };
    layer["intGridCsv"] = Value::Array(vec![Value::from(0); count as usize]);
    layer["__type"] = json!(kind);
    Ok(())
}

// Removing or converting the source must not discard the target's rules.
fn detach_layer_links(def: &mut Value, uid: i64, new_kind: Option<&str>) {
    if new_kind != Some("IntGrid") && def["autoSourceLayerDefUid"] == uid {
        def["autoSourceLayerDefUid"] = Value::Null;
    }
    if !matches!(new_kind, Some("IntGrid" | "Tiles")) {
        if let Some(blockers) = def["layerUidsPreventingAutoTilingHere"].as_array_mut() {
            blockers.retain(|blocker| blocker.as_i64() != Some(uid));
        }
        if def["autoTilesKilledByOtherLayerUid"] == uid {
            def["autoTilesKilledByOtherLayerUid"] = Value::Null;
        }
    }
}

fn clear_tileset_references(v: &mut Value, uid: i64) {
    match v {
        Value::Object(m) => {
            for key in [
                "tilesetDefUid",
                "tilesetUid",
                "tilesetId",
                "iconTilesetUid",
                "overrideTilesetUid",
            ] {
                if m.get(key).is_some_and(|v| *v == uid) {
                    m.insert(key.into(), Value::Null);
                }
            }
            for value in m.values_mut() {
                clear_tileset_references(value, uid);
            }
        }
        Value::Array(a) => {
            for v in a {
                clear_tileset_references(v, uid);
            }
        }
        _ => {}
    }
}
fn refresh_refs(field: &mut Value, refs: &EntityReferences) {
    let Some(array) = entity_ref_array(field) else {
        return;
    };
    if let Some(values) = field["realEditorValues"].as_array_mut() {
        if array {
            values.retain(|v| {
                v.is_null() || v["params"][0].as_str().is_none_or(|i| refs.contains_key(i))
            });
        } else {
            for v in values {
                if v["params"][0]
                    .as_str()
                    .is_some_and(|i| !refs.contains_key(i))
                {
                    *v = Value::Null;
                }
            }
        }
    }
    if array {
        if let Some(values) = field["__value"].as_array_mut() {
            values.retain_mut(|v| {
                if v.is_null() {
                    return true;
                }
                if let Some(new) = ref_iid(v).and_then(|iid| refs.get(iid)) {
                    *v = new.clone();
                    true
                } else {
                    false
                }
            });
        }
    } else {
        field["__value"] = ref_iid(&field["__value"])
            .and_then(|i| refs.get(i))
            .cloned()
            .unwrap_or(Value::Null);
    }
}
impl Project {
    /// Rename a definition tag using LDtk's Free identifier rules.
    /// Entity-wide renames also update entity field and layer tag filters.
    /// Layer renames are scoped to layer UI tags.
    pub fn rename_definition_tag(
        &mut self,
        kind: &str,
        uid: i64,
        old: &str,
        new: &str,
        everywhere: bool,
    ) -> Result<()> {
        fn rename(tags: &mut Value, old: &str, new: &str) {
            if let Some(tags) = tags.as_array_mut()
                && tags.iter().any(|v| v == old)
            {
                tags.retain(|v| v != old);
                if !tags.iter().any(|v| v == new) {
                    tags.push(json!(new));
                }
            }
        }
        let new = Self::cleanup_tag(new).ok_or_else(|| invalid("invalid tag"))?;
        let key = match kind {
            "layers" => "uiFilterTags",
            "entities" | "tilesets" | "enums" => "tags",
            _ => return Err(invalid("unsupported tag definition kind")),
        };
        self.edit_document(|p| {
            let defs = p.json["defs"][kind]
                .as_array_mut()
                .ok_or_else(|| invalid("definitions missing"))?;
            if !defs.iter().any(|d| {
                d["uid"] == uid
                    && d[key]
                        .as_array()
                        .is_some_and(|t| t.iter().any(|v| v == old))
            }) {
                return Err(invalid("definition tag not found"));
            }
            if old == new {
                return Ok(());
            }
            for def in defs {
                if (everywhere || def["uid"] == uid)
                    && let Some(tags) = def.get_mut(key)
                {
                    rename(tags, old, &new);
                }
                if everywhere && kind == "entities" {
                    for field in def
                        .get_mut("fieldDefs")
                        .and_then(Value::as_array_mut)
                        .into_iter()
                        .flatten()
                    {
                        if let Some(tags) = field.get_mut("allowedRefTags") {
                            rename(tags, old, &new);
                        }
                    }
                }
            }
            if everywhere && kind == "entities" {
                for field in p.json["defs"]["levelFields"]
                    .as_array_mut()
                    .into_iter()
                    .flatten()
                {
                    if let Some(tags) = field.get_mut("allowedRefTags") {
                        rename(tags, old, &new);
                    }
                }
                for layer in p.json["defs"]["layers"]
                    .as_array_mut()
                    .into_iter()
                    .flatten()
                {
                    for key in ["requiredTags", "excludedTags"] {
                        if let Some(tags) = layer.get_mut(key) {
                            rename(tags, old, &new);
                        }
                    }
                }
            }
            if kind == "layers" {
                Ok(())
            } else {
                p.refresh_derived_data()
            }
        })
    }

    pub fn update_entity_definition(&mut self, uid: i64, patch: &Value) -> Result<()> {
        Self::validate_tag_patch(patch, &["tags"])?;
        self.edit_document(|p| {
            let old = p
                .definition("entities", uid)
                .ok_or_else(|| invalid("entity definition not found"))?
                .clone();
            let fields = patch
                .as_object()
                .ok_or_else(|| invalid("entity patch must be an object"))?;
            if fields
                .keys()
                .any(|k| ["uid", "fieldDefs"].contains(&k.as_str()))
            {
                return Err(invalid("UID and fields require explicit operations"));
            }
            if let Some(id) = patch.get("identifier") {
                let name = id.as_str().unwrap_or_default();
                p.rename_definition("entities", uid, name)?;
            }
            let d = p.json["defs"]["entities"]
                .as_array_mut()
                .expect("found entities")
                .iter_mut()
                .find(|d| d["uid"] == uid)
                .expect("found entity");
            for (k, v) in fields {
                d[k] = v.clone();
            }
            if fields
                .get("exportToToc")
                .and_then(Value::as_bool)
                .is_some_and(|enabled| enabled != (old["exportToToc"] == true))
                && let Some(field_defs) = d["fieldDefs"].as_array_mut()
            {
                for field in field_defs
                    .iter_mut()
                    .filter(|field| field["exportToToc"] == true)
                {
                    field["exportToToc"] = json!(false);
                }
            }
            for key in ["width", "height"] {
                if d[key]
                    .as_i64()
                    .is_none_or(|n| n <= 0 || n > i64::from(i32::MAX))
                {
                    return Err(invalid("entity dimensions must be positive integers"));
                }
            }
            for key in ["pivotX", "pivotY"] {
                if d[key].as_f64().is_none_or(|n| !n.is_finite()) {
                    return Err(invalid("entity pivot must be a finite number"));
                }
            }
            for (min, max) in [("minWidth", "maxWidth"), ("minHeight", "maxHeight")] {
                if d[min]
                    .as_i64()
                    .zip(d[max].as_i64())
                    .is_some_and(|(a, b)| a > b)
                {
                    return Err(invalid("entity minimum exceeds maximum"));
                }
            }
            let new = d.clone();
            for key in p.level_keys() {
                let level = p
                    .level_summary_mut(key)
                    .ok_or_else(|| invalid("level not loaded"))?;
                if let Some(ls) = level["layerInstances"].as_array_mut() {
                    for l in ls {
                        if let Some(es) = l["entityInstances"].as_array_mut() {
                            for e in es {
                                if e["defUid"] != uid {
                                    continue;
                                }
                                for (axis, resizable, min, max) in [
                                    ("width", "resizableX", "minWidth", "maxWidth"),
                                    ("height", "resizableY", "minHeight", "maxHeight"),
                                ] {
                                    let mut value =
                                        if new[resizable] != true || e[axis] == old[axis] {
                                            new[axis].as_i64().expect("validated size")
                                        } else {
                                            e[axis].as_i64().unwrap_or(1)
                                        };
                                    if let Some(m) = new[min].as_i64() {
                                        value = value.max(m);
                                    }
                                    if let Some(m) = new[max].as_i64() {
                                        value = value.min(m);
                                    }
                                    e[axis] = json!(value);
                                }
                                e["__smartColor"] = new["color"].clone();
                                e["__tile"] = new["tileRect"].clone();
                            }
                        }
                    }
                }
            }
            p.refresh_derived_data()
        })
    }
    pub fn update_tileset_definition(&mut self, uid: i64, patch: &Value) -> Result<()> {
        self.update_tileset_definition_with_policy(
            uid,
            patch,
            crate::definitions::TilesetRemap::AtlasCoordinates,
            false,
        )
        .map(|_| ())
    }
    pub fn update_definition(&mut self, kind: &str, uid: i64, patch: &Value) -> Result<()> {
        match kind {
            "entities" => self.update_entity_definition(uid, patch),
            "tilesets" => self.update_tileset_definition(uid, patch),
            "layers" => self.update_layer_properties(uid, patch),
            "enums" => self.update_enum_definition(uid, patch),
            _ => Err(invalid("unknown editable definition kind")),
        }
    }
}
impl Project {
    pub fn set_world_layout(
        &mut self,
        world: Option<usize>,
        layout: &str,
        grid_w: i32,
        grid_h: i32,
    ) -> Result<()> {
        self.edit_document(|p| {
            if !["Free", "GridVania", "LinearHorizontal", "LinearVertical"].contains(&layout)
                || grid_w <= 0
                || grid_h <= 0
            {
                return Err(invalid("invalid world layout or grid dimensions"));
            }
            let old = container(p, world)?["worldLayout"]
                .as_str()
                .unwrap_or("Free")
                .to_owned();
            let old_w = container(p, world)?["worldGridWidth"]
                .as_i64()
                .unwrap_or(256)
                .max(1);
            let old_h = container(p, world)?["worldGridHeight"]
                .as_i64()
                .unwrap_or(256)
                .max(1);
            let mut linear_pos = 0;
            for key in p.level_keys_in_world(world) {
                let l = p
                    .level_mut(key)
                    .ok_or_else(|| invalid("level not loaded"))?;
                if layout.starts_with("Linear") {
                    l["worldX"] = json!(-1);
                    l["worldY"] = json!(-1);
                } else if layout == "GridVania" {
                    let (x, y) = if old == "LinearHorizontal" {
                        let x = linear_pos * i64::from(grid_w);
                        linear_pos += (l["pxWid"].as_i64().unwrap_or(1) + i64::from(grid_w) - 1)
                            / i64::from(grid_w);
                        (x, 0)
                    } else if old == "LinearVertical" {
                        let y = linear_pos * i64::from(grid_h);
                        linear_pos += (l["pxHei"].as_i64().unwrap_or(1) + i64::from(grid_h) - 1)
                            / i64::from(grid_h);
                        (0, y)
                    } else {
                        let denom_x = if old == "GridVania" {
                            old_w
                        } else {
                            i64::from(grid_w)
                        };
                        let denom_y = if old == "GridVania" {
                            old_h
                        } else {
                            i64::from(grid_h)
                        };
                        (
                            l["worldX"].as_i64().unwrap_or(0) / denom_x * i64::from(grid_w),
                            l["worldY"].as_i64().unwrap_or(0) / denom_y * i64::from(grid_h),
                        )
                    };
                    l["worldX"] = json!(x);
                    l["worldY"] = json!(y);
                } else if old.starts_with("Linear") {
                    if old == "LinearHorizontal" {
                        l["worldX"] = json!(linear_pos);
                        l["worldY"] = json!(0);
                        linear_pos += l["pxWid"].as_i64().unwrap_or(0) + 48;
                    } else {
                        l["worldY"] = json!(linear_pos);
                        l["worldX"] = json!(0);
                        linear_pos += l["pxHei"].as_i64().unwrap_or(0) + 48;
                    }
                }
            }
            let w = world_mut(p, world)?;
            w["worldLayout"] = json!(layout);
            w["worldGridWidth"] = json!(grid_w);
            w["worldGridHeight"] = json!(grid_h);
            if old != layout {
                tidy_gridvania_defaults(w);
            }
            p.refresh_derived_data()
        })
    }
    pub fn change_layer_grid_size(&mut self, uid: i64, new_grid: i32) -> Result<()> {
        self.edit_document(|p| {
            if new_grid <= 0 {
                return Err(invalid("grid size must be positive"));
            }
            p.layer_def(uid)
                .ok_or_else(|| invalid("layer definition not found"))?;
            let affected: Vec<_> = p.json["defs"]["layers"]
                .as_array()
                .expect("found layers")
                .iter()
                .filter(|d| d["uid"] == uid || d["autoSourceLayerDefUid"] == uid)
                .filter_map(|d| d["uid"].as_i64())
                .collect();
            let entities = p.json["defs"]["entities"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            let mut grid_presence = std::mem::take(&mut p.grid_presence);
            for key in p.level_keys() {
                let l = p
                    .level_mut(key)
                    .ok_or_else(|| invalid("level not loaded"))?;
                let pw = l["pxWid"].as_i64().unwrap_or(0);
                let ph = l["pxHei"].as_i64().unwrap_or(0);
                if let Some(ls) = l["layerInstances"].as_array_mut() {
                    for layer in ls {
                        if !affected.iter().any(|uid| layer["layerDefUid"] == *uid) {
                            continue;
                        }
                        let old = layer["__gridSize"]
                            .as_i64()
                            .filter(|n| *n > 0)
                            .ok_or_else(|| invalid("invalid old grid size"))?;
                        let g = i64::from(new_grid);
                        let nw = layer_cell_extent(pw, layer["pxOffsetX"].as_i64().unwrap_or(0), g);
                        let nh = layer_cell_extent(ph, layer["pxOffsetY"].as_i64().unwrap_or(0), g);
                        let cells = nw
                            .checked_mul(nh)
                            .filter(|n| *n <= MAX_LAYER_CELLS)
                            .ok_or_else(|| invalid("grid allocation too large"))?;
                        match layer["__type"].as_str() {
                            Some("IntGrid") => {
                                reflow_int_grid(
                                    layer,
                                    nw,
                                    cells,
                                    [0, 0],
                                    &mut grid_presence,
                                    old != g,
                                )?;
                            }
                            Some("Tiles") => {
                                if let Some(tiles) = layer["gridTiles"].as_array_mut() {
                                    tiles.retain_mut(|t| {
                                        let x = t["px"][0].as_i64().unwrap_or(0) / old;
                                        let y = t["px"][1].as_i64().unwrap_or(0) / old;
                                        t["px"] = json!([x * g, y * g]);
                                        t["d"] = json!([y * nw + x]);
                                        x >= 0 && y >= 0 && x < nw && y < nh
                                    });
                                }
                            }
                            Some("Entities") => {
                                if let Some(es) = layer["entityInstances"].as_array_mut() {
                                    for e in es {
                                        for i in 0..2 {
                                            e["px"][i] = json!(
                                                (e["px"][i].as_f64().unwrap_or(0.) * g as f64
                                                    / old as f64)
                                                    .floor()
                                                    as i64
                                            );
                                        }
                                        if let Some(d) =
                                            entities.iter().find(|d| d["uid"] == e["defUid"])
                                        {
                                            for axis in ["width", "height"] {
                                                if e[axis] != d[axis] {
                                                    e[axis] = json!(
                                                        (e[axis].as_f64().unwrap_or(1.) * g as f64
                                                            / old as f64)
                                                            .floor()
                                                            .max(1.)
                                                            as i64
                                                    );
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                            _ => {}
                        }
                        layer["__gridSize"] = json!(g);
                        layer["__cWid"] = json!(nw);
                        layer["__cHei"] = json!(nh);
                        layer["autoLayerTiles"] = json!([]);
                    }
                }
            }
            p.grid_presence = grid_presence;
            for d in p.json["defs"]["layers"]
                .as_array_mut()
                .expect("found layers")
            {
                if affected.iter().any(|uid| d["uid"] == *uid) {
                    d["gridSize"] = json!(new_grid);
                }
            }
            for key in p.level_keys() {
                p.rebuild_auto_layers(key)?;
            }
            p.refresh_derived_data()
        })
    }
    /// Explicitly discard incompatible content. Auto-layer tiles can be flattened into Tiles.
    pub fn convert_layer_type(&mut self, uid: i64, kind: &str, allow_loss: bool) -> Result<()> {
        if !matches!(kind, "IntGrid" | "Entities" | "Tiles" | "AutoLayer") {
            return Err(invalid("unknown layer type"));
        }
        let def = self
            .layer_def(uid)
            .ok_or_else(|| invalid("layer definition not found"))?;
        if def["type"] == kind {
            return Ok(());
        }
        self.edit_document(|p| {
            let mut grid_presence = std::mem::take(&mut p.grid_presence);
            for key in p.level_keys() {
                let level = p.level_mut(key).ok_or_else(|| invalid("level not loaded"))?;
                for layer in level["layerInstances"].as_array_mut().into_iter().flatten() {
                    if layer["layerDefUid"] == uid {
                        convert_layer_instance(layer, kind, allow_loss, &mut grid_presence)?;
                    }
                }
            }
            p.grid_presence = grid_presence;
            let defs = p.json["defs"]["layers"].as_array_mut().expect("found layers");
            let def = defs.iter_mut().find(|d|d["uid"] == uid).expect("found definition");
            def["type"] = json!(kind);
            def["__type"] = json!(kind);
            if matches!(kind, "Tiles" | "Entities") {
                def["autoRuleGroups"] = json!([]);
                def["autoSourceLayerDefUid"] = Value::Null;
            }
            if kind == "IntGrid" && def["intGridValues"].as_array().is_none_or(Vec::is_empty) {
                def["intGridValues"] = json!([{"value":1,"identifier":null,"color":"#000000","tile":null,"groupUid":0}]);
            }
            // Capture dependencies before unlinking. A blocker converted to
            // another valid type can still have a different occupied area.
            let mut affected = Vec::new();
            for other in defs {
                if (other["autoSourceLayerDefUid"] == uid || crate::autotile::blocks_auto_layer(other, uid))
                    && let Some(target) = other["uid"].as_i64()
                {
                    affected.push(target);
                }
                detach_layer_links(other, uid, Some(kind));
            }
            for key in p.level_keys() {
                for &target in &affected {
                    p.rebuild_auto_layer(key, target)?;
                }
            }
            p.refresh_derived_data()
        })
    }
}
impl Project {
    #[allow(clippy::too_many_arguments)]
    pub fn transfer_entity(
        &mut self,
        from: LevelKey,
        from_layer: usize,
        index: usize,
        to: LevelKey,
        to_layer: usize,
        x: i32,
        y: i32,
    ) -> Result<()> {
        self.edit_document(|p| {
            let mut entity = p
                .layer_summary(from, from_layer)
                .and_then(|l| l["entityInstances"].get(index))
                .cloned()
                .ok_or_else(|| invalid("entity not found"))?;
            let destination = p
                .layer_summary(to, to_layer)
                .ok_or_else(|| invalid("destination layer not found"))?;
            if destination["__type"] != "Entities" {
                return Err(invalid("destination requires an Entities layer"));
            }
            destination["entityInstances"]
                .as_array()
                .ok_or_else(|| invalid("destination entity array missing"))?;
            let def = p
                .definition("entities", entity["defUid"].as_i64().unwrap_or(-1))
                .ok_or_else(|| invalid("entity definition missing"))?;
            if !p.layer_accepts_entity(destination, def) {
                return Err(invalid("destination layer excludes this entity's tags"));
            }
            let targets = entity["iid"]
                .as_str()
                .map(str::to_owned)
                .into_iter()
                .collect();
            entity["px"] = json!([x, y]);
            p.layer_summary_mut(from, from_layer)
                .expect("validated source")["entityInstances"]
                .as_array_mut()
                .expect("validated source array")
                .remove(index);
            p.layer_summary_mut(to, to_layer)
                .expect("validated destination")["entityInstances"]
                .as_array_mut()
                .expect("validated destination array")
                .push(entity);
            p.refresh_entity_edits([from, to], targets)
        })
    }
}
impl Project {
    pub(crate) fn refresh_auto_and_derived(&mut self) -> Result<()> {
        self.refresh_derived_data()?;
        for key in self.level_keys() {
            self.rebuild_auto_layers(key)?;
        }
        self.refresh_derived_data()
    }
}
fn smart_color(
    defs: Option<&Vec<Value>>,
    fields: Option<&Vec<Value>>,
    enums: &crate::FieldEnumLookup<'_>,
) -> Option<Value> {
    for d in defs? {
        if d["useForSmartColor"] != true {
            continue;
        }
        let f = fields?.iter().find(|f| f["defUid"] == d["uid"])?;
        let kind = f["__type"].as_str().unwrap_or("");
        let values = if kind.starts_with("Array<") {
            f["__value"].as_array().map_or(&[][..], Vec::as_slice)
        } else {
            std::slice::from_ref(&f["__value"])
        };
        for v in values {
            if v.is_null() {
                continue;
            }
            if matches!(kind, "Color" | "Array<Color>") {
                return Some(v.clone());
            }
            if let Some((_, name)) = kind.trim_end_matches('>').split_once('.')
                && let Some(color) = enums.entity_color(name, v)
            {
                if let Some(c) = color.as_i64() {
                    return Some(json!(format!("#{:06X}", c & 0xFFFFFF)));
                }
                return Some(color.clone());
            }
        }
    }
    None
}
pub(crate) fn canonical_number(n: f64) -> Value {
    let n = (n * 1000. + 0.5).floor() / 1000.;
    if n.fract() == 0. {
        json!(n as i64)
    } else {
        json!(n)
    }
}
impl Project {
    pub fn move_level_to_world(
        &mut self,
        key: LevelKey,
        world: Option<usize>,
        index: usize,
    ) -> Result<LevelKey> {
        self.edit_document(|p| {
            p.level_summary(key)
                .ok_or_else(|| invalid("source level not loaded"))?;
            let target_len = container(p, world)?["levels"]
                .as_array()
                .ok_or_else(|| invalid("destination levels missing"))?
                .len()
                - usize::from(key.world == world);
            if index > target_len {
                return Err(invalid("destination level index outside world"));
            }
            let level = levels_mut(p, key.world)?.remove(key.level);
            levels_mut(p, world)?.insert(index, level);
            p.refresh_derived_data()?;
            Ok(LevelKey {
                world,
                level: index,
            })
        })
    }
    pub fn duplicate_world(&mut self, index: usize, name: &str) -> Result<usize> {
        self.edit_document(|p| {
            let mut world = container(p, Some(index))?.clone();
            world["iid"] = iid();
            world["identifier"] = json!(name);
            let levels = world["levels"]
                .as_array_mut()
                .ok_or_else(|| invalid("levels missing"))?;
            // Inline levels were copied with the world. Load only the external stubs.
            for (key, level) in p.level_keys_in_world(Some(index)).zip(levels.iter_mut()) {
                if level["externalRelPath"].is_string() {
                    *level = p
                        .clone_level_data(key)
                        .ok_or_else(|| invalid("source level not loaded"))?;
                }
            }
            let new_index = p.add_world(name)?;
            let uids = alloc_uids(p, levels.len())?;
            let mut remaps = BTreeMap::new();
            let mut names: BTreeSet<_> = p
                .iter_level_keys()
                .filter_map(|key| {
                    p.level_summary(key)?["identifier"]
                        .as_str()
                        .map(str::to_owned)
                })
                .collect();
            for (level, uid) in levels.iter_mut().zip(uids) {
                p.assign_copy_ids(level, uid, &mut remaps)?;
                let original = level["identifier"].as_str().unwrap_or("Level");
                let mut name = format!("{original}_copy");
                if !valid_identifier(&name) {
                    return Err(invalid("invalid level identifier"));
                }
                let mut suffix = 2;
                while names.contains(&name) {
                    name = format!("{original}_copy{suffix}");
                    suffix += 1;
                }
                names.insert(name.clone());
                level["identifier"] = Value::String(name);
            }
            for level in levels {
                remap_refs(level, &remaps, true);
            }
            p.json["worlds"][new_index] = world;
            p.refresh_derived_data()?;
            Ok(new_index)
        })
    }
}
/// Preview a right/bottom entity handle without allocating or changing a document.
/// A height-only request uses the original vertical-handle aspect-ratio rule.
pub fn constrained_entity_size(
    def: &Value,
    requested: [i32; 2],
    initial: [i32; 2],
    snap: Option<i32>,
) -> [i32; 2] {
    let resizable = [def["resizableX"] == true, def["resizableY"] == true];
    let mut size = initial.map(i64::from);
    for axis in 0..2 {
        if resizable[axis] {
            size[axis] = i64::from(requested[axis]);
            if requested[axis] != initial[axis]
                && let Some(grid) = snap.filter(|g| *g > 0)
            {
                size[axis] =
                    ((size[axis] as f64 / f64::from(grid) + 0.5).floor() as i64) * i64::from(grid);
            }
        }
    }
    if resizable[0] && resizable[1] && def["keepAspectRatio"] == true {
        let ratio = def["height"]
            .as_f64()
            .unwrap_or(f64::from(initial[1]))
            .max(1.)
            / def["width"]
                .as_f64()
                .unwrap_or(f64::from(initial[0]))
                .max(1.);
        if requested[0] == initial[0] && requested[1] != initial[1] {
            size[0] = (size[1] as f64 / ratio + 0.5).floor() as i64;
        } else {
            size[1] = (size[0] as f64 * ratio + 0.5).floor() as i64;
        }
    }
    for (axis, (min, max)) in [("minWidth", "maxWidth"), ("minHeight", "maxHeight")]
        .into_iter()
        .enumerate()
    {
        if let Some(n) = def[min].as_i64() {
            size[axis] = size[axis].max(n);
        }
        if let Some(n) = def[max].as_i64() {
            size[axis] = size[axis].min(n);
        }
        size[axis] = size[axis].clamp(1, i64::from(i32::MAX));
    }
    size.map(|v| v as i32)
}
/// Original EntityTool anchors a snapped placement at cell origin plus its pivot.
pub fn snapped_entity_position(def: &Value, local: [f32; 2], grid: i32, snap: bool) -> [i32; 2] {
    let local = local.map(|v| (f64::from(v) + 0.5).floor());
    if !snap || grid <= 0 {
        return local.map(|v| v as i32);
    }
    let grid = f64::from(grid);
    ["pivotX", "pivotY"].map(|key| {
        let axis = usize::from(key == "pivotY");
        let cell = (local[axis] / grid).floor();
        ((cell + def[key].as_f64().unwrap_or(0.)) * grid + 0.5).floor() as i32
    })
}

pub(crate) fn entity_out_of_layer_bounds(p: &Project, layer: &Value, entity: &Value) -> bool {
    let definition = p.layer_def(layer["layerDefUid"].as_i64().unwrap_or(-1));
    let factor = definition
        .and_then(|d| d["parallaxFactorX"].as_f64())
        .unwrap_or(0.);
    let scale = if definition.is_some_and(|d| d["parallaxScaling"] == true) && factor != 0. {
        (1. - factor).max(0.01)
    } else {
        1.
    };
    let grid = layer["__gridSize"].as_f64().unwrap_or(1.) * scale;
    (0..2).any(|axis| {
        let offset = layer[if axis == 0 {
            "__pxTotalOffsetX"
        } else {
            "__pxTotalOffsetY"
        }]
        .as_f64()
        .unwrap_or(0.);
        let limit = layer[if axis == 0 { "__cWid" } else { "__cHei" }]
            .as_f64()
            .unwrap_or(0.)
            * grid;
        let px = entity["px"][axis].as_f64().unwrap_or(0.);
        px < offset || px > offset + limit
    })
}
impl Project {
    /// Finish a drag and tidy just its entity. Returns true when the entity was removed.
    pub fn finish_entity_transform(
        &mut self,
        key: LevelKey,
        layer_index: usize,
        index: usize,
    ) -> Result<bool> {
        self.edit_document(|p| {
            let layer = p
                .layer_summary(key, layer_index)
                .ok_or_else(|| invalid("entity layer missing"))?;
            let entity = layer["entityInstances"]
                .get(index)
                .ok_or_else(|| invalid("entity not found"))?;
            let def = p
                .definition("entities", entity["defUid"].as_i64().unwrap_or(-1))
                .ok_or_else(|| invalid("entity definition missing"))?;
            if def["allowOutOfBounds"] != true && entity_out_of_layer_bounds(p, layer, entity) {
                return p.remove_and_refresh(key, layer_index, index);
            }
            let mut touched = json!({"entityInstances":[entity.clone()]});
            crate::field_edit::offset_point_fields(
                &mut touched,
                0,
                0,
                layer["__cWid"].as_i64().unwrap_or(0),
                layer["__cHei"].as_i64().unwrap_or(0),
            )?;
            p.layer_summary_mut(key, layer_index)
                .expect("validated layer")["entityInstances"][index] =
                touched["entityInstances"][0].take();
            p.refresh_level_entities(key)?;
            Ok(false)
        })
    }
}

#[path = "entity_transfer.rs"]
mod entity_transfer;

#[path = "level_partition.rs"]
mod level_partition;
pub use level_partition::SplitConflict;
