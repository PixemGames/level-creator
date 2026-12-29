//! LDtk public field values and the original ValueWrapper editor representation.
use crate::ldtk_string::{escape, unescape};
use crate::workflow::{
    EntityReferences, alloc_uid, invalid, invalid_enum_identifier, valid_identifier,
    visit_fields_mut,
};
use crate::{Error, LevelKey, Project, Result};
use serde_json::{Value, json};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap};

mod cut_links;
pub use cut_links::CutLinks;

/// One source editor array action, preserving every untouched ValueWrapper.
#[derive(Debug, Clone, PartialEq)]
pub enum FieldArrayEdit {
    Set { index: usize, value: Value },
    Insert { index: usize },
    InsertValue { index: usize, value: Value },
    Remove { index: usize },
    Move { from: usize, to: usize },
    Reset { index: usize },
}

fn base(d: &Value) -> &str {
    let s = d["__type"].as_str().unwrap_or("");
    s.strip_prefix("Array<")
        .and_then(|s| s.strip_suffix('>'))
        .unwrap_or(s)
}
fn array(d: &Value) -> bool {
    d["isArray"].as_bool().unwrap_or_else(|| {
        d["__type"]
            .as_str()
            .is_some_and(|s| s.starts_with("Array<"))
    })
}
pub(crate) fn field_definitions(p: &Project) -> impl Iterator<Item = &Value> {
    p.json["defs"]["levelFields"]
        .as_array()
        .into_iter()
        .flatten()
        .chain(
            p.json["defs"]["entities"]
                .as_array()
                .into_iter()
                .flatten()
                .flat_map(|entity| entity["fieldDefs"].as_array().into_iter().flatten()),
        )
}
fn field_defs(p: &Project) -> Vec<Value> {
    field_definitions(p).cloned().collect()
}
fn field_def(p: &Project, uid: i64) -> Result<Value> {
    field_definitions(p)
        .find(|d| d["uid"] == uid)
        .cloned()
        .ok_or_else(|| invalid("field definition not found"))
}
fn field_def_mut(p: &mut Project, uid: i64) -> Option<&mut Value> {
    let defs = p.json["defs"].as_object_mut()?;
    let entity_owner = defs
        .get("entities")
        .and_then(Value::as_array)
        .and_then(|entities| {
            entities.iter().position(|e| {
                e["fieldDefs"]
                    .as_array()
                    .is_some_and(|fields| fields.iter().any(|f| f["uid"] == uid))
            })
        });
    if let Some(i) = entity_owner {
        defs.get_mut("entities")?
            .get_mut(i)?
            .get_mut("fieldDefs")?
            .as_array_mut()?
            .iter_mut()
            .find(|d| d["uid"] == uid)
    } else {
        defs.get_mut("levelFields")?
            .as_array_mut()?
            .iter_mut()
            .find(|d| d["uid"] == uid)
    }
}
fn type_data(p: &Project, kind: &str, is_array: bool) -> Result<(String, Value)> {
    let internal = match kind {
        "Int" => json!("F_Int"),
        "Float" => json!("F_Float"),
        "Bool" => json!("F_Bool"),
        "Color" => json!("F_Color"),
        "String" => json!("F_String"),
        "Multilines" => json!("F_Text"),
        "FilePath" => json!("F_Path"),
        "Point" => json!("F_Point"),
        "Tile" => json!("F_Tile"),
        "EntityRef" => json!("F_EntityRef"),
        _ => {
            let (defs, name) = if let Some(s) = kind.strip_prefix("LocalEnum.") {
                ("enums", s)
            } else if let Some(s) = kind.strip_prefix("ExternEnum.") {
                ("externalEnums", s)
            } else {
                return Err(invalid("unknown field type"));
            };
            let e = p.json["defs"][defs]
                .as_array()
                .and_then(|defs| defs.iter().find(|e| e["identifier"] == name))
                .ok_or_else(|| invalid("enum definition not found"))?;
            json!(format!("F_Enum({})", e["uid"]))
        }
    };
    Ok((
        if is_array {
            format!("Array<{kind}>")
        } else {
            kind.into()
        },
        internal,
    ))
}
fn wrapper_value(v: &Value, depth: usize) -> Value {
    let mut value = v["params"][0].clone();
    if let Value::String(s) = &mut value {
        for _ in 0..depth {
            match unescape(s) {
                Cow::Owned(decoded) => *s = decoded,
                Cow::Borrowed(_) => break,
            }
        }
    }
    value
}
fn wrapper(d: &Value, v: &Value, depth: usize) -> Result<Value> {
    if v.is_null() {
        return Ok(Value::Null);
    }
    let kind = base(d);
    let (id, mut raw) = match kind {
        "Int" => (
            "V_Int",
            json!(
                v.as_i64()
                    .ok_or_else(|| invalid("Int value must be an integer"))?
            ),
        ),
        "Float" => (
            "V_Float",
            json!(
                v.as_f64()
                    .ok_or_else(|| invalid("Float value must be numeric"))?
            ),
        ),
        "Bool" => (
            "V_Bool",
            json!(
                v.as_bool()
                    .ok_or_else(|| invalid("Bool value must be boolean"))?
            ),
        ),
        "Color" => {
            let color = if let Some(s) = v.as_str() {
                i64::from_str_radix(s.strip_prefix('#').unwrap_or(s), 16)
                    .map_err(|_| invalid("invalid color"))?
            } else {
                v.as_i64().ok_or_else(|| invalid("invalid color"))?
            };
            if !(0..=0xFFFFFF).contains(&color) {
                return Err(invalid("color outside RGB range"));
            }
            ("V_Int", json!(color))
        }
        "Point" => {
            let x = v["cx"]
                .as_i64()
                .ok_or_else(|| invalid("Point value requires integer cx,cy"))?;
            let y = v["cy"]
                .as_i64()
                .ok_or_else(|| invalid("Point value requires integer cx,cy"))?;
            ("V_String", json!(format!("{x},{y}")))
        }
        "Tile" => {
            let mut coords = vec![];
            for k in ["x", "y", "w", "h"] {
                coords.push(
                    v[k].as_i64()
                        .ok_or_else(|| invalid("Tile value requires integer x,y,w,h"))?,
                );
            }
            if coords[0] < 0 || coords[1] < 0 || coords[2] <= 0 || coords[3] <= 0 {
                return Err(invalid("invalid Tile rectangle"));
            }
            (
                "V_String",
                json!(
                    coords
                        .iter()
                        .map(ToString::to_string)
                        .collect::<Vec<_>>()
                        .join(",")
                ),
            )
        }
        "EntityRef" => (
            "V_String",
            json!(
                v.as_str()
                    .or_else(|| v["entityIid"].as_str())
                    .ok_or_else(|| invalid("EntityRef requires entity IID"))?
            ),
        ),
        _ => (
            "V_String",
            json!(
                v.as_str()
                    .ok_or_else(|| invalid("field value must be a string"))?
            ),
        ),
    };
    if let Some(s) = raw.as_str() {
        let mut s = s.to_owned();
        for _ in 0..depth {
            s = escape(&s);
        }
        raw = json!(s);
    }
    Ok(json!({"id":id,"params":[raw]}))
}
fn value_from_raw(d: &Value, raw: Value) -> Result<Value> {
    if raw.is_null() {
        return Ok(Value::Null);
    }
    let kind = base(d);
    Ok(match kind {
        "Int" | "Float" => {
            let mut n = raw
                .as_f64()
                .ok_or_else(|| invalid("invalid numeric wrapper"))?;
            if let Some(min) = d["min"].as_f64() {
                n = n.max(if kind == "Int" {
                    (min + 0.5).floor()
                } else {
                    min
                });
            }
            if let Some(max) = d["max"].as_f64() {
                n = n.min(if kind == "Int" {
                    (max + 0.5).floor()
                } else {
                    max
                });
            }
            if kind == "Int" {
                json!(n as i64)
            } else {
                let n = (n * 1000. + 0.5).floor() / 1000.;
                if n.fract() == 0. && n >= i64::MIN as f64 && n < i64::MAX as f64 {
                    json!(n as i64)
                } else {
                    json!(n)
                }
            }
        }
        "Bool" => raw,
        "Color" => json!(format!(
            "#{:06X}",
            raw.as_i64()
                .ok_or_else(|| invalid("invalid Color wrapper"))?
                & 0xFFFFFF
        )),
        "Point" | "Tile" => {
            let parts = raw
                .as_str()
                .ok_or_else(|| invalid("invalid coordinate wrapper"))?
                .split(',')
                .map(str::parse::<i64>)
                .collect::<std::result::Result<Vec<_>, _>>()
                .map_err(|_| invalid("invalid coordinate numbers"))?;
            if kind == "Point" && parts.len() == 2 {
                json!({"cx":parts[0],"cy":parts[1]})
            } else if kind == "Tile" && parts.len() == 4 {
                json!({"tilesetUid":d["tilesetUid"],"x":parts[0],"y":parts[1],"w":parts[2],"h":parts[3]})
            } else {
                return Err(invalid("invalid coordinate count"));
            }
        }
        s if s.starts_with("LocalEnum.") || s.starts_with("ExternEnum.") => raw,
        _ => json!(escape(
            raw.as_str()
                .ok_or_else(|| invalid("invalid String wrapper"))?
        )),
    })
}
#[derive(Clone, Copy)]
struct FieldEnums<'a> {
    groups: [&'a Value; 2],
    identifier_style: &'a str,
}

// Local enum wrappers can preserve the original spelling ("Heavy sword")
// even when the definition uses the cleaned identifier ("Heavy_sword").
fn local_enum_matches(value: &Value, id: &str, style: &str) -> bool {
    value
        .as_str()
        .is_some_and(|raw| raw == id || crate::naming::cleanup(raw, style) == id)
}

impl<'a> FieldEnums<'a> {
    fn from_project(p: &'a Project) -> Self {
        Self {
            groups: [&p.json["defs"]["enums"], &p.json["defs"]["externalEnums"]],
            identifier_style: p.json["identifierStyle"].as_str().unwrap_or("Capitalize"),
        }
    }

    fn definitions(self) -> impl Iterator<Item = &'a Value> {
        self.groups
            .into_iter()
            .filter_map(Value::as_array)
            .flatten()
    }

    fn field_value(self, d: &Value, value: &Value) -> Option<&'a Value> {
        self.resolve_field(d, value).map(|(_, item)| item)
    }

    fn resolve_field(self, d: &Value, value: &Value) -> Option<(&'a Value, &'a Value)> {
        let value = value.as_str()?;
        let definition = self.definition(&d["type"], base(d))?;
        Some((definition, self.item(definition, value)?))
    }

    fn definition(self, ty: &Value, kind: &str) -> Option<&'a Value> {
        let uid = if ty["id"] == "F_Enum" {
            ty["params"][0].as_i64()
        } else {
            ty.as_str()
                .and_then(|s| s.strip_prefix("F_Enum("))
                .and_then(|s| s.strip_suffix(')'))
                .and_then(|s| s.parse::<i64>().ok())
        };
        if let Some(uid) = uid {
            self.definitions().find(|e| e["uid"] == uid)
        } else {
            let name = kind
                .strip_prefix("LocalEnum.")
                .or_else(|| kind.strip_prefix("ExternEnum."))?;
            self.definitions().find(|e| e["identifier"] == name)
        }
    }

    fn item(self, definition: &'a Value, value: &str) -> Option<&'a Value> {
        if let Some(exact) = definition["values"]
            .as_array()?
            .iter()
            .find(|v| v["id"] == value)
        {
            return Some(exact);
        }
        let normalized;
        let value = if definition["externalRelPath"].is_string() {
            value
        } else {
            normalized = crate::naming::cleanup(value, self.identifier_style);
            normalized.as_str()
        };
        definition["values"]
            .as_array()?
            .iter()
            .find(|v| v["id"] == value)
    }
}
impl Project {
    /// The source level tint before or after blending it 45% toward white.
    pub fn level_smart_color(&self, level: &Value, bright: bool) -> [u8; 3] {
        let parse_color = |value: &Value| {
            value
                .as_str()
                .and_then(|hex| u32::from_str_radix(hex.trim_start_matches('#'), 16).ok())
                .or_else(|| value.as_i64().map(|color| color as u32))
        };
        let field_color = self.json["defs"]["levelFields"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|def| def["useForSmartColor"] == true)
            .find_map(|def| {
                let field = level["fieldInstances"]
                    .as_array()?
                    .iter()
                    .find(|field| field["defUid"] == def["uid"])?;
                let value = &field["__value"];
                let values = if array(def) {
                    value.as_array()?.as_slice()
                } else {
                    std::slice::from_ref(value)
                };
                match base(def) {
                    "Color" => values.iter().find_map(parse_color),
                    kind if kind.starts_with("LocalEnum.") || kind.starts_with("ExternEnum.") => {
                        values
                            .iter()
                            .find_map(|value| {
                                FieldEnums::from_project(self).field_value(def, value)
                            })
                            .and_then(|value| parse_color(&value["color"]))
                    }
                    _ => None,
                }
            });
        let color = field_color
            .or_else(|| parse_color(&level["bgColor"]))
            .or_else(|| parse_color(&self.json["defaultLevelBgColor"]))
            .or_else(|| parse_color(&level["__bgColor"]))
            .unwrap_or(0x696A79);
        let [_, r, g, b] = color.to_be_bytes();
        [r, g, b].map(|channel| {
            if bright {
                ((u16::from(channel) * 55 + 255 * 45 + 50) / 100) as u8
            } else {
                channel
            }
        })
    }

    pub(crate) fn exported_level_smart_color(&self, level: &Value) -> String {
        let [r, g, b] = self.level_smart_color(level, true);
        format!("#{r:02X}{g:02X}{b:02X}")
    }

    pub fn cleanup_identifier(&self, input: &str) -> String {
        crate::naming::cleanup(
            input,
            self.json["identifierStyle"]
                .as_str()
                .unwrap_or("Capitalize"),
        )
    }
    /// Original EnumDef.getValue: local enums normalize a lookup, external enums compare verbatim.
    /// Stored legacy wrappers keep their original strings when this lookup succeeds.
    pub fn enum_value(&self, uid: i64, value: &str) -> Option<&Value> {
        let enums = FieldEnums::from_project(self);
        enums.item(enums.definitions().find(|e| e["uid"] == uid)?, value)
    }

    /// Resolve the enum for a picker even when no value is selected yet.
    pub fn field_enum_definition(&self, field: &Value, scalar_kind: &str) -> Option<&Value> {
        FieldEnums::from_project(self).definition(&field["type"], scalar_kind)
    }

    /// The referenced enum UID takes precedence over the cached type name.
    pub fn resolve_field_enum(&self, field: &Value, value: &Value) -> Option<(&Value, &Value)> {
        FieldEnums::from_project(self).resolve_field(field, value)
    }
}
fn refresh_field(
    enums: FieldEnums<'_>,
    refs: &EntityReferences,
    d: &Value,
    f: &mut Value,
) -> Result<()> {
    let values = f["realEditorValues"]
        .as_array()
        .cloned()
        .or_else(|| f.get("realEditorValue").map(|v| vec![v.clone()]))
        .unwrap_or_default();
    let mut values: Vec<_> = if array(d) {
        values
    } else {
        values.into_iter().take(1).collect()
    };
    let mut out = vec![];
    let count = if array(d) { values.len() } else { 1 };
    for i in 0..count {
        if base(d).contains("Enum.")
            && let Some(value) = values.get_mut(i)
            && !value.is_null()
            && enums.field_value(d, &wrapper_value(value, 2)).is_none()
        {
            *value = Value::Null;
        }
        let v = values.get(i).unwrap_or(&Value::Null);
        out.push(if v.is_null() {
            field_default_value(enums, d)?
        } else {
            let raw = wrapper_value(v, 2);
            if base(d) == "EntityRef" && !raw.is_null() {
                let iid = raw
                    .as_str()
                    .ok_or_else(|| invalid("invalid entity reference wrapper"))?;
                refs.get(iid).cloned().unwrap_or_else(
                    || json!({"entityIid":iid, "layerIid":"?", "levelIid":"?", "worldIid":"?"}),
                )
            } else {
                value_from_raw(d, raw)?
            }
        });
    }
    f["__identifier"] = d["identifier"].clone();
    f["__type"] = d["__type"].clone();
    f["__value"] = if array(d) {
        Value::Array(out)
    } else {
        out.into_iter().next().unwrap_or(Value::Null)
    };
    f["realEditorValues"] = Value::Array(values);
    f["__tile"] = Value::Null;
    if d["editorDisplayMode"] == "EntityTile" || d["editorDisplayMode"] == "LevelTile" {
        let v = if array(d) {
            &f["__value"][0]
        } else {
            &f["__value"]
        };
        if base(d) == "Tile" {
            f["__tile"] = v.clone();
        } else if base(d).contains("Enum.") {
            f["__tile"] = enums
                .field_value(d, v)
                .map(|value| value["tileRect"].clone())
                .unwrap_or(Value::Null);
        }
    }
    Ok(())
}
pub(crate) fn refresh_field_values(
    p: &mut Project,
    refs: &EntityReferences,
    keys: &[LevelKey],
) -> Result<()> {
    for definition in field_defs(p) {
        if base(&definition).contains("Enum.")
            && !definition["defaultOverride"].is_null()
            && FieldEnums::from_project(p)
                .field_value(
                    &definition,
                    &wrapper_value(&definition["defaultOverride"], 1),
                )
                .is_none()
            && let Some(uid) = definition["uid"].as_i64()
            && let Some(definition) = field_def_mut(p, uid)
        {
            definition["defaultOverride"] = Value::Null;
        }
    }
    let defs = field_defs(p);
    let mut order = HashMap::with_capacity(defs.len());
    for (index, def) in defs.iter().enumerate() {
        order.entry(&def["uid"]).or_insert(index);
    }
    // Field conversion reads enum definitions while mutating the level documents.
    let enums = FieldEnums::from_project(p);
    let groups = enums.groups.map(Value::clone);
    let style = enums.identifier_style.to_owned();
    let enums = FieldEnums {
        groups: groups.each_ref(),
        identifier_style: &style,
    };
    for &key in keys {
        let level = p
            .level_summary_mut(key)
            .ok_or_else(|| invalid("level not loaded"))?;
        let sort = |fields: &mut Vec<Value>| {
            fields.sort_by_key(|f| order.get(&f["defUid"]).copied().unwrap_or(usize::MAX));
        };
        if let Some(fields) = level["fieldInstances"].as_array_mut() {
            sort(fields);
        }
        if let Some(layers) = level["layerInstances"].as_array_mut() {
            for layer in layers {
                if let Some(es) = layer["entityInstances"].as_array_mut() {
                    for e in es {
                        if let Some(fields) = e["fieldInstances"].as_array_mut() {
                            sort(fields);
                        }
                    }
                }
            }
        }
        let mut error = None;
        visit_fields_mut(level, |f| {
            if let Some(&index) = order.get(&f["defUid"])
                && let Err(e) = refresh_field(enums, refs, &defs[index], f)
            {
                error = Some(e);
            }
        });
        if let Some(e) = error {
            return Err(e);
        }
    }
    Ok(())
}
fn refresh_fields(p: &mut Project) -> Result<()> {
    p.refresh_derived_data()
}
fn fields_at_mut<'a>(
    p: &'a mut Project,
    key: LevelKey,
    entity: Option<&str>,
) -> Result<&'a mut Vec<Value>> {
    let level = p
        .level_summary_mut(key)
        .ok_or_else(|| invalid("level not loaded"))?;
    if let Some(iid) = entity {
        let layers = level["layerInstances"]
            .as_array_mut()
            .ok_or_else(|| invalid("layers not loaded"))?;
        for l in layers {
            if let Some(entities) = l["entityInstances"].as_array_mut() {
                for e in entities {
                    if e["iid"] == iid {
                        return e["fieldInstances"]
                            .as_array_mut()
                            .ok_or_else(|| invalid("entity fields missing"));
                    }
                }
            }
        }
        Err(invalid("entity not found"))
    } else {
        level["fieldInstances"]
            .as_array_mut()
            .ok_or_else(|| invalid("level fields missing"))
    }
}
fn field_default_value(enums: FieldEnums<'_>, d: &Value) -> Result<Value> {
    let kind = base(d);
    if ["Point", "FilePath", "EntityRef"].contains(&kind) {
        return Ok(Value::Null);
    }
    let raw = if !d["defaultOverride"].is_null() {
        wrapper_value(&d["defaultOverride"], 1)
    } else if d["canBeNull"] == true {
        Value::Null
    } else {
        match kind {
            "Int" | "Float" | "Color" => json!(0),
            "Bool" => json!(false),
            "String" | "Multilines" => json!(""),
            _ => Value::Null,
        }
    };
    if kind.contains("Enum.") && !raw.is_null() {
        return Ok(enums
            .field_value(d, &raw)
            .map(|value| value["id"].clone())
            .unwrap_or(Value::Null));
    }
    value_from_raw(d, raw)
}
impl Project {
    /// Resolve the default value for a scalar field or one element of an array field.
    pub fn field_default_value(&self, d: &Value) -> Result<Value> {
        field_default_value(FieldEnums::from_project(self), d)
    }
    pub fn make_field_instance(&self, d: &Value) -> Result<Value> {
        let mut f = json!({"defUid":d["uid"],"__identifier":d["identifier"],"__type":d["__type"],"__value":null,"__tile":null,"realEditorValues":[]});
        refresh_field(
            FieldEnums::from_project(self),
            &EntityReferences::default(),
            d,
            &mut f,
        )?;
        Ok(f)
    }
    pub fn set_field_value(
        &mut self,
        key: LevelKey,
        entity: Option<&str>,
        uid: i64,
        value: Value,
    ) -> Result<()> {
        self.set_field_input(key, entity, uid, value, true)
    }

    /// Apply a committed editor value. Array bounds are reported as errors in the
    /// form, so users can build or remove an array one item at a time.
    pub fn set_field_editor_value(
        &mut self,
        key: LevelKey,
        entity: Option<&str>,
        uid: i64,
        value: Value,
    ) -> Result<()> {
        self.set_field_input(key, entity, uid, value, false)
    }

    /// Edit one array slot without materializing defaults in untouched slots.
    /// Length constraints are diagnostics, as in the source field editor.
    pub fn edit_field_array(
        &mut self,
        key: LevelKey,
        entity: Option<&str>,
        uid: i64,
        edit: FieldArrayEdit,
    ) -> Result<()> {
        self.edit_document(|p| {
            let d = field_def(p, uid)?;
            if !array(&d) {
                return Err(invalid("field is not an array"));
            }
            let f = fields_at_mut(p, key, entity)?
                .iter()
                .find(|f| f["defUid"] == uid)
                .ok_or_else(|| invalid("field instance not found"))?;
            let mut values = f["realEditorValues"]
                .as_array()
                .cloned()
                .ok_or_else(|| invalid("field editor values missing"))?;
            let insert = matches!(edit, FieldArrayEdit::InsertValue { .. });
            match edit {
                FieldArrayEdit::Set { index, value }
                | FieldArrayEdit::InsertValue { index, value } => {
                    if index > values.len() || !insert && index == values.len() {
                        return Err(invalid("array index outside field"));
                    }
                    let mut value = value;
                    // The source file picker uses slashes before parsing text escapes.
                    if base(&d) == "FilePath"
                        && let (Some(path), Some(base)) =
                            (value.as_str(), p.path.as_ref().and_then(|p| p.parent()))
                        && std::path::Path::new(path.trim()).is_absolute()
                    {
                        value = json!(crate::project::relative_to(
                            std::path::Path::new(path.trim()),
                            base
                        )?);
                    }
                    p.check_field_input(&d, &value)?;
                    let value = normalize_input(&d, value, true)?;
                    if base(&d) == "EntityRef" {
                        validate_refs(p, key, entity, &d, std::slice::from_ref(&value))?;
                    }
                    let value = wrapper(&d, &value, 2)?;
                    if insert {
                        values.insert(index, value);
                    } else {
                        values[index] = value;
                    }
                }
                FieldArrayEdit::Insert { index } => {
                    if index > values.len() {
                        return Err(invalid("array index outside field"));
                    }
                    values.insert(index, Value::Null);
                }
                FieldArrayEdit::Remove { index } => {
                    if index >= values.len() {
                        return Err(invalid("array index outside field"));
                    }
                    values.remove(index);
                }
                FieldArrayEdit::Move { from, to } => {
                    if from >= values.len() || to >= values.len() {
                        return Err(invalid("array index outside field"));
                    }
                    let value = values.remove(from);
                    values.insert(to, value);
                }
                FieldArrayEdit::Reset { index } => {
                    let value = values
                        .get_mut(index)
                        .ok_or_else(|| invalid("array index outside field"))?;
                    *value = Value::Null;
                }
            }
            p.commit_field_wrappers(key, entity, &d, values)
        })
    }

    // A legacy wrapper may resolve by spelling, but new writes must match a real ID.
    fn check_field_input(&self, d: &Value, value: &Value) -> Result<()> {
        if value.is_null() {
            return Ok(());
        }
        if base(d).contains("Enum.") {
            let id = value.as_str().unwrap_or_default();
            if !valid_identifier(id) {
                return Err(invalid_enum_identifier());
            }
            if !self
                .field_enum_definition(d, base(d))
                .and_then(|def| def["values"].as_array())
                .is_some_and(|items| items.iter().any(|item| item["id"] == id))
            {
                return Err(invalid(&format!(
                    "unknown enum value for {}: {id}",
                    d["identifier"]
                )));
            }
        }
        if base(d) == "String" && d["levelEditor"]["identifierOnly"] == true {
            let text = value
                .as_str()
                .ok_or_else(|| invalid("String field requires text"))?;
            if !text.is_empty() {
                crate::check_identifier(text)?;
            }
        }
        Ok(())
    }

    pub(crate) fn validate_pasted_field(&self, d: &Value) -> Result<()> {
        crate::check_identifier(d["identifier"].as_str().unwrap_or_default())?;
        if !d["defaultOverride"].is_null() {
            self.check_field_input(d, &wrapper_value(&d["defaultOverride"], 1))?;
        }
        Ok(())
    }

    fn set_field_input(
        &mut self,
        key: LevelKey,
        entity: Option<&str>,
        uid: i64,
        value: Value,
        enforce_length: bool,
    ) -> Result<()> {
        self.edit_document(|p| {
            let d = field_def(p, uid)?;
            let wrappers = p.field_wrappers(key, entity, &d, value, enforce_length)?;
            p.commit_field_wrappers(key, entity, &d, wrappers)
        })
    }

    fn commit_field_wrappers(
        &mut self,
        key: LevelKey,
        entity: Option<&str>,
        d: &Value,
        wrappers: Vec<Value>,
    ) -> Result<()> {
        let mut edited = Vec::new();
        self.write_field_wrappers(key, entity, d, wrappers, &mut edited)?;
        self.refresh_field_edits(key, edited)
    }

    fn refresh_field_edits(&mut self, key: LevelKey, edited: Vec<LevelKey>) -> Result<()> {
        if edited.iter().all(|&k| k == key) {
            self.refresh_level_entities(key)
        } else {
            self.refresh_entity_edits(edited, BTreeSet::new())
        }
    }

    /// Set existing instance fields together by exact identifier. Null removes
    /// the override. Invalid names, enum IDs or values reject the whole edit.
    pub fn set_field_values(
        &mut self,
        key: LevelKey,
        entity: Option<&str>,
        fields: &serde_json::Map<String, Value>,
    ) -> Result<bool> {
        self.edit_document(|p| {
            let edited = p.apply_field_values(key, entity, fields)?;
            let changed = !edited.is_empty();
            if changed {
                p.refresh_field_edits(key, edited)?;
            }
            Ok(changed)
        })
    }

    /// Caller owns the edit transaction and must refresh all returned levels.
    pub(crate) fn apply_field_values(
        &mut self,
        key: LevelKey,
        entity: Option<&str>,
        fields: &serde_json::Map<String, Value>,
    ) -> Result<Vec<LevelKey>> {
        let mut edited = Vec::new();
        for (name, value) in fields {
            let uid = fields_at_mut(self, key, entity)?
                .iter()
                .find(|f| f["__identifier"] == name.as_str())
                .and_then(|f| f["defUid"].as_i64())
                .ok_or_else(|| invalid(&format!("unknown field: {name}")))?;
            let d = field_def(self, uid)?;
            let wrappers = if value.is_null() {
                Vec::new()
            } else {
                self.field_wrappers(key, entity, &d, value.clone(), true)
                    .map_err(|err| invalid(&format!("field {name}: {err}")))?
            };
            self.write_field_wrappers(key, entity, &d, wrappers, &mut edited)?;
        }
        Ok(edited)
    }

    fn field_wrappers(
        &self,
        key: LevelKey,
        entity: Option<&str>,
        d: &Value,
        value: Value,
        enforce_length: bool,
    ) -> Result<Vec<Value>> {
        let mut values = if array(d) {
            let a = value
                .as_array()
                .ok_or_else(|| invalid("array field requires an array"))?;
            if enforce_length
                && (d["arrayMinLength"]
                    .as_u64()
                    .is_some_and(|n| a.len() < (n as usize))
                    || d["arrayMaxLength"]
                        .as_u64()
                        .is_some_and(|n| a.len() > (n as usize)))
            {
                return Err(invalid("array length outside definition limits"));
            }
            a.clone()
        } else {
            vec![value]
        };
        for v in &mut values {
            if base(d) == "FilePath"
                && let (Some(path), Some(base)) =
                    (v.as_str(), self.path.as_ref().and_then(|p| p.parent()))
                && std::path::Path::new(path.trim()).is_absolute()
            {
                *v = json!(crate::project::relative_to(
                    std::path::Path::new(path.trim()),
                    base
                )?);
            }
            self.check_field_input(d, v)?;
            *v = normalize_input(d, v.clone(), true)?;
        }
        if base(d) == "EntityRef" {
            validate_refs(self, key, entity, d, &values)?;
        }
        values.iter().map(|v| wrapper(d, v, 2)).collect()
    }

    fn write_field_wrappers(
        &mut self,
        key: LevelKey,
        entity: Option<&str>,
        d: &Value,
        wrappers: Vec<Value>,
        edited: &mut Vec<LevelKey>,
    ) -> Result<()> {
        let f = fields_at_mut(self, key, entity)?
            .iter_mut()
            .find(|f| f["defUid"] == d["uid"])
            .ok_or_else(|| invalid("field instance not found"))?;
        if f["realEditorValues"].as_array() == Some(&wrappers) {
            return Ok(());
        }
        edited.push(key);
        if base(d) == "EntityRef"
            && d["symmetricalRef"] == true
            && let Some(source) = entity
        {
            let old = wrapper_ids(f).into_iter().collect();
            f["realEditorValues"] = Value::Array(wrappers);
            let new = wrapper_ids(f).into_iter().collect();
            symmetry(self, source, d, old, new, edited)?;
        } else {
            f["realEditorValues"] = Value::Array(wrappers);
        }
        Ok(())
    }

    /// Source-compatible form diagnostics; invalid semantic values remain editable.
    pub fn field_value_errors(
        &self,
        key: LevelKey,
        entity: Option<&str>,
        uid: i64,
    ) -> Result<Vec<String>> {
        let d = field_definitions(self)
            .find(|d| d["uid"] == uid)
            .ok_or_else(|| invalid("field definition not found"))?;
        let level = self
            .level_summary(key)
            .ok_or_else(|| invalid("level not loaded"))?;
        let owner = if let Some(iid) = entity {
            level["layerInstances"]
                .as_array()
                .into_iter()
                .flatten()
                .flat_map(|l| l["entityInstances"].as_array().into_iter().flatten())
                .find(|e| e["iid"] == iid)
                .ok_or_else(|| invalid("entity not found"))?
        } else {
            level
        };
        let field = owner["fieldInstances"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|f| f["defUid"] == uid)
            .ok_or_else(|| invalid("field instance not found"))?;
        Ok(self.field_value_reporter()(d, field, entity.map(|_| owner)))
    }

    /// Check an entity and its definition when the caller has already resolved both.
    pub fn entity_has_field_value_errors(&self, entity: &Value, definition: &Value) -> bool {
        self.entity_has_field_value_errors_with(entity, definition, |iid| {
            self.entity_by_iid(iid).map(|found| found.entity)
        })
    }

    /// Reuse reference target lookups while validating a batch in its current project snapshot.
    pub fn entity_field_validator(&self) -> impl FnMut(&Value, &Value) -> bool + '_ {
        let mut target = self.field_reference_lookup();
        move |entity, definition| {
            self.entity_has_field_value_errors_with(entity, definition, &mut target)
        }
    }

    /// Report errors on already resolved fields, sharing reference lookups across the batch.
    /// Pass the owning entity for entity fields and None for level fields.
    pub fn field_value_reporter(
        &self,
    ) -> impl FnMut(&Value, &Value, Option<&Value>) -> Vec<String> + '_ {
        let mut target = self.field_reference_lookup();
        move |definition, field, entity| {
            self.field_value_diagnostics(definition, field, entity, &mut target)
                .collect()
        }
    }

    fn field_reference_lookup<'a>(&'a self) -> impl FnMut(&str) -> Option<&'a Value> + 'a {
        let mut lookup = self.entity_location_lookup();
        move |iid| lookup(iid).map(|(_, entity)| entity)
    }

    fn entity_location_lookup<'a>(
        &'a self,
    ) -> impl FnMut(&str) -> Option<(LevelKey, &'a Value)> + 'a {
        let mut targets = self
            .iter_entities()
            .filter_map(|found| Some((found.entity["iid"].as_str()?, (found.level, found.entity))));
        let mut seen = HashMap::new();
        let mut first_reference = true;
        move |iid| {
            if std::mem::take(&mut first_reference) {
                return self
                    .entity_by_iid(iid)
                    .map(|found| (found.level, found.entity));
            }
            if let Some(&entity) = seen.get(iid) {
                return Some(entity);
            }
            for (key, entity) in targets.by_ref() {
                seen.entry(key).or_insert(entity);
                if key == iid {
                    return Some(entity);
                }
            }
            None
        }
    }

    fn entity_has_field_value_errors_with<'a, 'target: 'a>(
        &'a self,
        entity: &'a Value,
        definition: &'a Value,
        mut target: impl FnMut(&str) -> Option<&'target Value>,
    ) -> bool {
        let definitions = definition["fieldDefs"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        entity["fieldInstances"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|field| {
                let Some(uid) = field["defUid"].as_i64() else {
                    return false;
                };
                definitions
                    .iter()
                    .find(|d| d["uid"] == uid)
                    .or_else(|| field_definitions(self).find(|d| d["uid"] == uid))
                    .is_some_and(|d| {
                        self.field_value_diagnostics(d, field, Some(entity), &mut target)
                            .next()
                            .is_some()
                    })
            })
    }

    fn field_value_diagnostics<'a, 'target: 'a>(
        &'a self,
        d: &'a Value,
        field: &'a Value,
        entity: Option<&'a Value>,
        mut reference_target: impl FnMut(&str) -> Option<&'target Value> + 'a,
    ) -> impl Iterator<Item = String> + 'a {
        let array = array(d);
        let value = &field["__value"];
        let values = if array {
            value.as_array().map(Vec::as_slice).unwrap_or_default()
        } else {
            std::slice::from_ref(value)
        };
        let too_short = array
            && d["arrayMinLength"]
                .as_u64()
                .is_some_and(|n| values.len() < n as usize);
        let too_long = array
            && d["arrayMaxLength"]
                .as_u64()
                .is_some_and(|n| values.len() > n as usize);
        let kind = base(d);
        [(too_short, "Array too short"), (too_long, "Array too long")]
            .into_iter()
            .filter(|(invalid, _)| *invalid)
            .map(|(_, message)| message.to_owned())
            .chain(values.iter().filter_map(move |value| {
                if value.is_null() {
                    if d["canBeNull"] != true
                        && (matches!(kind, "Point" | "FilePath" | "EntityRef" | "Tile")
                            || kind.contains("Enum."))
                    {
                        Some("Value required".to_owned())
                    } else {
                        None
                    }
                } else if kind == "String"
                    && d["levelEditor"]["identifierOnly"] == true
                    && value
                        .as_str()
                        .is_some_and(|s| !s.is_empty() && !valid_identifier(s))
                {
                    Some("Invalid English identifier".to_owned())
                } else if kind == "FilePath" {
                    let exists = self
                        .make_absolute_file_path(value.as_str().unwrap_or(""))
                        .is_ok_and(|p| p.exists());
                    (!exists).then(|| "File not found".to_owned())
                } else if kind == "EntityRef" {
                    let target = value["entityIid"].as_str().and_then(&mut reference_target);
                    match target {
                        None => Some("Lost reference!".to_owned()),
                        Some(target) => match d["allowedRefs"].as_str().unwrap_or("Any") {
                            "OnlySame"
                                if entity
                                    .is_some_and(|owner| owner["defUid"] != target["defUid"]) =>
                            {
                                Some(format!(
                                    "Invalid ref type {}",
                                    target["__identifier"].as_str().unwrap_or("")
                                ))
                            }
                            "OnlySpecificEntity"
                                if target["defUid"] != d["allowedRefsEntityUid"] =>
                            {
                                Some(format!(
                                    "Invalid ref type {}",
                                    target["__identifier"].as_str().unwrap_or("")
                                ))
                            }
                            "OnlyTags" => {
                                let target_tags = self
                                    .definition("entities", target["defUid"].as_i64().unwrap_or(-1))
                                    .and_then(|def| def["tags"].as_array());
                                let allowed = d["allowedRefTags"].as_array().is_some_and(|tags| {
                                    target_tags.is_some_and(|target| {
                                        tags.iter().any(|tag| target.contains(tag))
                                    })
                                });
                                (!allowed).then(|| "Invalid ref tags".into())
                            }
                            _ => None,
                        },
                    }
                } else {
                    None
                }
            }))
    }

    // Check incoming and outgoing references before refresh can prune an
    // incompatible target. Other unresolved references are unrelated to the edit.
    pub(crate) fn check_converted_references(&self, iid: &str) -> Result<()> {
        let check = |key, owner: Option<&str>, instance: &Value| -> Result<()> {
            for f in instance["fieldInstances"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|f| base(f) == "EntityRef")
            {
                let ids: Vec<_> = wrapper_ids(f)
                    .into_iter()
                    .filter(|id| owner == Some(iid) || id == iid)
                    .map(Value::String)
                    .collect();
                if ids.is_empty() {
                    continue;
                }
                let d = field_def(self, f["defUid"].as_i64().unwrap_or(-1))?;
                if d["symmetricalRef"] == true {
                    return Err(invalid(
                        "disconnect symmetrical references before conversion",
                    ));
                }
                validate_refs(self, key, owner, &d, &ids)?;
            }
            Ok(())
        };
        for key in self.iter_level_keys() {
            if let Some(level) = self.level_summary(key) {
                check(key, None, level)?;
            }
        }
        for found in self.iter_entities() {
            check(found.level, found.entity["iid"].as_str(), found.entity)?;
        }
        Ok(())
    }

    pub fn reset_field_value(
        &mut self,
        key: LevelKey,
        entity: Option<&str>,
        uid: i64,
    ) -> Result<()> {
        self.edit_document(|p| {
            let d = field_def(p, uid)?;
            p.commit_field_wrappers(key, entity, &d, Vec::new())
        })
    }
    pub fn add_field_definition(
        &mut self,
        entity_uid: Option<i64>,
        name: &str,
        kind: &str,
        is_array: bool,
    ) -> Result<i64> {
        self.edit_document(|p|{if !valid_identifier(name){return Err(invalid("invalid field identifier"));}let (public,internal)=type_data(p,kind,is_array)?;let defs=if let Some(uid)=entity_uid{p.definition("entities",uid).ok_or_else(||invalid("entity definition not found"))?["fieldDefs"].as_array()}else{p.json["defs"]["levelFields"].as_array()}.ok_or_else(||invalid("field definitions missing"))?;if defs.iter().any(|f|f["identifier"]==name){return Err(invalid("field identifier already exists"));}let uid=alloc_uid(p)?;let nullable=["String","Multilines","FilePath","Point"].contains(&kind)||(kind=="EntityRef"&&!is_array);let d=json!({"identifier":name,"doc":null,"__type":public,"uid":uid,"type":internal,"isArray":is_array,"canBeNull":nullable,"arrayMinLength":null,"arrayMaxLength":null,"editorDisplayMode":match kind{"Point"=>"PointPath","EntityRef"=>"RefLinkBetweenCenters","Tile"=>"EntityTile",_=>"Hidden"},"editorDisplayPos":"Above","editorDisplayScale":1,"editorLinkStyle":if kind=="EntityRef"{"CurvedArrow"}else{"StraightArrow"},"editorAlwaysShow":false,"editorShowInWorld":true,"editorCutLongValues":true,"editorTextSuffix":null,"editorTextPrefix":null,"useForSmartColor":kind=="Color"||kind.contains("Enum."),"min":null,"max":null,"regex":null,"acceptFileTypes":null,"defaultOverride":null,"textLanguageMode":null,"symmetricalRef":false,"autoChainRef":true,"allowOutOfLevelRef":true,"allowedRefs":"OnlySame","allowedRefsEntityUid":null,"allowedRefTags":[],"tilesetUid":null,"exportToToc":false,"searchable":false});let f=p.make_field_instance(&d)?;
 if let Some(owner)=entity_uid{let e=p.json["defs"]["entities"].as_array_mut().expect("validated definitions").iter_mut().find(|e|e["uid"]==owner).expect("validated entity");e["fieldDefs"].as_array_mut().expect("validated fields").push(d);for key in p.level_keys(){let level=p.level_summary_mut(key).ok_or_else(||invalid("level not loaded"))?;if let Some(layers)=level["layerInstances"].as_array_mut(){for l in layers{if let Some(es)=l["entityInstances"].as_array_mut(){for e in es{if e["defUid"]==owner{e["fieldInstances"].as_array_mut().ok_or_else(||invalid("entity fields missing"))?.push(f.clone());}}}}}}}else{p.json["defs"]["levelFields"].as_array_mut().expect("validated fields").push(d);for key in p.level_keys(){fields_at_mut(p,key,None)?.push(f.clone());}}p.refresh_derived_data()?;Ok(uid)})
    }
    pub fn set_field_default(&mut self, uid: i64, value: Value) -> Result<()> {
        self.edit_document(|p| {
            let d = field_def(p, uid)?;
            p.check_field_input(&d, &value)?;
            let value = normalize_input(&d, value, false)?;
            let w = wrapper(&d, &value, 1)?;
            let optional_tile = base(&d) == "Tile" && !w.is_null();
            let definition = field_def_mut(p, uid).expect("validated field");
            definition["defaultOverride"] = w;
            if optional_tile {
                definition["canBeNull"] = json!(true);
            }
            refresh_fields(p)
        })
    }
    pub fn update_field_definition(&mut self, uid: i64, patch: &Value) -> Result<()> {
        Self::validate_tag_patch(patch, &["allowedRefTags"])?;
        self.edit_document(|p| {
            let patch = patch
                .as_object()
                .ok_or_else(|| invalid("field patch must be an object"))?;
            if patch
                .keys()
                .any(|k| ["uid", "type", "__type", "isArray"].contains(&k.as_str()))
            {
                return Err(invalid("field type requires explicit conversion"));
            }
            if patch
                .get("identifier")
                .is_some_and(|v| !v.as_str().is_some_and(valid_identifier))
            {
                return Err(invalid("invalid field identifier"));
            }
            if let Some(name) = patch.get("identifier").and_then(Value::as_str) {
                let owners = p.json["defs"]["entities"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default();
                let fields = owners
                    .iter()
                    .find(|e| {
                        e["fieldDefs"]
                            .as_array()
                            .is_some_and(|fs| fs.iter().any(|f| f["uid"] == uid))
                    })
                    .map(|e| e["fieldDefs"].clone())
                    .unwrap_or_else(|| p.json["defs"]["levelFields"].clone());
                if fields.as_array().is_some_and(|fs| {
                    fs.iter()
                        .any(|f| f["uid"] != uid && f["identifier"] == name)
                }) {
                    return Err(invalid("field identifier already exists"));
                }
            }
            // Validate the effective default against the new mode, including when
            // changing both in one edit. Leave existing instance values for diagnostics.
            if patch.contains_key("defaultOverride") || patch.contains_key("levelEditor") {
                let mut next = field_def(p, uid)?;
                let checked_before = next["levelEditor"]["identifierOnly"] == true;
                if let Some(meta) = patch.get("levelEditor") {
                    next["levelEditor"] = meta.clone();
                }
                let enabling = !checked_before
                    && base(&next) == "String"
                    && next["levelEditor"]["identifierOnly"] == true;
                if let Some(default) = patch
                    .get("defaultOverride")
                    .or_else(|| enabling.then_some(&next["defaultOverride"]))
                    .filter(|v| !v.is_null())
                {
                    p.check_field_input(&next, &wrapper_value(default, 1))?;
                }
            }
            if let Some(pattern) = patch.get("regex").and_then(Value::as_str) {
                compile_regex(pattern)?;
            }
            let d = field_def_mut(p, uid).ok_or_else(|| invalid("field definition not found"))?;
            for (k, v) in patch {
                d[k] = v.clone();
            }
            if d["min"]
                .as_f64()
                .zip(d["max"].as_f64())
                .is_some_and(|(a, b)| a > b)
            {
                let old_min = d["min"].clone();
                d["min"] = d["max"].clone();
                d["max"] = old_min;
            }
            if ["Int", "Float"].contains(&base(d)) && !d["defaultOverride"].is_null() {
                let raw = wrapper_value(&d["defaultOverride"], 1);
                let normalized = normalize_input(d, raw, false)?;
                d["defaultOverride"] = wrapper(d, &normalized, 1)?;
            }
            refresh_fields(p)
        })
    }
    pub fn remove_field_definition(&mut self, uid: i64) -> Result<()> {
        self.edit_document(|p| {
            field_def(p, uid)?;
            if let Some(defs) = p.json["defs"]["levelFields"].as_array_mut() {
                defs.retain(|d| d["uid"] != uid);
            }
            if let Some(es) = p.json["defs"]["entities"].as_array_mut() {
                for e in es {
                    if let Some(fs) = e["fieldDefs"].as_array_mut() {
                        fs.retain(|d| d["uid"] != uid);
                    }
                }
            }
            for key in p.level_keys() {
                let l = p
                    .level_summary_mut(key)
                    .ok_or_else(|| invalid("level not loaded"))?;
                if let Some(fs) = l["fieldInstances"].as_array_mut() {
                    fs.retain(|f| f["defUid"] != uid);
                }
                if let Some(ls) = l["layerInstances"].as_array_mut() {
                    for l in ls {
                        if let Some(es) = l["entityInstances"].as_array_mut() {
                            for e in es {
                                if let Some(fs) = e["fieldInstances"].as_array_mut() {
                                    fs.retain(|f| f["defUid"] != uid);
                                }
                            }
                        }
                    }
                }
            }
            let mut affects_tiles = false;
            if let Some(layers) = p.json["defs"]["layers"].as_array_mut() {
                for layer in layers {
                    if layer["biomeFieldUid"] == uid {
                        affects_tiles = true;
                        layer["biomeFieldUid"] = Value::Null;
                        if let Some(groups) = layer["autoRuleGroups"].as_array_mut() {
                            for group in groups {
                                group["requiredBiomeValues"] = json!([]);
                                group["biomeRequirementMode"] = json!(0);
                            }
                        }
                    }
                }
            }
            if affects_tiles {
                p.refresh_auto_and_derived()
            } else {
                refresh_fields(p)
            }
        })
    }
    /// Conversions available in original FieldTypeConverter; `round` chooses rounding over truncation.
    pub fn convert_field_type(
        &mut self,
        uid: i64,
        kind: &str,
        is_array: bool,
        round: bool,
    ) -> Result<()> {
        self.edit_document(|p| {
            let old = field_def(p, uid)?;
            let from = base(&old);
            if array(&old) && !is_array {
                return Err(invalid("array to scalar would discard values"));
            }
            if from != kind
                && !matches!(
                    (from, kind),
                    ("String", "Multilines")
                        | ("Multilines", "String")
                        | ("FilePath", "String")
                        | ("String", "FilePath")
                        | ("Int", "Float")
                        | ("Bool", "Int")
                        | ("Float", "Int")
                )
            {
                return Err(Error::Unsupported(format!(
                    "field conversion {from} to {kind}"
                )));
            }
            let (public, internal) = type_data(p, kind, is_array)?;
            let d = field_def_mut(p, uid).expect("validated field");
            d["__type"] = json!(public);
            d["type"] = internal;
            d["isArray"] = json!(is_array);
            // Keep existing Point and Tile coordinate strings when only the
            // array flag changes. Other types still require wrapper validation.
            if from == kind && matches!(kind, "Point" | "Tile") {
                return refresh_fields(p);
            }
            let new = d.clone();
            let convert = |w: &Value, depth| -> Result<Value> {
                if w.is_null() {
                    return Ok(Value::Null);
                }
                let raw = wrapper_value(w, depth);
                let raw = match (from, kind) {
                    ("Bool", "Int") => json!(i64::from(raw.as_bool().unwrap_or(false))),
                    ("Float", "Int") => {
                        let n = raw.as_f64().ok_or_else(|| invalid("invalid Float value"))?;
                        json!(if round {
                            (n + 0.5).floor() as i64
                        } else {
                            n as i64
                        })
                    }
                    ("Multilines", "String") => {
                        json!(raw.as_str().unwrap_or("").replace('\n', " "))
                    }
                    _ => raw,
                };
                wrapper(&new, &raw, depth)
            };
            let default = convert(&old["defaultOverride"], 1)?;
            field_def_mut(p, uid).expect("validated field")["defaultOverride"] = default;
            for key in p.level_keys() {
                let l = p
                    .level_summary_mut(key)
                    .ok_or_else(|| invalid("level not loaded"))?;
                let mut err = None;
                visit_fields_mut(l, |f| {
                    if f["defUid"] == uid
                        && let Some(vs) = f["realEditorValues"].as_array_mut()
                    {
                        for v in vs {
                            match convert(v, 2) {
                                Ok(new) => *v = new,
                                Err(e) => err = Some(e),
                            }
                        }
                    }
                });
                if let Some(e) = err {
                    return Err(e);
                }
            }
            refresh_fields(p)
        })
    }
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
            let kind = format!("LocalEnum.{name}");
            let style = FieldEnums::from_project(p).identifier_style.to_owned();
            let mut uids = Vec::new();
            let mut preserved_defaults = Vec::new();
            for mut field in field_defs(p) {
                let Some(uid) = field["uid"].as_i64() else {
                    continue;
                };
                let field_kind = base(&field);
                let affected = field_kind == kind;
                let default = &field["defaultOverride"];
                if !update_defaults && field_kind.contains("Enum.") && !default.is_null() {
                    preserved_defaults.push((uid, std::mem::take(&mut field["defaultOverride"])));
                } else if update_defaults
                    && affected
                    && local_enum_matches(&wrapper_value(default, 1), old, &style)
                {
                    field_def_mut(p, uid).expect("found field")["defaultOverride"]["params"][0] =
                        json!(escape(new));
                }
                if affected {
                    uids.push(uid);
                }
            }
            for key in p.level_keys() {
                let l = p
                    .level_summary_mut(key)
                    .ok_or_else(|| invalid("level missing"))?;
                visit_fields_mut(l, |f| {
                    if uids.iter().any(|uid| f["defUid"] == *uid)
                        && let Some(vs) = f["realEditorValues"].as_array_mut()
                    {
                        for v in vs {
                            if local_enum_matches(&wrapper_value(v, 2), old, &style) {
                                v["params"][0] = json!(escape(&escape(new)));
                            }
                        }
                    }
                });
            }
            update_enum_uses(p, uid, &uids, old, Some(new))?;
            // The panel leaves the invalid default in the definition until the next tidy.
            // Derived instance values already reflect its absence.
            for (uid, default) in preserved_defaults {
                field_def_mut(p, uid).expect("found field")["defaultOverride"] = default;
            }
            Ok(())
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
        self.edit_document(|p| {
            let e = p.json["defs"]["enums"]
                .as_array_mut()
                .and_then(|es| es.iter_mut().find(|e| e["uid"] == uid))
                .ok_or_else(|| invalid("enum definition missing"))?;
            let name = e["identifier"].as_str().unwrap_or("").to_owned();
            let vs = e["values"]
                .as_array_mut()
                .ok_or_else(|| invalid("enum values missing"))?;
            let before = vs.len();
            vs.retain(|v| v["id"] != value);
            if before == vs.len() {
                return Err(invalid("enum value missing"));
            }
            let style = FieldEnums::from_project(p).identifier_style.to_owned();
            let uids: Vec<_> = field_defs(p)
                .into_iter()
                .filter(|d| base(d) == format!("LocalEnum.{name}"))
                .filter_map(|d| d["uid"].as_i64())
                .collect();
            for uid in &uids {
                let d = field_def_mut(p, *uid).expect("found field");
                if local_enum_matches(&wrapper_value(&d["defaultOverride"], 1), value, &style) {
                    d["defaultOverride"] = Value::Null;
                }
            }
            for key in p.level_keys() {
                let l = p
                    .level_summary_mut(key)
                    .ok_or_else(|| invalid("level missing"))?;
                visit_fields_mut(l, |f| {
                    if uids.iter().any(|uid| f["defUid"] == *uid)
                        && let Some(vs) = f["realEditorValues"].as_array_mut()
                    {
                        for v in vs {
                            if local_enum_matches(&wrapper_value(v, 2), value, &style) {
                                *v = Value::Null;
                            }
                        }
                    }
                });
            }
            update_enum_uses(p, uid, &uids, value, None)
        })
    }
}
impl Project {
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
        let defs = field_defs(self);
        for d in defs {
            if base(&d) == old_type {
                let uid = d["uid"]
                    .as_i64()
                    .ok_or_else(|| invalid("field UID missing"))?;
                field_def_mut(self, uid).expect("found field")["__type"] = json!(if array(&d) {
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
                let removed: Vec<_> = p
                    .definition("enums", uid)
                    .ok_or_else(|| invalid("enum definition missing"))?["values"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|old| {
                        old["id"]
                            .as_str()
                            .filter(|id| !values.iter().any(|new| new["id"] == *id))
                            .map(str::to_owned)
                    })
                    .collect();
                for value in removed {
                    p.remove_enum_value(uid, &value)?;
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
fn validate_refs(
    p: &Project,
    key: LevelKey,
    source: Option<&str>,
    d: &Value,
    values: &[Value],
) -> Result<()> {
    validate_refs_with(p, key, source, d, values, |iid| {
        p.entity_by_iid(iid)
            .map(|found| (found.level, found.entity))
    })
}

fn validate_refs_with<'a>(
    p: &Project,
    key: LevelKey,
    source: Option<&str>,
    d: &Value,
    values: &[Value],
    mut lookup: impl FnMut(&str) -> Option<(LevelKey, &'a Value)>,
) -> Result<()> {
    let source_def = source
        .and_then(&mut lookup)
        .map(|(_, entity)| &entity["defUid"]);
    for v in values {
        if v.is_null() {
            continue;
        }
        let id = v
            .as_str()
            .or_else(|| v["entityIid"].as_str())
            .ok_or_else(|| invalid("EntityRef requires an IID"))?;
        let (target_level, target) =
            lookup(id).ok_or_else(|| invalid("referenced entity does not exist"))?;
        if d["allowOutOfLevelRef"] == false && target_level != key {
            return Err(invalid("field disallows references outside this level"));
        }
        let target_def = p
            .definition("entities", target["defUid"].as_i64().unwrap_or(-1))
            .ok_or_else(|| invalid("referenced entity definition missing"))?;
        match d["allowedRefs"].as_str().unwrap_or("Any") {
            "OnlySame" => {
                if source_def.is_some_and(|s| *s != target["defUid"]) {
                    return Err(invalid("field only allows entities of the same type"));
                }
            }
            "OnlySpecificEntity" => {
                if target["defUid"] != d["allowedRefsEntityUid"] {
                    return Err(invalid("referenced entity type is not allowed"));
                }
            }
            "OnlyTags"
                if !d["allowedRefTags"].as_array().is_some_and(|tags| {
                    tags.iter().any(|tag| {
                        target_def["tags"]
                            .as_array()
                            .is_some_and(|ts| ts.contains(tag))
                    })
                }) =>
            {
                return Err(invalid("referenced entity tags are not allowed"));
            }
            _ => {}
        }
    }
    Ok(())
}
fn wrapper_ids(f: &Value) -> Vec<String> {
    f["realEditorValues"]
        .as_array()
        .map(|vs| {
            vs.iter()
                .filter_map(|v| wrapper_value(v, 2).as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}
fn symmetry(
    p: &mut Project,
    source: &str,
    d: &Value,
    old_ids: BTreeSet<String>,
    new_ids: BTreeSet<String>,
    edited: &mut Vec<LevelKey>,
) -> Result<()> {
    let uid = d["uid"]
        .as_i64()
        .ok_or_else(|| invalid("field UID missing"))?;
    let mut touched = BTreeSet::new();
    for target in old_ids.symmetric_difference(&new_ids) {
        let Some(found) = p.entity_by_iid(target) else {
            continue;
        };
        let key = found.level;
        let fields = fields_at_mut(p, key, Some(target))?;
        let Some(f) = fields.iter_mut().find(|f| f["defUid"] == uid) else {
            continue;
        };
        let values = f["realEditorValues"]
            .as_array_mut()
            .ok_or_else(|| invalid("target editor values missing"))?;
        let contains = values.iter().any(|v| wrapper_value(v, 2) == source);
        edited.push(key);
        touched.insert(target.clone());
        if new_ids.contains(target) {
            if !contains {
                let w = wrapper(d, &json!(source), 2)?;
                if array(d) {
                    values.push(w);
                } else {
                    *values = vec![w];
                }
            }
        } else if contains {
            if array(d) {
                values.retain(|v| wrapper_value(v, 2) != source);
            } else {
                values.clear();
            }
        }
    }
    tidy_symmetric_refs(p, uid, &touched, edited)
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
        let fields: Vec<_> = field_defs(self)
            .into_iter()
            .filter(|d| base(d) == public)
            .filter_map(|d| d["uid"].as_i64())
            .collect();
        for uid in fields {
            self.remove_field_definition(uid)?;
        }
        Ok(())
    }
}
fn compile_regex(pattern: &str) -> Result<regress::Regex> {
    let (body, flags) = pattern
        .strip_prefix('/')
        .and_then(|s| s.rsplit_once('/'))
        .ok_or_else(|| invalid("regex must use /pattern/flags"))?;
    if flags.chars().any(|c| !"dgimsuvy".contains(c)) {
        return Err(invalid("unsupported regex flag"));
    }
    regress::Regex::with_flags(body, flags)
        .map_err(|e| invalid(&format!("invalid field regex: {e}")))
}
fn apply_regex(pattern: &str, text: &str) -> Result<String> {
    let regex = compile_regex(pattern)?;
    let units: Vec<u16> = text.encode_utf16().collect();
    let mut remaining = units.as_slice();
    let mut output = vec![];
    let sticky = pattern
        .rsplit_once('/')
        .is_some_and(|(_, flags)| flags.contains('y'));
    while let Some(found) = regex.find_from_utf16(remaining, 0).next() {
        if sticky && found.range.start != 0 {
            break;
        }
        output.extend_from_slice(&remaining[found.range.clone()]);
        if found.range.end == 0 {
            break;
        }
        remaining = &remaining[found.range.end..];
        if remaining.is_empty() {
            break;
        }
    }
    String::from_utf16(&output).map_err(|_| invalid("regex produced an unpaired UTF-16 surrogate"))
}
fn normalize_input(d: &Value, mut value: Value, parse: bool) -> Result<Value> {
    if value.is_null() {
        return Ok(value);
    }
    match base(d) {
        "Int" | "Float" => {
            let mut n = value
                .as_f64()
                .ok_or_else(|| invalid("numeric field requires a number"))?;
            if let Some(min) = d["min"].as_f64() {
                n = n.max(if base(d) == "Int" {
                    (min + 0.5).floor()
                } else {
                    min
                });
            }
            if let Some(max) = d["max"].as_f64() {
                n = n.min(if base(d) == "Int" {
                    (max + 0.5).floor()
                } else {
                    max
                });
            }
            if base(d) == "Int" {
                if value.as_i64().is_none() {
                    return Err(invalid("Int field requires an integer"));
                }
                value = json!(n as i64);
            } else {
                value = json!(n);
            }
        }
        "String" | "FilePath" => {
            let raw = value
                .as_str()
                .ok_or_else(|| invalid("String field requires text"))?
                .trim();
            if raw.is_empty() {
                return Ok(Value::Null);
            }
            let mut raw = raw.to_owned();
            if d["levelEditor"]["identifierOnly"] == true && base(d) == "String" {
                crate::check_identifier(&raw)?;
            } else if parse
                && base(d) == "String"
                && let Some(pattern) = d["regex"].as_str()
            {
                raw = apply_regex(pattern, &raw)?;
            }
            value = json!(raw);
        }
        "Multilines" if value.as_str() == Some("") => {
            value = Value::Null;
        }
        _ => {}
    }
    Ok(value)
}
pub(crate) fn offset_point_fields(
    layer: &mut Value,
    dx: i64,
    dy: i64,
    width: i64,
    height: i64,
) -> Result<()> {
    if let Some(es) = layer["entityInstances"].as_array_mut() {
        for e in es {
            if let Some(fs) = e["fieldInstances"].as_array_mut() {
                for f in fs {
                    let kind = f["__type"].as_str().unwrap_or("");
                    if kind != "Point" && kind != "Array<Point>" {
                        continue;
                    }
                    let is_array = kind.starts_with("Array<");
                    let mut out = vec![];
                    let mut wrappers = vec![];
                    for mut v in f["realEditorValues"]
                        .as_array()
                        .cloned()
                        .unwrap_or_default()
                    {
                        if v.is_null() {
                            if is_array {
                                out.push(Value::Null);
                                wrappers.push(v);
                            }
                            continue;
                        }
                        let raw = wrapper_value(&v, 2);
                        let coords: Vec<_> = raw
                            .as_str()
                            .ok_or_else(|| invalid("invalid Point wrapper"))?
                            .split(',')
                            .map(str::parse::<i64>)
                            .collect::<std::result::Result<_, _>>()
                            .map_err(|_| invalid("invalid Point coordinates"))?;
                        if coords.len() != 2 {
                            return Err(invalid("invalid Point coordinates"));
                        }
                        let x = coords[0] + dx;
                        let y = coords[1] + dy;
                        if x >= 0 && y >= 0 && x < width && y < height {
                            out.push(json!({"cx":x,"cy":y}));
                            if dx != 0 || dy != 0 {
                                v["params"][0] = json!(format!("{x},{y}"));
                            }
                            wrappers.push(v);
                        }
                    }
                    f["__value"] = if is_array {
                        json!(out)
                    } else {
                        out.into_iter().next().unwrap_or(Value::Null)
                    };
                    f["realEditorValues"] = json!(wrappers);
                }
            }
        }
    }
    Ok(())
}
impl Project {
    pub fn reorder_field_definition(&mut self, uid: i64, index: usize) -> Result<()> {
        self.edit_document(|p| {
            field_def(p, uid)?;
            let owner = p.json["defs"]["entities"].as_array().and_then(|es| {
                es.iter().position(|e| {
                    e["fieldDefs"]
                        .as_array()
                        .is_some_and(|fs| fs.iter().any(|f| f["uid"] == uid))
                })
            });
            let fields = if let Some(i) = owner {
                p.json["defs"]["entities"][i]["fieldDefs"].as_array_mut()
            } else {
                p.json["defs"]["levelFields"].as_array_mut()
            }
            .ok_or_else(|| invalid("field definitions missing"))?;
            if index >= fields.len() {
                return Err(invalid("field index outside definition list"));
            }
            let from = fields
                .iter()
                .position(|f| f["uid"] == uid)
                .expect("found field");
            let field = fields.remove(from);
            fields.insert(index, field);
            p.refresh_derived_data()
        })
    }
}
fn update_enum_uses(
    p: &mut Project,
    enum_uid: i64,
    fields: &[i64],
    old: &str,
    new: Option<&str>,
) -> Result<()> {
    let mut affects_tiles = false;
    if let Some(layers) = p.json["defs"]["layers"].as_array_mut() {
        for layer in layers {
            if !fields.iter().any(|uid| layer["biomeFieldUid"] == *uid) {
                continue;
            }
            affects_tiles = true;
            if let Some(groups) = layer["autoRuleGroups"].as_array_mut() {
                for group in groups {
                    if let Some(values) = group["requiredBiomeValues"].as_array_mut() {
                        for v in values.iter_mut() {
                            if *v == old {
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
                        if tag["enumValueId"] == old {
                            tag["enumValueId"] = json!(new);
                        }
                    }
                } else {
                    tags.retain(|tag| tag["enumValueId"] != old);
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
fn tidy_symmetric_refs(
    p: &mut Project,
    uid: i64,
    touched: &BTreeSet<String>,
    edited: &mut Vec<LevelKey>,
) -> Result<()> {
    if touched.is_empty() {
        return Ok(());
    }
    let mut links = BTreeMap::new();
    let mut affected = touched.clone();
    let mut candidates = Vec::new();
    for key in p.level_keys() {
        let mut check_level = false;
        let level = p
            .level_summary(key)
            .ok_or_else(|| invalid("level not loaded"))?;
        for layer in level["layerInstances"].as_array().into_iter().flatten() {
            for entity in layer["entityInstances"].as_array().into_iter().flatten() {
                let Some(iid) = entity["iid"].as_str() else {
                    continue;
                };
                check_level |= touched.contains(iid);
                for field in entity["fieldInstances"].as_array().into_iter().flatten() {
                    if matches!(
                        field["__type"].as_str(),
                        Some("EntityRef" | "Array<EntityRef>")
                    ) {
                        let targets = wrapper_ids(field);
                        // The source tidies changed targets and their incoming referers.
                        if targets.iter().any(|target| touched.contains(target)) {
                            affected.insert(iid.to_owned());
                            check_level = true;
                        }
                        if field["defUid"] == uid {
                            links.insert(iid.to_owned(), targets);
                        }
                    }
                }
            }
        }
        if check_level {
            candidates.push(key);
        }
    }
    for key in candidates {
        let level = p
            .level_summary_mut(key)
            .ok_or_else(|| invalid("level not loaded"))?;
        for layer in level["layerInstances"].as_array_mut().into_iter().flatten() {
            for entity in layer["entityInstances"]
                .as_array_mut()
                .into_iter()
                .flatten()
            {
                let Some(iid) = entity["iid"]
                    .as_str()
                    .filter(|iid| affected.contains(*iid))
                    .map(str::to_owned)
                else {
                    continue;
                };
                for field in entity["fieldInstances"]
                    .as_array_mut()
                    .into_iter()
                    .flatten()
                {
                    if field["defUid"] != uid {
                        continue;
                    }
                    if let Some(values) = field["realEditorValues"].as_array_mut() {
                        let before = values.len();
                        values.retain(|v| {
                            let raw = wrapper_value(v, 2);
                            raw.as_str().is_none_or(|target| {
                                links.get(target).is_some_and(|refs| refs.contains(&iid))
                            })
                        });
                        // Replacing B's link can also unlink its previous partner C.
                        if values.len() != before {
                            edited.push(key);
                        }
                    }
                }
            }
        }
    }
    Ok(())
}
