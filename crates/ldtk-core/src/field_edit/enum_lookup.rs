//! Scalar and bulk lookup follow the same LDtk enum precedence and spelling rules.
use super::base;
use crate::Project;
use serde_json::Value;
use std::{cell::OnceCell, collections::HashMap};

#[derive(Clone, Copy)]
pub(super) struct FieldEnums<'a> {
    groups: [&'a Value; 2],
    pub(super) identifier_style: &'a str,
}

impl<'a> FieldEnums<'a> {
    pub(super) fn from_project(p: &'a Project) -> Self {
        Self::from_defs(
            &p.json["defs"],
            p.json["identifierStyle"].as_str().unwrap_or("Capitalize"),
        )
    }

    fn from_defs(defs: &'a Value, identifier_style: &'a str) -> Self {
        Self {
            groups: [&defs["enums"], &defs["externalEnums"]],
            identifier_style,
        }
    }

    fn definitions(self) -> impl Iterator<Item = &'a Value> {
        self.groups
            .into_iter()
            .filter_map(Value::as_array)
            .flatten()
    }

    fn resolve_field(self, d: &Value, value: &Value) -> Option<(&'a Value, &'a Value)> {
        let value = value.as_str()?;
        let definition = self.definition(&d["type"], base(d))?;
        Some((definition, self.item(definition, value)?))
    }

    fn definition(self, ty: &Value, kind: &str) -> Option<&'a Value> {
        match EnumKey::parse(ty, kind)? {
            EnumKey::Uid(uid) => self.definitions().find(|e| e["uid"] == uid),
            EnumKey::Name(name) => self.definitions().find(|e| e["identifier"] == name),
        }
    }

    fn item(self, definition: &'a Value, value: &str) -> Option<&'a Value> {
        let values = definition["values"].as_array()?;
        self.find_item(definition, value, |id| {
            values.iter().find(|v| v["id"] == id)
        })
    }

    fn find_item(
        self,
        definition: &Value,
        value: &str,
        find: impl Fn(&str) -> Option<&'a Value>,
    ) -> Option<&'a Value> {
        if let Some(item) = find(value) {
            return Some(item);
        }
        if definition["externalRelPath"].is_string() {
            return None;
        }
        let normalized = crate::naming::cleanup(value, self.identifier_style);
        if normalized == value {
            return None;
        }
        find(&normalized)
    }
}

#[derive(PartialEq, Eq, Hash)]
enum EnumKey<'a> {
    Uid(i64),
    Name(&'a str),
}

impl<'a> EnumKey<'a> {
    fn parse(ty: &Value, kind: &'a str) -> Option<Self> {
        let uid = if ty["id"] == "F_Enum" {
            ty["params"][0].as_i64()
        } else {
            ty.as_str()
                .and_then(|s| s.strip_prefix("F_Enum("))
                .and_then(|s| s.strip_suffix(')'))
                .and_then(|s| s.parse::<i64>().ok())
        };
        if let Some(uid) = uid {
            return Some(Self::Uid(uid));
        }
        kind.strip_prefix("LocalEnum.")
            .or_else(|| kind.strip_prefix("ExternEnum."))
            .map(Self::Name)
    }
}

// First definitions and values win, just like a linear scan in document order.
struct EnumIndex<'a> {
    keys: HashMap<EnumKey<'a>, usize>,
    entries: Vec<EnumEntry<'a>>,
}

struct EnumEntry<'a> {
    definition: &'a Value,
    items: OnceCell<HashMap<&'a str, &'a Value>>,
}

impl<'a> EnumEntry<'a> {
    fn by_id(&self, id: &str) -> Option<&'a Value> {
        let values = self.definition["values"].as_array()?;
        if values.len() <= 8 {
            return values.iter().find(|v| v["id"] == id);
        }
        let items = self.items.get_or_init(|| {
            let mut items = HashMap::with_capacity(values.len());
            for value in values {
                if let Some(id) = value["id"].as_str() {
                    items.entry(id).or_insert(value);
                }
            }
            items
        });
        items.get(id).copied()
    }
}

impl<'a> EnumIndex<'a> {
    fn new(enums: FieldEnums<'a>) -> Self {
        let mut keys = HashMap::new();
        let mut entries = Vec::new();
        for definition in enums.definitions() {
            if let Some(uid) = definition["uid"].as_i64() {
                keys.entry(EnumKey::Uid(uid)).or_insert(entries.len());
            }
            if let Some(name) = definition["identifier"].as_str() {
                keys.entry(EnumKey::Name(name)).or_insert(entries.len());
            }
            entries.push(EnumEntry {
                definition,
                items: OnceCell::new(),
            });
        }
        Self { keys, entries }
    }
}

/// Borrowed resolver for a single search, render or field refresh. Only enums
/// actually used by that operation have their values indexed.
pub struct FieldEnumLookup<'a> {
    enums: FieldEnums<'a>,
    index: OnceCell<EnumIndex<'a>>,
}

impl<'a> FieldEnumLookup<'a> {
    pub fn new(project: &'a Project) -> Self {
        Self::from_enums(FieldEnums::from_project(project))
    }

    pub(crate) fn from_defs(defs: &'a Value, identifier_style: &'a str) -> Self {
        Self::from_enums(FieldEnums::from_defs(defs, identifier_style))
    }

    fn from_enums(enums: FieldEnums<'a>) -> Self {
        Self {
            enums,
            index: OnceCell::new(),
        }
    }

    fn entry(&self, key: EnumKey<'_>) -> Option<&EnumEntry<'a>> {
        let index = self.index.get_or_init(|| EnumIndex::new(self.enums));
        Some(&index.entries[*index.keys.get(&key)?])
    }

    pub fn resolve(&self, field: &Value, value: &Value) -> Option<(&'a Value, &'a Value)> {
        let raw = value.as_str()?;
        let entry = self.entry(EnumKey::parse(&field["type"], base(field))?)?;
        let item = self
            .enums
            .find_item(entry.definition, raw, |id| entry.by_id(id))?;
        Some((entry.definition, item))
    }

    // Cached entity colors follow the instance type name and canonicalize
    // local values first. A picker must instead prefer the exact stored ID.
    pub(crate) fn entity_color(&self, name: &str, value: &Value) -> Option<&'a Value> {
        let entry = self.entry(EnumKey::Name(name))?;
        let item = match value.as_str() {
            Some(raw) if entry.definition["externalRelPath"].is_string() => entry.by_id(raw)?,
            Some(raw) => entry.by_id(&crate::naming::cleanup(raw, self.enums.identifier_style))?,
            None => entry.definition["values"]
                .as_array()?
                .iter()
                .find(|item| item["id"] == *value)?,
        };
        item.get("color").filter(|color| !color.is_null())
    }
}

pub(super) trait EnumValues<'a> {
    fn field_value(&self, field: &Value, value: &Value) -> Option<&'a Value>;
}

impl<'a> EnumValues<'a> for FieldEnums<'a> {
    fn field_value(&self, field: &Value, value: &Value) -> Option<&'a Value> {
        self.resolve_field(field, value).map(|(_, item)| item)
    }
}

impl<'a> EnumValues<'a> for FieldEnumLookup<'a> {
    fn field_value(&self, field: &Value, value: &Value) -> Option<&'a Value> {
        self.resolve(field, value).map(|(_, item)| item)
    }
}

impl Project {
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn indexed_lookup_keeps_scalar_identity_and_only_indexes_used_members() {
        let mut project = Project::new();
        let defs = &mut project.json["defs"];
        defs["enums"] = json!([
            {"uid":1, "identifier":"Local", "values":[
                {"id":"Heavy_sword"},{"id":"Same","color":1},{"id":"Same","color":2},
                {"id":"Raw_value"},{"id":"Raw value"},{},{},{},{},{}
            ]},
            {"uid":1, "identifier":"Other", "values":[{"id":"Other"}]},
            {"uid":2, "identifier":"Local", "values":[{"id":"Unused"}]}
        ]);
        defs["externalEnums"] = json!([
            {"uid":7,"identifier":"File","externalRelPath":"file.hx",
             "values":[{"id":"Heavy_sword"},{},{},{},{},{},{},{},{}]}
        ]);
        let lookup = FieldEnumLookup::new(&project);
        assert!(
            lookup
                .resolve(&json!({"__type":"String"}), &json!("test"))
                .is_none()
        );
        assert!(lookup.index.get().is_none());
        for field in [
            json!({"type":"F_Enum(1)","__type":"ExternEnum.File"}),
            json!({"type":{"id":"F_Enum","params":[7]},"__type":"LocalEnum.Local"}),
            json!({"__type":"Array<LocalEnum.Local>"}),
            json!({"__type":"ExternEnum.File"}),
            json!({"__type":"LocalEnum.Other"}),
            json!({"type":"F_Enum(99)","__type":"LocalEnum.Local"}),
        ] {
            for value in [
                "Heavy sword",
                "Heavy_sword",
                "Raw value",
                "Same",
                "Other",
                "Unused",
                "",
            ] {
                let value = json!(value);
                let expected = project.resolve_field_enum(&field, &value);
                let actual = lookup.resolve(&field, &value);
                assert_eq!(actual, expected, "{field} / {value}");
            }
        }
        let entries = &lookup.index.get().unwrap().entries;
        assert!(entries[0].items.get().is_some());
        assert!(entries[2].items.get().is_none());
        assert!(entries[3].items.get().is_some());
    }
}
