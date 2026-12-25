//! Layer captions belong to the definition. Instances and exports keep their identifiers.
use ldtk_core::{Error, Project, Result};
use serde_json::Value;

pub(super) fn display_name(def: &Value) -> Option<&str> {
    def["levelEditor"]["displayName"]
        .as_str()
        .map(str::trim)
        .filter(|name| !name.is_empty())
}

pub(super) fn label<'a>(def: &'a Value, fallback: &'a str) -> &'a str {
    display_name(def)
        .or_else(|| def["identifier"].as_str())
        .unwrap_or(fallback)
}

// Keep destinations unambiguous even when two layers have the same display name.
pub(super) fn choice<'a>(def: &'a Value, fallback: &'a str) -> std::borrow::Cow<'a, str> {
    let id = def["identifier"].as_str().unwrap_or(fallback);
    match display_name(def) {
        Some(name) if name != id => format!("{name} ({id})").into(),
        _ => id.into(),
    }
}

pub(super) fn instance<'a>(project: &'a Project, layer: &'a Value) -> &'a str {
    let identifier = layer["__identifier"].as_str().unwrap_or_default();
    layer["layerDefUid"]
        .as_i64()
        .and_then(|uid| project.layer_def(uid))
        .map_or(identifier, |def| label(def, identifier))
}

pub(super) fn tooltip(label: &str, identifier: &str, doc: &str, elided: bool) -> String {
    if label != identifier {
        let mut hint = format!("{label}\n{identifier}");
        if !doc.is_empty() && doc != label && doc != identifier {
            hint.push('\n');
            hint.push_str(doc);
        }
        hint
    } else if !elided {
        doc.to_owned()
    } else if doc.is_empty() || doc == label {
        label.to_owned()
    } else {
        format!("{label}\n{doc}")
    }
}

// A caption edit must not run the layer conversion or auto-tiling paths.
pub(super) fn set_display_name(project: &mut Project, uid: i64, name: &str) -> Result<()> {
    let def = project.json["defs"]["layers"]
        .as_array_mut()
        .and_then(|defs| defs.iter_mut().find(|def| def["uid"] == uid))
        .ok_or_else(|| Error::Invalid("Layer definition not found".into()))?;
    if def.get("levelEditor").is_some_and(|meta| !meta.is_object()) {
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn captions_round_trip_without_touching_external_levels_or_other_metadata() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Map.ldtk");
        let mut project = Project::new();
        let uid = project.add_layer("Details", "Tiles", 16).unwrap();
        project
            .update_layer_properties(uid, &json!({"levelEditor":{"extra":true}}))
            .unwrap();
        project.set_external_levels(true).unwrap();
        project.save(&path).unwrap();
        let level = dir.path().join(
            project.json["levels"][0]["externalRelPath"]
                .as_str()
                .unwrap(),
        );
        let original = std::fs::read(&level).unwrap();
        set_display_name(&mut project, uid, "装饰 · Grass").unwrap();
        project.save(&path).unwrap();
        let mut loaded = Project::load(&path).unwrap();
        let def = loaded.layer_def(uid).unwrap();
        assert_eq!(label(def, ""), "装饰 · Grass");
        assert_eq!(choice(def, ""), "装饰 · Grass (Details)");
        assert_eq!(def["identifier"], "Details");
        assert_eq!(std::fs::read(&level).unwrap(), original);
        set_display_name(&mut loaded, uid, "").unwrap();
        let def = loaded.layer_def(uid).unwrap();
        assert_eq!(label(def, ""), "Details");
        assert_eq!(def["levelEditor"], json!({"extra":true}));
    }
}
