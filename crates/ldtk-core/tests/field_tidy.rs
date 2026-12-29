use ldtk_core::Project;
use serde_json::{Value, json};

#[test]
fn refresh_normalizes_scalar_storage_without_losing_wrapper_metadata() {
    let mut project = Project::new();
    project
        .add_field_definition(None, "Count", "Int", false)
        .unwrap();
    let wrapper = json!({"id":"V_Int","params":[7],"custom":{"key":1}});
    let field = &mut project.json["levels"][0]["fieldInstances"][0];
    field.as_object_mut().unwrap().remove("realEditorValues");
    field["realEditorValue"] = wrapper.clone();
    project.refresh_derived_data().unwrap();
    let field = &mut project.json["levels"][0]["fieldInstances"][0];
    assert_eq!(field["realEditorValues"], json!([wrapper]));
    assert_eq!(field["__value"], 7);
    field["realEditorValues"] = json!([wrapper,{"id":"V_Int","params":[8]}]);
    project.refresh_derived_data().unwrap();
    let field = &project.json["levels"][0]["fieldInstances"][0];
    assert_eq!(field["realEditorValues"], json!([wrapper]));
    assert_eq!(field["__value"], 7);
}

#[test]
fn failed_reference_conversion_preserves_original_field() {
    let mut project = Project::new();
    project
        .add_field_definition(None, "Targets", "EntityRef", true)
        .unwrap();
    let field = &mut project.json["levels"][0]["fieldInstances"][0];
    field["realEditorValues"] = json!([
        {"id":"V_String","params":["target"],"note":"retain"},
        {"id":"V_String","params":[42]}
    ]);
    let before = field.clone();
    assert!(project.refresh_derived_data().is_err());
    assert_eq!(project.json["levels"][0]["fieldInstances"][0], before);
}

#[test]
fn explicit_refresh_tidies_invalid_enum_wrappers_and_defaults_without_guessing_identifiers() {
    let mut p = Project::new();
    p.add_enum_definition("State", &["Idle", "Run"]).unwrap();
    let f = p
        .add_field_definition(None, "Mode", "LocalEnum.State", true)
        .unwrap();
    p.json["defs"]["levelFields"][0]["defaultOverride"] =
        json!({"id":"V_String","params":["LostDefault"]});
    p.json["defs"]["levelFields"][0]["extension"] = json!({"keep":true});
    let field = &mut p.json["levels"][0]["fieldInstances"][0];
    field["realEditorValues"] = json!([{"id":"V_String","params":["Idle"]},{"id":"V_String","params":["Lost"]},null,{"id":"V_String","params":["Run"]}]);
    field["__value"] = json!(["Idle", "Lost", null, "Run"]);
    field["extension"] = json!({"future":[1,2]});
    let raw = p.json.clone();
    let mut loaded = Project::from_json(raw.clone()).unwrap();
    assert_eq!(loaded.json, raw);
    loaded.refresh_derived_data().unwrap();
    assert_eq!(
        loaded.json["defs"]["levelFields"][0]["defaultOverride"],
        Value::Null
    );
    let field = &loaded.json["levels"][0]["fieldInstances"][0];
    assert_eq!(field["defUid"], f);
    assert_eq!(field["__value"], json!(["Idle", null, null, "Run"]));
    assert_eq!(field["realEditorValues"][1], Value::Null);
    assert_eq!(
        field["realEditorValues"][0],
        raw["levels"][0]["fieldInstances"][0]["realEditorValues"][0]
    );
    assert_eq!(field["extension"], json!({"future":[1,2]}));
    assert_eq!(
        loaded.json["defs"]["levelFields"][0]["extension"],
        json!({"keep":true})
    );
    loaded.json["defs"]["levelFields"][0]["defaultOverride"] =
        json!({"id":"V_String","params":["Run"]});
    loaded.refresh_derived_data().unwrap();
    assert_eq!(
        loaded.json["levels"][0]["fieldInstances"][0]["__value"],
        json!(["Idle", "Run", "Run", "Run"])
    );
}
#[test]
fn original_entities_fixture_legacy_spaced_value_stays_valid_through_source_lookup() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/original/Entities.ldtk");
    let mut p = Project::load(path).unwrap();
    let key = p.level_keys()[0];
    let find = |p: &Project| {
        p.level(key).unwrap()["layerInstances"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|l| l["entityInstances"].as_array().into_iter().flatten())
            .find(|e| e["__identifier"] == "Chest")
            .unwrap()["fieldInstances"][0]
            .clone()
    };
    let raw = find(&p);
    assert_eq!(raw["__value"], json!(["Sword", "Heavy sword", "Bow"]));
    p.migrate_to_current().unwrap();
    let fixed = find(&p);
    assert_eq!(fixed["__value"], json!(["Sword", "Heavy sword", "Bow"]));
    assert_eq!(fixed["realEditorValues"][1], raw["realEditorValues"][1]);
    assert_eq!(fixed["realEditorValues"][0], raw["realEditorValues"][0]);
    assert_eq!(fixed["realEditorValues"][2], raw["realEditorValues"][2]);

    p.rename_enum_value_from_editor(5, "Heavy_sword", "long_blade")
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("renamed.ldtk");
    p.save(&path).unwrap();
    let renamed = find(&Project::load(&path).unwrap());
    assert_eq!(renamed["__value"], json!(["Sword", "Long_blade", "Bow"]));
    let mut expected = fixed["realEditorValues"].clone();
    expected[1]["params"][0] = json!("Long_blade");
    assert_eq!(renamed["realEditorValues"], expected);
}

#[test]
fn local_enum_usage_and_rename_match_legacy_spellings_only_for_the_selected_enum() {
    let mut p = Project::new();
    let key = p.level_keys()[0];
    let items = p.add_enum_definition("Items", &["Heavy_sword"]).unwrap();
    let other_enum = p.add_enum_definition("Other", &["Heavy_sword"]).unwrap();
    let item = p
        .add_field_definition(None, "Item", "LocalEnum.Items", false)
        .unwrap();
    let other = p
        .add_field_definition(None, "Other", "LocalEnum.Other", false)
        .unwrap();
    for field in [item, other] {
        p.set_field_editor_value(key, None, field, json!("Heavy_sword"))
            .unwrap();
    }
    // Simulate a legacy file without allowing new non-identifier writes.
    for f in p.level_mut(key).unwrap()["fieldInstances"]
        .as_array_mut()
        .unwrap()
    {
        f["realEditorValues"][0]["params"][0] = json!("heavy sword");
    }
    p.json["defs"]["levelFields"][0]["defaultOverride"] =
        json!({"id":"V_String","params":["Heavy sword"]});
    p.refresh_derived_data().unwrap();
    assert!(p.is_enum_value_used(items, "Heavy_sword"));
    p.rename_enum_value(items, "Heavy_sword", "Blade").unwrap();
    let fields = &p.level(key).unwrap()["fieldInstances"];
    assert_eq!(fields[0]["realEditorValues"][0]["params"][0], "Blade");
    assert_eq!(fields[0]["__value"], "Blade");
    assert_eq!(fields[1]["__value"], "heavy sword");
    assert_eq!(
        p.json["defs"]["levelFields"][0]["defaultOverride"]["params"][0],
        "Blade"
    );

    p.remove_enum_value(other_enum, "Heavy_sword").unwrap();
    let fields = &p.level(key).unwrap()["fieldInstances"];
    assert_eq!(fields[0]["__value"], "Blade");
    assert!(fields[1]["__value"].is_null());
    assert!(fields[1]["realEditorValues"][0].is_null());
}
#[test]
fn normalized_local_default_and_smart_caches_use_canonical_lookup_but_external_ids_are_verbatim() {
    let mut p = Project::new();
    let e = p.add_enum_definition("Items", &["Heavy_sword"]).unwrap();
    p.json["defs"]["enums"][0]["values"][0]["tileRect"] =
        json!({"tilesetUid":3,"x":80,"y":432,"w":16,"h":16});
    p.json["defs"]["enums"][0]["values"][0]["color"] = json!(0x123456);
    let owner = p.add_entity_def("Chest", 16, 16).unwrap();
    let f = p
        .add_field_definition(Some(owner), "Item", "LocalEnum.Items", false)
        .unwrap();
    p.add_layer("Objects", "Entities", 16).unwrap();
    let key = p.level_keys()[0];
    p.add_entity(key, 0, owner, 16, 16).unwrap();
    let d = &mut p.json["defs"]["entities"][0]["fieldDefs"][0];
    d["defaultOverride"] = json!({"id":"V_String","params":["Heavy sword"]});
    d["editorDisplayMode"] = json!("EntityTile");
    d["useForSmartColor"] = json!(true);
    p.refresh_derived_data().unwrap();
    assert_eq!(
        p.layer(key, 0).unwrap()["entityInstances"][0]["fieldInstances"][0]["__value"],
        "Heavy_sword"
    );
    let iid = p.layer(key, 0).unwrap()["entityInstances"][0]["iid"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(
        p.set_field_editor_value(key, Some(&iid), f, json!("Heavy sword"))
            .is_err()
    );
    p.layer_mut(key, 0).unwrap()["entityInstances"][0]["fieldInstances"][0]["realEditorValues"] =
        json!([{"id":"V_String","params":["Heavy sword"]}]);
    p.refresh_derived_data().unwrap();
    let instance = &p.layer(key, 0).unwrap()["entityInstances"][0];
    assert_eq!(instance["fieldInstances"][0]["__value"], "Heavy sword");
    assert_eq!(instance["__tile"]["x"], 80);
    assert_eq!(instance["__smartColor"], "#123456");
    assert_eq!(p.enum_value(e, "Heavy sword").unwrap()["id"], "Heavy_sword");
    p.json["defs"]["externalEnums"] = json!([{"uid":1000,"identifier":"External","externalRelPath":"external.json","values":[{"id":"Heavy_sword"}]}]);
    assert!(p.enum_value(1000, "Heavy sword").is_none());
    assert!(p.enum_value(1000, "Heavy_sword").is_some());
}
