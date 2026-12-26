use ldtk_core::{History, LevelKey, Project};
use serde_json::json;

const FIRST: LevelKey = LevelKey {
    world: None,
    level: 0,
};

#[test]
fn split_rejects_crossing_bodies_and_waypoints_without_mutation() {
    let mut p = Project::new();
    p.add_layer("Entities", "Entities", 16).unwrap();
    let def = p.add_entity_def("Guard", 32, 16).unwrap();
    let route = p
        .add_field_definition(Some(def), "Patrol", "Point", true)
        .unwrap();
    p.add_entity(FIRST, 0, def, 48, 32).unwrap();
    let id = p.layer(FIRST, 0).unwrap()["entityInstances"][0]["iid"]
        .as_str()
        .unwrap()
        .to_owned();
    p.set_field_value(
        FIRST,
        Some(&id),
        route,
        json!([{"cx":3,"cy":2},{"cx":10,"cy":2}]),
    )
    .unwrap();
    let before = p.json.clone();
    assert_eq!(
        p.split_conflicts(FIRST, true, 64).unwrap()[0].rect,
        [48., 32., 32., 16.]
    );
    let hit = p.split_conflicts(FIRST, true, 128).unwrap();
    assert_eq!(hit[0].path, vec![[56., 40.], [168., 40.]]);
    for cut in [0, 64, 123, 128, 256] {
        assert!(p.split_level(FIRST, true, cut, false, "East").is_err());
        assert_eq!(p.json, before);
    }
    assert!(p.split_conflicts(FIRST, true, 48).unwrap().is_empty());
    let right = p.split_level(FIRST, true, 48, false, "East").unwrap();
    let moved = p.entity_by_iid(&id).unwrap();
    assert_eq!(moved.level, right);
    assert_eq!(moved.entity["px"], json!([0, 32]));
    assert_eq!(
        moved.entity["fieldInstances"][0]["realEditorValues"][1]["params"][0],
        "7,2"
    );
    assert_eq!(moved.entity["fieldInstances"][0]["__value"][1]["cx"], 7);
}

#[test]
fn unequal_disjoint_merge_preserves_tiles_and_zero_fills_gap() {
    let mut p = Project::new();
    p.add_layer("Ground", "IntGrid", 16).unwrap();
    p.resize_level(FIRST, 32, 48, 0, 0).unwrap();
    p.move_level(FIRST, -48, -16, 0).unwrap();
    let b = p.add_level(None, "East", 48, 16).unwrap();
    p.move_level(b, 16, 16, 0).unwrap();
    p.layer_mut(FIRST, 0).unwrap()["intGridCsv"] = json!([1, 2, 3, 4, 5, 6]);
    p.layer_mut(b, 0).unwrap()["intGridCsv"] = json!([7, 8, 9]);
    p.layer_mut(b, 0).unwrap()["gridTiles"] =
        json!([{"px":[16,0],"t":3,"d":[1],"f":2,"src":[0,0]}]);
    let id = p.level(b).unwrap()["iid"].clone();
    let third = p.add_level(None, "Obstacle", 16, 16).unwrap();
    p.move_level(third, 0, 0, 0).unwrap();
    let before = p.json.clone();
    assert!(p.merge_levels(b, FIRST, "East").is_err());
    assert_eq!(p.json, before);
    p.move_level(third, 0, 0, 1).unwrap();
    assert_eq!(p.merge_bounds(b, FIRST).unwrap(), [-48, -16, 112, 48]);
    let merged = p.merge_levels(b, FIRST, "Joined").unwrap();
    assert_eq!(merged, FIRST);
    let l = p.level(merged).unwrap();
    assert_eq!(l["iid"], id);
    assert_eq!(l["identifier"], "Joined");
    let layer = p.layer(merged, 0).unwrap();
    assert_eq!(
        layer["intGridCsv"],
        json!([
            1, 2, 0, 0, 0, 0, 0, 3, 4, 0, 0, 0, 0, 0, 5, 6, 0, 0, 7, 8, 9
        ])
    );
    assert_eq!(layer["gridTiles"][0]["px"], json!([80, 32]));
    assert_eq!(layer["gridTiles"][0]["d"], json!([19]));
    let upper = p.split_level(merged, false, 32, true, "Upper").unwrap();
    assert_eq!(p.level(merged).unwrap()["worldY"], 16);
    assert_eq!(
        p.layer(merged, 0).unwrap()["gridTiles"][0]["px"],
        json!([80, 0])
    );
    assert_eq!(
        p.layer(upper, 0).unwrap()["intGridCsv"]
            .as_array()
            .unwrap()
            .len(),
        14
    );
}

#[test]
fn external_identity_reference_save_and_history_roundtrip() {
    let mut p = Project::new();
    p.enable_multiworlds().unwrap();
    let key = p.level_keys()[0];
    p.add_layer("Actors", "Entities", 16).unwrap();
    let def = p.add_entity_def("Gate", 16, 16).unwrap();
    p.update_entity_definition(def, &json!({"pivotY":1}))
        .unwrap();
    let link = p
        .add_field_definition(Some(def), "Destination", "EntityRef", false)
        .unwrap();
    let gid = p
        .add_field_definition(Some(def), "Gid", "String", false)
        .unwrap();
    let spawn = p
        .add_field_definition(None, "Start", "Point", false)
        .unwrap();
    p.set_field_value(key, None, spawn, json!({"cx":4,"cy":10}))
        .unwrap();
    let outside = p.add_level(key.world, "Cave", 32, 32).unwrap();
    p.move_level(outside, 320, 0, 0).unwrap();
    p.add_entity(outside, 0, def, 0, 16).unwrap();
    p.add_entity(key, 0, def, 64, 176).unwrap();
    let id = |k| {
        p.layer(k, 0).unwrap()["entityInstances"][0]["iid"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let (owner, target) = (id(outside), id(key));
    p.set_field_value(key, Some(&target), gid, json!("from_cave"))
        .unwrap();
    p.set_field_value(outside, Some(&owner), link, json!({"entityIid":target}))
        .unwrap();
    p.set_external_levels(true).unwrap();
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("World.ldtk");
    p.save(&file).unwrap();
    let mut p = Project::load(&file).unwrap();
    let mut history = History::default();
    let keep = p.level(key).unwrap()["iid"].as_str().unwrap().to_owned();
    history.begin_project(&p);
    let lower = p.split_level(key, false, 128, false, "Lower").unwrap();
    assert!(history.commit_partition(&p, keep.clone()));
    assert_eq!(history.next_partition(false), Some(keep.as_str()));
    let verify = |p: &Project, k: LevelKey| {
        let e = p.entity_by_iid(&target).unwrap();
        assert_eq!(e.level, k);
        assert_eq!(e.entity["__worldY"], 176);
        assert_eq!(e.entity["fieldInstances"][1]["__value"], "from_cave");
        let reference = &p.entity_by_iid(&owner).unwrap().entity["fieldInstances"][0]["__value"];
        assert_eq!(reference["entityIid"], target);
        assert_eq!(reference["levelIid"], p.level(k).unwrap()["iid"]);
        assert_eq!(reference["layerIid"], p.layer(k, 0).unwrap()["iid"]);
    };
    verify(&p, lower);
    assert_eq!(
        p.level(lower).unwrap()["fieldInstances"][0]["__value"]["cy"],
        2
    );
    assert!(p.level(key).unwrap()["fieldInstances"][0]["__value"].is_null());
    assert!(history.undo(&mut p));
    verify(&p, key);
    assert!(history.redo(&mut p));
    verify(&p, lower);
    p.save(&file).unwrap();
    let mut p = Project::load(&file).unwrap();
    verify(&p, lower);
    let retired = folder.path().join(
        p.json["worlds"][0]["levels"][lower.level]["externalRelPath"]
            .as_str()
            .unwrap(),
    );
    assert!(retired.is_file());
    history.begin_project(&p);
    p.merge_levels(key, lower, "Joined").unwrap();
    assert_eq!(
        p.level(key).unwrap()["fieldInstances"][0]["__value"],
        json!({"cx":4,"cy":10})
    );
    assert!(history.commit_partition(&p, keep));
    verify(&p, key);
    assert!(history.undo(&mut p));
    verify(&p, lower);
    assert!(history.redo(&mut p));
    verify(&p, key);
    p.save(&file).unwrap();
    assert!(!retired.exists());
    let p = Project::load(&file).unwrap();
    assert_eq!(p.level_keys().len(), 2);
    verify(&p, key);
}

#[test]
fn coarse_background_only_constrains_cuts_when_painted() {
    let mut p = Project::new();
    p.add_layer("Backdrop", "Tiles", 64).unwrap();
    assert!(p.split_conflicts(FIRST, true, 48).unwrap().is_empty());
    p.layer_mut(FIRST, 0).unwrap()["gridTiles"] =
        json!([{"px":[64,64],"d":[5],"src":[0,0],"t":0,"f":0}]);
    let before = p.json.clone();
    let error = p.split_conflicts(FIRST, true, 48).unwrap_err();
    assert!(error.to_string().contains("Align cut to grid: 64"));
    assert!(p.split_level(FIRST, true, 48, false, "East").is_err());
    assert_eq!(before, p.json);
    let east = p.split_level(FIRST, true, 64, false, "East").unwrap();
    assert_eq!(
        p.layer(east, 0).unwrap()["gridTiles"][0]["px"],
        json!([0, 64])
    );
    p.merge_levels(FIRST, east, "Rejoined").unwrap();
    assert_eq!(
        p.layer(FIRST, 0).unwrap()["gridTiles"][0]["px"],
        json!([64, 64])
    );
}

#[test]
fn merging_at_a_fraction_of_an_art_tile_keeps_world_pixels() {
    let mut p = Project::new();
    p.add_layer("Sky", "Tiles", 64).unwrap();
    p.resize_level(FIRST, 48, 32, 0, 0).unwrap();
    let b = p.add_level(None, "B", 128, 128).unwrap();
    p.move_level(b, 48, 16, 0).unwrap();
    p.layer_mut(b, 0).unwrap()["gridTiles"] =
        json!([{"px":[64,0],"d":[1],"src":[0,0],"t":0,"f":0}]);
    p.merge_levels(FIRST, b, "Merged").unwrap();
    let sky = p.layer(FIRST, 0).unwrap();
    assert_eq!(sky["__pxTotalOffsetX"], 48);
    assert_eq!(sky["__pxTotalOffsetY"], 16);
    assert_eq!(sky["gridTiles"][0]["px"], json!([64, 0]));
    assert_eq!(sky["__cWid"], 2);
    let east = p.split_level(FIRST, true, 48, false, "East").unwrap();
    let sky = p.layer(east, 0).unwrap();
    assert_eq!(sky["__pxTotalOffsetX"], 0);
    assert_eq!(sky["gridTiles"][0]["px"], json!([64, 0]));
}

#[test]
fn partition_does_not_replay_stale_local_grid_edits() {
    let mut p = Project::new();
    p.add_layer("Floor", "IntGrid", 16).unwrap();
    let far = p.add_level(None, "Far", 32, 32).unwrap();
    p.move_level(far, 2048, 0, 0).unwrap();
    let mut h = History::default();
    for key in [FIRST, far] {
        h.begin_layer(&p, key, 0);
        p.layer_mut(key, 0).unwrap()["intGridCsv"][0] = json!(1);
        assert!(h.commit(&p));
    }
    let id = p.level(FIRST).unwrap()["iid"].as_str().unwrap().to_owned();
    h.begin_project(&p);
    p.split_level(FIRST, true, 64, false, "East").unwrap();
    assert!(h.commit_partition(&p, id));
    assert!(!h.undo_level(&mut p, FIRST));
    assert!(h.can_undo_level(&p, far));
    assert!(h.undo(&mut p));
    assert_eq!(p.layer(FIRST, 0).unwrap()["intGridCsv"][0], 1);
    assert!(h.undo_level(&mut p, far));
    assert_eq!(p.layer(far, 0).unwrap()["intGridCsv"][0], 0);
}

#[test]
fn playtest_position_follows_content_across_resize_split_merge_and_duplicate() {
    let mut p = Project::new();
    p.add_layer("Ground", "IntGrid", 16).unwrap();
    p.level_mut(FIRST).unwrap()["levelEditor"] = json!({"keep": true});
    p.set_playtest_position(FIRST, Some([144, 10])).unwrap();
    assert!(p.set_playtest_position(FIRST, Some([256, 10])).is_err());
    let position = |p: &Project, key| Project::playtest_position(p.level(key).unwrap());
    // The point in the larger piece can be outside the retained piece's old bounds.
    let right = p.split_level(FIRST, true, 64, false, "Right").unwrap();
    assert_eq!(position(&p, FIRST), None);
    assert_eq!(position(&p, right), Some([80, 10]));
    let joined = p.merge_levels(FIRST, right, "Joined").unwrap();
    assert_eq!(position(&p, joined), Some([144, 10]));
    p.resize_level(joined, 272, 256, 16, 0).unwrap();
    assert_eq!(position(&p, joined), Some([160, 10]));
    let duplicate = p.duplicate_level(joined, "Other").unwrap();
    p.resize_level(joined, 128, 256, 0, 0).unwrap();
    assert_eq!(position(&p, joined), None);
    assert_eq!(
        p.level(joined).unwrap()["levelEditor"],
        json!({"keep":true})
    );
    assert_eq!(position(&p, duplicate), Some([160, 10]));
}

#[test]
fn coarse_cuts_check_external_grid_and_tiles_without_unpacking() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("map.ldtk");
    for kind in ["Tiles", "IntGrid"] {
        let mut p = Project::new();
        p.add_layer("Coarse", kind, 64).unwrap();
        let east = p.add_level(None, "East", 256, 256).unwrap();
        if kind == "Tiles" {
            p.layer_mut(east, 0).unwrap()["gridTiles"] =
                json!([{"px":[64,64],"d":[5],"src":[0,0],"t":0,"f":0}]);
        } else {
            p.paint_int_grid(east, 0, 1, 1, 1).unwrap();
        }
        p.set_external_levels(true).unwrap();
        p.save(&path).unwrap();
        let mut loaded = Project::load(&path).unwrap();
        assert!(loaded.split_conflicts(FIRST, true, 48).unwrap().is_empty());
        assert!(loaded.split_conflicts(east, true, 48).is_err());
        // One idle sweep marks recently accessed documents, the next evicts them.
        assert_eq!(
            loaded.external_levels.release_unused() + loaded.external_levels.release_unused(),
            0
        );
    }
}

#[test]
fn damaged_point_data_cannot_be_silently_removed_or_panic_during_a_split() {
    for field in [
        json!({"__type":"Array<Point>","__value":{"cx":1,"cy":2}}),
        json!({"__type":"Point","__value":{"cx":1,"cy":2},"realEditorValues":[{"id":"V_String","params":[]}]}),
    ] {
        let mut p = Project::new();
        p.level_mut(FIRST).unwrap()["fieldInstances"] = json!([field]);
        let original = p.json.clone();
        assert!(p.split_level(FIRST, true, 128, false, "Right").is_err());
        assert_eq!(p.json, original);
    }
}

#[test]
fn corrupt_offsets_and_entity_extents_do_not_break_cut_preview() {
    let mut p = Project::new();
    p.add_layer("Actors", "Entities", 16).unwrap();
    let def = p.add_entity_def("Guard", 16, 16).unwrap();
    p.add_entity(FIRST, 0, def, 48, 32).unwrap();
    let layer = p.layer_mut(FIRST, 0).unwrap();
    layer["__pxTotalOffsetX"] = json!(i64::MAX);
    assert!(p.split_conflicts(FIRST, true, 128).is_err());
    let layer = p.layer_mut(FIRST, 0).unwrap();
    layer["__pxTotalOffsetX"] = json!(0);
    layer["entityInstances"][0]["width"] = json!(-1);
    assert!(p.split_conflicts(FIRST, true, 128).is_err());
    let mut p = Project::new();
    p.add_layer("Coarse", "Tiles", 64).unwrap();
    p.layer_mut(FIRST, 0).unwrap()["pxOffsetX"] = json!(i64::MIN);
    assert!(p.split_conflicts(FIRST, true, 48).is_err());
}

#[test]
fn zero_width_cannot_hide_a_negative_grid_height() {
    let mut p = Project::new();
    p.add_layer("Floor", "IntGrid", 16).unwrap();
    let grid = p.layer_mut(FIRST, 0).unwrap();
    grid["__cWid"] = json!(0);
    grid["__cHei"] = json!(-1);
    grid["intGridCsv"] = json!([]);
    let before = p.json.clone();
    assert!(p.split_level(FIRST, true, 128, false, "East").is_err());
    assert_eq!(p.json, before);
}
