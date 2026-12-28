use ldtk_core::{History, LevelKey, Project};
use serde_json::json;
const K: LevelKey = LevelKey {
    world: None,
    level: 0,
};

#[test]
fn level_markers_follow_changed_levels_until_save_even_when_undo_restores_their_values() {
    let mut project = Project::new();
    project.json["worldLayout"] = json!("Free");
    let second = project.add_level(None, "Second", 256, 256).unwrap();
    let id = project.level(K).unwrap()["iid"]
        .as_str()
        .unwrap()
        .to_owned();
    let second_id = project.level(second).unwrap()["iid"]
        .as_str()
        .unwrap()
        .to_owned();
    let mut history = History::default();
    history.begin(&project, K);
    project.move_level(K, 32, 0, 0).unwrap();
    assert!(history.commit(&project));
    assert_eq!(
        history.modified_levels(),
        &[id.clone()].into_iter().collect()
    );
    assert!(history.undo_level(&mut project, K));
    assert!(history.modified_levels().contains(&id));
    history.clear_modified_levels();
    assert!(history.modified_levels().is_empty());
    assert!(history.redo_level(&mut project, K));
    assert!(history.modified_levels().contains(&id));
    history.clear_modified_levels();

    history.begin_project(&project);
    project.level_mut(second).unwrap()["identifier"] = json!("Renamed");
    assert!(history.commit(&project));
    assert_eq!(
        history.modified_levels(),
        &[second_id].into_iter().collect()
    );
}

#[test]
fn feedback_bounds_follow_source_expansion_and_do_not_leak_between_transactions() {
    let mut p = Project::new();
    let mut h = History::default();
    h.mark_rect_change([900., 900., 1., 1.]); // no pending edit
    h.begin(&p, K);
    h.mark_rect_change([10., 20., 16., 16.]);
    h.mark_rect_change([30., 5., 16., 16.]);
    p.move_level(K, 4, 0, 0).unwrap();
    assert!(h.commit(&p));
    // The first source rectangle includes x+w; later expansions use x+w-1.
    assert_eq!(
        h.level_change_bounds(&p, K, false),
        Some([10., 5., 35., 31.])
    );
    assert!(h.undo_level(&mut p, K));
    assert_eq!(
        h.level_change_bounds(&p, K, true),
        Some([10., 5., 35., 31.])
    );
    assert!(h.redo_level(&mut p, K));
    h.begin(&p, K);
    h.mark_rect_change([800., 800., 8., 8.]);
    assert!(!h.commit(&p));
    h.begin(&p, K);
    h.mark_rect_change([700., 700., 7., 7.]);
    p.move_level(K, 8, 0, 0).unwrap();
    assert!(h.cancel(&mut p));
    h.begin(&p, K);
    p.move_level(K, 12, 0, 0).unwrap();
    assert!(h.commit(&p));
    assert_eq!(h.level_change_bounds(&p, K, false), None);
}
#[test]
fn feedback_marks_raw_layer_offsets_and_rounds_entity_pivots() {
    let mut p = Project::new();
    let layer_uid = p.add_layer("Actors", "Entities", 16).unwrap();
    p.update_layer_properties(layer_uid, &json!({"pxOffsetX":3,"pxOffsetY":-4}))
        .unwrap();
    let uid = p.add_entity_def("Actor", 17, 19).unwrap();
    p.update_entity_definition(uid, &json!({"pivotX":0.5,"pivotY":0.5}))
        .unwrap();
    p.add_entity(K, 0, uid, 10, 20).unwrap();
    let mut h = History::default();
    h.begin(&p, K);
    h.mark_entity_change(&p, K, 0, &p.layer(K, 0).unwrap()["entityInstances"][0]);
    p.move_level(K, 4, 0, 0).unwrap();
    assert!(h.commit(&p));
    assert_eq!(
        h.level_change_bounds(&p, K, false),
        Some([5., 7., 17., 19.])
    );
    h.begin_layer(&p, K, 0);
    h.mark_grid_change(&p, K, 0, -1, 2);
    p.move_level(K, 8, 0, 0).unwrap();
    assert!(h.commit(&p));
    assert_eq!(
        h.level_change_bounds(&p, K, false),
        Some([-13., 28., 16., 16.])
    );
}
#[test]
fn history_restores_external_documents_and_changed_root_properties_only() {
    let mut p = Project::new();
    let full = p.json["levels"][0].clone();
    p.json["levels"][0]["externalRelPath"] = json!("level.ldtkl");
    p.json["levels"][0]["layerInstances"] = serde_json::Value::Null;
    p.external_levels.insert("level.ldtkl".into(), full);
    let mut h = History::default();
    h.begin(&p, K);
    p.move_level(K, 8, 16, 2).unwrap();
    assert!(h.commit(&p));
    p.json["levels"][0]["future"] = json!("later");
    assert!(h.undo(&mut p));
    assert_eq!(p.level(K).unwrap()["worldX"], 0);
    assert_eq!(p.json["levels"][0]["future"], "later");
    assert!(h.redo(&mut p));
    assert_eq!(p.level(K).unwrap()["worldX"], 8);
}
#[test]
fn bounded_history_discards_oldest_actions_and_keeps_redo_correct() {
    let mut p = Project::new();
    let mut h = History::default();
    for i in 1..=35 {
        h.begin_project(&p);
        p.json["defaultGridSize"] = json!(i);
        assert!(h.commit(&p));
    }
    for _ in 0..30 {
        assert!(h.undo(&mut p));
    }
    assert!(!h.undo(&mut p));
    assert_eq!(p.json["defaultGridSize"], 5);
    for _ in 0..30 {
        assert!(h.redo(&mut p));
    }
    assert_eq!(p.json["defaultGridSize"], 35);
}
#[test]
fn failed_empty_or_unfinished_transactions_do_not_create_actions() {
    let mut p = Project::new();
    let mut h = History::default();
    assert!(!h.commit(&p));
    h.begin_project(&p);
    assert!(!h.commit(&p));
    h.begin_project(&p);
    p.json["defaultGridSize"] = json!(99);
    assert!(h.cancel(&mut p));
    assert_eq!(p.json["defaultGridSize"], 16);
    assert!(!h.can_undo());
}
#[test]
fn level_insertion_after_commit_does_not_redirect_entity_undo() {
    let mut p = Project::new();
    let mut h = History::default();
    h.begin_project(&p);
    p.move_level(K, 20, 40, 0).unwrap();
    h.commit(&p);
    let mut later = p.json["levels"][0].clone();
    later["iid"] = json!("later");
    later["worldX"] = json!(999);
    p.json["levels"].as_array_mut().unwrap().insert(0, later);
    assert!(h.undo(&mut p));
    assert_eq!(p.json["levels"][0]["worldX"], 999);
    assert_eq!(p.json["levels"][1]["worldX"], 0);
}
#[test]
fn mixed_array_edits_follow_unique_ids_through_undo_and_redo() {
    let mut p = Project::new();
    // Projects may carry extension data. A repeated key cannot identify its items.
    let before = json!([
        {"iid":"shared","uid":1,"value":10},
        {"iid":"shared","uid":2,"value":20},
        {"iid":"third","uid":3,"value":30}
    ]);
    let after = json!([
        {"iid":"third","uid":3,"value":31},
        {"iid":"shared","uid":4,"value":40},
        {"iid":"shared","uid":2,"value":20}
    ]);
    p.json["extensionItems"] = before.clone();
    let mut history = History::default();
    history.begin_project(&p);
    p.json["extensionItems"] = after.clone();
    assert!(history.commit(&p));
    // A later update to the unchanged item must follow it across the reorder.
    p.json["extensionItems"][2]["value"] = json!(21);
    let mut expected = before;
    expected[1]["value"] = json!(21);
    assert!(history.undo(&mut p));
    assert_eq!(p.json["extensionItems"], expected);
    let mut expected = after;
    expected[2]["value"] = json!(21);
    assert!(history.redo(&mut p));
    assert_eq!(p.json["extensionItems"], expected);
}

#[test]
fn undo_structural_addition_preserves_later_level() {
    let mut p = Project::new();
    let mut h = History::default();
    h.begin_project(&p);
    p.add_level(None, "Second", 32, 32).unwrap();
    h.commit(&p);
    p.add_level(None, "Later", 32, 32).unwrap();
    assert!(h.undo(&mut p));
    let names: Vec<_> = p.json["levels"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["identifier"].as_str().unwrap())
        .collect();
    assert_eq!(names, vec!["Level_0", "Later"]);
    assert!(h.redo(&mut p));
    assert_eq!(p.json["levels"].as_array().unwrap().len(), 3);
}

#[test]
fn external_history_survives_save_as_and_retains_current_paths_and_metadata() {
    let dir = tempfile::tempdir().unwrap();
    let mut p = Project::new();
    p.set_external_levels(true).unwrap();
    p.save(dir.path().join("first.ldtk")).unwrap();
    let mut h = History::default();
    h.begin(&p, K);
    p.move_level(K, 20, 40, 0).unwrap();
    h.commit(&p);
    p.save(dir.path().join("second.ldtk")).unwrap();
    let path = p.json["levels"][0]["externalRelPath"].clone();
    p.json["levels"][0]["stubFuture"] = json!("keep");
    p.level_mut(K).unwrap()["documentFuture"] = json!("also keep");
    assert!(h.undo(&mut p));
    assert_eq!(p.level(K).unwrap()["worldX"], 0);
    assert_eq!(p.json["levels"][0]["externalRelPath"], path);
    assert_eq!(p.json["levels"][0]["stubFuture"], "keep");
    assert_eq!(p.level(K).unwrap()["documentFuture"], "also keep");
    assert!(h.redo(&mut p));
    assert_eq!(p.level(K).unwrap()["worldX"], 20);
    assert_eq!(p.external_levels.len(), 1);
}

#[test]
fn inline_history_survives_externalization_and_saved_toggle_undo_redo() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("game.ldtk");
    let mut p = Project::new();
    p.save(&path).unwrap();
    let mut h = History::default();
    h.begin(&p, K);
    p.move_level(K, 20, 40, 0).unwrap();
    h.commit(&p);
    h.begin_project(&p);
    p.set_external_levels(true).unwrap();
    h.commit(&p);
    p.save(&path).unwrap();
    assert!(h.undo(&mut p));
    assert_eq!(p.json["externalLevels"], false);
    assert_eq!(p.level(K).unwrap()["worldX"], 20);
    assert!(h.undo(&mut p));
    assert_eq!(p.level(K).unwrap()["worldX"], 0);
    assert!(h.redo(&mut p));
    assert_eq!(p.level(K).unwrap()["worldX"], 20);
    assert!(h.redo(&mut p));
    p.save(&path).unwrap();
    assert_eq!(Project::load(path).unwrap().level(K).unwrap()["worldX"], 20);
}

#[test]
fn external_history_survives_inlining_and_renamed_level_publication() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("game.ldtk");
    let mut p = Project::new();
    p.set_external_levels(true).unwrap();
    p.save(&path).unwrap();
    let mut h = History::default();
    h.begin(&p, K);
    p.level_mut(K).unwrap()["identifier"] = json!("Renamed");
    h.commit(&p);
    p.save(&path).unwrap();
    assert!(h.undo(&mut p));
    assert_eq!(p.level(K).unwrap()["identifier"], "Level_0");
    assert!(h.redo(&mut p));
    p.set_external_levels(false).unwrap();
    assert!(h.undo(&mut p));
    assert_eq!(p.level(K).unwrap()["identifier"], "Level_0");
    assert!(p.external_levels.is_empty());
}

#[test]
fn resource_path_undo_after_save_as_remains_relative_to_new_project_directory() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("moved")).unwrap();
    let mut p = Project::new();
    p.json["defs"]["tilesets"] = json!([{"uid":1,"relPath":"before.png"}]);
    p.save(dir.path().join("first.ldtk")).unwrap();
    let mut h = History::default();
    h.begin_project(&p);
    p.json["defs"]["tilesets"][0]["relPath"] = json!("after.png");
    h.commit(&p);
    p.save(dir.path().join("moved/second.ldtk")).unwrap();
    assert!(h.undo(&mut p));
    assert_eq!(p.json["defs"]["tilesets"][0]["relPath"], "../before.png");
    assert!(h.redo(&mut p));
    assert_eq!(p.json["defs"]["tilesets"][0]["relPath"], "../after.png");
}

#[test]
fn inline_edit_undo_follows_a_level_externalized_after_the_action() {
    let dir = tempfile::tempdir().unwrap();
    let mut p = Project::new();
    let mut h = History::default();
    h.begin(&p, K);
    p.move_level(K, 20, 40, 0).unwrap();
    h.commit(&p);
    p.set_external_levels(true).unwrap();
    p.save(dir.path().join("external.ldtk")).unwrap();
    assert!(h.undo(&mut p));
    assert_eq!(p.level(K).unwrap()["worldX"], 0);
    assert_eq!(p.json["levels"][0]["worldX"], 0);
    assert_eq!(p.external_levels.len(), 1);
    assert!(h.redo(&mut p));
    assert_eq!(p.level(K).unwrap()["worldX"], 20);
}

#[test]
fn deleted_external_level_can_be_undone_and_saved_after_save_as() {
    let dir = tempfile::tempdir().unwrap();
    let mut p = Project::new();
    p.add_level(None, "Second", 32, 32).unwrap();
    p.set_external_levels(true).unwrap();
    p.save(dir.path().join("first.ldtk")).unwrap();
    let original = p.level(K).unwrap().clone();
    let mut h = History::default();
    h.begin_project(&p);
    p.remove_level(K).unwrap();
    h.commit(&p);
    p.save(dir.path().join("second.ldtk")).unwrap();
    assert!(h.undo(&mut p));
    assert_eq!(p.level(K).unwrap(), &original);
    p.save(dir.path().join("second.ldtk")).unwrap();
    assert_eq!(
        p.json["levels"][0]["externalRelPath"],
        "second/Level_0.ldtkl"
    );
    assert!(h.redo(&mut p));
    assert_eq!(p.level_keys().len(), 1);
    assert_eq!(p.level(K).unwrap()["identifier"], "Second");
    assert_eq!(p.external_levels.len(), 1);
}

#[test]
fn level_undo_reverts_selected_level_and_preserves_other_level_redo() {
    let mut p = Project::new();
    let second = p.add_level(None, "Second", 32, 32).unwrap();
    let mut h = History::default();
    h.begin(&p, K);
    p.move_level(K, 10, 0, 0).unwrap();
    h.commit(&p);
    h.begin(&p, second);
    p.move_level(second, 20, 0, 0).unwrap();
    h.commit(&p);
    assert!(h.undo_level(&mut p, K));
    assert_eq!(p.level(K).unwrap()["worldX"], 0);
    assert_eq!(p.level(second).unwrap()["worldX"], 20);
    assert!(h.undo_level(&mut p, second));
    assert!(h.redo_level(&mut p, K));
    assert_eq!(p.level(K).unwrap()["worldX"], 10);
    assert_eq!(p.level(second).unwrap()["worldX"], 0);
    assert!(h.can_redo_level(&p, second));
    assert!(h.redo_level(&mut p, second));
    assert_eq!(p.level(second).unwrap()["worldX"], 20);
}

#[test]
fn layer_history_restores_dependency_output_but_not_unrelated_layers() {
    let mut p = Project::new();
    let active = p.add_layer("Walls", "IntGrid", 16).unwrap();
    let auto = p.add_layer("Auto", "AutoLayer", 16).unwrap();
    let killer = p.add_layer("KillerOutput", "IntGrid", 16).unwrap();
    let unrelated = p.add_layer("Unrelated", "Tiles", 16).unwrap();
    for def in p.json["defs"]["layers"].as_array_mut().unwrap() {
        if def["uid"] == auto {
            def["autoSourceLayerDefUid"] = json!(active);
        }
        if def["uid"] == killer {
            def.as_object_mut()
                .unwrap()
                .remove("layerUidsPreventingAutoTilingHere");
            def["autoTilesKilledByOtherLayerUid"] = json!(active);
        }
    }
    let index = p.level(K).unwrap()["layerInstances"]
        .as_array()
        .unwrap()
        .iter()
        .position(|l| l["layerDefUid"] == active)
        .unwrap();
    let mut h = History::default();
    h.begin_layer(&p, K, index);
    for layer in p.level_mut(K).unwrap()["layerInstances"]
        .as_array_mut()
        .unwrap()
    {
        if layer["layerDefUid"] == active {
            layer["intGridCsv"][0] = json!(1);
        }
        if layer["layerDefUid"] == auto || layer["layerDefUid"] == killer {
            layer["autoLayerTiles"] = json!([{"t":42}]);
        }
        if layer["layerDefUid"] == unrelated {
            layer["future"] = json!("independent");
        }
    }
    assert!(h.commit(&p));
    assert!(h.undo_level(&mut p, K));
    for layer in p.level(K).unwrap()["layerInstances"].as_array().unwrap() {
        if layer["layerDefUid"] == active {
            assert_eq!(layer["intGridCsv"][0], 0);
        }
        if layer["layerDefUid"] == auto || layer["layerDefUid"] == killer {
            assert_eq!(layer["autoLayerTiles"], json!([]));
        }
        if layer["layerDefUid"] == unrelated {
            assert_eq!(layer["future"], "independent");
        }
    }
    assert!(h.redo_level(&mut p, K));
}

#[test]
fn scoped_layer_history_follows_external_save_as_and_level_reordering() {
    let dir = tempfile::tempdir().unwrap();
    let mut p = Project::new();
    p.add_layer("Walls", "IntGrid", 16).unwrap();
    p.add_level(None, "Second", 32, 32).unwrap();
    p.set_external_levels(true).unwrap();
    p.save(dir.path().join("a.ldtk")).unwrap();
    let mut h = History::default();
    h.begin_layer(&p, K, 0);
    p.paint_int_grid(K, 0, 0, 0, 1).unwrap();
    h.commit(&p);
    p.save(dir.path().join("b.ldtk")).unwrap();
    p.json["levels"].as_array_mut().unwrap().swap(0, 1);
    let moved = LevelKey {
        world: None,
        level: 1,
    };
    assert!(h.undo_level(&mut p, moved));
    assert_eq!(p.layer(moved, 0).unwrap()["intGridCsv"][0], 0);
    assert!(h.redo_level(&mut p, moved));
    assert_eq!(p.layer(moved, 0).unwrap()["intGridCsv"][0], 1);
    assert!(p.external_levels.keys().all(|key| key.starts_with("b/")));
}

#[test]
fn source_timeline_capacity_is_independent_for_each_level() {
    let mut p = Project::new();
    let second = p.add_level(None, "Second", 32, 32).unwrap();
    let mut h = History::default();
    h.begin(&p, K);
    p.move_level(K, 1, 0, 0).unwrap();
    h.commit(&p);
    for x in 1..=40 {
        h.begin(&p, second);
        p.move_level(second, x, 0, 0).unwrap();
        h.commit(&p);
    }
    assert!(h.undo_level(&mut p, K));
    assert_eq!(p.level(K).unwrap()["worldX"], 0);
    let mut count = 0;
    while h.undo_level(&mut p, second) {
        count += 1;
    }
    assert_eq!(count, 29);
    assert_eq!(p.level(second).unwrap()["worldX"], 11);
}

#[test]
fn transfer_undo_is_atomic_and_respects_later_destination_edits() {
    let mut p = Project::new();
    p.add_layer("Actors", "Entities", 16).unwrap();
    let def = p.add_entity_def("Actor", 16, 16).unwrap();
    let link = p
        .add_field_definition(None, "Link", "EntityRef", false)
        .unwrap();
    let destination = p.add_level(None, "Second", 64, 64).unwrap();
    let owner = p.add_level(None, "Third", 64, 64).unwrap();
    p.add_entity(K, 0, def, 16, 16).unwrap();
    let id = p.layer(K, 0).unwrap()["entityInstances"][0]["iid"].clone();
    p.set_field_value(owner, None, link, id.clone()).unwrap();
    let mut h = History::default();
    h.begin(&p, K);
    p.transfer_entity(K, 0, 0, destination, 0, 32, 32).unwrap();
    h.commit(&p);

    for (redo, current, empty) in [(false, K, destination), (true, destination, K)] {
        assert!(h.try_level_change(&mut p, K, redo).unwrap());
        assert_eq!(
            p.layer(current, 0).unwrap()["entityInstances"][0]["iid"],
            id
        );
        assert_eq!(p.layer(empty, 0).unwrap()["entityInstances"], json!([]));
        assert_eq!(
            p.level(owner).unwrap()["fieldInstances"][0]["__value"]["levelIid"],
            p.level(current).unwrap()["iid"]
        );
    }
    p.move_entity(destination, 0, 0, 48, 32).unwrap();
    let before = p.json.clone();
    assert!(h.try_level_change(&mut p, K, false).is_err());
    assert_eq!(p.json, before);
    assert!(h.can_undo_level(&p, K));
}

#[test]
fn undo_cut_and_paste_preserves_unrelated_external_links() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("Links.ldtk");
    let mut p = Project::new();
    let dest = p.add_level(None, "Dest", 160, 80).unwrap();
    let idle = p.add_level(None, "Idle", 160, 80).unwrap();
    let observer = p.add_level(None, "Observer", 160, 80).unwrap();
    p.add_layer("Actors", "Entities", 16).unwrap();
    p.add_layer("Triggers", "Entities", 16).unwrap();
    let actor = p.add_entity_def("Actor", 16, 16).unwrap();
    p.update_entity_definition(actor, &json!({"exportToToc":true}))
        .unwrap();
    let links = p
        .add_field_definition(None, "Targets", "EntityRef", true)
        .unwrap();
    for layer in 0..2 {
        p.add_entity(K, layer, actor, 8, 8).unwrap();
    }
    let ids = [0, 1].map(|i| p.layer(K, i).unwrap()["entityInstances"][0]["iid"].clone());
    p.set_field_value(K, None, links, json!(ids)).unwrap();
    p.set_external_levels(true).unwrap();
    // A project under repair may still contain a broken link in a different level.
    let broken = &mut p.level_mut(idle).unwrap()["fieldInstances"][0];
    broken["__value"] = json!([{"entityIid":"missing"}]);
    broken["realEditorValues"] = json!([{"id":"V_String","params":["missing"]}]);
    p.save(&file).unwrap();
    let (mut p, snapshot) = Project::load_with_snapshot(&file).unwrap();
    let idle_path = dir.path().join(
        p.json["levels"][idle.level]["externalRelPath"]
            .as_str()
            .unwrap(),
    );
    let original = std::fs::read(&idle_path).unwrap();
    let revision = p.level_revision(idle);
    let geo = json!([0, 1].map(
        |i| json!({"layerDefUid":p.layer(K,i).unwrap()["layerDefUid"],"origin":[0.,0.],"scale":1.})
    ));
    let group = p.copy_selection_group(K, &[0, 1], [0, 0, 16, 16]).unwrap();
    let mut h = History::default();
    h.begin(&p, K);
    let cut = p.cut_group_for_paste(K, &group).unwrap();
    assert!(h.commit(&p));
    h.begin(&p, dest);
    cut.paste(&mut p, dest, &group, [32., 0.], &geo, false)
        .unwrap();
    assert!(h.commit(&p));
    // Newly added links are absent from the recorded diff but must also be
    // cleared when undoing the paste removes their targets.
    p.set_field_value(observer, None, links, json!(ids))
        .unwrap();
    assert!(p.level_revision(idle) == revision);
    for (level, redo, target) in [
        (dest, false, None),
        (K, false, Some(K)),
        (K, true, None),
        (dest, true, Some(dest)),
    ] {
        assert!(h.try_level_change(&mut p, level, redo).unwrap());
        let values = &p.level(K).unwrap()["fieldInstances"][0]["__value"];
        if let Some(target) = target {
            for (index, id) in ids.iter().enumerate() {
                assert_eq!(values[index]["entityIid"], *id);
                assert_eq!(values[index]["levelIid"], p.level(target).unwrap()["iid"]);
                assert_eq!(
                    values[index]["layerIid"],
                    p.layer(target, index).unwrap()["iid"]
                );
            }
        } else {
            assert_eq!(values, &json!([]));
            assert_eq!(
                p.level(observer).unwrap()["fieldInstances"][0]["__value"],
                json!([])
            );
        }
        assert!(p.level_revision(idle) == revision);
    }
    p.save_with_snapshot_and_progress(&file, Some(&snapshot), |_, _, _, _| {})
        .unwrap();
    assert_eq!(std::fs::read(idle_path).unwrap(), original);
}

#[test]
fn selective_entity_undo_repairs_later_inbound_references() {
    let mut p = Project::new();
    p.add_layer("Actors", "Entities", 16).unwrap();
    let def = p.add_entity_def("Actor", 16, 16).unwrap();
    let field = p
        .add_field_definition(Some(def), "Link", "EntityRef", false)
        .unwrap();
    let second = p.add_level(None, "Second", 64, 64).unwrap();
    p.add_entity(second, 0, def, 16, 16).unwrap();
    let owner = p.layer(second, 0).unwrap()["entityInstances"][0]["iid"]
        .as_str()
        .unwrap()
        .to_owned();
    let mut h = History::default();
    h.begin(&p, K);
    p.add_entity(K, 0, def, 16, 16).unwrap();
    h.commit(&p);
    let created = p.layer(K, 0).unwrap()["entityInstances"][0]["iid"].clone();
    p.set_field_value(second, Some(&owner), field, created)
        .unwrap();
    assert!(h.undo_level(&mut p, K));
    assert!(
        p.layer(second, 0).unwrap()["entityInstances"][0]["fieldInstances"][0]["__value"].is_null()
    );
}

#[test]
fn missing_link_source_blocks_cut_and_undo_without_consuming_history() {
    let mut p = Project::new();
    let owner = p.add_level(None, "Owner", 128, 64).unwrap();
    p.add_layer("Actors", "Entities", 16).unwrap();
    let actor = p.add_entity_def("Actor", 16, 16).unwrap();
    p.set_external_levels(true).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("Missing.ldtk");
    p.save(&file).unwrap();
    let mut p = Project::load(&file).unwrap();
    let mut history = History::default();
    history.begin(&p, K);
    p.add_entity(K, 0, actor, 8, 8).unwrap();
    assert!(history.commit(&p));
    history.clear_modified_levels();
    let group = p.copy_selection_group(K, &[0], [0, 0, 16, 16]).unwrap();
    let path = p.json["levels"][owner.level]["externalRelPath"]
        .as_str()
        .unwrap()
        .to_owned();
    let document = p.external_levels.remove(&path).unwrap();
    let before = p.level_revision(K);
    assert!(history.try_level_change(&mut p, K, false).is_err());
    assert!(p.cut_group_for_paste(K, &group).is_err());
    assert!(p.level_revision(K) == before);
    assert!(history.modified_levels().is_empty());
    p.external_levels.insert(path, document);
    assert!(history.undo_level(&mut p, K));
    assert!(
        p.layer(K, 0).unwrap()["entityInstances"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}

#[test]
fn undo_marks_later_incoming_links_only_if_their_values_change() {
    for external in [false, true] {
        let mut p = Project::new();
        p.enable_multiworlds().unwrap();
        let source = LevelKey {
            world: Some(0),
            ..K
        };
        let other = p.add_world("Other").unwrap();
        let owner = p.add_level(Some(other), "Owner", 128, 64).unwrap();
        p.add_layer("Actors", "Entities", 16).unwrap();
        let actor = p.add_entity_def("Actor", 16, 16).unwrap();
        let targets = p
            .add_field_definition(None, "Links", "EntityRef", true)
            .unwrap();
        p.add_entity(owner, 0, actor, 8, 8).unwrap();
        let existing = p.layer(owner, 0).unwrap()["entityInstances"][0]["iid"].clone();
        p.set_external_levels(external).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("Links.ldtk");
        p.save(&file).unwrap();
        let mut p = Project::load(&file).unwrap();
        assert_eq!(p.level_revision(owner).is_some(), external);
        let owner_id = p.level(owner).unwrap()["iid"].as_str().unwrap().to_owned();
        let mut history = History::default();
        history.begin(&p, source);
        p.add_entity(source, 0, actor, 8, 8).unwrap();
        assert!(history.commit(&p));
        let added = p.layer(source, 0).unwrap()["entityInstances"][0]["iid"].clone();
        p.set_field_value(owner, None, targets, json!([added, existing]))
            .unwrap();
        let linked = p.level(owner).unwrap()["fieldInstances"].clone();
        history.clear_modified_levels();
        assert!(history.undo_level(&mut p, source));
        let values = &p.level(owner).unwrap()["fieldInstances"][0]["__value"];
        assert_eq!(values.as_array().unwrap().len(), 1);
        assert_eq!(values[0]["entityIid"], existing);
        assert!(history.modified_levels().contains(&owner_id));

        // An external edit may already contain the exact reference being
        // restored. Merely visiting this level must not mark it as modified.
        p.level_mut(owner).unwrap()["fieldInstances"] = linked.clone();
        history.clear_modified_levels();
        assert!(history.redo_level(&mut p, source));
        assert_eq!(p.level(owner).unwrap()["fieldInstances"], linked);
        assert!(!history.modified_levels().contains(&owner_id));
    }
}

#[test]
fn selective_entity_undo_does_not_overwrite_newer_reference_edits_in_other_levels() {
    let mut p = Project::new();
    p.add_layer("Actors", "Entities", 16).unwrap();
    let def = p.add_entity_def("Actor", 16, 16).unwrap();
    let field = p
        .add_field_definition(Some(def), "Link", "EntityRef", false)
        .unwrap();
    let second = p.add_level(None, "Second", 64, 64).unwrap();
    p.add_entity(K, 0, def, 16, 16).unwrap();
    p.add_entity(second, 0, def, 16, 16).unwrap();
    p.add_entity(second, 0, def, 32, 16).unwrap();
    let original = p.layer(K, 0).unwrap()["entityInstances"][0]["iid"].clone();
    let owner = p.layer(second, 0).unwrap()["entityInstances"][0]["iid"]
        .as_str()
        .unwrap()
        .to_owned();
    let later = p.layer(second, 0).unwrap()["entityInstances"][1]["iid"].clone();
    p.set_field_value(second, Some(&owner), field, original)
        .unwrap();
    let mut h = History::default();
    h.begin(&p, K);
    p.remove_entity(K, 0, 0).unwrap();
    h.commit(&p);
    p.set_field_value(second, Some(&owner), field, later.clone())
        .unwrap();
    assert!(h.undo_level(&mut p, K));
    assert_eq!(
        p.layer(K, 0).unwrap()["entityInstances"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        p.layer(second, 0).unwrap()["entityInstances"][0]["fieldInstances"][0]["__value"]["entityIid"],
        later
    );
}

fn actor_layer(count: i32) -> Project {
    let mut project = Project::new();
    project.resize_level(K, 128 * 16, 64 * 16, 0, 0).unwrap();
    project.add_layer("Actors", "Entities", 16).unwrap();
    let def_uid = project.add_entity_def("Actor", 16, 16).unwrap();
    let actors = (0..count)
        .map(|i| {
            json!({
                "iid":format!("actor-{i}"), "defUid":def_uid, "fieldInstances":[],
                "px":[(i%64)*16+8,(i/64)*16+8]
            })
        })
        .collect();
    project.layer_mut(K, 0).unwrap()["entityInstances"] = serde_json::Value::Array(actors);
    project.refresh_derived_data().unwrap();
    project
}

#[test]
fn batch_entity_history_preserves_manual_depth_and_later_field_edits() {
    for external in [false, true] {
        let mut project = actor_layer(6);
        let dir = tempfile::tempdir().unwrap();
        if external {
            project.set_external_levels(true).unwrap();
            project.save(dir.path().join("Map.ldtk")).unwrap();
            assert_eq!(project.external_levels.len(), 1);
        }
        let mut before = project.layer(K, 0).unwrap()["entityInstances"].clone();
        let mut history = History::default();
        history.begin(&project, K);
        let actors = &mut project.layer_mut(K, 0).unwrap()["entityInstances"];
        *actors = json!([before[4], before[0], before[2]]);
        assert!(history.commit(&project));

        // Only IIDs and order identify the survivors. Keep their live fields.
        project.layer_mut(K, 0).unwrap()["entityInstances"][0]["future"] = json!(42);
        before[4]["future"] = json!(42);
        let after = project.layer(K, 0).unwrap()["entityInstances"].clone();
        assert!(history.undo_level(&mut project, K));
        assert_eq!(project.layer(K, 0).unwrap()["entityInstances"], before);
        assert!(history.redo_level(&mut project, K));
        assert_eq!(project.layer(K, 0).unwrap()["entityInstances"], after);
    }
}

#[test]
fn batch_entity_history_handles_conflicts_and_changed_membership_before_retry() {
    let mut project = actor_layer(5);
    let other = project.add_level(None, "Other", 256, 256).unwrap();
    let before = project.layer(K, 0).unwrap()["entityInstances"].clone();
    let mut history = History::default();
    history.begin(&project, K);
    project.layer_mut(K, 0).unwrap()["entityInstances"] = json!([before[0], before[4]]);
    assert!(history.commit(&project));

    // A separate paste in another level owns one of the removed IIDs.
    project.layer_mut(other, 0).unwrap()["entityInstances"] = json!([before[2]]);
    let conflicted = project.json.clone();
    assert!(history.try_level_change(&mut project, K, false).is_err());
    assert_eq!(project.json, conflicted);
    assert!(history.can_undo_level(&project, K));

    // The count still matches, but a restored IID is already here. The
    // ordinary per-item restore must update it rather than insert a duplicate.
    project.layer_mut(other, 0).unwrap()["entityInstances"] = json!([]);
    project.layer_mut(K, 0).unwrap()["entityInstances"] = json!([before[2], before[0]]);
    assert!(history.undo_level(&mut project, K));
    assert_eq!(
        project.layer(K, 0).unwrap()["entityInstances"],
        json!([before[0], before[1], before[2], before[3]])
    );
    assert!(history.redo_level(&mut project, K));
    assert_eq!(
        project.layer(K, 0).unwrap()["entityInstances"],
        json!([before[0]])
    );
}

fn move_actors(project: &mut Project) -> History {
    let mut history = History::default();
    history.begin(project, K);
    for actor in project.layer_mut(K, 0).unwrap()["entityInstances"]
        .as_array_mut()
        .unwrap()
    {
        actor["px"][0] = json!(actor["px"][0].as_i64().unwrap() + 16);
    }
    project.refresh_derived_data().unwrap();
    assert!(history.commit(project));
    history
}

#[test]
fn translation_history_follows_entity_ids_after_an_insert_and_reorder() {
    let mut project = actor_layer(3);
    let before = project.layer(K, 0).unwrap()["entityInstances"].clone();
    let mut history = move_actors(&mut project);
    let after = project.layer(K, 0).unwrap()["entityInstances"].clone();
    let mut extra = before[2].clone();
    extra["iid"] = json!("unrelated");
    let reordered = |actors: &serde_json::Value| json!([extra, actors[2], actors[1], actors[0]]);
    project.layer_mut(K, 0).unwrap()["entityInstances"] = reordered(&after);

    assert!(history.undo_level(&mut project, K));
    assert_eq!(
        project.layer(K, 0).unwrap()["entityInstances"],
        reordered(&before)
    );
    assert!(history.redo_level(&mut project, K));
    assert_eq!(
        project.layer(K, 0).unwrap()["entityInstances"],
        reordered(&after)
    );
}

#[test]
#[ignore = "release undo and redo latency for a large entity translation"]
fn benchmark_large_entity_translation() {
    use std::time::{Duration, Instant};

    let mut project = actor_layer(2_000);
    let before = project.layer(K, 0).unwrap()["entityInstances"].clone();
    let mut history = move_actors(&mut project);
    let after = project.layer(K, 0).unwrap()["entityInstances"].clone();
    let mut undo = [Duration::ZERO; 5];
    let mut redo = undo;
    for sample in 0..undo.len() {
        let start = Instant::now();
        assert!(history.undo_level(&mut project, K));
        undo[sample] = start.elapsed();
        assert_eq!(project.layer(K, 0).unwrap()["entityInstances"], before);
        let start = Instant::now();
        assert!(history.redo_level(&mut project, K));
        redo[sample] = start.elapsed();
        assert_eq!(project.layer(K, 0).unwrap()["entityInstances"], after);
    }
    for (name, times) in [("undo", &mut undo), ("redo", &mut redo)] {
        times.sort_unstable();
        eprintln!(
            "Large entity translation {name}: median {:?}; samples {times:?}",
            times[2]
        );
    }
}

#[test]
#[ignore = "release history latency for a large entity reorder"]
fn benchmark_large_entity_reorder_history() {
    use std::time::{Duration, Instant};

    let mut project = Project::new();
    let entities = (0..8_000)
        .map(|index| json!({"iid":format!("entity-{index}"),"px":[index,0],"defUid":1}))
        .collect::<Vec<_>>();
    project.level_mut(K).unwrap()["layerInstances"] =
        json!([{"iid":"actors","layerDefUid":1,"entityInstances":entities}]);
    let before = project.json.clone();
    let mut commit_times = [Duration::ZERO; 7];
    let mut undo_times = commit_times;
    let mut redo_times = commit_times;
    for sample in 0..commit_times.len() {
        let mut history = History::default();
        history.begin(&project, K);
        project.layer_mut(K, 0).unwrap()["entityInstances"]
            .as_array_mut()
            .unwrap()
            .reverse();
        let after = project.json.clone();
        let start = Instant::now();
        assert!(history.commit(&project));
        commit_times[sample] = start.elapsed();
        let start = Instant::now();
        assert!(history.undo(&mut project));
        undo_times[sample] = start.elapsed();
        assert_eq!(project.json, before);
        let start = Instant::now();
        assert!(history.redo(&mut project));
        redo_times[sample] = start.elapsed();
        assert_eq!(project.json, after);
        assert!(history.undo(&mut project));
    }
    for (name, times) in [
        ("commit", &mut commit_times),
        ("undo", &mut undo_times),
        ("redo", &mut redo_times),
    ] {
        times.sort_unstable();
        eprintln!(
            "Large entity reorder {name}: median {:?}; samples {times:?}",
            times[3]
        );
    }
}

#[test]
#[ignore = "manual history comparison for editing a dense tile layer"]
fn benchmark_dense_tile_stroke_history() {
    use std::time::{Duration, Instant};

    let mut project = Project::new();
    project.add_layer("Tiles", "Tiles", 16).unwrap();
    let (width, height) = (128, 96);
    project
        .resize_level(K, width * 16, height * 16, 0, 0)
        .unwrap();
    let tiles = (0..height)
        .flat_map(|y| {
            (0..width).map(
                move |x| json!({"px":[x*16,y*16],"src":[0,0],"t":0,"f":0,"a":1,"d":[y*width+x]}),
            )
        })
        .collect::<Vec<_>>();
    let original = serde_json::Value::Array(tiles);
    project.layer_mut(K, 0).unwrap()["gridTiles"] = original.clone();
    let cells: Vec<_> = (16..112).map(|x| [x, 48]).collect();
    let mut commit_times = [Duration::ZERO; 5];
    for time in &mut commit_times {
        let mut history = History::default();
        history.begin_layer(&project, K, 0);
        assert_eq!(
            project
                .erase_tile_cells_with_deferred(K, 0, &cells, None)
                .unwrap(),
            cells
        );
        let edited = project.layer(K, 0).unwrap()["gridTiles"].clone();
        let start = Instant::now();
        assert!(history.commit(&project));
        *time = start.elapsed();
        assert!(history.undo_level(&mut project, K));
        assert_eq!(project.layer(K, 0).unwrap()["gridTiles"], original);
        assert!(history.redo_level(&mut project, K));
        assert_eq!(project.layer(K, 0).unwrap()["gridTiles"], edited);
        assert!(history.undo_level(&mut project, K));
    }
    commit_times.sort_unstable();
    eprintln!(
        "Dense tile stroke history commit: median {:?}; samples {commit_times:?}",
        commit_times[2]
    );
}

#[test]
#[ignore = "release history latency measurement on pinned original large-level fixture"]
fn scoped_history_large_level_release_latency() {
    use std::time::{Duration, Instant};
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../.reference/ldtk/tests/largeLevels/world1.ldtk");
    let mut p = Project::load(path).unwrap();
    p.migrate_to_current().unwrap();
    let key = p.level_keys()[0];
    let (layer, uid) = p.level(key).unwrap()["layerInstances"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
        .find_map(|(index, l)| {
            (l["__type"] == "IntGrid").then(|| (index, l["layerDefUid"].as_i64().unwrap()))
        })
        .unwrap();
    let value = p.layer_def(uid).unwrap()["intGridValues"][0]["value"]
        .as_i64()
        .unwrap() as i32;
    let original = p.layer(key, layer).unwrap()["intGridCsv"][0]
        .as_i64()
        .unwrap() as i32;
    let replacement = if original == 0 { value } else { 0 };
    let mut h = History::default();
    let mut totals = Vec::new();
    for _ in 0..6 {
        let start = Instant::now();
        h.begin_layer(&p, key, layer);
        let begin = start.elapsed();
        p.paint_int_grid(key, layer, 0, 0, replacement).unwrap();
        let start = Instant::now();
        assert!(h.commit(&p));
        let commit = start.elapsed();
        let start = Instant::now();
        assert!(h.undo_level(&mut p, key));
        let undo = start.elapsed();
        assert_eq!(p.layer(key, layer).unwrap()["intGridCsv"][0], original);
        eprintln!("scoped history begin={begin:?} commit={commit:?} undo={undo:?}");
        totals.push(begin + commit);
    }
    let warm = totals[1..].iter().copied().sum::<Duration>() / 5;
    eprintln!("warm mean begin+commit={warm:?}; target: approximately 16ms in release mode");
}

#[test]
fn structural_invalidation_clears_level_undo_redo_but_keeps_project_history() {
    let mut p = Project::new();
    let second = p.add_level(None, "Second", 32, 32).unwrap();
    let mut h = History::default();
    h.begin_project(&p);
    p.json["defaultGridSize"] = json!(32);
    h.commit(&p);
    h.begin(&p, K);
    p.move_level(K, 10, 0, 0).unwrap();
    h.commit(&p);
    h.begin(&p, second);
    p.move_level(second, 20, 0, 0).unwrap();
    h.commit(&p);
    assert!(h.undo_level(&mut p, second));
    h.clear_level_timelines();
    assert!(!h.can_undo_level(&p, K));
    assert!(!h.can_redo_level(&p, second));
    assert!(h.undo(&mut p));
    assert_eq!(p.json["defaultGridSize"], 16);
    assert_eq!(p.level(K).unwrap()["worldX"], 10);
    assert_eq!(p.level(second).unwrap()["worldX"], 0);
    h.begin_project(&p);
    p.json["defaultGridSize"] = json!(24);
    h.clear_level_timelines();
    assert!(h.commit(&p));
    assert!(h.undo(&mut p));
    assert_eq!(p.json["defaultGridSize"], 16);
    h.begin(&p, K);
    p.move_level(K, 30, 0, 0).unwrap();
    h.clear_level_timelines();
    assert!(!h.commit(&p));
    assert_eq!(p.level(K).unwrap()["worldX"], 30);
}

#[test]
fn preview_154_blocker_layer_history_restores_dependent_output() {
    let mut p = Project::new();
    let blocker = p.add_layer("Blocker", "IntGrid", 16).unwrap();
    let auto = p.add_layer("Auto", "IntGrid", 16).unwrap();
    p.update_layer_properties(
        auto,
        &json!({"layerUidsPreventingAutoTilingHere":[blocker]}),
    )
    .unwrap();
    let index = p.level(K).unwrap()["layerInstances"]
        .as_array()
        .unwrap()
        .iter()
        .position(|l| l["layerDefUid"] == blocker)
        .unwrap();
    let mut h = History::default();
    h.begin_layer(&p, K, index);
    for layer in p.level_mut(K).unwrap()["layerInstances"]
        .as_array_mut()
        .unwrap()
    {
        if layer["layerDefUid"] == blocker {
            layer["intGridCsv"][0] = json!(1);
        }
        if layer["layerDefUid"] == auto {
            layer["autoLayerTiles"] = json!([{"t":42}]);
        }
    }
    assert!(h.commit(&p));
    assert!(h.undo_level(&mut p, K));
    let layers = p.level(K).unwrap()["layerInstances"].as_array().unwrap();
    assert_eq!(
        layers.iter().find(|l| l["layerDefUid"] == auto).unwrap()["autoLayerTiles"],
        json!([])
    );
    assert!(h.redo_level(&mut p, K));
    let layers = p.level(K).unwrap()["layerInstances"].as_array().unwrap();
    assert_eq!(
        layers.iter().find(|l| l["layerDefUid"] == auto).unwrap()["autoLayerTiles"],
        json!([{"t":42}])
    );
}
