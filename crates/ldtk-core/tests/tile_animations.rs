use ldtk_core::{History, Project, TilesetRemap};
use serde_json::{Value, json};
use std::path::Path;

fn setup() -> (Project, i64) {
    let mut p = Project::new();
    let uid = p.add_tileset(Path::new("water.png"), 16, 64, 32).unwrap();
    (p, uid)
}
fn water(uid: i64, base: i64) -> Value {
    json!({"tilesetUid":uid,"baseTileId":base,"startMode":"Directional","direction":"Down","cellsPerCycle":4,
        "frames":[{"tileId":4,"durationMs":100},{"tileId":4,"durationMs":240},{"tileId":7,"durationMs":600}]})
}

#[test]
fn crop_confirms_and_remaps_every_animation_reference_in_one_undo() {
    let (mut p, uid) = setup();
    p.json["levelEditor"] = json!({"version":1,"tileAnimations":[water(uid,0),water(uid,7)]});
    let mut history = History::default();
    let before = p.json.clone();
    let patch = json!({"pxWid":32});
    assert!(
        p.update_tileset_definition_with_policy(uid, &patch, TilesetRemap::AtlasCoordinates, false)
            .is_err()
    );
    assert_eq!(p.json, before);
    history.begin_project(&p);
    let lost = p
        .update_tileset_definition_with_policy(uid, &patch, TilesetRemap::AtlasCoordinates, true)
        .unwrap();
    assert_eq!(lost, 5);
    let defs = &p.json["levelEditor"]["tileAnimations"];
    assert_eq!(defs.as_array().unwrap().len(), 1);
    assert_eq!(
        defs[0]["frames"],
        json!([{"tileId":2,"durationMs":100},{"tileId":2,"durationMs":240}])
    );
    assert!(history.commit(&p));
    assert!(history.undo(&mut p));
    assert_eq!(p.json, before);
    assert!(history.redo(&mut p));
    assert_eq!(
        p.json["levelEditor"]["tileAnimations"][0]["frames"][1]["tileId"],
        2
    );
}

#[test]
fn duplicate_copies_only_recognized_records_and_delete_preserves_opaque_json() {
    let (mut p, uid) = setup();
    let opaque =
        json!({"tilesetUid":uid,"baseTileId":1,"startMode":"Future","nested":{"tilesetUid":uid}});
    p.json["levelEditor"] =
        json!({"version":1,"extra":{"tilesetUid":uid},"tileAnimations":[water(uid,0),opaque]});
    let new_uid = p
        .duplicate_definition("tilesets", uid, "WaterCopy")
        .unwrap();
    assert_eq!(
        p.json["levelEditor"]["tileAnimations"],
        json!([water(uid, 0), opaque, water(new_uid, 0)])
    );
    p.remove_definition("tilesets", new_uid).unwrap();
    assert_eq!(
        p.json["levelEditor"]["tileAnimations"],
        json!([water(uid, 0), opaque])
    );
    let before = p.json.clone();
    assert!(p.remove_definition("tilesets", uid).is_err());
    assert_eq!(p.json, before);
}

#[test]
fn unknown_payload_is_opaque_through_save_as_and_backup() {
    let dir = tempfile::tempdir().unwrap();
    let (mut p, uid) = setup();
    let future = json!({"version":2,"tileAnimations":[{"tilesetUid":uid,"relPath":"water.png","baseTileId":0}]});
    p.json["levelEditor"] = future.clone();
    p.set_external_levels(true).unwrap();
    let original = dir.path().join("original.ldtk");
    p.save(&original).unwrap();
    let sub = dir.path().join("sub");
    std::fs::create_dir(&sub).unwrap();
    let dest = sub.join("copy.ldtk");
    for style in ["Full", "Compact", "Minified"] {
        p.json["jsonStyle"] = json!(style);
        p.save(&dest).unwrap();
        let copy = Project::load(&dest).unwrap();
        assert_eq!(copy.json["levelEditor"], future);
        assert!(
            copy.external_levels
                .values()
                .all(|l| l.get("levelEditor").is_none())
        );
    }
    let backup = p.backup().unwrap().unwrap().join("copy.ldtk");
    p.json.as_object_mut().unwrap().remove("levelEditor");
    p.save(&dest).unwrap();
    assert_eq!(
        Project::restore_backup(&backup, &dest).unwrap().json["levelEditor"],
        future
    );
}

#[test]
fn staged_edit_reorder_and_delete_preserve_other_atlases_and_extension_fields() {
    use ldtk_core::{AnimationFrame, StartMode, TileAnimation};
    let (mut p, uid) = setup();
    let copy = p.add_tileset(Path::new("other.png"), 16, 64, 32).unwrap();
    let mut anim = TileAnimation {
        display_name: None,
        tileset_uid: uid,
        base_tile_id: 0,
        start_mode: StartMode::RandomStart,
        frames: vec![],
    };
    assert!(p.tile_animations().animations.is_empty());
    p.set_tile_animation(&anim).unwrap();
    assert!(p.json.get("levelEditor").is_none());
    p.json["levelEditor"] = json!({"version":1,"tileAnimations":[],"otherData":[1,2]});
    let untouched = p.json.clone();
    p.set_tile_animation(&anim).unwrap();
    assert_eq!(p.json, untouched);
    p.json["levelEditor"] = json!({"otherData":[1,2]});
    anim.frames.push(AnimationFrame {
        tile_id: 4,
        duration_ms: 100,
    });
    p.set_tile_animation(&anim).unwrap();
    assert_eq!(
        p.json["levelEditor"]["tileAnimations"][0],
        json!({"tilesetUid":uid,"baseTileId":0,"frames":[{"tileId":4,"durationMs":100}],"startMode":"RandomStart"})
    );
    let other = TileAnimation {
        tileset_uid: copy,
        ..anim.clone()
    };
    p.set_tile_animation(&other).unwrap();
    let second = TileAnimation {
        base_tile_id: 1,
        ..anim.clone()
    };
    p.set_tile_animation(&second).unwrap();
    p.reorder_tile_animation(uid, 1, 0).unwrap();
    assert_eq!(
        p.tile_animations().animations,
        vec![second, other, anim.clone()]
    );
    let before = p.json.clone();
    anim.frames[0].duration_ms = 0;
    assert!(p.set_tile_animation(&anim).is_err());
    assert_eq!(p.json, before);
    anim.frames.clear();
    p.set_tile_animation(&anim).unwrap();
    p.remove_tile_animation(copy, 0).unwrap();
    p.remove_tile_animation(uid, 1).unwrap();
    assert_eq!(p.json["levelEditor"]["otherData"], json!([1, 2]));
    assert!(p.json["levelEditor"].get("tileAnimations").is_none());
}

#[test]
fn malformed_or_duplicate_keys_stay_static_and_isolated() {
    let (mut p, uid) = setup();
    let other = p.add_tileset(Path::new("clean.png"), 16, 64, 32).unwrap();
    let mut bad = water(uid, 1);
    bad["frames"][0]["durationMs"] = json!(0);
    let raw = json!([
        water(uid, 0),
        bad,
        water(uid, 2),
        water(uid, 2),
        water(uid, 99)
    ]);
    p.json["levelEditor"] = json!({"version":1,"tileAnimations":raw});
    let report = p.tile_animations();
    assert_eq!(report.animations.len(), 1);
    assert_eq!(report.animations[0].base_tile_id, 0);
    assert_eq!(report.diagnostics.len(), 4);
    assert!(!report.read_only);
    assert!(report.has_unknown_references(uid));
    assert!(!report.has_unknown_references(other));
    assert!(p.remove_tile_animation(uid, 2).is_err());
    let before = p.json.clone();
    let patch = json!({"pxWid":128});
    assert!(
        p.update_tileset_definition_with_policy(uid, &patch, TilesetRemap::TileIds, false)
            .is_err()
    );
    assert_eq!(p.json, before);
    p.update_tileset_definition_with_policy(uid, &patch, TilesetRemap::TileIds, true)
        .unwrap();
    assert_eq!(p.json["levelEditor"]["tileAnimations"], raw);
    let mut history = History::default();
    history.begin_project(&p);
    p.remove_definition_with_animation_loss("tilesets", uid, true)
        .unwrap();
    assert_eq!(
        p.json["levelEditor"]["tileAnimations"],
        json!(raw.as_array().unwrap()[1..])
    );
    assert!(history.commit(&p));
    assert!(history.undo(&mut p));
    assert_eq!(p.json["levelEditor"]["tileAnimations"], raw);
}

#[test]
fn unrecognized_extension_shapes_are_read_only_but_map_edits_and_maintenance_work() {
    let (mut p, uid) = setup();
    let other = p.add_tileset(Path::new("other.png"), 16, 64, 32).unwrap();
    for extension in [
        json!(null),
        json!([]),
        json!({"version":1,"tileAnimations":"unknown"}),
        json!({"version":2,"tileAnimations":[water(uid,0), {"uid":i64::MAX}]}),
    ] {
        p.json["levelEditor"] = extension.clone();
        assert!(p.tile_animations().read_only);
        assert!(p.tile_animations().has_unknown_references(other));
        let before = p.json.clone();
        let patch = json!({"padding":1});
        assert!(
            p.update_tileset_definition_with_policy(uid, &patch, TilesetRemap::TileIds, false)
                .is_err()
        );
        assert_eq!(p.json, before);
        let mut h = History::default();
        h.begin_project(&p);
        p.update_tileset_definition_with_policy(uid, &patch, TilesetRemap::TileIds, true)
            .unwrap();
        assert!(h.commit(&p));
        assert_eq!(p.json["levelEditor"], extension);
        assert!(h.undo(&mut p));
        assert_eq!(p.json, before);
        assert!(p.remove_tile_animation(uid, 0).is_err());
        p.add_layer("MapEdit", "Tiles", 16).unwrap();
        assert_eq!(p.json["levelEditor"], extension);
        let layer_uid = p.json["defs"]["layers"][0]["uid"].as_i64().unwrap();
        p.remove_definition("layers", layer_uid).unwrap();
    }
}

#[test]
fn ids_clear_and_offline_image_preserve_the_expected_frames() {
    let (mut p, uid) = setup();
    p.json["levelEditor"] = json!({"version":1,"tileAnimations":[water(uid,0)]});
    p.json["defs"]["tilesets"][0]["customData"] = json!([{"tileId":0,"data":"water"}]);
    p.remove_tileset_image(uid).unwrap();
    assert_eq!(p.tile_animations().animations.len(), 1);
    p.update_tileset_definition(uid, &json!({"relPath":"new.png","pxWid":64,"pxHei":32}))
        .unwrap();
    assert_eq!(p.json["levelEditor"]["tileAnimations"][0], water(uid, 0));
    assert!(
        p.update_tileset_definition_with_policy(
            uid,
            &json!({"pxWid":32}),
            TilesetRemap::TileIds,
            false
        )
        .is_err()
    );
    let removed = p
        .update_tileset_definition_with_policy(
            uid,
            &json!({"pxWid":32}),
            TilesetRemap::TileIds,
            true,
        )
        .unwrap();
    assert_eq!(removed, 4);
    assert_eq!(
        p.json["defs"]["tilesets"][0]["customData"],
        json!([{"tileId":0,"data":"water"}])
    );
    assert!(p.json["levelEditor"].get("tileAnimations").is_none());
    p.json["levelEditor"] = json!({"version":1,"tileAnimations":[{"tilesetUid":uid,"baseTileId":0,"startMode":"Sync","frames":[{"tileId":1,"durationMs":100}]}]});
    assert_eq!(
        p.update_tileset_definition_with_policy(
            uid,
            &json!({"pxWid":16}),
            TilesetRemap::Clear,
            true
        )
        .unwrap(),
        3
    );
    assert!(p.json["levelEditor"].get("tileAnimations").is_none());
}

#[test]
fn only_v1_object_frames_and_known_start_properties_are_editable() {
    let (mut p, uid) = setup();
    let mut records = Vec::new();
    for (i, frame) in [
        json!([0, 100]),
        json!({"tileId":1,"durationMs":100,"audio":"later"}),
        json!({"tileId":0,"durationMs":2.5}),
    ]
    .into_iter()
    .enumerate()
    {
        records.push(json!({"tilesetUid":uid,"baseTileId":i,"frames":[frame],"startMode":"Sync"}));
    }
    for (i, extra) in [json!({"direction":"Right"}), json!({"future":[1,2]})]
        .into_iter()
        .enumerate()
    {
        let mut raw = json!({"tilesetUid":uid,"baseTileId":3+i,"frames":[{"tileId":1,"durationMs":20}],"startMode":"Sync"});
        raw.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        records.push(raw);
    }
    records.extend([json!(null), json!([uid, 6, "Sync", []])]);
    p.json["levelEditor"] = json!({"version":1,"tileAnimations":records});
    assert_eq!(p.tile_animations().diagnostics.len(), 7);
    assert!(p.tile_animations().animations.is_empty());
    assert_eq!(p.json["levelEditor"]["tileAnimations"], json!(records));
}

#[test]
fn ordered_duplicates_and_static_map_ids_survive_external_save_as_backup_and_reopen() {
    let (mut p, uid) = setup();
    let key = p.level_keys()[0];
    let layer = p.add_layer("Water", "Tiles", 16).unwrap();
    p.assign_tileset(layer, uid).unwrap();
    p.paint_tile(key, 0, 0, 0, 1, [16, 0], 0, false).unwrap();
    p.update_tileset_definition(uid, &json!({"customData":[{"tileId":1,"data":"meta"}]}))
        .unwrap();
    let original = json!({"version":1,"tileAnimations":[water(uid,0),water(uid,1)]});
    p.json["levelEditor"] = original;
    p.reorder_tile_animation(uid, 1, 0).unwrap();
    let expected = json!({"version":1,"tileAnimations":[water(uid,1),water(uid,0)]});
    p.set_external_levels(true).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("water.ldtk");
    p.save(&path).unwrap();
    for style in ["Compact", "Full", "Minified"] {
        p.json["jsonStyle"] = json!(style);
        let dest = dir.path().join(format!("{style}.ldtk"));
        p.save(&dest).unwrap();
        p = Project::load(&dest).unwrap();
        assert_eq!(p.json["levelEditor"], expected);
        assert_eq!(p.tile_animations().animations[0].frames[1].duration_ms, 240);
        assert_eq!(p.layer(key, 0).unwrap()["gridTiles"][0]["t"], 1);
        assert_eq!(p.tileset(uid).unwrap()["customData"][0]["data"], "meta");
        assert!(
            p.external_levels
                .values()
                .all(|l| l.get("levelEditor").is_none())
        );
    }
    let dest = p.path.as_ref().unwrap().clone();
    let backup = p.backup().unwrap().unwrap().join(dest.file_name().unwrap());
    p.remove_tile_animation(uid, 1).unwrap();
    p.save(&dest).unwrap();
    let recovered = Project::restore_backup(backup, dest).unwrap();
    assert_eq!(recovered.json["levelEditor"], expected);
}

#[test]
fn metadata_patch_and_embedded_read_only_tileset_keep_animation_definitions() {
    let (mut p, uid) = setup();
    p.json["levelEditor"] = json!({"version":1,"tileAnimations":[water(uid,0)]});
    let before = p.json["levelEditor"].clone();
    p.update_tileset_definition_with_policy(
        uid,
        &json!({"tags":["wet"]}),
        TilesetRemap::Clear,
        true,
    )
    .unwrap();
    assert_eq!(p.json["levelEditor"], before);
    let embedded = p.ensure_embedded_icons().unwrap();
    let mut anim = p.tile_animations().animations.remove(0);
    anim.tileset_uid = embedded;
    assert!(p.set_tile_animation(&anim).is_err());
    assert_eq!(p.json["levelEditor"], before);
}

#[test]
fn editor_clipboard_duplicate_carries_the_copied_frame_snapshot_to_a_new_uid() {
    use ldtk_core::clipboard::ClipboardData;
    let (mut source, uid) = setup();
    let opaque = json!({"tilesetUid":uid,"baseTileId":2,"startMode":"Future"});
    source.json["levelEditor"] =
        json!({"version":1,"tileAnimations":[water(uid,1),opaque,water(uid,0)]});
    let clip = source.copy_definition("tilesets", uid).unwrap();
    let data = ClipboardData::decode(&clip.encode("1.5.3").unwrap()).unwrap();
    source.remove_tile_animation(uid, 1).unwrap();
    let mut dest = Project::new();
    dest.json["nextUid"] = json!(23);
    let copy = dest.paste_definition(&data, None).unwrap();
    assert_eq!(copy, 23);
    assert_eq!(
        dest.json["levelEditor"]["tileAnimations"],
        json!([water(copy, 1), water(copy, 0)])
    );
    let mut expected = source.tileset(uid).unwrap().clone();
    expected["uid"] = json!(23);
    expected["identifier"] = dest.tileset(copy).unwrap()["identifier"].clone();
    assert_eq!(*dest.tileset(copy).unwrap(), expected);
    // A destination with an incompatible version must not partially install the atlas.
    dest.json["levelEditor"]["version"] = json!(2);
    let before = dest.json.clone();
    assert!(dest.paste_definition(&data, Some(copy)).is_err());
    assert_eq!(dest.json, before);
}

#[test]
fn animation_remap_risk_matches_replacement_and_coordinate_loss() {
    use ldtk_core::AnimationRemapRisk::{LostReferences, UnknownReferences};
    let (mut p, uid) = setup();
    p.json["levelEditor"] = json!({"version":1,"tileAnimations":[water(uid,0)]});
    let risk = |p: &Project, patch, mode| p.animation_remap_risk(uid, &patch, mode).unwrap();
    assert_eq!(
        risk(&p, json!({"pxWid":32}), TilesetRemap::AtlasCoordinates),
        Some(LostReferences)
    );
    assert_eq!(risk(&p, json!({"pxWid":128}), TilesetRemap::TileIds), None);
    p.json["levelEditor"]["version"] = json!(3);
    assert_eq!(
        risk(&p, json!({"relPath":"lava.png"}), TilesetRemap::TileIds),
        Some(UnknownReferences)
    );
    assert_eq!(
        risk(
            &p,
            json!({"relPath":null,"pxWid":0,"pxHei":0}),
            TilesetRemap::AtlasCoordinates
        ),
        None
    );
}

#[test]
fn editor_captions_survive_external_level_saves_without_changing_exported_data() {
    let (mut p, uid) = setup();
    let dir = tempfile::tempdir().unwrap();
    p.set_external_levels(true).unwrap();
    let key = p.level_keys()[0];
    p.add_layer("Actors", "Entities", 16).unwrap();
    let actor = p.add_entity_def("Actor", 16, 16).unwrap();
    p.add_entity(key, 0, actor, 16, 16).unwrap();
    let grid = p.add_layer("Terrain", "IntGrid", 16).unwrap();
    let group = p.add_auto_rule_group(grid, "Edges").unwrap();
    let rule = p.add_auto_rule(grid, group, 1).unwrap();
    p.json["levelEditor"] = json!({"version":1,"tileAnimations":[water(uid,1)]});
    p.json["defs"]["tilesets"][0]["savedSelections"] = json!([{"ids":[0],"mode":"Stamp"}]);
    let export = |project: &Project, name: &str| {
        let out = dir.path().join(name);
        project.export_simplified(&out).unwrap();
        std::fs::read(out.join("Level_0/data.json")).unwrap()
    };
    let before = export(&p, "before");
    p.json["levelEditor"]["tileAnimations"][0]["displayName"] = json!("水面");
    ldtk_core::set_display_name(
        &mut p.json["defs"]["tilesets"][0]["savedSelections"][0],
        "浅水",
    )
    .unwrap();
    let layer = p.iter_entities().next().unwrap().layer_index;
    ldtk_core::set_display_name(
        &mut p.layer_mut(key, layer).unwrap()["entityInstances"][0],
        "入口",
    )
    .unwrap();
    p.set_rule_display_name(grid, group, rule, "上边缘")
        .unwrap();
    let path = dir.path().join("scene.ldtk");
    p.save(&path).unwrap();
    let loaded = Project::load(&path).unwrap();
    assert_eq!(
        loaded.iter_entities().next().unwrap().entity["levelEditor"]["displayName"],
        "入口"
    );
    assert_eq!(
        loaded.tile_animations().animations[0]
            .display_name
            .as_deref(),
        Some("水面")
    );
    assert_eq!(
        loaded.json["defs"]["tilesets"][0]["savedSelections"][0]["levelEditor"]["displayName"],
        "浅水"
    );
    let terrain = loaded.json["defs"]["layers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["uid"] == grid)
        .unwrap();
    assert_eq!(
        terrain["autoRuleGroups"][0]["rules"][0]["levelEditor"]["displayName"],
        "上边缘"
    );
    assert_eq!(before, export(&loaded, "after"));
}
