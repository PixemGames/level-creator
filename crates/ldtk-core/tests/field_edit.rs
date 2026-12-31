use ldtk_core::{LevelKey, Project};
use serde_json::{Value, json};
const K: LevelKey = LevelKey {
    world: None,
    level: 0,
};
#[test]
fn fields_encode_original_editor_wrappers_for_all_types() {
    let mut p = Project::new();
    let cases = [
        ("Int", json!(7), json!({"id":"V_Int","params":[7]})),
        ("Float", json!(1.5), json!({"id":"V_Float","params":[1.5]})),
        ("Bool", json!(true), json!({"id":"V_Bool","params":[true]})),
        (
            "Color",
            json!("#AABBCC"),
            json!({"id":"V_Int","params":[11189196]}),
        ),
        (
            "String",
            json!("hello"),
            json!({"id":"V_String","params":["hello"]}),
        ),
        (
            "Multilines",
            json!("hello\nworld"),
            json!({"id":"V_String","params":["hello\\\\nworld"]}),
        ),
        (
            "FilePath",
            json!("art/hero.png"),
            json!({"id":"V_String","params":["art/hero.png"]}),
        ),
        (
            "Point",
            json!({"cx":2,"cy":3}),
            json!({"id":"V_String","params":["2,3"]}),
        ),
    ];
    for (i, (kind, value, wrapper)) in cases.into_iter().enumerate() {
        let uid = p
            .add_field_definition(None, &format!("Field{i}"), kind, false)
            .unwrap();
        p.set_field_value(K, None, uid, value).unwrap();
        let f = &p.level(K).unwrap()["fieldInstances"][i];
        assert_eq!(f["realEditorValues"], json!([wrapper]), "{kind}");
    }
}
#[test]
fn literal_backslashes_and_newlines_round_trip_through_defaults_edits_and_disk() {
    let mut project = Project::new();
    let path = tempfile::tempdir().unwrap();
    let file = path.path().join("text.ldtk");
    let literal = r"C:\new\readme\notes";
    let encoded_literal = r"C:\\new\\readme\\notes";
    let multiline = format!("{literal}\n第二行");
    let encoded_multiline = format!("{encoded_literal}\\n第二行");
    for (index, (kind, input, expected)) in [
        ("String", literal, encoded_literal),
        ("Multilines", multiline.as_str(), encoded_multiline.as_str()),
    ]
    .into_iter()
    .enumerate()
    {
        let uid = project
            .add_field_definition(None, kind, kind, false)
            .unwrap();
        project.set_field_default(uid, json!(input)).unwrap();
        assert_eq!(
            project.level(K).unwrap()["fieldInstances"][index]["__value"],
            expected
        );
        project
            .set_field_editor_value(K, None, uid, json!(input))
            .unwrap();
        project.save(&file).unwrap();
        project = Project::load(&file).unwrap();
        project.refresh_derived_data().unwrap();
        assert_eq!(
            project.level(K).unwrap()["fieldInstances"][index]["__value"],
            expected
        );
    }
}

#[test]
fn tile_default_enables_optional_and_follows_the_current_tileset() {
    let mut p = Project::new();
    let plain = p
        .add_tileset(std::path::Path::new("Plain.png"), 16, 32, 32)
        .unwrap();
    let canopy = p
        .add_tileset(std::path::Path::new("Canopy.png"), 16, 32, 32)
        .unwrap();
    let uid = p
        .add_field_definition(None, "Marker", "Tile", false)
        .unwrap();
    p.update_field_definition(uid, &json!({"tilesetUid":plain}))
        .unwrap();

    let tile = |atlas| json!({"tilesetUid":atlas,"x":16,"y":0,"w":16,"h":16});
    p.set_field_default(uid, tile(plain)).unwrap();
    let def = &p.json["defs"]["levelFields"][0];
    assert_eq!(def["canBeNull"], true);
    let wrapper = json!({"id":"V_String","params":["16,0,16,16"]});
    assert_eq!(def["defaultOverride"], wrapper);
    assert_eq!(
        p.level(K).unwrap()["fieldInstances"][0]["__value"],
        tile(plain)
    );

    p.update_field_definition(uid, &json!({"tilesetUid":canopy}))
        .unwrap();
    assert_eq!(p.json["defs"]["levelFields"][0]["defaultOverride"], wrapper);
    assert_eq!(
        p.level(K).unwrap()["fieldInstances"][0]["__value"],
        tile(canopy)
    );

    p.set_field_default(uid, Value::Null).unwrap();
    let def = &p.json["defs"]["levelFields"][0];
    assert!(def["defaultOverride"].is_null());
    assert_eq!(def["canBeNull"], true);
    assert!(p.level(K).unwrap()["fieldInstances"][0]["__value"].is_null());
}

#[test]
fn numeric_defaults_ranges_arrays_and_reset() {
    let mut p = Project::new();
    let uid = p.add_field_definition(None, "Count", "Int", false).unwrap();
    p.update_field_definition(uid, &json!({"min":3,"max":8}))
        .unwrap();
    p.set_field_default(uid, json!(5)).unwrap();
    assert_eq!(p.level(K).unwrap()["fieldInstances"][0]["__value"], 5);
    p.set_field_value(K, None, uid, json!(99)).unwrap();
    assert_eq!(p.level(K).unwrap()["fieldInstances"][0]["__value"], 8);
    p.reset_field_value(K, None, uid).unwrap();
    assert_eq!(p.level(K).unwrap()["fieldInstances"][0]["__value"], 5);
    assert_eq!(
        p.level(K).unwrap()["fieldInstances"][0]["realEditorValues"],
        json!([])
    );
    p.convert_field_type(uid, "Float", true, false).unwrap();
    assert_eq!(
        p.level(K).unwrap()["fieldInstances"][0]["__type"],
        "Array<Float>"
    );
    assert_eq!(
        p.level(K).unwrap()["fieldInstances"][0]["__value"],
        json!([])
    );
    p.set_field_value(K, None, uid, json!([1., 9.])).unwrap();
    assert_eq!(
        p.level(K).unwrap()["fieldInstances"][0]["__value"],
        json!([3, 8])
    );
}

#[test]
fn equivalent_float_spellings_do_not_mark_a_level_modified_on_open() {
    let mut p = Project::new();
    let speed = p
        .add_field_definition(None, "Speed", "Float", false)
        .unwrap();
    let offsets = p
        .add_field_definition(None, "Offsets", "Float", true)
        .unwrap();
    p.set_field_default(speed, json!(4)).unwrap();
    p.set_field_value(K, None, offsets, json!([-2, 0, 1.5]))
        .unwrap();
    p.migrate_to_current().unwrap();

    let fields = &mut p.level_mut(K).unwrap()["fieldInstances"];
    fields[0]["__value"] = json!(4.0);
    fields[1]["__value"] = json!([-2.0, 0.0, 1.5]);
    let before = p.json.clone();
    assert_eq!(p.migrate_to_current_with_levels().unwrap(), (false, vec![]));
    assert_eq!(p.json, before);

    // A stale value still needs repair, even alongside equivalent numbers.
    p.level_mut(K).unwrap()["fieldInstances"][1]["__value"][1] = json!(0.001);
    assert_eq!(p.migrate_to_current_with_levels().unwrap(), (true, vec![K]));
    assert_eq!(
        p.level(K).unwrap()["fieldInstances"][1]["__value"],
        json!([-2.0, 0, 1.5])
    );
    assert!(!p.migrate_to_current().unwrap());
}

#[test]
fn converting_to_an_array_rejects_malformed_scalar_wrappers_atomically() {
    for (kind, valid, invalid) in [
        ("Int", json!(3), json!(3.5)),
        ("Bool", json!(true), json!(1)),
    ] {
        let mut p = Project::new();
        let uid = p.add_field_definition(None, "Field", kind, false).unwrap();
        p.set_field_value(K, None, uid, valid).unwrap();
        let field = &mut p.level_mut(K).unwrap()["fieldInstances"][0];
        field["realEditorValues"][0]["params"][0] = invalid;
        let before = p.json.clone();
        assert!(
            p.convert_field_type(uid, kind, true, false).is_err(),
            "{kind}"
        );
        assert_eq!(p.json, before);
    }
}

#[test]
fn point_and_tile_fields_keep_editor_values_when_converted_to_arrays() {
    let mut p = Project::new();
    let ts = p
        .add_tileset(std::path::Path::new("atlas.png"), 16, 32, 32)
        .unwrap();
    for (index, (kind, value)) in [
        ("Point", json!({"cx":2,"cy":3})),
        ("Tile", json!({"tilesetUid":ts,"x":16,"y":0,"w":16,"h":16})),
    ]
    .into_iter()
    .enumerate()
    {
        let uid = p.add_field_definition(None, kind, kind, false).unwrap();
        if kind == "Tile" {
            p.update_field_definition(uid, &json!({"tilesetUid":ts}))
                .unwrap();
            p.set_field_default(uid, json!({"tilesetUid":ts,"x":0,"y":16,"w":16,"h":16}))
                .unwrap();
        }
        p.set_field_value(K, None, uid, value.clone()).unwrap();
        let default = p.json["defs"]["levelFields"][index]["defaultOverride"].clone();
        let wrappers = &mut p.level_mut(K).unwrap()["fieldInstances"][index]["realEditorValues"];
        wrappers[0]["extension"] = json!("keep");
        let original = wrappers.clone();

        p.convert_field_type(uid, kind, true, false).unwrap();
        let field = &p.level(K).unwrap()["fieldInstances"][index];
        assert_eq!(field["__type"], format!("Array<{kind}>"));
        assert_eq!(field["__value"], json!([value]));
        assert_eq!(field["realEditorValues"], original);
        assert_eq!(
            p.json["defs"]["levelFields"][index]["defaultOverride"],
            default
        );
        assert!(p.convert_field_type(uid, kind, false, false).is_err());
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("fields.ldtk");
    p.save(&path).unwrap();
    let saved = Project::load(&path).unwrap();
    assert_eq!(
        saved.level(K).unwrap()["fieldInstances"],
        p.level(K).unwrap()["fieldInstances"]
    );
}

#[test]
#[ignore = "manual bulk enum patch benchmark"]
fn benchmark_bulk_enum_patch() {
    use std::time::{Duration, Instant};
    let mut project = Project::new();
    let names: Vec<_> = (0..64).map(|i| format!("Item_{i}")).collect();
    let ids: Vec<_> = names.iter().map(String::as_str).collect();
    let uid = project.add_enum_definition("Item", &ids).unwrap();
    let field = project
        .add_field_definition(None, "Inventory", "LocalEnum.Item", true)
        .unwrap();
    let contents = (0..512).map(|i| json!(ids[i % 64])).collect();
    project
        .set_field_value(K, None, field, serde_json::Value::Array(contents))
        .unwrap();
    let patch = json!({"values":[{"id":"Item_0"}, {"id":"Item_63"}]});
    let mut times = [Duration::ZERO; 5];
    for time in &mut times {
        let mut edited = project.clone();
        let start = Instant::now();
        edited.update_enum_definition(uid, &patch).unwrap();
        *time = start.elapsed();
        let values = edited.level(K).unwrap()["fieldInstances"][0]["__value"]
            .as_array()
            .unwrap();
        assert_eq!(values.len(), 512);
        for (i, item) in values.iter().enumerate() {
            if matches!(i % 64, 0 | 63) {
                assert_eq!(item, ids[i % 64]);
            } else {
                assert!(item.is_null());
            }
        }
    }
    times.sort_unstable();
    eprintln!("Bulk enum patch: median {:?}", times[2]);
}

#[test]
#[ignore = "manual enum definition editing benchmark"]
fn benchmark_many_enum_fields() {
    use std::time::{Duration, Instant};
    let mut project = Project::new();
    let enum_id = project
        .add_enum_definition("State", &["Idle", "Walk"])
        .unwrap();
    let uid = project
        .add_field_definition(None, "State", "LocalEnum.State", false)
        .unwrap();
    project.set_field_default(uid, json!("Idle")).unwrap();
    project
        .set_field_value(K, None, uid, json!("Walk"))
        .unwrap();
    let def = project.json["defs"]["levelFields"][0].clone();
    let instance = project.level(K).unwrap()["fieldInstances"][0].clone();
    let mut defs = Vec::new();
    let mut instances = Vec::new();
    for i in 0..512 {
        let mut field = def.clone();
        field["identifier"] = json!(format!("State{i}"));
        field["uid"] = json!(uid + i);
        defs.push(field);
        let mut value = instance.clone();
        value["defUid"] = json!(uid + i);
        instances.push(value);
    }
    project.json["defs"]["levelFields"] = defs.into();
    project.level_mut(K).unwrap()["fieldInstances"] = instances.into();
    project.refresh_derived_data().unwrap();
    for action in ["rename", "panel", "remove"] {
        let mut times = [Duration::ZERO; 5];
        for time in &mut times {
            let mut edited = project.clone();
            let start = Instant::now();
            match action {
                "rename" => edited.rename_enum_value(enum_id, "Idle", "Stop").unwrap(),
                "panel" => {
                    edited
                        .rename_enum_value_from_editor(enum_id, "Walk", "Run")
                        .unwrap();
                }
                _ => edited.remove_enum_value(enum_id, "Walk").unwrap(),
            }
            *time = start.elapsed();
            let (default, explicit) = match action {
                "rename" => ("Stop", "Walk"),
                "panel" => ("Idle", "Run"),
                _ => ("Idle", "Idle"),
            };
            for index in 0..512 {
                assert_eq!(
                    edited.json["defs"]["levelFields"][index]["defaultOverride"]["params"][0],
                    default
                );
                assert_eq!(
                    edited.level(K).unwrap()["fieldInstances"][index]["__value"],
                    explicit
                );
            }
        }
        times.sort_unstable();
        eprintln!("512 enum fields {action}: median {:?}", times[2]);
    }
}

#[test]
#[ignore = "manual large enum array conversion benchmark"]
fn benchmark_refresh_enum_array() {
    use std::time::{Duration, Instant};
    let mut p = Project::new();
    p.add_enum_definition("State", &["Idle"]).unwrap();
    let uid = p
        .add_field_definition(None, "States", "LocalEnum.State", true)
        .unwrap();
    p.set_field_default(uid, json!("Idle")).unwrap();
    let values = &mut p.json["defs"]["enums"][0]["values"];
    for i in 1..256 {
        values
            .as_array_mut()
            .unwrap()
            .push(json!({"id":format!("State_{i}")}));
    }
    p.level_mut(K).unwrap()["fieldInstances"][0]["realEditorValues"] = (0..8192)
        .map(|i| match i % 4 {
            0 => json!({"id":"V_String","params":["State_255"],"note":"keep"}),
            1 => json!({"id":"V_String","params":["State 128"]}),
            2 => json!({"id":"V_String","params":["Missing"]}),
            _ => serde_json::Value::Null,
        })
        .collect();
    let mut times = [Duration::ZERO; 5];
    for sample in &mut times {
        let mut refreshed = p.clone();
        let start = Instant::now();
        refreshed.refresh_derived_data().unwrap();
        *sample = start.elapsed();
        let field = &refreshed.level(K).unwrap()["fieldInstances"][0];
        let wrappers = field["realEditorValues"].as_array().unwrap();
        let values = field["__value"].as_array().unwrap();
        assert_eq!((wrappers.len(), values.len()), (8192, 8192));
        assert_eq!(wrappers[0]["note"], "keep");
        assert_eq!(wrappers[1]["params"][0], "State 128");
        assert!(wrappers[2].is_null());
        assert_eq!(&values[8188..], &["State_255", "State 128", "Idle", "Idle"]);
    }
    times.sort_unstable();
    eprintln!("Refresh enum array: median {:?}", times[2]);
}

#[test]
fn tile_and_enum_defaults_preserve_original_formats() {
    let mut p = Project::new();
    let ts = p
        .add_tileset(std::path::Path::new("a.png"), 16, 32, 32)
        .unwrap();
    let uid = p.add_field_definition(None, "Tile", "Tile", false).unwrap();
    p.update_field_definition(uid, &json!({"tilesetUid":ts}))
        .unwrap();
    p.set_field_default(uid, json!({"tilesetUid":ts,"x":16,"y":0,"w":16,"h":16}))
        .unwrap();
    let f = &p.level(K).unwrap()["fieldInstances"][0];
    assert_eq!(f["__value"]["x"], 16);
    assert_eq!(
        p.json["defs"]["levelFields"][0]["defaultOverride"]["params"][0],
        "16,0,16,16"
    );
    let e = p.add_enum_definition("Mood", &["Happy", "Sad"]).unwrap();
    let f = p
        .add_field_definition(None, "Mood", "LocalEnum.Mood", false)
        .unwrap();
    p.set_field_value(K, None, f, json!("Happy")).unwrap();
    p.rename_enum_value(e, "Happy", "Joy").unwrap();
    assert_eq!(p.level(K).unwrap()["fieldInstances"][1]["__value"], "Joy");
    p.remove_enum_value(e, "Joy").unwrap();
    assert!(p.level(K).unwrap()["fieldInstances"][1]["__value"].is_null());
}
#[test]
fn field_crud_updates_existing_entities_and_keeps_unknown_metadata() {
    let mut p = Project::new();
    p.add_layer("Actors", "Entities", 16).unwrap();
    let e = p.add_entity_def("Hero", 16, 16).unwrap();
    p.add_entity(K, 0, e, 0, 0).unwrap();
    let f = p
        .add_field_definition(Some(e), "Name", "String", false)
        .unwrap();
    let iid = p.layer(K, 0).unwrap()["entityInstances"][0]["iid"]
        .as_str()
        .unwrap()
        .to_owned();
    p.set_field_value(K, Some(&iid), f, json!("Hero")).unwrap();
    p.update_field_definition(f, &json!({"identifier":"Title","future":{"x":2}}))
        .unwrap();
    assert_eq!(
        p.layer(K, 0).unwrap()["entityInstances"][0]["fieldInstances"][0]["__identifier"],
        "Title"
    );
    p.remove_field_definition(f).unwrap();
    assert_eq!(
        p.layer(K, 0).unwrap()["entityInstances"][0]["fieldInstances"],
        json!([])
    );
}
#[test]
fn invalid_field_type_or_value_never_mutates_project() {
    let mut p = Project::new();
    let old = p.json.clone();
    assert!(
        p.add_field_definition(None, "Bad", "MadeUp", false)
            .is_err()
    );
    assert_eq!(p.json, old);
    let f = p.add_field_definition(None, "Count", "Int", false).unwrap();
    let old = p.json.clone();
    assert!(p.set_field_value(K, None, f, json!("oops")).is_err());
    assert_eq!(p.json, old);
    let _ = Value::Null;
}
#[test]
fn symmetrical_entity_refs_update_both_ends_and_clear_previous_target() {
    let mut p = Project::new();
    p.add_layer("Actors", "Entities", 16).unwrap();
    let e = p.add_entity_def("Hero", 16, 16).unwrap();
    let f = p
        .add_field_definition(Some(e), "Friend", "EntityRef", false)
        .unwrap();
    p.update_field_definition(f, &json!({"symmetricalRef":true}))
        .unwrap();
    for x in [16, 32, 48] {
        p.add_entity(K, 0, e, x, 16).unwrap();
    }
    let ids: Vec<String> = p.layer(K, 0).unwrap()["entityInstances"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["iid"].as_str().unwrap().into())
        .collect();
    p.set_field_value(K, Some(&ids[0]), f, json!(ids[1]))
        .unwrap();
    assert_eq!(
        p.layer(K, 0).unwrap()["entityInstances"][1]["fieldInstances"][0]["__value"]["entityIid"],
        ids[0]
    );
    p.set_field_value(K, Some(&ids[0]), f, json!(ids[2]))
        .unwrap();
    assert!(p.layer(K, 0).unwrap()["entityInstances"][1]["fieldInstances"][0]["__value"].is_null());
    assert_eq!(
        p.layer(K, 0).unwrap()["entityInstances"][2]["fieldInstances"][0]["__value"]["entityIid"],
        ids[0]
    );
}
#[test]
fn symmetric_links_refresh_external_targets_and_displaced_owners() {
    let mut p = Project::new();
    p.add_layer("Actors", "Entities", 32).unwrap();
    let actor = p.add_entity_def("Actor", 32, 32).unwrap();
    let link = p
        .add_field_definition(Some(actor), "Link", "EntityRef", false)
        .unwrap();
    let group = p
        .add_field_definition(Some(actor), "Group", "EntityRef", true)
        .unwrap();
    for uid in [link, group] {
        p.update_field_definition(uid, &json!({"symmetricalRef":true}))
            .unwrap();
    }
    let b = p.add_level(None, "B", 256, 256).unwrap();
    let c = p.add_level(None, "C", 256, 256).unwrap();
    let [first, second, third] = [K, b, c].map(|key| {
        p.add_entity(key, 0, actor, 32, 32).unwrap();
        p.layer(key, 0).unwrap()["entityInstances"][0]["iid"]
            .as_str()
            .unwrap()
            .to_owned()
    });
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("world.ldtk");
    p.set_external_levels(true).unwrap();
    p.save(&path).unwrap();
    let mut p = Project::load(&path).unwrap();
    let value = |p: &Project, key, index: usize| {
        p.layer(key, 0).unwrap()["entityInstances"][0]["fieldInstances"][index]["__value"].clone()
    };
    p.set_field_editor_value(K, Some(&first), link, json!(second))
        .unwrap();
    assert_eq!(value(&p, b, 0)["entityIid"], first);
    assert_eq!(value(&p, b, 0)["levelIid"], p.level(K).unwrap()["iid"]);
    let mut history = ldtk_core::History::default();
    history.begin(&p, c);
    let batch = json!({"Link":second});
    assert!(
        p.set_field_values(c, Some(&third), batch.as_object().unwrap())
            .unwrap()
    );
    assert!(history.commit(&p));
    assert!(value(&p, K, 0).is_null());
    assert_eq!(value(&p, b, 0)["entityIid"], third);
    assert!(history.undo_level(&mut p, c));
    assert_eq!(value(&p, K, 0)["entityIid"], second);
    assert_eq!(value(&p, b, 0)["entityIid"], first);
    assert!(history.redo_level(&mut p, c));
    p.edit_field_array(
        K,
        Some(&first),
        group,
        ldtk_core::FieldArrayEdit::InsertValue {
            index: 0,
            value: json!(second),
        },
    )
    .unwrap();
    assert_eq!(value(&p, b, 1)[0]["entityIid"], first);
    p.save(&path).unwrap();
    let mut p = Project::load(path).unwrap();
    assert!(value(&p, K, 0).is_null());
    assert_eq!(value(&p, b, 0)["entityIid"], third);
    assert_eq!(value(&p, b, 1)[0]["entityIid"], first);
    p.reset_field_value(c, Some(&third), link).unwrap();
    assert!(value(&p, b, 0).is_null());
    p.edit_field_array(
        K,
        Some(&first),
        group,
        ldtk_core::FieldArrayEdit::Remove { index: 0 },
    )
    .unwrap();
    assert_eq!(value(&p, b, 1), json!([]));
}
#[test]
fn enum_rename_updates_internal_type_and_instances() {
    let mut p = Project::new();
    let e = p.add_enum_definition("State", &["Idle"]).unwrap();
    let f = p
        .add_field_definition(None, "State", "LocalEnum.State", false)
        .unwrap();
    p.set_field_value(K, None, f, json!("Idle")).unwrap();
    p.rename_definition("enums", e, "Mode").unwrap();
    assert_eq!(p.json["defs"]["levelFields"][0]["__type"], "LocalEnum.Mode");
    assert_eq!(
        p.level(K).unwrap()["fieldInstances"][0]["__type"],
        "LocalEnum.Mode"
    );
    assert_eq!(p.level(K).unwrap()["fieldInstances"][0]["__value"], "Idle");
}
#[test]
fn absolute_file_fields_rebase_against_project_directory() {
    let dir = tempfile::tempdir().unwrap();
    let project_dir = dir.path().join("game with spaces");
    let mut p = Project::new();
    p.path = Some(project_dir.join("project.ldtk"));
    let f = p
        .add_field_definition(None, "Path", "FilePath", false)
        .unwrap();
    let asset = project_dir.join("assets/hero.png");
    assert!(
        asset.is_absolute(),
        "fixture must be an absolute path on this host"
    );
    p.set_field_value(K, None, f, json!(asset.to_string_lossy()))
        .unwrap();
    assert_eq!(
        p.level(K).unwrap()["fieldInstances"][0]["__value"],
        "assets/hero.png"
    );
}
#[test]
fn absolute_file_paths_use_slashes_before_parsing_string_escapes() {
    let dir = tempfile::tempdir().unwrap();
    let path = format!("{}/assets\\new\\readme.txt", dir.path().display());
    assert!(std::path::Path::new(&path).is_absolute());
    for is_array in [false, true] {
        let mut p = Project::new();
        p.path = Some(dir.path().join("project.ldtk"));
        let uid = p
            .add_field_definition(None, "File", "FilePath", is_array)
            .unwrap();
        p.set_field_editor_value(
            K,
            None,
            uid,
            if is_array { json!([path]) } else { json!(path) },
        )
        .unwrap();
        let expected = if is_array {
            json!(["assets/new/readme.txt"])
        } else {
            json!("assets/new/readme.txt")
        };
        assert_eq!(
            p.level(K).unwrap()["fieldInstances"][0]["__value"],
            expected
        );
        if is_array {
            p.edit_field_array(
                K,
                None,
                uid,
                ldtk_core::FieldArrayEdit::Set {
                    index: 0,
                    value: json!(path),
                },
            )
            .unwrap();
            assert_eq!(
                p.level(K).unwrap()["fieldInstances"][0]["__value"],
                expected
            );
        }
    }
}
#[test]
#[ignore = "requires pinned upstream historical fixtures under .reference/ldtk"]
fn original_fixture_defaults_match_saved_public_values() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.reference/ldtk/tests");
    let mut count = 0;
    for name in [
        "labRefs.ldtk",
        "lab1.ldtk",
        "lab2.ldtk",
        "multiLinesBug.ldtk",
        "lotsOfEntities.ldtk",
        "multiWorldsTest.ldtk",
    ] {
        let p = Project::load(root.join(name)).unwrap();
        let mut defs = p.json["defs"]["levelFields"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        for e in p.json["defs"]["entities"].as_array().unwrap() {
            defs.extend(e["fieldDefs"].as_array().unwrap().iter().cloned());
        }
        for key in p.level_keys() {
            let l = p.level(key).unwrap();
            let mut fields = l["fieldInstances"].as_array().cloned().unwrap_or_default();
            for layer in l["layerInstances"].as_array().unwrap() {
                for e in layer["entityInstances"].as_array().unwrap() {
                    fields.extend(e["fieldInstances"].as_array().unwrap().iter().cloned());
                }
            }
            for f in fields {
                if f["realEditorValues"] == json!([]) {
                    let d = defs.iter().find(|d| d["uid"] == f["defUid"]).unwrap();
                    let generated = p.make_field_instance(d).unwrap();
                    assert_eq!(
                        generated["__value"], f["__value"],
                        "{name}: {}",
                        f["__identifier"]
                    );
                    count += 1;
                }
            }
        }
    }
    assert!(count > 40, "{count}");
}
#[test]
fn strings_trim_filter_regex_and_numeric_wrappers_store_clamped_values() {
    let mut p = Project::new();
    let f = p
        .add_field_definition(None, "Letters", "String", false)
        .unwrap();
    p.update_field_definition(f, &json!({"regex":"/[a-z]+/gi"}))
        .unwrap();
    p.set_field_value(K, None, f, json!("  A1b2C  ")).unwrap();
    assert_eq!(p.level(K).unwrap()["fieldInstances"][0]["__value"], "AbC");
    let n = p
        .add_field_definition(None, "Number", "Int", false)
        .unwrap();
    p.update_field_definition(n, &json!({"min":2,"max":8}))
        .unwrap();
    p.set_field_value(K, None, n, json!(99)).unwrap();
    assert_eq!(
        p.level(K).unwrap()["fieldInstances"][1]["realEditorValues"][0]["params"][0],
        8
    );
}
#[test]
fn duplicate_field_identifier_patch_is_rejected_in_its_owner() {
    let mut p = Project::new();
    let f = p.add_field_definition(None, "First", "Int", false).unwrap();
    p.add_field_definition(None, "Second", "Int", false)
        .unwrap();
    let old = p.json.clone();
    assert!(
        p.update_field_definition(f, &json!({"identifier":"Second"}))
            .is_err()
    );
    assert_eq!(p.json, old);
}
#[test]
fn string_regex_supports_original_ecmascript_lookaround_and_backrefs() {
    let mut p = Project::new();
    let f = p
        .add_field_definition(None, "Words", "String", false)
        .unwrap();
    p.update_field_definition(f, &json!({"regex":"/(?<=#)([a-z]+)\\1/gi"}))
        .unwrap();
    p.set_field_value(K, None, f, json!("#abab no #cdcd"))
        .unwrap();
    assert_eq!(
        p.level(K).unwrap()["fieldInstances"][0]["__value"],
        "ababcdcd"
    );
}
#[test]
fn field_smart_color_and_tile_update_entity_export_caches() {
    let mut p = Project::new();
    p.add_layer("Actors", "Entities", 16).unwrap();
    let e = p.add_entity_def("Hero", 16, 16).unwrap();
    let color = p
        .add_field_definition(Some(e), "Tint", "Color", false)
        .unwrap();
    let tile = p
        .add_field_definition(Some(e), "Tile", "Tile", false)
        .unwrap();
    p.add_entity(K, 0, e, 16, 16).unwrap();
    let id = p.layer(K, 0).unwrap()["entityInstances"][0]["iid"]
        .as_str()
        .unwrap()
        .to_owned();
    p.set_field_value(K, Some(&id), color, json!("#010203"))
        .unwrap();
    p.set_field_value(
        K,
        Some(&id),
        tile,
        json!({"tilesetUid":null,"x":0,"y":0,"w":16,"h":16}),
    )
    .unwrap();
    let ent = &p.layer(K, 0).unwrap()["entityInstances"][0];
    assert_eq!(ent["__smartColor"], "#010203");
    assert_eq!(ent["__tile"]["w"], 16);
}
#[test]
fn raw_definition_default_refresh_updates_public_fields() {
    let mut p = Project::new();
    p.add_field_definition(None, "Count", "Int", false).unwrap();
    p.json["defs"]["levelFields"][0]["defaultOverride"] = json!({"id":"V_Int","params":[9]});
    p.refresh_derived_data().unwrap();
    assert_eq!(p.level(K).unwrap()["fieldInstances"][0]["__value"], 9);
}
#[test]
fn official_example_field_exports_match_original_saved_values() {
    fn fields(p: &Project) -> std::collections::BTreeMap<String, Value> {
        let mut out = std::collections::BTreeMap::new();
        for k in p.level_keys() {
            let l = p.level(k).unwrap();
            let id = l["iid"].as_str().unwrap();
            for f in l["fieldInstances"].as_array().unwrap() {
                out.insert(
                    format!("{id}:{}", f["defUid"]),
                    json!([f["__value"], f["__tile"]]),
                );
            }
            for li in l["layerInstances"].as_array().unwrap() {
                for e in li["entityInstances"].as_array().unwrap() {
                    let id = e["iid"].as_str().unwrap();
                    for f in e["fieldInstances"].as_array().unwrap() {
                        out.insert(
                            format!("{id}:{}", f["defUid"]),
                            json!([f["__value"], f["__tile"]]),
                        );
                    }
                }
            }
        }
        out
    }
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/original");
    let mut count = 0;
    for entry in std::fs::read_dir(root).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|ext| ext != "ldtk") {
            continue;
        }
        let mut p = Project::load(&path).unwrap();
        let before = fields(&p);
        p.refresh_derived_data().unwrap();
        let after = fields(&p);
        for (id, value) in &before {
            assert_eq!(after.get(id), Some(value), "{}: {id}", path.display());
        }
        count += before.len();
    }
    assert!(count > 100);
    eprintln!("Compared {count} original saved field exports");
}
#[test]
fn changing_numeric_limits_swaps_reversed_bounds_and_clamps_default_override() {
    let mut p = Project::new();
    let f = p.add_field_definition(None, "Count", "Int", false).unwrap();
    p.set_field_default(f, json!(9)).unwrap();
    p.update_field_definition(f, &json!({"min":8,"max":3}))
        .unwrap();
    let d = &p.json["defs"]["levelFields"][0];
    assert_eq!(d["min"], 3);
    assert_eq!(d["max"], 8);
    assert_eq!(d["defaultOverride"]["params"][0], 8);
}
#[test]
fn field_definition_reordering_reorders_matching_instances_without_changing_ids() {
    let mut p = Project::new();
    let a = p.add_field_definition(None, "A", "Int", false).unwrap();
    let b = p.add_field_definition(None, "B", "Int", false).unwrap();
    p.set_field_value(K, None, a, json!(7)).unwrap();
    p.reorder_field_definition(b, 0).unwrap();
    assert_eq!(p.json["defs"]["levelFields"][0]["uid"], b);
    assert_eq!(p.level(K).unwrap()["fieldInstances"][0]["defUid"], b);
    assert_eq!(p.level(K).unwrap()["fieldInstances"][1]["defUid"], a);
    assert_eq!(p.level(K).unwrap()["fieldInstances"][1]["__value"], 7);
}
#[test]
fn enum_value_rename_updates_biome_requirements_and_tileset_tags() {
    let mut p = Project::new();
    let e = p.add_enum_definition("Biome", &["Grass", "Snow"]).unwrap();
    let f = p
        .add_field_definition(None, "Biome", "LocalEnum.Biome", false)
        .unwrap();
    let layer = p.add_layer("Terrain", "IntGrid", 16).unwrap();
    let ts = p
        .add_tileset(std::path::Path::new("atlas.png"), 16, 32, 32)
        .unwrap();
    p.json["defs"]["layers"][0]["biomeFieldUid"] = json!(f);
    p.json["defs"]["layers"][0]["autoRuleGroups"] = json!([{"uid":100,"active":true,"requiredBiomeValues":["Grass"],"biomeRequirementMode":1,"rules":[]}]);
    p.json["defs"]["tilesets"][0]["tagsSourceEnumUid"] = json!(e);
    p.json["defs"]["tilesets"][0]["enumTags"] = json!([{"enumValueId":"Grass","tileIds":[0]}]);
    assert!(p.is_enum_value_used(e, "Grass"));
    assert!(!p.is_enum_value_used(e, "Snow"));
    p.rename_enum_value(e, "Grass", "Forest").unwrap();
    assert_eq!(
        p.layer_def(layer).unwrap()["autoRuleGroups"][0]["requiredBiomeValues"],
        json!(["Forest"])
    );
    assert_eq!(
        p.tileset(ts).unwrap()["enumTags"][0]["enumValueId"],
        "Forest"
    );
    p.remove_enum_value(e, "Forest").unwrap();
    assert_eq!(
        p.layer_def(layer).unwrap()["autoRuleGroups"][0]["requiredBiomeValues"],
        json!([])
    );
    assert_eq!(p.tileset(ts).unwrap()["enumTags"], json!([]));
}

#[test]
fn enum_panel_rename_normalizes_input_and_updates_explicit_uses() {
    let mut p = Project::new();
    let loot = p
        .add_enum_definition("Loot", &["OldCrown", "Coin"])
        .unwrap();
    let explicit = p
        .add_field_definition(None, "Treasure", "LocalEnum.Loot", false)
        .unwrap();
    let inherited = p
        .add_field_definition(None, "DefaultTreasure", "LocalEnum.Loot", false)
        .unwrap();
    p.set_field_value(K, None, explicit, json!("OldCrown"))
        .unwrap();
    p.set_field_default(inherited, json!("OldCrown")).unwrap();

    let original = p.json.clone();
    assert!(
        p.rename_enum_value_from_editor(loot, "OldCrown", "")
            .is_err()
    );
    assert_eq!(p.json, original);
    assert_eq!(
        p.rename_enum_value_from_editor(loot, "OldCrown", "coin")
            .unwrap(),
        "Coin2"
    );
    let fields = &p.level(K).unwrap()["fieldInstances"];
    assert_eq!(fields[0]["__value"], "Coin2");
    assert!(fields[1]["__value"].is_null());
    assert_eq!(
        p.json["defs"]["levelFields"][1]["defaultOverride"]["params"][0],
        "OldCrown"
    );

    let before = p.json.clone();
    assert!(
        p.rename_enum_value_from_editor(loot, "Coin2", "storm chest")
            .is_err()
    );
    assert_eq!(p.json, before);
    assert_eq!(
        p.rename_enum_value_from_editor(loot, "Coin2", "storm_chest")
            .unwrap(),
        "Storm_chest"
    );
    assert_eq!(
        p.level(K).unwrap()["fieldInstances"][0]["__value"],
        "Storm_chest"
    );
}

#[test]
fn enum_value_usage_includes_effective_defaults_and_entity_arrays() {
    let mut p = Project::new();
    let state = p
        .add_enum_definition("State", &["Idle", "Run", "Unused"])
        .unwrap();
    let other = p.add_enum_definition("OtherState", &["Run"]).unwrap();
    let level_field = p
        .add_field_definition(None, "Start", "LocalEnum.State", false)
        .unwrap();
    p.set_field_default(level_field, json!("Idle")).unwrap();
    p.add_layer("Actors", "Entities", 16).unwrap();
    let actor = p.add_entity_def("Actor", 16, 16).unwrap();
    let moves = p
        .add_field_definition(Some(actor), "Moves", "LocalEnum.State", true)
        .unwrap();
    p.add_entity(K, 0, actor, 0, 0).unwrap();
    let iid = p.layer(K, 0).unwrap()["entityInstances"][0]["iid"]
        .as_str()
        .unwrap()
        .to_owned();
    p.set_field_value(K, Some(&iid), moves, json!(["Run"]))
        .unwrap();

    assert!(p.is_enum_value_used(state, "Idle"));
    assert!(p.is_enum_value_used(state, "Run"));
    assert!(!p.is_enum_value_used(state, "Unused"));
    assert!(!p.is_enum_value_used(other, "Run"));
}
#[test]
fn removing_biome_field_clears_layer_biome_gating() {
    let mut p = Project::new();
    p.add_enum_definition("Biome", &["Grass"]).unwrap();
    let f = p
        .add_field_definition(None, "Biome", "LocalEnum.Biome", false)
        .unwrap();
    let layer = p.add_layer("Auto", "IntGrid", 16).unwrap();
    p.json["defs"]["layers"][0]["biomeFieldUid"] = json!(f);
    p.json["defs"]["layers"][0]["autoRuleGroups"] =
        json!([{"uid":100,"active":true,"requiredBiomeValues":["Grass"],"rules":[]}]);
    p.remove_field_definition(f).unwrap();
    assert!(p.layer_def(layer).unwrap()["biomeFieldUid"].is_null());
    assert_eq!(
        p.layer_def(layer).unwrap()["autoRuleGroups"][0]["requiredBiomeValues"],
        json!([])
    );
}
#[test]
fn retargeting_a_symmetric_link_clears_displaced_reverse_links() {
    let mut p = Project::new();
    p.add_layer("Actors", "Entities", 16).unwrap();
    let e = p.add_entity_def("Actor", 16, 16).unwrap();
    let f = p
        .add_field_definition(Some(e), "Link", "EntityRef", false)
        .unwrap();
    p.update_field_definition(f, &json!({"symmetricalRef":true}))
        .unwrap();
    for x in [16, 32, 48, 64] {
        p.add_entity(K, 0, e, x, 16).unwrap();
    }
    let ids: Vec<String> = p.layer(K, 0).unwrap()["entityInstances"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["iid"].as_str().unwrap().into())
        .collect();
    p.set_field_value(K, Some(&ids[0]), f, json!(ids[1]))
        .unwrap();
    p.set_field_value(K, Some(&ids[2]), f, json!(ids[3]))
        .unwrap();
    p.set_field_value(K, Some(&ids[0]), f, json!(ids[2]))
        .unwrap();
    assert!(p.layer(K, 0).unwrap()["entityInstances"][3]["fieldInstances"][0]["__value"].is_null());
}
#[test]
fn removing_enum_definition_clears_tileset_tag_source_and_values() {
    let mut p = Project::new();
    let e = p.add_enum_definition("Tags", &["Grass"]).unwrap();
    let ts = p
        .add_tileset(std::path::Path::new("atlas.png"), 16, 32, 32)
        .unwrap();
    p.json["defs"]["tilesets"][0]["tagsSourceEnumUid"] = json!(e);
    p.json["defs"]["tilesets"][0]["enumTags"] = json!([{"enumValueId":"Grass","tileIds":[0]}]);
    p.remove_definition("enums", e).unwrap();
    assert!(p.tileset(ts).unwrap()["tagsSourceEnumUid"].is_null());
    assert_eq!(p.tileset(ts).unwrap()["enumTags"], json!([]));
}
#[test]
fn bulk_enum_removal_matches_sequential_defaults_rules_tags_and_instance_updates() {
    let mut project = Project::new();
    let uid = project
        .add_enum_definition("Biome", &["Grass", "Snow", "Rain"])
        .unwrap();
    let scalar = project
        .add_field_definition(None, "Biome", "LocalEnum.Biome", false)
        .unwrap();
    project.set_field_default(scalar, json!("Snow")).unwrap();
    let actor = project.add_entity_def("Actor", 16, 16).unwrap();
    let array = project
        .add_field_definition(Some(actor), "Habitat", "LocalEnum.Biome", true)
        .unwrap();
    project.add_layer("Objects", "Entities", 16).unwrap();
    project.add_entity(K, 0, actor, 8, 8).unwrap();
    let iid = project.layer(K, 0).unwrap()["entityInstances"][0]["iid"]
        .as_str()
        .unwrap()
        .to_owned();
    project
        .set_field_value(K, Some(&iid), array, json!(["Snow", "Grass", "Rain"]))
        .unwrap();
    project.add_layer("Terrain", "IntGrid", 16).unwrap();
    project
        .add_tileset(std::path::Path::new("atlas.png"), 16, 32, 32)
        .unwrap();
    let defs = &mut project.json["defs"];
    let layer = defs["layers"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|d| d["identifier"] == "Terrain")
        .unwrap();
    layer["biomeFieldUid"] = json!(scalar);
    layer["autoRuleGroups"] = json!([{"uid":100,"active":true,"requiredBiomeValues":["Grass","Snow","Rain"],"biomeRequirementMode":1,"rules":[]}]);
    let tiles = &mut defs["tilesets"][0];
    tiles["tagsSourceEnumUid"] = json!(uid);
    tiles["enumTags"] = json!([{"enumValueId":"Snow","tileIds":[0]}, {"enumValueId":"Grass","tileIds":[1]}, {"enumValueId":"Rain","tileIds":[2]}]);
    let keep = defs["enums"][0]["values"][0].clone();
    let before = project.json.clone();
    assert!(
        project
            .update_enum_definition(uid, &json!({"values":[keep,keep]}))
            .is_err()
    );
    assert_eq!(project.json, before);
    let mut sequential = project.clone();
    sequential.remove_enum_value(uid, "Snow").unwrap();
    sequential.remove_enum_value(uid, "Rain").unwrap();
    project
        .update_enum_definition(uid, &json!({"values":[keep]}))
        .unwrap();
    assert_eq!(project.json, sequential.json);
    assert_eq!(
        project.json["defs"]["tilesets"][0]["enumTags"],
        json!([{"enumValueId":"Grass","tileIds":[1]}])
    );
}

#[test]
fn enum_values_patch_tidies_removed_and_truly_unknown_values() {
    let mut p = Project::new();
    let en = p.add_enum_definition("Kind", &["A", "B"]).unwrap();
    let f = p
        .add_field_definition(None, "Kind", "LocalEnum.Kind", true)
        .unwrap();
    assert!(
        p.set_field_value(K, None, f, json!(["A", "B", "LegacyUnknown"]))
            .is_err()
    );
    p.set_field_value(K, None, f, json!(["A", "B", "A"]))
        .unwrap();
    p.level_mut(K).unwrap()["fieldInstances"][0]["realEditorValues"][2]["params"][0] =
        json!("LegacyUnknown");
    p.update_enum_definition(
        en,
        &json!({"values":[{"id":"B","color":null,"tileRect":null}]}),
    )
    .unwrap();
    assert_eq!(
        p.level(K).unwrap()["fieldInstances"][0]["__value"],
        json!([null, "B", null])
    );
}

#[test]
fn editor_array_values_can_cross_length_limits_while_strict_api_stays_atomic() {
    let mut p = Project::new();
    let uid = p
        .add_field_definition(None, "Numbers", "Int", true)
        .unwrap();
    p.update_field_definition(uid, &json!({"arrayMinLength":3,"arrayMaxLength":4}))
        .unwrap();
    let before = p.json.clone();
    assert!(p.set_field_value(K, None, uid, json!([1])).is_err());
    assert_eq!(p.json, before);
    p.set_field_editor_value(K, None, uid, json!([1])).unwrap();
    assert_eq!(
        p.field_value_errors(K, None, uid).unwrap(),
        vec!["Array too short"]
    );
    p.set_field_editor_value(K, None, uid, json!([1, 2, 3]))
        .unwrap();
    assert!(p.field_value_errors(K, None, uid).unwrap().is_empty());
    p.set_field_editor_value(K, None, uid, json!([])).unwrap();
    assert_eq!(
        p.level(K).unwrap()["fieldInstances"][0]["__value"],
        json!([])
    );
    let before = p.json.clone();
    assert!(
        p.set_field_editor_value(K, None, uid, json!(["not a number"]))
            .is_err()
    );
    assert_eq!(p.json, before);
}

#[test]
fn editor_field_errors_match_required_values_and_do_not_validate_regex() {
    let mut p = Project::new();
    for kind in ["Point", "FilePath", "EntityRef", "Tile"] {
        let uid = p.add_field_definition(None, kind, kind, false).unwrap();
        p.update_field_definition(uid, &json!({"canBeNull":false}))
            .unwrap();
        p.set_field_editor_value(K, None, uid, Value::Null).unwrap();
        assert_eq!(
            p.field_value_errors(K, None, uid).unwrap(),
            vec!["Value required"],
            "{kind}"
        );
        p.update_field_definition(uid, &json!({"canBeNull":true}))
            .unwrap();
        assert!(
            p.field_value_errors(K, None, uid).unwrap().is_empty(),
            "{kind}"
        );
    }
    let uid = p
        .add_field_definition(None, "Code", "String", false)
        .unwrap();
    p.update_field_definition(uid, &json!({"regex":"/^[0-9]{3}$/","canBeNull":false}))
        .unwrap();
    p.set_field_editor_value(K, None, uid, json!("12")).unwrap();
    assert_eq!(
        p.level(K).unwrap()["fieldInstances"]
            .as_array()
            .unwrap()
            .last()
            .unwrap()["__value"],
        ""
    );
    assert!(p.field_value_errors(K, None, uid).unwrap().is_empty());
    p.set_field_editor_value(K, None, uid, json!("123"))
        .unwrap();
    assert_eq!(
        p.level(K).unwrap()["fieldInstances"]
            .as_array()
            .unwrap()
            .last()
            .unwrap()["__value"],
        "123"
    );
}

#[test]
fn editor_field_errors_report_missing_files_and_lost_references() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("missing-field-file.txt");
    assert!(!missing.exists());
    let mut p = Project::new();
    let path = p
        .add_field_definition(None, "File", "FilePath", false)
        .unwrap();
    p.set_field_editor_value(K, None, path, json!(missing.to_string_lossy()))
        .unwrap();
    assert_eq!(
        p.field_value_errors(K, None, path).unwrap(),
        vec!["File not found"]
    );
    let reference = p
        .add_field_definition(None, "Ref", "EntityRef", false)
        .unwrap();
    // Existing files can contain a reference whose target was removed externally.
    p.level_mut(K).unwrap()["fieldInstances"][1]["realEditorValues"] =
        json!([{"id":"V_String","params":["missing-iid"]}]);
    p.level_mut(K).unwrap()["fieldInstances"][1]["__value"] =
        json!({"entityIid":"missing-iid","layerIid":"?","levelIid":"?","worldIid":"?"});
    assert_eq!(
        p.field_value_errors(K, None, reference).unwrap(),
        vec!["Lost reference!"]
    );
}

#[test]
fn resolved_entity_diagnostics_agree_with_detailed_field_errors() {
    let directory = tempfile::tempdir().unwrap();
    let missing = directory.path().join("target.txt");
    let mut p = Project::new();
    p.add_layer("Actors", "Entities", 16).unwrap();
    let actor = p.add_entity_def("Actor", 16, 16).unwrap();
    let target = p.add_entity_def("Target", 16, 16).unwrap();
    let points = p
        .add_field_definition(Some(actor), "Points", "Point", true)
        .unwrap();
    let file = p
        .add_field_definition(Some(actor), "File", "FilePath", false)
        .unwrap();
    let reference = p
        .add_field_definition(Some(actor), "Target", "EntityRef", false)
        .unwrap();
    p.update_field_definition(points, &json!({"arrayMinLength":2,"canBeNull":false}))
        .unwrap();
    p.update_field_definition(
        reference,
        &json!({"allowedRefs":"OnlyTags","allowedRefTags":["Linkable"]}),
    )
    .unwrap();
    p.add_entity(K, 0, actor, 8, 8).unwrap();
    p.add_entity(K, 0, target, 24, 8).unwrap();
    let entities = p.layer_mut(K, 0).unwrap()["entityInstances"]
        .as_array_mut()
        .unwrap();
    let iid = entities[0]["iid"].as_str().unwrap().to_owned();
    let target_iid = entities[1]["iid"].clone();
    let fields = &mut entities[0]["fieldInstances"];
    fields[0]["__value"] = json!([null]);
    fields[1]["__value"] = json!(missing);
    fields[2]["__value"] = json!({"entityIid":target_iid});
    let has_errors = |p: &Project| {
        let entity = p.entity_by_iid(&iid).unwrap().entity;
        let definition = &p.json["defs"]["entities"][0];
        p.entity_has_field_value_errors(entity, definition)
    };
    let errors = |p: &Project, uid| p.field_value_errors(K, Some(&iid), uid).unwrap();

    assert!(has_errors(&p));
    assert_eq!(errors(&p, points), ["Array too short", "Value required"]);
    assert_eq!(errors(&p, file), ["File not found"]);
    assert_eq!(errors(&p, reference), ["Invalid ref tags"]);

    p.layer_mut(K, 0).unwrap()["entityInstances"][0]["fieldInstances"][0]["__value"] =
        json!([{"cx":0,"cy":0},{"cx":1,"cy":1}]);
    std::fs::write(&missing, "exists").unwrap();
    assert!(errors(&p, points).is_empty());
    assert!(errors(&p, file).is_empty());
    assert!(has_errors(&p));

    p.json["defs"]["entities"][1]["tags"] = json!(["Linkable"]);
    assert!(errors(&p, reference).is_empty());
    assert!(!has_errors(&p));
}

#[test]
fn batched_reference_diagnostics_follow_an_external_target_through_undo() {
    let mut p = Project::new();
    p.add_layer("Actors", "Entities", 16).unwrap();
    let actor = p.add_entity_def("Actor", 16, 16).unwrap();
    let fields = ["FirstTarget", "SecondTarget"].map(|name| {
        let field = p
            .add_field_definition(Some(actor), name, "EntityRef", false)
            .unwrap();
        p.update_field_definition(field, &json!({"canBeNull":false}))
            .unwrap();
        field
    });
    let other_world = p.add_world("Other").unwrap();
    let source = p.level_keys()[0];
    let target = p
        .add_level(Some(other_world), "Destination", 256, 256)
        .unwrap();
    p.add_entity(source, 0, actor, 8, 8).unwrap();
    p.add_entity(target, 0, actor, 8, 8).unwrap();
    let source_iid = p.layer(source, 0).unwrap()["entityInstances"][0]["iid"]
        .as_str()
        .unwrap()
        .to_owned();
    let target_iid = p.layer(target, 0).unwrap()["entityInstances"][0]["iid"].clone();
    for field in fields {
        p.set_field_value(
            source,
            Some(&source_iid),
            field,
            json!({"entityIid":target_iid}),
        )
        .unwrap();
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("References.ldtk");
    p.set_external_levels(true).unwrap();
    p.save(&path).unwrap();
    let mut p = Project::load(path).unwrap();
    assert_eq!(p.external_levels.len(), 2);

    let has_errors = |p: &Project| {
        let entity = p.entity_by_iid(&source_iid).unwrap().entity;
        let definition = &p.json["defs"]["entities"][0];
        let mut check = p.entity_field_validator();
        let result = check(entity, definition);
        assert_eq!(result, check(entity, definition));
        assert_eq!(result, p.entity_has_field_value_errors(entity, definition));
        result
    };
    assert!(!has_errors(&p));

    let mut history = ldtk_core::History::default();
    history.begin_project(&p);
    assert!(p.remove_entity(target, 0, 0).unwrap());
    assert!(history.commit(&p));
    assert!(has_errors(&p));
    assert!(history.undo(&mut p));
    assert!(!has_errors(&p));
}

#[test]
fn enum_identifiers_are_ascii_while_display_names_are_free_text() {
    let mut p = Project::new();
    let uid = p
        .add_enum_definition("Weather_2", &["_Rain1", "Sunny"])
        .unwrap();
    let field = p
        .add_field_definition(None, "Sky", "LocalEnum.Weather_2", false)
        .unwrap();
    p.set_field_value(K, None, field, json!("_Rain1")).unwrap();
    let def = &mut p.json["defs"]["enums"][0];
    def["levelEditor"]["displayName"] = json!("天气");
    def["values"][0]["levelEditor"]["displayName"] = json!("小雨 🌧");
    let before = p.json.clone();
    for name in [
        "天气",
        "ABC中",
        "été",
        "雨_RAIN",
        "1Rain",
        "a-b",
        "a b",
        "ＲＡＩＮ",
        "_☀",
    ] {
        assert!(p.add_enum_definition(name, &[]).is_err());
        assert!(p.add_enum_definition("Other", &[name]).is_err());
        assert!(
            p.update_enum_definition(uid, &json!({"identifier":name}))
                .is_err()
        );
        assert!(
            p.rename_enum_value_from_editor(uid, "_Rain1", name)
                .is_err()
        );
        assert!(p.rename_enum_value(uid, "_Rain1", name).is_err());
        let mut data = p.copy_definition("enums", uid).unwrap();
        data.value["values"][0]["id"] = json!(name);
        assert!(p.paste_definition(&data, None).is_err());
        assert!(
            p.update_enum_definition(uid, &json!({"values":data.value["values"]}))
                .is_err()
        );
        assert_eq!(p.json, before);
    }
    let data = p.copy_definition("enums", uid).unwrap();
    p.paste_definition(&data, None).unwrap();
    p.rename_enum_value_from_editor(uid, "_Rain1", "Rain_2")
        .unwrap();
    assert_eq!(
        p.level(K).unwrap()["fieldInstances"][0]["__value"],
        "Rain_2"
    );
    assert_eq!(
        p.json["defs"]["enums"][0]["values"][0]["levelEditor"]["displayName"],
        "小雨 🌧"
    );
}

#[test]
fn checked_names_cover_nested_paste_palette_and_field_writes() {
    let mut p = Project::new();
    let l = p.add_layer("Grid", "IntGrid", 16).unwrap();
    let actor = p.add_entity_def("Actor", 16, 16).unwrap();
    p.add_field_definition(Some(actor), "Key", "String", false)
        .unwrap();
    let mut clip = p.copy_definition("entities", actor).unwrap();
    clip.value["fieldDefs"][0]["identifier"] = json!("任务");
    let checked = p
        .add_field_definition(None, "Lookup", "String", false)
        .unwrap();
    let free = p
        .add_field_definition(None, "Note", "String", false)
        .unwrap();
    p.update_field_definition(checked, &json!({"levelEditor":{"identifierOnly":true}}))
        .unwrap();
    p.set_field_value(K, None, checked, json!("_Key2")).unwrap();
    p.set_field_value(K, None, free, json!("普通中文")).unwrap();
    p.add_enum_definition("Weather", &["Light_Rain", "Clear"])
        .unwrap();
    let sky = p
        .add_field_definition(None, "Sky", "LocalEnum.Weather", false)
        .unwrap();
    p.set_field_value(K, None, sky, json!("Clear")).unwrap();
    let original = p.json.clone();
    for v in ["Light雨Rain", "晴朗", "Light Rain", "123", "A-B"] {
        assert!(
            p.set_field_editor_value(K, None, checked, json!(v))
                .is_err()
        );
        assert!(p.set_field_editor_value(K, None, sky, json!(v)).is_err());
        assert!(p.set_field_default(sky, json!(v)).is_err());
        assert!(
            p.update_layer_properties(l, &json!({"intGridValues":[{"value":1,"identifier":v}]}))
                .is_err()
        );
        assert!(
            p.update_layer_properties(
                l,
                &json!({"intGridValuesGroups":[{"uid":2,"identifier":v}]})
            )
            .is_err()
        );
    }
    assert!(p.paste_definition(&clip, None).is_err());
    assert_eq!(p.json, original);
    p.set_field_editor_value(K, None, checked, json!(""))
        .unwrap();
    p.set_field_value(K, None, sky, json!("Light_Rain"))
        .unwrap();
}

#[test]
fn identifier_mode_checks_the_final_default_without_rewriting_user_values() {
    let mut p = Project::new();
    let uid = p
        .add_field_definition(None, "Key", "String", false)
        .unwrap();
    p.set_field_default(uid, json!("中文")).unwrap();
    let checked = json!({"identifierOnly":true,"displayName":"引用"});
    let before = p.json.clone();
    assert!(
        p.update_field_definition(uid, &json!({"levelEditor":checked}))
            .is_err()
    );
    assert_eq!(p.json, before);
    let patch = |mode: &Value, text: &str| json!({"levelEditor":mode, "defaultOverride":{"id":"V_String","params":[text]}});
    assert!(
        p.update_field_definition(uid, &patch(&checked, "bad key"))
            .is_err()
    );
    assert_eq!(p.json, before);
    p.update_field_definition(uid, &patch(&checked, "Valid_1"))
        .unwrap();
    assert_eq!(
        p.json["levels"][0]["fieldInstances"][0]["__value"],
        "Valid_1"
    );
    p.update_field_definition(uid, &patch(&json!({"displayName":"文字"}), "中文"))
        .unwrap();
    assert_eq!(p.json["levels"][0]["fieldInstances"][0]["__value"], "中文");
}
