#[path = "definitions.rs"]
mod definitions;
#[path = "validation.rs"]
mod validation;
use super::tools::MAX_INT_GRID_REGION_CELLS;
use ldtk_core::{FilesystemSnapshot, LevelKey, Project, TilePaint};
use serde_json::{Map, Value, json};
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
};

type Arguments = Map<String, Value>;
type ToolResult = Result<Value, String>;

#[derive(serde::Serialize)]
#[serde(untagged)]
pub(super) enum ToolPayload<'a> {
    Owned(Value),
    Borrowed(&'a Value),
    Layer {
        layer: Option<&'a Value>,
    },
    Entity {
        entity: &'a Value,
        level_iid: &'a Value,
        layer_iid: &'a Value,
        layer_offset_px: [i64; 2],
    },
    IntGridRegion {
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        values: Vec<i64>,
    },
    Levels {
        levels: Vec<LevelSummary<'a>>,
    },
    Level {
        #[serde(flatten)]
        summary: LevelSummary<'a>,
        layers: Vec<LayerSummary<'a>>,
        field_instances: &'a Value,
    },
}

#[derive(serde::Serialize)]
pub(super) struct LevelSummary<'a> {
    iid: &'a Value,
    identifier: &'a Value,
    world_iid: Option<&'a str>,
    world_x: &'a Value,
    world_y: &'a Value,
    px_width: &'a Value,
    px_height: &'a Value,
}

#[derive(serde::Serialize)]
pub(super) struct LayerSummary<'a> {
    iid: &'a Value,
    identifier: &'a Value,
    #[serde(rename = "type")]
    kind: &'a Value,
    definition_uid: &'a Value,
    columns: &'a Value,
    rows: &'a Value,
    grid_size: &'a Value,
    tileset_uid: &'a Value,
}

type EntityPosition = (LevelKey, usize, usize);

#[derive(Default)]
struct IidIndex<P> {
    positions: HashMap<String, P>,
    last_match: Option<P>,
    complete: bool,
}

impl<P: Copy> IidIndex<P> {
    fn lookup<'p, I>(&mut self, iid: &str, entries: impl FnOnce(Option<P>) -> I) -> Option<P>
    where
        I: Iterator<Item = (&'p str, P)>,
    {
        let cached = self.positions.get(iid).copied();
        if cached.is_some() || self.complete {
            return cached;
        }
        for (candidate, position) in entries(self.last_match) {
            self.positions
                .entry(candidate.to_owned())
                .or_insert(position);
            if candidate == iid {
                self.last_match = Some(position);
                return Some(position);
            }
        }
        self.complete = true;
        None
    }
}

impl IidIndex<EntityPosition> {
    fn entity(&mut self, project: &Project, iid: &str) -> Option<EntityPosition> {
        self.lookup(iid, |last| {
            project.iter_entities_after(last).filter_map(|found| {
                Some((
                    found.entity["iid"].as_str()?,
                    (found.level, found.layer_index, found.entity_index),
                ))
            })
        })
    }
}

pub(super) struct Session {
    path: PathBuf,
    project: Project,
    level_keys: IidIndex<LevelKey>,
    entity_index: IidIndex<EntityPosition>,
    snapshot: Option<FilesystemSnapshot>,
    dirty: bool,
}

impl Session {
    pub(super) fn open(path: PathBuf) -> ldtk_core::Result<Self> {
        let (project, snapshot) = Project::load_with_snapshot(&path)?;
        Ok(Self {
            path,
            project,
            level_keys: IidIndex::default(),
            entity_index: IidIndex::default(),
            snapshot: Some(snapshot),
            dirty: false,
        })
    }

    pub(super) fn execute(
        &mut self,
        name: &str,
        args: &Arguments,
    ) -> Result<ToolPayload<'_>, String> {
        let value = match name {
            "project_info" => Ok(self.info()),
            "reload_project" => {
                if self.dirty && args.get("discard_changes") != Some(&Value::Bool(true)) {
                    return Err("Unsaved changes. Save first or pass discard_changes=true.".into());
                }
                self.snapshot = Some(
                    self.project
                        .reload_with_snapshot()
                        .map_err(|error| error.to_string())?,
                );
                self.reset_lookup_indexes();
                self.dirty = false;
                Ok(self.info())
            }
            _ if self.snapshot.is_none() => {
                return Err("Call reload_project before using project tools again.".into());
            }
            "get_definitions" => {
                let defs = &self.project.json["defs"];
                if defs.is_object() {
                    return Ok(ToolPayload::Borrowed(defs));
                }
                Ok(json!({}))
            }
            "list_worlds" => Ok(self.list_worlds()),
            "list_levels" => {
                return self.list_levels(args.get("world_iid").and_then(Value::as_str));
            }
            "get_level" => return self.get_level(args["level_iid"].as_str().unwrap()),
            "get_layer" => {
                let (key, layer) = self.layer_key(args)?;
                return Ok(ToolPayload::Layer {
                    layer: self.project.layer(key, layer),
                });
            }
            "get_entity" => return self.get_entity(args["entity_iid"].as_str().unwrap()),
            "get_int_grid_region" => return self.get_int_grid_region(args),
            "validate_project" => self.validate(args),
            "save_project" => {
                self.preflight(args)?;
                self.save()
            }
            "edit_entities" => self.edit_entities(args),
            name if name.ends_with("_definition") || name == "rename_enum_value" => {
                self.edit_definition(name, args)
            }
            _ => self.edit(name, args),
        }?;
        Ok(ToolPayload::Owned(value))
    }

    fn info(&self) -> Value {
        json!({
            "path":self.path.to_string_lossy(),
            "iid":self.project.json["iid"],
            "json_version":self.project.json["jsonVersion"],
            "external_levels":self.project.json["externalLevels"],
            "dirty":self.dirty,
            "reload_required":self.snapshot.is_none()
        })
    }

    fn root_world_iid(&self) -> &str {
        self.project.json["dummyWorldIid"]
            .as_str()
            .unwrap_or("root")
    }

    fn world_iid(&self, world: Option<usize>) -> Option<&str> {
        match world {
            Some(index) => self.project.json["worlds"][index]["iid"].as_str(),
            None => Some(self.root_world_iid()),
        }
    }

    fn worlds(&self) -> impl Iterator<Item = (Option<usize>, &Value)> {
        let root = &self.project.json;
        let nested = root["worlds"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        let include_root = nested.is_empty() || items(&root["levels"]).next().is_some();
        include_root.then_some((None, root)).into_iter().chain(
            nested
                .iter()
                .enumerate()
                .map(|(index, world)| (Some(index), world)),
        )
    }

    fn list_worlds(&self) -> Value {
        let worlds: Vec<_> = self.worlds().map(|(index, world)| {
            if index.is_some() {
                json!({"iid":world["iid"], "identifier":world["identifier"], "layout":world["worldLayout"]})
            } else {
                json!({"iid":self.root_world_iid(), "identifier":"World", "layout":world["worldLayout"]})
            }
        }).collect();
        Value::from_iter([("worlds", Value::Array(worlds))])
    }

    fn list_levels(&self, world_iid: Option<&str>) -> Result<ToolPayload<'_>, String> {
        let mut worlds = self
            .worlds()
            .filter(|(index, _)| world_iid.is_none_or(|iid| self.world_iid(*index) == Some(iid)))
            .peekable();
        if let Some(iid) = world_iid
            && worlds.peek().is_none()
        {
            return Err(format!("World IID not found: {iid}"));
        }
        let levels = worlds
            .flat_map(|(index, _)| self.project.level_summaries_in_world(index))
            .map(|(key, level)| self.level_summary(key, level))
            .collect();
        Ok(ToolPayload::Levels { levels })
    }

    fn level_summary<'a>(&'a self, key: LevelKey, level: &'a Value) -> LevelSummary<'a> {
        LevelSummary {
            iid: &level["iid"],
            identifier: &level["identifier"],
            world_iid: self.world_iid(key.world),
            world_x: &level["worldX"],
            world_y: &level["worldY"],
            px_width: &level["pxWid"],
            px_height: &level["pxHei"],
        }
    }

    fn get_level(&mut self, iid: &str) -> Result<ToolPayload<'_>, String> {
        let key = self.level_key(iid)?;
        let level = self.project.level_summary(key).expect("indexed level");
        let layers = items(&level["layerInstances"])
            .map(|layer| LayerSummary {
                iid: &layer["iid"],
                identifier: &layer["__identifier"],
                kind: &layer["__type"],
                definition_uid: &layer["layerDefUid"],
                columns: &layer["__cWid"],
                rows: &layer["__cHei"],
                grid_size: &layer["__gridSize"],
                tileset_uid: &layer["__tilesetDefUid"],
            })
            .collect();
        Ok(ToolPayload::Level {
            summary: self.level_summary(key, level),
            layers,
            field_instances: &level["fieldInstances"],
        })
    }

    fn level_key(&mut self, iid: &str) -> Result<LevelKey, String> {
        self.level_keys
            .lookup(iid, |last| {
                let start = last
                    .map(|key| LevelKey {
                        level: key.level + 1,
                        ..key
                    })
                    .unwrap_or_default();
                self.project
                    .iter_level_summaries_from(start)
                    .filter_map(|(key, level)| Some((level["iid"].as_str()?, key)))
            })
            .ok_or_else(|| format!("Level IID not found: {iid}"))
    }

    fn layer_key(&mut self, args: &Arguments) -> Result<(LevelKey, usize), String> {
        let key = self.level_key(args["level_iid"].as_str().unwrap())?;
        let level = self.project.level_summary(key).expect("indexed level");
        let iid = args["layer_iid"].as_str().unwrap();
        let index = items(&level["layerInstances"])
            .position(|layer| layer["iid"] == iid)
            .ok_or_else(|| format!("Layer IID not found: {iid}"))?;
        Ok((key, index))
    }

    fn get_entity(&mut self, iid: &str) -> Result<ToolPayload<'_>, String> {
        let (key, layer_index, entity_index) = self
            .entity_index
            .entity(&self.project, iid)
            .ok_or_else(|| format!("Entity IID not found: {iid}"))?;
        let level = self.project.level_summary(key).expect("indexed level");
        let layer = &level["layerInstances"][layer_index];
        Ok(ToolPayload::Entity {
            entity: &layer["entityInstances"][entity_index],
            level_iid: &level["iid"],
            layer_iid: &layer["iid"],
            layer_offset_px: ["__pxTotalOffsetX", "__pxTotalOffsetY"]
                .map(|field| layer[field].as_i64().unwrap_or(0)),
        })
    }

    fn reset_lookup_indexes(&mut self) {
        self.level_keys = IidIndex::default();
        self.entity_index = IidIndex::default();
    }

    fn get_int_grid_region(&mut self, args: &Arguments) -> Result<ToolPayload<'_>, String> {
        let (key, index) = self.layer_key(args)?;
        let layer = self
            .project
            .layer_summary(key, index)
            .expect("resolved layer");
        if layer["__type"] != "IntGrid" {
            return Err("Reading an IntGrid region requires an IntGrid layer.".into());
        }
        let [x, y, width, height] = ["x", "y", "width", "height"].map(|arg| integer(args, arg));
        let count = width * height;
        if count > MAX_INT_GRID_REGION_CELLS {
            return Err(format!(
                "An IntGrid region can contain at most {MAX_INT_GRID_REGION_CELLS} cells."
            ));
        }
        let last = |start: i32, length: i32| {
            start
                .checked_add(length - 1)
                .ok_or("Requested region is outside the layer bounds.")
        };
        let bounds = dimensions(layer, ["__cWid", "__cHei"]);
        in_bounds(bounds, x, y)?;
        in_bounds(bounds, last(x, width)?, last(y, height)?)?;
        let [Ok(columns), Ok(rows)] = bounds.map(usize::try_from) else {
            return Err("Invalid IntGrid layer dimensions.".into());
        };
        let csv = self
            .project
            .int_grid_values(key, index)
            .ok_or("intGridCsv must be an array.")?;
        if columns.checked_mul(rows) != Some(csv.len()) {
            return Err("IntGrid cell count does not match layer dimensions.".into());
        }
        let mut values = Vec::with_capacity(count as usize);
        for row in y as usize..y as usize + height as usize {
            let start = row * columns + x as usize;
            for cell in csv.clone().skip(start).take(width as usize) {
                values.push(cell.ok_or("Invalid IntGrid cell value.")?);
            }
        }
        Ok(ToolPayload::IntGridRegion {
            x,
            y,
            width,
            height,
            values,
        })
    }

    fn edit_entities(&mut self, args: &Arguments) -> ToolResult {
        let original = self.project.clone();
        let was_dirty = self.dirty;
        let result = self.apply_entity_edits(args);
        if result.is_err() {
            self.project = original;
            self.dirty = was_dirty;
            self.reset_lookup_indexes();
        }
        result
    }

    fn apply_entity_edits(&mut self, args: &Arguments) -> ToolResult {
        let mut results = Vec::new();
        let mut changed = false;
        for (index, op) in items(&args["operations"]).enumerate() {
            let name = op["tool"].as_str().expect("validated edit");
            let args = op["arguments"].as_object().expect("validated arguments");
            let result = self
                .edit(name, args)
                .map_err(|err| format!("operations[{index}] {name}: {err}"))?;
            if name == "add_entity" && result["changed"] == false {
                return Err(format!(
                    "operations[{index}]: placement rejected by layer filter or count limit"
                ));
            }
            changed |= result["changed"] == true;
            results.push(result);
        }
        self.preflight(args)?;
        Ok(json!({"changed":changed,"dirty":self.dirty,"results":results}))
    }

    fn edit(&mut self, name: &str, args: &Arguments) -> ToolResult {
        if name == "set_level_fields" {
            let key = self.level_key(args["level_iid"].as_str().unwrap())?;
            let changed = self
                .project
                .set_field_values(key, None, args["fields"].as_object().unwrap())
                .map_err(|error| error.to_string())?;
            self.dirty |= changed;
            return Ok(json!({"changed":changed, "dirty":self.dirty}));
        }
        let (key, index) = self.layer_key(args)?;
        if matches!(
            name,
            "paint_int_grid_cells" | "paint_tile_cells" | "erase_tile_cells"
        ) {
            return self.edit_cells(name, key, index, args);
        }
        let layer = self
            .project
            .layer_summary(key, index)
            .expect("resolved layer");
        let coordinates = || (integer(args, "x"), integer(args, "y"));
        let mut placed_iid = None;
        let mut size = None;
        let changed = match name {
            "paint_int_grid" => {
                let (x, y) = coordinates();
                in_bounds(dimensions(layer, ["__cWid", "__cHei"]), x, y)?;
                self.project
                    .paint_int_grid(key, index, x, y, integer(args, "value"))
            }
            "paint_tile" | "erase_tile" => {
                let (x, y) = coordinates();
                in_bounds(dimensions(layer, ["__cWid", "__cHei"]), x, y)?;
                let erase = name == "erase_tile";
                let (tile, src, flips) = if erase {
                    (0, [0, 0], 0)
                } else {
                    tile_values(args)
                };
                self.project
                    .paint_tile(key, index, x, y, tile, src, flips, erase)
            }
            "add_entity" => {
                let (x, y) = coordinates();
                let level = self.project.level_summary(key).expect("resolved level");
                in_bounds(dimensions(level, ["pxWid", "pxHei"]), x, y)?;
                let position = layer_local_position(layer, x, y)?;
                let changed = place_entity(&mut self.project, key, index, args, [x, y], position);
                if matches!(changed, Ok(true)) {
                    let updated = self
                        .project
                        .layer_summary(key, index)
                        .expect("resolved layer");
                    let placed = items(&updated["entityInstances"])
                        .next_back()
                        .expect("placed entity");
                    placed_iid = Some(placed["iid"].clone());
                    if args.contains_key("width") {
                        size = Some(dimensions(placed, ["width", "height"]));
                    }
                }
                changed
            }
            "move_entity" | "remove_entity" | "resize_entity" | "set_entity_fields"
            | "convert_entity" => {
                let iid = args["entity_iid"].as_str().unwrap();
                let (entity_index, entity) = items(&layer["entityInstances"])
                    .enumerate()
                    .find(|(_, entity)| entity["iid"] == iid)
                    .ok_or_else(|| format!("Entity IID not found: {iid}"))?;
                match name {
                    "convert_entity" => {
                        placed_iid = Some(entity["iid"].clone());
                        self.project.convert_entity(
                            key,
                            index,
                            entity_index,
                            args["def_uid"].as_i64().unwrap(),
                            args.get("fields").and_then(Value::as_object),
                            args.get("allow_field_loss") == Some(&Value::Bool(true)),
                        )
                    }
                    "remove_entity" => self.project.remove_entity(key, index, entity_index),
                    "set_entity_fields" => self.project.set_field_values(
                        key,
                        Some(iid),
                        args["fields"].as_object().unwrap(),
                    ),
                    "resize_entity" => {
                        let initial = dimensions(entity, ["width", "height"]);
                        self.project
                            .resize_entity(
                                key,
                                index,
                                entity_index,
                                integer(args, "width"),
                                integer(args, "height"),
                            )
                            .map(|()| {
                                let layer = self
                                    .project
                                    .layer_summary(key, index)
                                    .expect("resolved layer");
                                let actual = dimensions(
                                    &layer["entityInstances"][entity_index],
                                    ["width", "height"],
                                );
                                size = Some(actual);
                                actual != initial
                            })
                    }
                    _ => {
                        let (x, y) = coordinates();
                        let level = self.project.level_summary(key).expect("resolved level");
                        in_bounds(dimensions(level, ["pxWid", "pxHei"]), x, y)?;
                        let [local_x, local_y] = layer_local_position(layer, x, y)?;
                        if entity["px"] == json!([local_x, local_y]) {
                            Ok(false)
                        } else {
                            self.project
                                .move_entity(key, index, entity_index, local_x, local_y)
                                .map(|()| true)
                        }
                    }
                }
            }
            _ => unreachable!("registered editing tool"),
        }
        .map_err(|error| error.to_string())?;
        // Placement rules may also remove or relocate entities in other levels.
        if changed && matches!(name, "add_entity" | "remove_entity") {
            self.entity_index = IidIndex::default();
        }
        self.dirty |= changed;
        let mut result = json!({"changed":changed,"dirty":self.dirty});
        if let Some([width, height]) = size {
            result["width"] = json!(width);
            result["height"] = json!(height);
        }
        if let Some(iid) = placed_iid {
            result["entity_iid"] = iid;
        }
        Ok(result)
    }

    fn edit_cells(
        &mut self,
        name: &str,
        key: LevelKey,
        layer_index: usize,
        args: &Arguments,
    ) -> ToolResult {
        let layer = self
            .project
            .layer_summary(key, layer_index)
            .expect("resolved layer");
        let bounds = dimensions(layer, ["__cWid", "__cHei"]);
        let cells = items(&args["cells"]).enumerate().map(|(index, cell)| {
            let cell = cell.as_object().expect("validated cell");
            let (x, y) = (integer(cell, "x"), integer(cell, "y"));
            in_bounds(bounds, x, y).map_err(|error| format!("cells[{index}]: {error}"))?;
            Ok(([x, y], cell))
        });
        let count = match name {
            "paint_int_grid_cells" => {
                let edits = cells
                    .map(|cell| cell.map(|(position, args)| (position, integer(args, "value"))))
                    .collect::<Result<Vec<_>, String>>()?;
                self.project.paint_int_grid_cells(key, layer_index, &edits)
            }
            "paint_tile_cells" => {
                let edits = cells
                    .map(|cell| {
                        let (cell, args) = cell?;
                        let (id, src, flips) = tile_values(args);
                        Ok((
                            TilePaint {
                                cell,
                                id,
                                src,
                                stack: false,
                            },
                            flips,
                        ))
                    })
                    .collect::<Result<Vec<_>, String>>()?;
                self.project
                    .paint_tile_cells(key, layer_index, &edits)
                    .map(|changed| {
                        changed
                            .into_iter()
                            .map(|index| edits[index].0.cell)
                            .collect::<HashSet<_>>()
                            .len()
                    })
            }
            "erase_tile_cells" => {
                let edits = cells
                    .map(|cell| cell.map(|(position, _)| position))
                    .collect::<Result<Vec<_>, String>>()?;
                self.project
                    .erase_tile_cells_with_deferred(key, layer_index, &edits, None)
                    .map(|changed| changed.len())
            }
            _ => unreachable!("registered batch editing tool"),
        }
        .map_err(|error| error.to_string())?;
        let changed = count > 0;
        self.dirty |= changed;
        Ok(json!({"changed":changed,"changed_cells":count,"dirty":self.dirty}))
    }

    fn save(&mut self) -> ToolResult {
        if !self.dirty {
            return Ok(json!({"saved":false,"dirty":false}));
        }
        let snapshot = self.snapshot.as_ref().expect("validated save baseline");
        let reload = self
            .project
            .save_and_reload_if_unchanged(&self.path, snapshot)
            .map_err(|error| error.to_string())?;
        self.dirty = false;
        match reload {
            Ok(snapshot) => {
                self.snapshot = Some(snapshot);
                self.reset_lookup_indexes();
                Ok(json!({"saved":true,"dirty":false}))
            }
            Err(error) => {
                self.snapshot = None;
                Ok(json!({
                    "saved":true,"dirty":false,"reload_required":true,"message":error.to_string()
                }))
            }
        }
    }
}

fn items(value: &Value) -> impl DoubleEndedIterator<Item = &Value> {
    value.as_array().into_iter().flatten()
}

fn integer(args: &Arguments, name: &str) -> i32 {
    args[name].as_i64().expect("validated i32") as i32
}

fn tile_values(args: &Arguments) -> (i32, [i32; 2], i32) {
    (
        integer(args, "tile_id"),
        [integer(args, "src_x"), integer(args, "src_y")],
        args.get("flips").and_then(Value::as_i64).unwrap_or(0) as i32,
    )
}

fn place_entity(
    project: &mut Project,
    key: LevelKey,
    index: usize,
    args: &Arguments,
    cursor: [i32; 2],
    position: [i32; 2],
) -> ldtk_core::Result<bool> {
    let def_uid = args["def_uid"].as_i64().unwrap();
    let place = |p: &mut Project| p.place_entity(key, index, def_uid, cursor, position);
    let fields = args.get("fields").and_then(Value::as_object);
    let resize = args.contains_key("width");
    if fields.is_none() && !resize {
        return place(project);
    }
    // A count limit may move an existing entity across levels. Roll back the
    // entire placement, including reference changes, if any override fails.
    project.edit_document(|p| {
        if !place(p)? {
            return Ok(false);
        }
        let layer = p.layer_summary(key, index).expect("resolved layer");
        let entities = layer["entityInstances"].as_array().expect("placed entity");
        let last = entities.len() - 1;
        let iid = entities[last]["iid"]
            .as_str()
            .expect("entity IID")
            .to_owned();
        if resize {
            p.resize_entity(
                key,
                index,
                last,
                integer(args, "width"),
                integer(args, "height"),
            )?;
        }
        if let Some(fields) = fields {
            p.set_field_values(key, Some(&iid), fields)?;
        }
        Ok(true)
    })
}

fn layer_local_position(layer: &Value, x: i32, y: i32) -> Result<[i32; 2], &'static str> {
    let local = |coordinate: i32, field: &str| {
        let offset = layer[field].as_i64().unwrap_or(0);
        i64::from(coordinate)
            .checked_sub(offset)
            .and_then(|value| i32::try_from(value).ok())
            .ok_or("Layer-local entity coordinates exceed the supported integer range.")
    };
    Ok([local(x, "__pxTotalOffsetX")?, local(y, "__pxTotalOffsetY")?])
}

fn dimensions(value: &Value, fields: [&str; 2]) -> [i64; 2] {
    fields.map(|field| value[field].as_i64().unwrap_or(0))
}

fn in_bounds([width, height]: [i64; 2], x: i32, y: i32) -> Result<(), String> {
    if x >= 0 && y >= 0 && i64::from(x) < width && i64::from(y) < height {
        Ok(())
    } else {
        Err(format!(
            "Coordinates ({x}, {y}) are outside the requested bounds."
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_region_reads_only_selected_cells_in_packed_and_edited_layers() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("map.ldtk");
        let mut p = Project::new();
        p.add_layer("Ground", "IntGrid", 32).unwrap();
        let key = p.level_keys()[0];
        p.paint_int_grid(key, 0, 3, 2, 1).unwrap();
        p.set_external_levels(true).unwrap();
        p.save(&path).unwrap();
        let args = json!({
            "level_iid":p.level(key).unwrap()["iid"], "layer_iid":p.layer(key, 0).unwrap()["iid"],
            "x":2,"y":1,"width":2,"height":2
        });
        let mut session = Session::open(path).unwrap();
        let read = |s: &mut Session| {
            serde_json::to_value(s.get_int_grid_region(args.as_object().unwrap()).unwrap()).unwrap()
        };
        assert_eq!(read(&mut session)["values"], json!([0, 0, 0, 1]));
        assert_eq!(session.project.external_levels.release_unused(), 0);
        assert_eq!(session.project.external_levels.release_unused(), 0);
        session.project.paint_int_grid(key, 0, 2, 1, 1).unwrap();
        assert_eq!(read(&mut session)["values"], json!([1, 0, 0, 1]));
    }

    #[test]
    fn validation_reports_fields_on_the_actual_owner_even_with_duplicate_iids() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("map.ldtk");
        let mut p = Project::new();
        p.add_layer("Actors", "Entities", 16).unwrap();
        let actor = p.add_entity_def("Actor", 16, 16).unwrap();
        let field = p
            .add_field_definition(Some(actor), "Target", "Point", false)
            .unwrap();
        p.update_field_definition(field, &json!({"canBeNull":false}))
            .unwrap();
        let key = p.level_keys()[0];
        p.add_entity(key, 0, actor, 16, 16).unwrap();
        p.save(&path).unwrap();
        let mut session = Session::open(path).unwrap();
        let instances = session.project.layer_mut(key, 0).unwrap()["entityInstances"]
            .as_array_mut()
            .unwrap();
        let mut duplicate = instances[0].clone();
        instances[0]["fieldInstances"][0]["__value"] = json!({"cx":1,"cy":1});
        duplicate["fieldInstances"][0]["__value"] = Value::Null;
        instances.push(duplicate);
        let report = session.validate(&Map::new()).unwrap();
        let issues = report["issues"].as_array().unwrap();
        assert!(issues.iter().any(|issue| issue["code"] == "invalid_iid"));
        assert!(
            issues.iter().any(|issue| issue["code"] == "field_value"
                && issue["message"] == "Target: Value required"),
            "{report}"
        );
    }

    #[test]
    fn metadata_queries_and_conversion_leave_external_tiles_packed() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("map.ldtk");
        let mut p = Project::new();
        p.add_layer("Solid", "IntGrid", 16).unwrap();
        p.add_layer("Actors", "Entities", 16).unwrap();
        let miner = p.add_entity_def("Miner", 16, 16).unwrap();
        let worker = p.add_entity_def("Worker", 16, 16).unwrap();
        p.add_level(None, "Second", 256, 256).unwrap();
        let key = p.level_keys()[1];
        p.paint_int_grid(key, 1, 1, 0, 1).unwrap();
        p.add_entity(key, 0, miner, 16, 16).unwrap();
        p.set_external_levels(true).unwrap();
        p.save(&path).unwrap();
        let level = p.level(key).unwrap();
        let layer = &level["layerInstances"][0];
        let args = json!({
            "level_iid":level["iid"], "layer_iid":layer["iid"],
            "entity_iid":layer["entityInstances"][0]["iid"], "def_uid":worker
        });
        let args = args.as_object().unwrap();
        let mut session = Session::open(path.clone()).unwrap();
        for name in [
            "list_levels",
            "get_level",
            "get_entity",
            "validate_project",
            "convert_entity",
        ] {
            session.execute(name, args).unwrap();
            for k in session.project.level_keys() {
                assert!(
                    session.project.world_layers(k).is_some(),
                    "{name} unpacked {k:?}"
                );
            }
            for _ in 0..2 {
                assert_eq!(
                    session.project.external_levels.release_unused(),
                    0,
                    "{name}"
                );
            }
        }
        session.save().unwrap();
        let reopened = Project::load(&path).unwrap();
        let layers = &reopened.level(key).unwrap()["layerInstances"];
        let entity = &layers[0]["entityInstances"][0];
        assert_eq!(entity["iid"], args["entity_iid"]);
        assert_eq!(entity["__identifier"], "Worker");
        assert_eq!(layers[1]["intGridCsv"][1], 1);
    }

    #[test]
    fn single_level_queries_only_index_through_the_requested_document() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("worlds.ldtk");
        let document = json!({
            "levels":[{"iid":"first","identifier":"Root"},{}],
            "worlds":[{"levels":[]},{"levels":[
                {"iid":"first","identifier":"Duplicate"},
                {"externalRelPath":"forest.ldtkl","iid":"stub"},
                {"iid":"last","identifier":"Last"}
            ]}]
        });
        std::fs::write(&path, document.to_string()).unwrap();
        std::fs::write(
            dir.path().join("forest.ldtkl"),
            r#"{"iid":"forest","identifier":"Forest"}"#,
        )
        .unwrap();
        let mut session = Session::open(path).unwrap();
        for (iid, identifier, indexed) in [
            ("first", "Root", 1),
            ("forest", "Forest", 2),
            ("first", "Root", 2),
        ] {
            let level = serde_json::to_value(session.get_level(iid).unwrap()).unwrap();
            assert_eq!(level["identifier"], identifier);
            assert_eq!(session.level_keys.positions.len(), indexed, "{iid}");
        }
        assert!(session.get_level("stub").is_err());
        let last = serde_json::to_value(session.get_level("last").unwrap()).unwrap();
        assert_eq!(last["identifier"], "Last");
    }

    #[test]
    fn entity_queries_index_only_through_the_requested_instance() {
        let mut project = Project::new();
        let root = project.level_keys()[0];
        project.json["levels"][0]["layerInstances"] = json!([
            {"entityInstances":[{"iid":"a"}, {}, {"iid":"b"}]},
            {"entityInstances":[]},
            {"entityInstances":[{"iid":"c"}]}
        ]);
        project.json["worlds"] = json!([
            {"levels":[]},
            {"levels":[{"layerInstances":[]}, {"layerInstances":[
                {"entityInstances":[{"iid":"a"}, {"iid":"d"}, {"iid":"e"}]}
            ]}]}
        ]);
        let nested = LevelKey {
            world: Some(1),
            level: 1,
        };
        let mut index = IidIndex::default();
        for (iid, position, indexed) in [
            ("a", (root, 0, 0), 1),
            ("b", (root, 0, 2), 2),
            ("c", (root, 2, 0), 3),
            ("d", (nested, 0, 1), 4),
            ("a", (root, 0, 0), 4),
        ] {
            assert_eq!(index.entity(&project, iid), Some(position));
            assert_eq!(index.positions.len(), indexed, "{iid}");
        }
        assert_eq!(index.entity(&project, "missing"), None);
        assert_eq!(index.entity(&project, "e"), Some((nested, 0, 2)));
        assert!(index.complete);
    }

    #[test]
    fn failed_post_save_reload_requires_recovery_before_project_tools() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("Map.ldtk");
        let mut project = Project::new();
        project.add_layer("Ground", "IntGrid", 16).unwrap();
        let key = project.level_keys()[0];
        project.paint_int_grid(key, 0, 0, 0, 1).unwrap();
        project.save(&path).unwrap();
        let level = project.level(key).unwrap();
        let layer = project.layer(key, 0).unwrap();
        let args = json!({
            "level_iid":level["iid"], "layer_iid":layer["iid"], "x":0, "y":0, "value":0
        });
        let args = args.as_object().unwrap();
        let document = std::fs::read(&path).unwrap();
        let mut session = Session::open(path.clone()).unwrap();
        // The core published the document but could not reacquire a filesystem snapshot.
        session.snapshot = None;
        let empty = Map::new();
        for (tool, arguments) in [
            ("get_layer", args),
            ("paint_int_grid", args),
            ("save_project", &empty),
        ] {
            let Err(error) = session.execute(tool, arguments) else {
                panic!("{tool} should request a reload");
            };
            assert!(error.contains("reload_project"), "{tool}: {error}");
        }
        assert!(session.execute("project_info", &empty).is_ok());
        assert_eq!(session.info()["reload_required"], true);
        assert_eq!(session.info()["dirty"], false);
        assert_eq!(std::fs::read(&path).unwrap(), document);

        std::fs::write(&path, b"{").unwrap();
        assert!(session.execute("reload_project", &empty).is_err());
        assert_eq!(session.info()["reload_required"], true);
        std::fs::write(&path, document).unwrap();

        assert!(session.execute("reload_project", &empty).is_ok());
        assert_eq!(session.info()["reload_required"], false);
        assert!(session.execute("get_layer", args).is_ok());
        assert!(session.execute("paint_int_grid", args).is_ok());
        assert_eq!(session.info()["dirty"], true);
        assert!(session.execute("save_project", &empty).is_ok());
        assert_eq!(session.info()["dirty"], false);
    }
}
