//! MCP definition commands delegate propagation of changes to the editor core.
use super::{Arguments, Session, ToolResult, integer, items};
use ldtk_core::{Error, Project, Result};
use serde_json::{Value, json};

fn invalid(message: &str) -> Error {
    Error::Invalid(message.to_owned())
}

fn field_defs(p: &Project) -> impl Iterator<Item = &Value> {
    let defs = &p.json["defs"];
    items(&defs["levelFields"]).chain(items(&defs["entities"]).flat_map(|e| items(&e["fieldDefs"])))
}

fn definition<'a>(p: &'a Project, kind: &str, uid: i64) -> Result<&'a Value> {
    items(&p.json["defs"][kind])
        .find(|v| v["uid"] == uid)
        .ok_or_else(|| invalid(&format!("unknown {kind} UID {uid}")))
}

impl Session {
    pub(super) fn edit_definition(&mut self, name: &str, args: &Arguments) -> ToolResult {
        // A definition plus its initial settings/default is one edit. Do not
        // consume a UID or retain partial changes if any part fails.
        let mut candidate = self.project.clone();
        let (key, uid) = apply(&mut candidate, name, args).map_err(|e| e.to_string())?;
        let changed = candidate.json["defs"] != self.project.json["defs"];
        if changed {
            self.project = candidate;
            self.dirty = true;
            self.reset_lookup_indexes();
        }
        Ok(json!({(key):uid,"changed":changed,"dirty":self.dirty}))
    }
}

fn set_colors(values: &mut Value, colors: &Value) -> Result<()> {
    for (name, color) in colors.as_object().expect("validated colors") {
        let opt = values
            .as_array_mut()
            .expect("enum values")
            .iter_mut()
            .find(|o| o["id"] == name.as_str())
            .ok_or_else(|| invalid(&format!("unknown enum option: {name}")))?;
        opt["color"] = color.clone();
    }
    Ok(())
}

fn apply(p: &mut Project, name: &str, args: &Arguments) -> Result<(&'static str, i64)> {
    let id = |key: &str| args[key].as_i64().expect("validated UID");
    let text = |key: &str| args[key].as_str().expect("validated identifier");
    let patch = args.get("properties");
    let loss = args.get("allow_loss") == Some(&Value::Bool(true));
    if name.starts_with("add_") && patch.is_some_and(|v| v.get("identifier").is_some()) {
        return Err(invalid(
            "supply identifier only at the top level when adding definitions",
        ));
    }
    match name {
        "add_entity_definition" | "update_entity_definition" => {
            let uid = if name == "add_entity_definition" {
                if patch.is_some_and(|v| v.get("width").is_some() || v.get("height").is_some()) {
                    return Err(invalid(
                        "supply width and height only at the top level on creation",
                    ));
                }
                p.add_entity_def(
                    text("identifier"),
                    integer(args, "width"),
                    integer(args, "height"),
                )?
            } else {
                id("def_uid")
            };
            if let Some(props) = patch {
                for k in ["tileRect", "uiTileRect"] {
                    if let Some(uid) = props[k]["tilesetUid"].as_i64() {
                        definition(p, "tilesets", uid)?;
                    }
                }
                if let Some(atlas) = props["tilesetId"].as_i64() {
                    definition(p, "tilesets", atlas)?;
                }
                p.update_entity_definition(uid, props)?;
            }
            Ok(("def_uid", uid))
        }
        "remove_entity_definition" => {
            let uid = id("def_uid");
            if !loss && p.iter_entities().any(|e| e.entity["defUid"] == uid) {
                return Err(invalid(
                    "instances still use this type. Convert them first or set allow_loss=true",
                ));
            }
            if field_defs(p).any(|f| f["allowedRefsEntityUid"] == uid) {
                return Err(invalid(
                    "change the fields targeting this entity type first",
                ));
            }
            p.remove_definition("entities", uid)?;
            Ok(("def_uid", uid))
        }
        "add_field_definition" | "update_field_definition" => {
            let uid = if name == "add_field_definition" {
                p.add_field_definition(
                    args.get("def_uid").and_then(Value::as_i64),
                    text("identifier"),
                    text("type"),
                    args.get("is_array") == Some(&Value::Bool(true)),
                )?
            } else {
                if patch.is_none() && !args.contains_key("default") {
                    return Err(invalid("supply properties or default"));
                }
                id("field_uid")
            };
            if let Some(props) = patch {
                if let Some(target) = props["allowedRefsEntityUid"].as_i64() {
                    definition(p, "entities", target)?;
                }
                if let Some(target) = props["tilesetUid"].as_i64() {
                    definition(p, "tilesets", target)?;
                }
                p.update_field_definition(uid, props)?;
            }
            let f = field_defs(p)
                .find(|f| f["uid"] == uid)
                .ok_or_else(|| invalid("unknown field UID"))?;
            if f["arrayMinLength"]
                .as_u64()
                .zip(f["arrayMaxLength"].as_u64())
                .is_some_and(|(a, b)| a > b)
            {
                return Err(invalid("array minimum exceeds maximum"));
            }
            if f["allowedRefs"] == "OnlySpecificEntity" && !f["allowedRefsEntityUid"].is_number() {
                return Err(invalid(
                    "allowedRefsEntityUid is required for OnlySpecificEntity",
                ));
            }
            if let Some(value) = args.get("default") {
                if !value.is_null()
                    && let Some(uid) = f["type"]
                        .as_str()
                        .and_then(|t| t.strip_prefix("F_Enum("))
                        .and_then(|t| t.strip_suffix(')'))
                        .and_then(|t| t.parse().ok())
                    && p.enum_value(uid, value.as_str().unwrap_or(""))
                        .is_none_or(|v| v["id"] != *value)
                {
                    return Err(invalid("unknown enum default"));
                }
                p.set_field_default(uid, value.clone())?;
            }
            Ok(("field_uid", uid))
        }
        "remove_field_definition" => {
            let uid = id("field_uid");
            let populated = |owner: &Value| {
                items(&owner["fieldInstances"]).any(|f| {
                    f["defUid"] == uid && items(&f["realEditorValues"]).any(|v| !v.is_null())
                })
            };
            if !loss
                && (p.iter_entities().any(|e| populated(e.entity))
                    || p.iter_level_keys()
                        .filter_map(|k| p.level_summary(k))
                        .any(populated)
                    || items(&p.json["defs"]["layers"]).any(|l| l["biomeFieldUid"] == uid))
            {
                return Err(invalid(
                    "field is in use. Set allow_loss=true to remove its data",
                ));
            }
            p.remove_field_definition(uid)?;
            Ok(("field_uid", uid))
        }
        "add_enum_definition" => {
            let values = items(&args["values"])
                .map(|v| v.as_str().unwrap())
                .collect::<Vec<_>>();
            let uid = p.add_enum_definition(text("identifier"), &values)?;
            if let Some(colors) = args.get("colors") {
                let mut opts = definition(p, "enums", uid)?["values"].clone();
                set_colors(&mut opts, colors)?;
                p.update_enum_definition(uid, &json!({"values":opts}))?;
            }
            Ok(("enum_uid", uid))
        }
        "update_enum_definition" => {
            let uid = id("enum_uid");
            let old = definition(p, "enums", uid)?;
            let mut changes = json!({});
            if let Some(identifier) = args.get("identifier") {
                changes["identifier"] = identifier.clone();
            }
            if let Some(values) = args.get("values") {
                let enum_type = format!(
                    "LocalEnum.{}",
                    old["identifier"].as_str().unwrap_or_default()
                );
                for opt in items(&old["values"]) {
                    let value = opt["id"]
                        .as_str()
                        .ok_or_else(|| invalid("enum option ID missing"))?;
                    if !loss
                        && !items(values).any(|v| v == value)
                        && (p.is_enum_value_used(uid, value)
                            || items(&p.json["defs"]["tilesets"]).any(|t| {
                                t["tagsSourceEnumUid"] == uid
                                    && items(&t["enumTags"]).any(|tag| tag["enumValueId"] == value)
                            })
                            || field_defs(p).any(|f| {
                                f["__type"].as_str().is_some_and(|t| {
                                    t == enum_type || t == format!("Array<{enum_type}>")
                                }) && f["defaultOverride"]["params"][0] == value
                            }))
                    {
                        return Err(invalid(&format!(
                            "option {value} is in use. Rename it or set allow_loss=true"
                        )));
                    }
                }
                changes["values"] = Value::Array(
                    items(values)
                        .map(|id| {
                            items(&old["values"])
                                .find(|o| o["id"] == *id)
                                .cloned()
                                .unwrap_or_else(|| json!({"id":id,"color":null,"tileRect":null}))
                        })
                        .collect(),
                );
            }
            if let Some(colors) = args.get("colors") {
                if changes["values"].is_null() {
                    changes["values"] = old["values"].clone();
                }
                set_colors(&mut changes["values"], colors)?;
            }
            if changes == json!({}) {
                return Err(invalid("supply identifier, values or colors"));
            }
            p.update_enum_definition(uid, &changes)?;
            Ok(("enum_uid", uid))
        }
        "rename_enum_value" => {
            let uid = id("enum_uid");
            p.rename_enum_value(uid, text("old"), text("new"))?;
            Ok(("enum_uid", uid))
        }
        "remove_enum_definition" => {
            let uid = id("enum_uid");
            if !loss
                && (p.is_enum_definition_used(uid)
                    || items(&p.json["defs"]["tilesets"]).any(|t| t["tagsSourceEnumUid"] == uid))
            {
                return Err(invalid(
                    "enum is in use. Set allow_loss=true to remove dependents",
                ));
            }
            p.remove_definition("enums", uid)?;
            Ok(("enum_uid", uid))
        }
        _ => unreachable!("registered definition edit"),
    }
}
