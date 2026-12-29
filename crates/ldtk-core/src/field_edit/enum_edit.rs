//! Enum definition edits and propagation to defaults, instances, biome rules and tags.
use super::{
    FieldEnums, array, base, field_definitions, field_definitions_mut, refresh_fields,
    wrapper_value,
};
use crate::ldtk_string::escape;
use crate::workflow::{
    alloc_uid, invalid, invalid_enum_identifier, valid_identifier, visit_fields_mut,
};
use crate::{Project, Result};
use serde_json::{Value, json};
use std::collections::{BTreeSet, HashMap};

fn local_enum_matches(value: &Value, id: &str, style: &str) -> bool {
    value
        .as_str()
        .is_some_and(|raw| raw == id || crate::naming::cleanup(raw, style) == id)
}

impl Project {
    pub fn add_enum_definition(&mut self, name: &str, values: &[&str]) -> Result<i64> {
        self.edit_document(|p| {
            if !valid_identifier(name) || values.iter().any(|s| !valid_identifier(s)) {
                return Err(invalid_enum_identifier());
            }
            let mut sorted = values.to_vec();
            sorted.sort_unstable();
            sorted.dedup();
            if sorted.len() != values.len() {
                return Err(invalid("duplicate enum value"));
            }
            if p.definition_name_scope("enums").any(|e| e["identifier"] == name) {
                return Err(invalid("enum identifier already exists"));
            }
            let uid = alloc_uid(p)?;
            let defs = p.json["defs"]["enums"]
                .as_array_mut()
                .ok_or_else(|| invalid("enum definitions missing"))?;
            defs.push(json!({
                "uid":uid,"identifier":name,"iconTilesetUid":null,"externalRelPath":null,
                "externalFileChecksum":null,"tags":[],
                "values":values.iter().map(|id|json!({"id":id,"tileRect":null,"color":null})).collect::<Vec<_>>()
            }));
            Ok(uid)
        })
    }
    pub fn rename_enum_value(&mut self, uid: i64, old: &str, new: &str) -> Result<()> {
        self.rename_enum_value_to(uid, old, new, true)
    }

    /// Resolve an identifier typed in the enum panel using the project's naming convention.
    pub fn rename_enum_value_from_editor(
        &mut self,
        uid: i64,
        old: &str,
        input: &str,
    ) -> Result<String> {
        // Reject invalid input before styling can silently replace it with "Unnamed".
        if !valid_identifier(input) {
            return Err(invalid_enum_identifier());
        }
        let values = self.json["defs"]["enums"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|e| e["uid"] == uid)
            .and_then(|e| e["values"].as_array())
            .ok_or_else(|| invalid("enum definition missing"))?;
        if !values.iter().any(|value| value["id"] == old) {
            return Err(invalid("enum value missing"));
        }
        let occupied = values
            .iter()
            .filter_map(|value| value["id"].as_str())
            .filter(|id| *id != old)
            .map(str::to_owned)
            .collect();
        let style = self.json["identifierStyle"]
            .as_str()
            .unwrap_or("Capitalize");
        let new = crate::naming::unique_name(input, style, &occupied);
        if new != old {
            // LDtk's panel rewrites explicit instances and leaves the stored default override.
            self.rename_enum_value_to(uid, old, &new, false)?;
        }
        Ok(new)
    }

    fn rename_enum_value_to(
        &mut self,
        uid: i64,
        old: &str,
        new: &str,
        update_defaults: bool,
    ) -> Result<()> {
        self.edit_document(|p| {
            if !valid_identifier(new) {
                return Err(invalid_enum_identifier());
            }
            let e = p.json["defs"]["enums"]
                .as_array_mut()
                .and_then(|es| es.iter_mut().find(|e| e["uid"] == uid))
                .ok_or_else(|| invalid("enum definition missing"))?;
            let name = e["identifier"].as_str().unwrap_or("").to_owned();
            let values = e["values"]
                .as_array_mut()
                .ok_or_else(|| invalid("enum values missing"))?;
            if values.iter().any(|v| v["id"] == new && v["id"] != old) {
                return Err(invalid("enum value already exists"));
            }
            let v = values
                .iter_mut()
                .find(|v| v["id"] == old)
                .ok_or_else(|| invalid("enum value missing"))?;
            v["id"] = json!(new);
            update_enum_fields(
                p,
                uid,
                &name,
                ValueEdit::Rename {
                    old,
                    new,
                    update_defaults,
                },
            )
        })
    }
    /// Whether a local enum is referenced by a level or entity field definition.
    pub fn is_enum_definition_used(&self, uid: i64) -> bool {
        let Some(definition) = self.definition("enums", uid) else {
            return false;
        };
        let kind = format!(
            "LocalEnum.{}",
            definition["identifier"].as_str().unwrap_or("")
        );
        field_definitions(self).any(|field| base(field) == kind)
    }

    /// Whether deleting this local enum value needs confirmation in the editor.
    pub fn is_enum_value_used(&self, uid: i64, value: &str) -> bool {
        fn items(value: &Value) -> &[Value] {
            value.as_array().map_or(&[], Vec::as_slice)
        }

        let defs = &self.json["defs"];
        let Some(definition) = items(&defs["enums"]).iter().find(|e| e["uid"] == uid) else {
            return false;
        };
        let kind = format!(
            "LocalEnum.{}",
            definition["identifier"].as_str().unwrap_or("")
        );
        let style = FieldEnums::from_project(self).identifier_style;
        let matches = |v: &Value| local_enum_matches(v, value, style);
        let fields_use_value = |fields: &Value| {
            items(fields).iter().any(|field| {
                let current = &field["__value"];
                base(field) == kind && (matches(current) || items(current).iter().any(matches))
            })
        };
        self.iter_level_keys()
            .filter_map(|key| self.level_summary(key))
            .any(|level| {
                fields_use_value(&level["fieldInstances"])
                    || items(&level["layerInstances"])
                        .iter()
                        .flat_map(|layer| items(&layer["entityInstances"]))
                        .any(|entity| fields_use_value(&entity["fieldInstances"]))
            })
            || items(&defs["layers"]).iter().any(|layer| {
                let biome_field = &layer["biomeFieldUid"];
                biome_field.is_number()
                    && items(&defs["levelFields"])
                        .iter()
                        .any(|field| field["uid"] == *biome_field && base(field) == kind)
                    && items(&layer["autoRuleGroups"])
                        .iter()
                        .flat_map(|group| items(&group["requiredBiomeValues"]))
                        .any(|v| v == value)
            })
    }
    pub fn remove_enum_value(&mut self, uid: i64, value: &str) -> Result<()> {
        self.edit_document(|p| remove_values(p, uid, &BTreeSet::from([value.to_owned()])))
    }
    pub(crate) fn rename_enum_type_cache(
        &mut self,
        kind: &str,
        old: &str,
        new: &str,
    ) -> Result<()> {
        let prefix = if kind == "externalEnums" {
            "ExternEnum"
        } else {
            "LocalEnum"
        };
        let old_type = format!("{prefix}.{old}");
        let new_type = format!("{prefix}.{new}");
        for d in field_definitions_mut(self) {
            if base(d) == old_type {
                d["uid"]
                    .as_i64()
                    .ok_or_else(|| invalid("field UID missing"))?;
                d["__type"] = json!(if array(d) {
                    format!("Array<{new_type}>")
                } else {
                    new_type.clone()
                });
            }
        }
        refresh_fields(self)
    }
    pub fn update_enum_definition(&mut self, uid: i64, patch: &Value) -> Result<()> {
        Self::validate_tag_patch(patch, &["tags"])?;
        self.edit_document(|p| {
            let fields = patch
                .as_object()
                .ok_or_else(|| invalid("enum patch must be an object"))?;
            if fields.contains_key("uid") {
                return Err(invalid("enum UID is immutable"));
            }
            if let Some(values) = patch.get("values") {
                let values = values
                    .as_array()
                    .ok_or_else(|| invalid("enum values must be an array"))?;
                let retained: BTreeSet<_> = values
                    .iter()
                    .filter_map(|value| value["id"].as_str())
                    .collect();
                let mut removed = BTreeSet::new();
                for old in p
                    .definition("enums", uid)
                    .ok_or_else(|| invalid("enum definition missing"))?["values"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|value| value["id"].as_str())
                {
                    if !retained.contains(old) && !removed.insert(old.to_owned()) {
                        return Err(invalid("enum value missing"));
                    }
                }
                // Already in the patch transaction. Remove all old uses before
                // installing new IDs, so stale wrappers cannot come back to life.
                if !removed.is_empty() {
                    remove_values(p, uid, &removed)?;
                }
            }
            if let Some(identifier) = patch.get("identifier") {
                let name = identifier.as_str().ok_or_else(invalid_enum_identifier)?;
                p.rename_definition("enums", uid, name)?;
            }
            let d = p.json["defs"]["enums"]
                .as_array_mut()
                .and_then(|ds| ds.iter_mut().find(|d| d["uid"] == uid))
                .ok_or_else(|| invalid("enum definition missing"))?;
            for (k, v) in fields {
                d[k] = v.clone();
            }
            let values = d["values"]
                .as_array()
                .ok_or_else(|| invalid("enum values must be an array"))?;
            let mut names = std::collections::BTreeSet::new();
            for value in values {
                let id = value["id"]
                    .as_str()
                    .filter(|s| valid_identifier(s))
                    .ok_or_else(invalid_enum_identifier)?;
                if !names.insert(id) {
                    return Err(invalid("duplicate enum value identifier"));
                }
            }
            refresh_fields(p)
        })
    }
}
impl Project {
    pub(crate) fn remove_enum_field_definitions(&mut self, name: &str, kind: &str) -> Result<()> {
        let public = format!(
            "{}.{name}",
            if kind == "enums" {
                "LocalEnum"
            } else {
                "ExternEnum"
            }
        );
        let fields = field_definitions(self)
            .filter(|d| base(d) == public)
            .filter_map(|d| d["uid"].as_i64())
            .collect();
        self.remove_fields_in_edit(&fields)
    }
}

fn remove_values(p: &mut Project, uid: i64, removed: &BTreeSet<String>) -> Result<()> {
    let definition = p.json["defs"]["enums"]
        .as_array_mut()
        .and_then(|defs| defs.iter_mut().find(|d| d["uid"] == uid))
        .ok_or_else(|| invalid("enum definition missing"))?;
    let name = definition["identifier"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    let values = definition["values"]
        .as_array_mut()
        .ok_or_else(|| invalid("enum values missing"))?;
    let before = values.len();
    values.retain(|value| !value["id"].as_str().is_some_and(|id| removed.contains(id)));
    if before == values.len() {
        return Err(invalid("enum value missing"));
    }
    update_enum_fields(p, uid, &name, ValueEdit::Remove(removed))
}

#[derive(Clone, Copy)]
enum ValueEdit<'a> {
    Rename {
        old: &'a str,
        new: &'a str,
        update_defaults: bool,
    },
    Remove(&'a BTreeSet<String>),
}

impl<'a> ValueEdit<'a> {
    fn matches(self, id: &str) -> bool {
        match self {
            Self::Rename { old, .. } => id == old,
            Self::Remove(ids) => ids.contains(id),
        }
    }

    fn matches_field(self, value: &Value, style: &str) -> bool {
        value.as_str().is_some_and(|raw| {
            self.matches(raw) || self.matches(&crate::naming::cleanup(raw, style))
        })
    }

    fn replacement(self) -> Option<&'a str> {
        match self {
            Self::Rename { new, .. } => Some(new),
            Self::Remove(_) => None,
        }
    }
}

fn update_enum_fields(
    p: &mut Project,
    enum_uid: i64,
    name: &str,
    edit: ValueEdit<'_>,
) -> Result<()> {
    let update_defaults = !matches!(
        edit,
        ValueEdit::Rename {
            update_defaults: false,
            ..
        }
    );
    let new = edit.replacement();
    let kind = format!("LocalEnum.{name}");
    let style = FieldEnums::from_project(p).identifier_style.to_owned();
    let mut affected = BTreeSet::new();
    let mut preserved_defaults = HashMap::new();
    for field in field_definitions_mut(p) {
        let Some(uid) = field["uid"].as_i64() else {
            continue;
        };
        let field_kind = base(field);
        let default = &field["defaultOverride"];
        if !update_defaults && field_kind.contains("Enum.") && !default.is_null() {
            preserved_defaults.insert(uid, default.clone());
        }
        if field_kind != kind {
            continue;
        }
        affected.insert(uid);
        if update_defaults && edit.matches_field(&wrapper_value(default, 1), &style) {
            if let Some(new) = new {
                field["defaultOverride"]["params"][0] = json!(escape(new));
            } else {
                field["defaultOverride"] = Value::Null;
            }
        }
    }

    // Explicit editor values are escaped twice, definition defaults only once.
    let replacement = new.map(|new| escape(&escape(new)));
    if !affected.is_empty() {
        for key in p.level_keys() {
            let level = p
                .level_summary_mut(key)
                .ok_or_else(|| invalid("level missing"))?;
            visit_fields_mut(level, |field| {
                if field["defUid"]
                    .as_i64()
                    .is_some_and(|id| affected.contains(&id))
                    && let Some(values) = field["realEditorValues"].as_array_mut()
                {
                    for value in values {
                        if edit.matches_field(&wrapper_value(value, 2), &style) {
                            if let Some(new) = &replacement {
                                value["params"][0] = json!(new);
                            } else {
                                *value = Value::Null;
                            }
                        }
                    }
                }
            });
        }
    }
    update_enum_uses(p, enum_uid, &affected, edit)?;
    // Panel edits keep invalid defaults until the next tidy, but derived
    // instances already reflect the refresh without those defaults.
    if !preserved_defaults.is_empty() {
        for field in field_definitions_mut(p) {
            if let Some(default) = field["uid"]
                .as_i64()
                .and_then(|uid| preserved_defaults.remove(&uid))
            {
                field["defaultOverride"] = default;
            }
        }
    }
    Ok(())
}

fn update_enum_uses(
    p: &mut Project,
    enum_uid: i64,
    fields: &BTreeSet<i64>,
    edit: ValueEdit<'_>,
) -> Result<()> {
    let new = edit.replacement();
    let mut affects_tiles = false;
    if let Some(layers) = p.json["defs"]["layers"].as_array_mut() {
        for layer in layers {
            if !layer["biomeFieldUid"]
                .as_i64()
                .is_some_and(|uid| fields.contains(&uid))
            {
                continue;
            }
            affects_tiles = true;
            if let Some(groups) = layer["autoRuleGroups"].as_array_mut() {
                for group in groups {
                    if let Some(values) = group["requiredBiomeValues"].as_array_mut() {
                        for v in values.iter_mut() {
                            if v.as_str().is_some_and(|id| edit.matches(id)) {
                                *v = new.map_or(Value::Null, |v| json!(v));
                            }
                        }
                        values.retain(|v| !v.is_null());
                        if values.len() <= 1 {
                            group["biomeRequirementMode"] = json!(0);
                        }
                    }
                }
            }
        }
    }
    if let Some(tilesets) = p.json["defs"]["tilesets"].as_array_mut() {
        for tileset in tilesets {
            if tileset["tagsSourceEnumUid"] != enum_uid {
                continue;
            }
            if let Some(tags) = tileset["enumTags"].as_array_mut() {
                if let Some(new) = new {
                    for tag in tags {
                        if tag["enumValueId"]
                            .as_str()
                            .is_some_and(|id| edit.matches(id))
                        {
                            tag["enumValueId"] = json!(new);
                        }
                    }
                } else {
                    tags.retain(|tag| {
                        !tag["enumValueId"]
                            .as_str()
                            .is_some_and(|id| edit.matches(id))
                    });
                }
            }
        }
    }
    if affects_tiles {
        p.refresh_auto_and_derived()
    } else {
        refresh_fields(p)
    }
}
