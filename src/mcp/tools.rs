use serde_json::{Map, Value, json};

pub(super) const MAX_INT_GRID_REGION_CELLS: i32 = 4096;

#[derive(Clone, Copy)]
enum Kind {
    Iid,
    Integer(i64, i64),
    Bool,
    Fields,
    Text,
    Number,
    Unit,
    Any,
    Color,
    Colors,
    Nullable(&'static Kind),
    Strings,
    Choice(&'static [&'static str]),
    Object(&'static [Argument]),
    Batch,
    ObjectArray(&'static [Argument]),
}

#[derive(Clone, Copy)]
struct Argument(&'static str, Kind, bool);

impl Argument {
    fn schema(self) -> Value {
        match self.1 {
            Kind::Iid => json!({"type":"string","minLength":1}),
            Kind::Integer(min, max) => json!({"type":"integer","minimum":min,"maximum":max}),
            Kind::Fields => json!({"type":"object","minProperties":1,"additionalProperties":true}),
            Kind::Text => json!({"type":"string"}),
            Kind::Number => json!({"type":"number"}),
            Kind::Unit => json!({"type":"number","minimum":0,"maximum":1}),
            Kind::Any => json!({}),
            Kind::Colors => {
                json!({"type":"object","minProperties":1,"additionalProperties":{"type":["integer","null"],"minimum":0,"maximum":16777215}})
            }
            Kind::Color => json!({"type":"string","pattern":"^#[0-9a-fA-F]{6}$"}),
            Kind::Nullable(inner) => {
                json!({"anyOf":[Argument(self.0,*inner,true).schema(),{"type":"null"}]})
            }
            Kind::Strings => {
                json!({"type":"array","items":{"type":"string","minLength":1},"uniqueItems":true})
            }
            Kind::Choice(options) => json!({"type":"string","enum":options}),
            Kind::Object(fields) => {
                let mut schema = object_schema(fields);
                schema["minProperties"] = json!(1);
                schema
            }
            Kind::Batch => {
                let options=ENTITY_EDITS.iter().map(|name| {
                    let tool=Tool::named(name).expect("registered entity edit");
                    json!({"type":"object","additionalProperties":false,"required":["tool","arguments"],
                        "properties":{"tool":{"const":name},"arguments":object_schema(tool.arguments)}})
                }).collect::<Vec<_>>();
                json!({"type":"array","minItems":1,"items":{"oneOf":options}})
            }
            Kind::Bool => json!({"type":"boolean"}),
            Kind::ObjectArray(fields) => json!({"type":"array","items":object_schema(fields)}),
        }
    }

    fn validate(self, value: &Value) -> Result<(), String> {
        let invalid = || format!("Invalid argument: {}", self.0);
        let valid = match self.1 {
            Kind::Iid => value.as_str().is_some_and(|iid| !iid.is_empty()),
            Kind::Integer(min, max) => value.as_i64().is_some_and(|n| (min..=max).contains(&n)),
            Kind::Text => value.is_string(),
            Kind::Number => value.is_number(),
            Kind::Unit => value.as_f64().is_some_and(|n| (0.0..=1.0).contains(&n)),
            Kind::Any => true,
            Kind::Colors => value.as_object().is_some_and(|m| {
                !m.is_empty()
                    && m.values()
                        .all(|v| v.is_null() || v.as_u64().is_some_and(|n| n <= 0xffffff))
            }),
            Kind::Color => value.as_str().is_some_and(|s| {
                s.len() == 7 && s.starts_with('#') && s[1..].bytes().all(|b| b.is_ascii_hexdigit())
            }),
            Kind::Nullable(inner) => {
                value.is_null() || Argument(self.0, *inner, true).validate(value).is_ok()
            }
            Kind::Strings => {
                let mut seen = std::collections::HashSet::new();
                value.as_array().is_some_and(|a| {
                    a.iter()
                        .all(|s| s.as_str().is_some_and(|s| !s.is_empty() && seen.insert(s)))
                })
            }
            Kind::Choice(options) => value.as_str().is_some_and(|s| options.contains(&s)),
            Kind::Object(fields) => {
                let obj = value
                    .as_object()
                    .filter(|o| !o.is_empty())
                    .ok_or_else(invalid)?;
                validate_arguments(fields, obj).map_err(|e| format!("{}: {e}", self.0))?;
                true
            }
            Kind::Batch => {
                let batch = value
                    .as_array()
                    .filter(|a| !a.is_empty())
                    .ok_or_else(invalid)?;
                for (i, item) in batch.iter().enumerate() {
                    let name = item["tool"]
                        .as_str()
                        .filter(|s| ENTITY_EDITS.contains(s))
                        .ok_or_else(|| format!("operations[{i}]: expected an entity edit"))?;
                    let args = item["arguments"]
                        .as_object()
                        .filter(|_| item.as_object().is_some_and(|o| o.len() == 2))
                        .ok_or_else(|| format!("operations[{i}]: expected tool and arguments"))?;
                    Tool::named(name)
                        .expect("registered entity edit")
                        .validate(args)
                        .map_err(|e| format!("operations[{i}]: {e}"))?;
                }
                true
            }
            Kind::Bool => value.is_boolean(),
            Kind::Fields => value.as_object().is_some_and(|v| !v.is_empty()),
            Kind::ObjectArray(fields) => {
                let array = value.as_array().ok_or_else(invalid)?;
                for (index, value) in array.iter().enumerate() {
                    let args = value
                        .as_object()
                        .ok_or_else(|| format!("Expected an object at {}[{index}]", self.0))?;
                    validate_arguments(fields, args)
                        .map_err(|error| format!("{}[{index}]: {error}", self.0))?;
                }
                true
            }
        };
        valid.then_some(()).ok_or_else(invalid)
    }
}

const LEVEL: Argument = Argument("level_iid", Kind::Iid, true);
const LAYER: Argument = Argument("layer_iid", Kind::Iid, true);
const ENTITY: Argument = Argument("entity_iid", Kind::Iid, true);
const INT32: Kind = Kind::Integer(i32::MIN as i64, i32::MAX as i64);
const NONNEGATIVE_INT32: Kind = Kind::Integer(0, i32::MAX as i64);
const PIXELS: Kind = Kind::Integer(1, i32::MAX as i64);
const FIELDS: Argument = Argument("fields", Kind::Fields, true);
const GRID_REGION_EXTENT: Kind = Kind::Integer(1, MAX_INT_GRID_REGION_CELLS as i64);
const X: Argument = Argument("x", INT32, true);
const Y: Argument = Argument("y", INT32, true);
const INT_GRID_VALUE: Argument = Argument("value", INT32, true);
const TILE_ID: Argument = Argument("tile_id", NONNEGATIVE_INT32, true);
const SRC_X: Argument = Argument("src_x", NONNEGATIVE_INT32, true);
const SRC_Y: Argument = Argument("src_y", NONNEGATIVE_INT32, true);
const FLIPS: Argument = Argument("flips", Kind::Integer(0, 3), false);

const ENTITY_EDITS: &[&str] = &[
    "add_entity",
    "move_entity",
    "resize_entity",
    "set_entity_fields",
    "convert_entity",
    "remove_entity",
];
#[path = "properties.rs"]
mod properties;
use properties::*;

pub(super) struct Tool {
    name: &'static str,
    description: &'static str,
    arguments: &'static [Argument],
    read_only: bool,
}

const fn read(
    name: &'static str,
    description: &'static str,
    arguments: &'static [Argument],
) -> Tool {
    Tool {
        name,
        description,
        arguments,
        read_only: true,
    }
}

const fn edit(
    name: &'static str,
    description: &'static str,
    arguments: &'static [Argument],
) -> Tool {
    Tool {
        name,
        description,
        arguments,
        read_only: false,
    }
}

const TOOLS: &[Tool] = &[
    read(
        "project_info",
        "Get the bound project's path, LDtk version, unsaved status and whether reload_project is required.",
        &[],
    ),
    read(
        "get_definitions",
        "Read LDtk definitions, including layer palettes, entity definitions and tilesets.",
        &[],
    ),
    read(
        "list_worlds",
        "List worlds and their stable IIDs, including the project's top-level world.",
        &[],
    ),
    read(
        "list_levels",
        "List level summaries and stable IIDs, optionally filtered by a world IID.",
        &[Argument("world_iid", Kind::Iid, false)],
    ),
    read(
        "get_level",
        "Read level metadata and layer summaries by level IID.",
        &[LEVEL],
    ),
    read(
        "get_layer",
        "Read an LDtk layer instance, including its IntGrid, tiles or entities.",
        &[LEVEL, LAYER],
    ),
    read(
        "get_entity",
        "Read one LDtk entity instance by IID, including unsaved edits. Returns entity, level_iid, layer_iid and layer_offset_px. Add layer_offset_px to entity.px for level-local pixel coordinates.",
        &[ENTITY],
    ),
    read(
        "get_int_grid_region",
        "Read a rectangle of at most 4096 cells from one IntGrid layer. Use zero-based layer grid coordinates x and y and positive width and height in cells. Returns values left to right, top to bottom; 0 means empty. Includes unsaved edits in this session.",
        &[
            LEVEL,
            LAYER,
            X,
            Y,
            Argument("width", GRID_REGION_EXTENT, true),
            Argument("height", GRID_REGION_EXTENT, true),
        ],
    ),
    edit(
        "paint_int_grid",
        "Set one IntGrid cell at zero-based layer grid coordinates x and y. Use a defined palette value or 0 to clear.",
        &[LEVEL, LAYER, X, Y, INT_GRID_VALUE],
    ),
    edit(
        "paint_int_grid_cells",
        "Set multiple cells in one IntGrid layer and update its dependent auto layers together. Each cell uses zero-based grid coordinates x and y and a palette value (0 clears). The last write to a repeated cell wins. Invalid cells reject the whole batch. Returns the number of cells changed.",
        &[
            LEVEL,
            LAYER,
            Argument("cells", Kind::ObjectArray(&[X, Y, INT_GRID_VALUE]), true),
        ],
    ),
    edit(
        "paint_tile",
        "Replace tiles at one Tiles layer cell (grid x and y). Supply the atlas tile ID and its source pixel origin (src_x, src_y). Flips range from 0 to 3.",
        &[LEVEL, LAYER, X, Y, TILE_ID, SRC_X, SRC_Y, FLIPS],
    ),
    edit(
        "paint_tile_cells",
        "Replace tiles at multiple cells on one Tiles layer. Each entry has zero-based x and y, tile_id, src_x, src_y, and optional flips (0–3, defaults to 0). Writes run in input order. Invalid entries reject the whole batch. Returns the number of distinct cells edited.",
        &[
            LEVEL,
            LAYER,
            Argument(
                "cells",
                Kind::ObjectArray(&[X, Y, TILE_ID, SRC_X, SRC_Y, FLIPS]),
                true,
            ),
        ],
    ),
    edit(
        "erase_tile",
        "Erase the tiles at one cell (grid x and y) on a Tiles layer.",
        &[LEVEL, LAYER, X, Y],
    ),
    edit(
        "erase_tile_cells",
        "Erase every tile at each requested cell on a Tiles layer. Each entry has zero-based x and y. Invalid entries reject the whole batch. Returns the number of distinct cells erased.",
        &[
            LEVEL,
            LAYER,
            Argument("cells", Kind::ObjectArray(&[X, Y]), true),
        ],
    ),
    edit(
        "add_entity",
        "Place an entity of def_uid at level-local pixel coordinates x and y. Respects layer filters and count limits. Optionally supply fields as in set_entity_fields and both width and height in pixels. Placement and overrides are atomic.",
        &[
            LEVEL,
            LAYER,
            Argument("def_uid", Kind::Integer(i64::MIN, i64::MAX), true),
            X,
            Y,
            Argument("fields", Kind::Fields, false),
            Argument("width", PIXELS, false),
            Argument("height", PIXELS, false),
        ],
    ),
    edit(
        "set_entity_fields",
        "Update one entity's existing fields together. Map exact field identifiers to LDtk values, e.g. enum IDs, {cx,cy} points, entity IIDs or arrays. Null resets a field. See get_definitions and get_entity.",
        &[LEVEL, LAYER, ENTITY, FIELDS],
    ),
    edit(
        "set_level_fields",
        "Update existing level fields together. Map exact field identifiers to LDtk values as in set_entity_fields. Null resets a field. See get_definitions and get_level.",
        &[LEVEL, FIELDS],
    ),
    edit(
        "resize_entity",
        "Resize an entity around its existing pivot. Supply width and height in pixels. Returns the actual dimensions after applying definition constraints.",
        &[
            LEVEL,
            LAYER,
            ENTITY,
            Argument("width", PIXELS, true),
            Argument("height", PIXELS, true),
        ],
    ),
    edit(
        "move_entity",
        "Move an existing entity by IID to level-local pixel coordinates x and y.",
        &[LEVEL, LAYER, ENTITY, X, Y],
    ),
    edit(
        "remove_entity",
        "Remove an entity by IID and refresh its references.",
        &[LEVEL, LAYER, ENTITY],
    ),
    read(
        "validate_project",
        "Check the current session including unsaved data. Returns valid and addressed issues. Optional checks cover uniqueness (group_by_level_field scopes it), grid alignment, overlap and expected_fields per entity IID.",
        &[CHECKS],
    ),
    edit(
        "add_entity_definition",
        "Create an entity type and return def_uid. Supply identifier, width and height in pixels. Optional properties use LDtk keys. Add fields separately.",
        &[
            NAME,
            Argument("width", PIXELS, true),
            Argument("height", PIXELS, true),
            opt("properties", ENTITY_PROPERTIES),
        ],
    ),
    edit(
        "update_entity_definition",
        "Patch an entity definition and its instances by def_uid. To rename, pass identifier in properties.",
        &[DEF, Argument("properties", ENTITY_PROPERTIES, true)],
    ),
    edit(
        "remove_entity_definition",
        "Remove an entity type. Existing instances require explicit allow_loss=true.",
        &[DEF, ALLOW_LOSS],
    ),
    edit(
        "add_field_definition",
        "Create a field on entity type def_uid or on levels if omitted. Use LDtk types such as String, Point, EntityRef, LocalEnum.Name. Set is_array separately. Returns field_uid.",
        &[
            opt("def_uid", INT32),
            NAME,
            Argument("type", Kind::Iid, true),
            opt("is_array", Kind::Bool),
            DEFAULT,
            opt("properties", FIELD_PROPERTIES),
        ],
    ),
    edit(
        "update_field_definition",
        "Patch field settings by field_uid, including identifier and display options. Pass default as a typed value or null to clear it.",
        &[FIELD_UID, DEFAULT, opt("properties", FIELD_PROPERTIES)],
    ),
    edit(
        "remove_field_definition",
        "Remove a field from its definition and all instances. Populated fields require allow_loss=true.",
        &[FIELD_UID, ALLOW_LOSS],
    ),
    edit(
        "add_enum_definition",
        "Create a local enum from an ordered list of option IDs. Optional colors maps IDs to RGB integers. Returns enum_uid.",
        &[
            NAME,
            Argument("values", Kind::Strings, true),
            opt("colors", Kind::Colors),
        ],
    ),
    edit(
        "update_enum_definition",
        "Rename a local enum or supply the complete ordered list of values. Existing option metadata is preserved by ID. Use rename_enum_value when changing a used ID.",
        &[
            ENUM_UID,
            opt("identifier", Kind::Iid),
            opt("values", Kind::Strings),
            opt("colors", Kind::Colors),
            ALLOW_LOSS,
        ],
    ),
    edit(
        "rename_enum_value",
        "Rename one local enum option and migrate instance values, defaults and rule references.",
        &[
            ENUM_UID,
            Argument("old", Kind::Iid, true),
            Argument("new", Kind::Iid, true),
        ],
    ),
    edit(
        "remove_enum_definition",
        "Remove a local enum. Removing dependent fields and tags requires allow_loss=true.",
        &[ENUM_UID, ALLOW_LOSS],
    ),
    edit(
        "convert_entity",
        "Convert an entity to def_uid in place, preserving IID, pivot position and compatible fields. Optional fields override target values. Only discard unmatched populated fields with allow_field_loss=true.",
        &[
            LEVEL,
            LAYER,
            ENTITY,
            DEF,
            opt("fields", Kind::Fields),
            opt("allow_field_loss", Kind::Bool),
        ],
    ),
    edit(
        "edit_entities",
        "Apply an ordered batch of entity edits across levels atomically. Each operation includes tool and arguments. Returns per-operation results. Pass validate=true or checks to roll back on validation errors.",
        &[
            Argument("operations", Kind::Batch, true),
            opt("validate", Kind::Bool),
            CHECKS,
        ],
    ),
    edit(
        "save_project",
        "Save in-memory changes to the bound project and its external levels after checking for disk changes. Pass validate=true or checks to reject invalid edits before writing.",
        &[opt("validate", Kind::Bool), CHECKS],
    ),
    edit(
        "reload_project",
        "Reload the bound project from disk. Use discard_changes=true to explicitly discard unsaved changes.",
        &[Argument("discard_changes", Kind::Bool, false)],
    ),
];

pub(super) fn list() -> Vec<Value> {
    TOOLS
        .iter()
        .map(|tool| {
            json!({
                "name":tool.name,
                "description":tool.description,
                "inputSchema":object_schema(tool.arguments),
                "annotations":{"readOnlyHint":tool.read_only,"openWorldHint":false}
            })
        })
        .collect()
}

fn object_schema(arguments: &[Argument]) -> Value {
    let properties: Map<String, Value> = arguments
        .iter()
        .map(|arg| (arg.0.into(), arg.schema()))
        .collect();
    let required: Vec<_> = arguments
        .iter()
        .filter(|arg| arg.2)
        .map(|arg| arg.0)
        .collect();
    json!({
        "type":"object",
        "properties":properties,
        "required":required,
        "additionalProperties":false
    })
}

impl Tool {
    pub(super) fn named(name: &str) -> Option<&'static Self> {
        TOOLS.iter().find(|tool| tool.name == name)
    }

    pub(super) fn validate(&self, args: &Map<String, Value>) -> Result<(), String> {
        validate_arguments(self.arguments, args)?;
        if self.name == "add_entity" && args.contains_key("width") != args.contains_key("height") {
            return Err("Supply width and height together.".into());
        }
        Ok(())
    }
}

fn validate_arguments(arguments: &[Argument], args: &Map<String, Value>) -> Result<(), String> {
    for key in args.keys() {
        if !arguments.iter().any(|arg| arg.0 == key) {
            return Err(format!("Unexpected argument: {key}"));
        }
    }
    for &arg in arguments {
        match args.get(arg.0) {
            Some(value) => arg.validate(value)?,
            None if arg.2 => return Err(format!("Missing argument: {}", arg.0)),
            None => {}
        }
    }
    Ok(())
}
