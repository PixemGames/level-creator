use ldtk_core::{
    Project,
    clipboard::{ClipboardData, ClipboardKind},
};
use serde_json::json;

#[test]
#[ignore = "manual auto-rule group paste performance comparison"]
fn benchmark_large_auto_rule_group_paste() {
    use std::time::{Duration, Instant};

    let mut project = Project::new();
    let key = project.level_keys()[0];
    let (width, height) = (128, 96);
    project
        .resize_level(key, width * 16, height * 16, 0, 0)
        .unwrap();
    let source = project.add_layer("Rules", "IntGrid", 16).unwrap();
    project.add_layer("Art", "Tiles", 16).unwrap();
    let group = project.add_auto_rule_group(source, "Template").unwrap();
    project.add_auto_rule(source, group, 1).unwrap();
    let mut data = project.copy_auto_rule(source, group, None).unwrap();
    data.value["active"] = json!(false);
    let mut rule = data.value["rules"][0].clone();
    rule["extension"] = json!({"preserve":true});
    let rule_count = 64;
    data.value["rules"] = json!(vec![rule; rule_count]);
    let tiles = (0..width * height)
        .map(|index| json!({"px":[index % width * 16,index / width * 16],"t":0,"src":[0,0],"f":0}))
        .collect::<Vec<_>>();
    project.layer_mut(key, 0).unwrap()["gridTiles"] = json!(tiles);
    project.json["extension"]["lastUid"] = json!({"uid":1024});
    project.json["nextUid"] = json!(1);

    let mut times = [Duration::ZERO; 5];
    for time in &mut times {
        let mut edited = project.clone();
        let start = Instant::now();
        assert_eq!(
            edited
                .paste_auto_rule_group(source, &data, Some(group))
                .unwrap(),
            1025
        );
        *time = start.elapsed();
        let pasted = &edited.layer_def(source).unwrap()["autoRuleGroups"][1];
        let rules = pasted["rules"].as_array().unwrap();
        assert_eq!(pasted["uid"], 1025);
        assert_eq!(rules.len(), rule_count);
        for (index, rule) in rules.iter().enumerate() {
            assert_eq!(rule["uid"], 1026 + index);
            assert_eq!(rule["extension"], json!({"preserve":true}));
        }
        assert_eq!(edited.json["nextUid"], 1026 + rule_count);
        assert_eq!(
            edited.layer(key, 0).unwrap()["gridTiles"],
            project.layer(key, 0).unwrap()["gridTiles"]
        );
    }
    times.sort_unstable();
    eprintln!(
        "Large auto-rule group paste: median {:?}; samples {times:?}",
        times[2]
    );
}

#[test]
fn rule_group_paste_allocates_uids_at_the_limit_and_rolls_back_overflow() {
    let mut project = Project::new();
    let layer = project.add_layer("Rules", "IntGrid", 16).unwrap();
    let group = project.add_auto_rule_group(layer, "Template").unwrap();
    project.add_auto_rule(layer, group, 1).unwrap();
    project.add_auto_rule(layer, group, 1).unwrap();
    let data = project.copy_auto_rule(layer, group, None).unwrap();
    let limit = i64::from(i32::MAX);

    project.json["nextUid"] = json!(limit - 2);
    let original = project.json.clone();
    let error = project
        .paste_auto_rule_group(layer, &data, Some(group))
        .unwrap_err();
    assert!(error.to_string().contains("UID overflow"));
    assert_eq!(project.json, original);

    project.json["nextUid"] = json!(limit - 3);
    let uid = project
        .paste_auto_rule_group(layer, &data, Some(group))
        .unwrap();
    let pasted = &project.layer_def(layer).unwrap()["autoRuleGroups"][1];
    assert_eq!(uid, limit - 3);
    assert_eq!(pasted["rules"][0]["uid"], limit - 2);
    assert_eq!(pasted["rules"][1]["uid"], limit - 1);
    assert_eq!(project.json["nextUid"], limit);
}

#[test]
fn exact_upstream_envelope_is_readable_with_crlf_and_rejects_foreign_text() {
    let d = ClipboardData {
        kind: ClipboardKind::EntityDef,
        value: json!({"uid":7,"identifier":"Actor"}),
    };
    let raw = d.encode("1.5.3").unwrap();
    assert_eq!(
        raw,
        "LDtk 1.5.3 clipboard\n----\nCEntityDef\n----\n{\"uid\":7,\"identifier\":\"Actor\"}"
    );
    assert_eq!(
        ClipboardData::decode(&raw.replace('\n', "\r\n")).unwrap(),
        d
    );
    assert!(ClipboardData::decode("{\"uid\":7}").is_err());
    assert!(ClipboardData::decode("LDtk 1.5.3 clipboard\n----\nUnknown\n----\n{}").is_err());
}
#[test]
fn copied_definitions_and_fields_regenerate_nested_uids_and_keep_metadata() {
    let mut p = Project::new();
    let actor = p.add_entity_def("Actor", 16, 16).unwrap();
    let field = p
        .add_field_definition(Some(actor), "Health", "Int", false)
        .unwrap();
    p.json["defs"]["entities"][0]["custom"] = json!({"future":true});
    let copied = p.copy_definition("entities", actor).unwrap();
    let copy = p.paste_definition(&copied, Some(actor)).unwrap();
    assert_ne!(copy, actor);
    let defs = p.json["defs"]["entities"].as_array().unwrap();
    assert_eq!(defs[1]["custom"], json!({"future":true}));
    assert_eq!(defs[1]["identifier"], "Actor2");
    assert_ne!(defs[1]["fieldDefs"][0]["uid"], field);
    let clip = p.copy_field_definition(field).unwrap();
    let new = p
        .paste_field_definition(Some(actor), &clip, Some(field))
        .unwrap();
    assert_ne!(field, new);
    assert_eq!(
        p.json["defs"]["entities"][0]["fieldDefs"][1]["identifier"],
        "Health2"
    );
    let before = p.json.clone();
    let mut bad = copied.clone();
    bad.value["tilesetId"] = json!(9999);
    assert!(p.paste_definition(&bad, None).is_err());
    assert_eq!(p.json, before);
}
#[test]
fn layer_rule_and_group_clipboards_are_atomic_and_remap_every_owned_uid() {
    let mut p = Project::new();
    let layer = p.add_layer("Ground", "IntGrid", 16).unwrap();
    let group = p.add_auto_rule_group(layer, "Walls").unwrap();
    let rule = p.add_auto_rule(layer, group, 1).unwrap();
    p.update_auto_rule(
        layer,
        group,
        rule,
        &json!({"pattern":[1],"futureRuleData":{"a":true}}),
    )
    .unwrap();
    let clip = p.copy_auto_rule(layer, group, None).unwrap();
    let new_group = p.paste_auto_rule(layer, group, &clip, Some(group)).unwrap();
    assert_ne!(new_group, group);
    let groups = p.layer_def(layer).unwrap()["autoRuleGroups"]
        .as_array()
        .unwrap();
    assert_eq!(groups.len(), 2);
    assert_ne!(groups[1]["rules"][0]["uid"], rule);
    assert_eq!(groups[1]["rules"][0]["futureRuleData"], json!({"a":true}));
    let clip = p.copy_auto_rule(layer, group, Some(rule)).unwrap();
    let new_rule = p.paste_auto_rule(layer, group, &clip, Some(rule)).unwrap();
    assert_ne!(rule, new_rule);
    assert_eq!(
        p.layer_def(layer).unwrap()["autoRuleGroups"][0]["rules"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let layer_clip = p.copy_definition("layers", layer).unwrap();
    let new_layer = p.paste_definition(&layer_clip, Some(layer)).unwrap();
    assert_ne!(new_layer, layer);
    assert_eq!(p.layer(p.level_keys()[0], 1).unwrap()["intGridCsv"][0], 0);
}
#[test]
fn rule_group_and_layer_clips_apply_source_rule_tidy_before_pasting() {
    let mut project = Project::new();
    let source = project.add_layer("Values", "IntGrid", 16).unwrap();
    let layer = project.add_layer("Result", "AutoLayer", 16).unwrap();
    project.json["defs"]["tilesets"] = json!([{"uid":400,"tileGridSize":16,"pxWid":64,"pxHei":32}]);
    project
        .update_layer_properties(layer, &json!({"autoSourceLayerDefUid":source}))
        .unwrap();
    project.assign_tileset(layer, 400).unwrap();
    let group = project.add_auto_rule_group(layer, "Walls").unwrap();
    let first = project.add_auto_rule(layer, group, 3).unwrap();
    let second = project.add_auto_rule(layer, group, 1).unwrap();
    project
        .update_auto_rule(
            layer,
            group,
            first,
            &json!({"pattern":[0,0,0,0,1,0,0,0,0],"tileRectsIds":[[0]],"flipX":true,
                "flipY":true,"checker":"Horizontal","xModulo":1,"yModulo":2,
                "outOfBoundsValue":99,"extension":{"preserve":true}}),
        )
        .unwrap();
    project
        .update_auto_rule(layer, group, second, &json!({"outOfBoundsValue":1}))
        .unwrap();
    let before = project.json.clone();

    let single = project.copy_auto_rule(layer, group, Some(first)).unwrap();
    let group_clip = project.copy_auto_rule(layer, group, None).unwrap();
    let layer_clip = project.copy_definition("layers", layer).unwrap();
    let remap = project
        .remap_rule_group_clipboard(layer, group, "Remapped", &[(1, 2)].into(), [1, 0])
        .unwrap();
    let mut expected = project.layer_def(layer).unwrap()["autoRuleGroups"][0]["rules"][0].clone();
    for (key, val) in [
        ("size", json!(1)),
        ("pattern", json!([1])),
        ("flipX", json!(false)),
        ("flipY", json!(false)),
        ("checker", json!("Vertical")),
        ("outOfBoundsValue", serde_json::Value::Null),
    ] {
        expected[key] = val;
    }
    assert_eq!(single.value, expected);
    assert_eq!(group_clip.value["rules"][0], expected);
    assert_eq!(group_clip.value["rules"][1]["outOfBoundsValue"], 1);
    assert_eq!(layer_clip.value["autoRuleGroups"][0], group_clip.value);
    assert_eq!(remap.value["rules"][0]["size"], 1);
    assert_eq!(remap.value["rules"][0]["pattern"], json!([2]));
    assert_eq!(remap.value["rules"][0]["tileRectsIds"], json!([[1]]));
    assert_eq!(remap.value["rules"][1]["outOfBoundsValue"], 2);
    assert_eq!(project.json, before);

    let duplicate = project
        .paste_auto_rule(layer, group, &single, Some(first))
        .unwrap();
    expected["uid"] = json!(duplicate);
    assert_eq!(
        project.layer_def(layer).unwrap()["autoRuleGroups"][0]["rules"][1],
        expected
    );
}

#[test]
fn paste_keeps_stamp_cells_together_and_respects_current_rule_data() {
    let mut p = Project::new();
    let layer = p.add_layer("Ground", "IntGrid", 16).unwrap();
    let group = p.add_auto_rule_group(layer, "Walls").unwrap();
    let rule = p.add_auto_rule(layer, group, 1).unwrap();
    let mut clip = p.copy_auto_rule(layer, group, Some(rule)).unwrap();
    clip.value["tileMode"] = json!("Stamp");
    clip.value["tileIds"] = json!([1, null, 3]);
    clip.value.as_object_mut().unwrap().remove("tileRectsIds");
    for (current, expected) in [
        (None, json!([[1, null, 3]])),
        (Some(json!([])), json!([[1, null, 3]])),
        (Some(json!([[2, null, 4]])), json!([[2, null, 4]])),
    ] {
        if let Some(rects) = current {
            clip.value["tileRectsIds"] = rects;
        }
        p.paste_auto_rule(layer, group, &clip, Some(rule)).unwrap();
        let pasted = &p.layer_def(layer).unwrap()["autoRuleGroups"][0]["rules"][1];
        assert_eq!(pasted["tileRectsIds"], expected);
        assert!(pasted.get("tileIds").is_none());
    }
}

#[test]
fn duplicate_remap_preserves_pattern_sign_and_checks_tile_coordinates() {
    let mut p = Project::new();
    let layer = p.add_layer("Ground", "IntGrid", 16).unwrap();
    p.json["defs"]["tilesets"] = json!([{"uid":400,"tileGridSize":16,"pxWid":64,"pxHei":32}]);
    p.assign_tileset(layer, 400).unwrap();
    let group = p.add_auto_rule_group(layer, "Walls").unwrap();
    let rule = p.add_auto_rule(layer, group, 3).unwrap();
    p.update_auto_rule(
        layer,
        group,
        rule,
        &json!({"pattern":[0,-1,0,1,1,0,0,0,0],"tileRectsIds":[[0,null,1]],"outOfBoundsValue":1}),
    )
    .unwrap();
    let uid = p
        .duplicate_rule_group_remapped(layer, group, "Grass", &[(1, 2)].into(), [1, 1])
        .unwrap();
    let copy = p.layer_def(layer).unwrap()["autoRuleGroups"]
        .as_array()
        .unwrap()
        .iter()
        .find(|g| g["uid"] == uid)
        .unwrap();
    assert_eq!(copy["name"], "Grass");
    assert_eq!(
        copy["rules"][0]["pattern"],
        json!([0, -2, 0, 2, 2, 0, 0, 0, 0])
    );
    assert_eq!(copy["rules"][0]["tileRectsIds"], json!([[5, null, 6]]));
    assert_eq!(copy["rules"][0]["outOfBoundsValue"], 2);
    let before = p.json.clone();
    assert!(
        p.duplicate_rule_group_remapped(layer, group, "Invalid", &Default::default(), [-1, 0])
            .is_err()
    );
    assert_eq!(p.json, before);
}

#[test]
fn pasted_auto_layer_resolves_the_destination_grid_and_rejects_wrong_sources() {
    let mut source = Project::new();
    let grid = source.add_layer("Ground", "IntGrid", 16).unwrap();
    let auto = source.add_layer("Walls", "AutoLayer", 16).unwrap();
    source
        .update_layer_properties(auto, &json!({"autoSourceLayerDefUid":grid}))
        .unwrap();
    let clip = source.copy_definition("layers", auto).unwrap();

    let mut wrong = Project::new();
    assert_eq!(wrong.add_layer("Actors", "Entities", 16).unwrap(), grid);
    let before = wrong.json.clone();
    assert!(wrong.paste_definition(&clip, None).is_err());
    assert_eq!(wrong.json, before);

    let mut dest = Project::new();
    assert_eq!(dest.add_layer("Ground", "IntGrid", 32).unwrap(), grid);
    let mut bad = clip.clone();
    bad.value["gridSize"] = json!(0);
    assert!(dest.paste_definition(&bad, Some(grid)).is_err());
    let pasted = dest.paste_definition(&clip, Some(grid)).unwrap();
    assert_eq!(dest.layer_def(pasted).unwrap()["gridSize"], 32);
    let key = dest.level_keys()[0];
    let source_layer = dest.layer(key, 0).unwrap();
    let pasted_layer = dest.layer(key, 1).unwrap();
    assert_eq!(pasted_layer["layerDefUid"], pasted);
    for field in ["__gridSize", "__cWid", "__cHei"] {
        assert_eq!(pasted_layer[field], source_layer[field]);
    }
}

#[test]
fn preview_154_pasting_layer_rejects_missing_blocker_dependencies() {
    let mut source = Project::new();
    let layer = source.add_layer("Auto", "IntGrid", 16).unwrap();
    let blocker = source.add_layer("Blocker", "Tiles", 16).unwrap();
    source
        .update_layer_properties(
            layer,
            &json!({"layerUidsPreventingAutoTilingHere":[blocker]}),
        )
        .unwrap();
    let clip = source.copy_definition("layers", layer).unwrap();
    let mut dest = Project::new();
    let before = dest.json.clone();
    assert!(dest.paste_definition(&clip, None).is_err());
    assert_eq!(dest.json, before);
}
