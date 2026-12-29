use ldtk_core::{LevelKey, Project};
use serde_json::{Value, json};
const K: LevelKey = LevelKey {
    world: None,
    level: 0,
};

#[test]
#[ignore = "release overlapping selection append benchmark"]
fn benchmark_append_intgrid_selections() {
    use std::time::{Duration, Instant};

    let mut project = Project::new();
    let side = 128;
    let width = side + side / 2;
    project
        .resize_level(K, width * 16, side * 16, 0, 0)
        .unwrap();
    let layer = project.add_layer("Cells", "IntGrid", 16).unwrap();
    let geometry = json!([{"layerDefUid":layer,"origin":[0.,0.],"scale":1.}]);
    let cells: Value = (0..side * width)
        .map(|i| i32::from(i % 7 != 0))
        .collect::<Vec<_>>()
        .into();
    project.layer_mut(K, 0).unwrap()["intGridCsv"] = cells.clone();
    let select = |x| {
        project
            .copy_selection_group(K, &[0], [x * 16, 0, side * 16, side * 16])
            .unwrap()
    };
    let previous = select(side / 2);
    let added = select(0);
    let mask: Value = (0..side * width)
        .filter(|i| i % 7 != 0)
        .collect::<Vec<_>>()
        .into();
    let mut times = [Duration::ZERO; 7];
    for time in &mut times {
        let more = added.clone();
        let start = Instant::now();
        let merged = project
            .append_selection_group(K, &previous, more, &geometry)
            .unwrap();
        *time = start.elapsed();
        assert_eq!(merged["layers"][0]["clipboard"]["intGridCsv"], cells);
        assert_eq!(merged["layers"][0]["cellMask"], mask);
    }
    times.sort_unstable();
    eprintln!(
        "Append IntGrid selection: median {:?}; samples {times:?}",
        times[3]
    );
}

#[test]
fn appending_after_a_scaled_move_preserves_fractional_bounds_and_unselected_cells() {
    let mut p = Project::new();
    let layer = p.add_layer("Cells", "IntGrid", 16).unwrap();
    for x in [0, 2, 4] {
        p.paint_int_grid(K, 0, x, 0, 1).unwrap();
    }
    for delta in [8_f64, 8.5] {
        let geometry = json!([{"layerDefUid":layer,"origin":[0.,0.],"scale":delta / 16.}]);
        let select = |p: &Project, x: i32| {
            let regions = json!([{"layerIndex":0,"rect":[x,0,1,1],"geometry":geometry[0]}]);
            let size = delta.ceil() as i32;
            p.copy_selection_group_from_regions(
                K,
                &regions,
                [(f64::from(x) * delta) as i32, 0, size, size],
            )
            .unwrap()
        };
        let mut edited = p.clone();
        let (moved, _) = edited
            .drag_selection_group_with_report(
                K,
                &select(&p, 0),
                [delta, 0.],
                &geometry,
                false,
                false,
                None,
            )
            .unwrap();
        let merged = edited
            .append_selection_group(K, &moved, select(&edited, 4), &geometry)
            .unwrap();
        assert_eq!(merged["origin"][0].as_f64(), Some(delta));
        assert_eq!(merged["size"][0].as_f64(), Some(3. * delta + delta.ceil()));
        assert_eq!(merged["layers"][0]["rect"], json!([1, 0, 4, 1]));
        assert_eq!(merged["layers"][0]["cellMask"], json!([0, 3]));
        assert_eq!(
            merged["layers"][0]["clipboard"]["intGridCsv"],
            json!([1, 0, 0, 1])
        );
        let (moved, _) = edited
            .drag_selection_group_with_report(
                K,
                &merged,
                [0., delta],
                &geometry,
                false,
                false,
                None,
            )
            .unwrap();
        assert_eq!(moved["origin"], json!([delta, delta]));
        assert_eq!(moved["layers"][0]["rect"], json!([1, 1, 4, 1]));
        let copied = edited
            .refresh_selection_group_geometry(K, &moved, &geometry)
            .unwrap();
        let pasted = edited
            .paste_selection_group_with_geometry(
                K,
                &copied,
                [delta * 3.; 2],
                &geometry,
                false,
                false,
                false,
            )
            .unwrap();
        assert_eq!(pasted["layers"][0]["rect"], json!([3, 3, 4, 1]));
        assert_eq!(pasted["layers"][0]["cellMask"], json!([0, 3]));
        edited.delete_selection_group(K, &moved).unwrap();
        assert_eq!(edited.layer(K, 0).unwrap()["intGridCsv"][2], 1);
    }
}

#[test]
fn missing_arrival_rectangles_fall_back_to_fractional_world_bounds() {
    let mut p = Project::new();
    let layer = p.add_layer("Cells", "IntGrid", 16).unwrap();
    p.paint_int_grid(K, 0, 0, 0, 1).unwrap();
    let geometry = json!([{"layerDefUid":layer,"origin":[0.,0.],"scale":0.5}]);
    let mut group = p.copy_selection_group(K, &[0], [0, 0, 16, 16]).unwrap();
    group["emptySpace"] = json!(true);
    group["origin"] = json!([0.25, 0.5]);
    group["size"] = json!([8.5, 8.75]);
    let pasted = p
        .paste_selection_group_with_geometry(K, &group, [8.25, 0.5], &geometry, false, false, false)
        .unwrap();
    assert_eq!(
        pasted["originalRects"],
        json!([{
            "leftPx":8.25,"rightPx":15.75,"topPx":0.5,"bottomPx":8.25
        }])
    );
}

#[test]
fn appending_overlapping_cells_deduplicates_the_mask_and_keeps_both_rectangles() {
    let mut p = Project::new();
    let layer = p.add_layer("Cells", "IntGrid", 16).unwrap();
    let geometry = json!([{"layerDefUid":layer,"origin":[0.,0.],"scale":1.}]);
    for (x, y) in [(0, 0), (1, 1), (2, 2)] {
        p.paint_int_grid(K, 0, x, y, 1).unwrap();
    }
    let select = |x| {
        let regions = json!([{"layerIndex":0,"rect":[x,x,2,2],"geometry":geometry[0]}]);
        p.copy_selection_group_from_regions(K, &regions, [x * 16, x * 16, 32, 32])
            .unwrap()
    };
    let mut first = select(1);
    first["layers"][0]["clipboard"]["extension"] = json!("keep");
    let second = select(0);
    let rects = json!([first["originalRects"][0], second["originalRects"][0]]);
    let merged = p
        .append_selection_group(K, &first, second, &geometry)
        .unwrap();
    assert_eq!(merged["originalRects"], rects);
    assert_eq!(merged["elementCount"], 3);
    assert_eq!(merged["layers"][0]["cellMask"], json!([0, 4, 8]));
    assert_eq!(merged["layers"][0]["clipboard"]["extension"], "keep");
    assert_eq!(
        merged["layers"][0]["clipboard"]["intGridCsv"],
        json!([1, 0, 0, 0, 1, 0, 0, 0, 1])
    );
}

#[test]
fn append_rejects_invalid_intgrid_masks_without_mutating_the_source() {
    let mut p = Project::new();
    let layer = p.add_layer("Cells", "IntGrid", 16).unwrap();
    p.paint_int_grid(K, 0, 0, 0, 1).unwrap();
    let geometry = json!([{"layerDefUid":layer,"origin":[0.,0.],"scale":1.}]);
    let group = p.copy_selection_group(K, &[0], [0, 0, 16, 16]).unwrap();
    let original = p.json.clone();
    for (index, width) in [(1, 1), (-1, 1), (0, 0), (0, i64::MAX), (0, 2)] {
        let mut more = group.clone();
        more["layers"][0]["cellMask"] = json!([index]);
        more["layers"][0]["clipboard"]["width"] = json!(width);
        assert!(
            p.append_selection_group(K, &group, more, &geometry)
                .is_err()
        );
        assert_eq!(p.json, original);
    }
}

#[test]
#[ignore = "manual IntGrid clipboard performance comparison"]
fn benchmark_large_intgrid_group_paste() {
    use std::time::{Duration, Instant};

    let mut project = Project::new();
    let side = 128;
    project
        .resize_level(K, 2 * side * 16, side * 16, 0, 0)
        .unwrap();
    project.add_layer("Terrain", "IntGrid", 16).unwrap();
    project.json["defs"]["layers"][0]["intGridValues"] = (1..=256)
        .map(|v| json!({"value":v,"color":"#FFFFFF"}))
        .collect::<Vec<_>>()
        .into();
    let value = |x, y| 193 + (x + y * 3) % 64;
    project.layer_mut(K, 0).unwrap()["intGridCsv"] = (0..side)
        .flat_map(|y| (0..2 * side).map(move |x| if x < side { value(x, y) } else { 0 }))
        .collect::<Vec<_>>()
        .into();
    let group = project
        .copy_selection_group(K, &[0], [0, 0, side * 16, side * 16])
        .unwrap();
    let mut times = [Duration::ZERO; 5];
    for time in &mut times {
        let mut edited = project.clone();
        let start = Instant::now();
        let count = edited
            .paste_selection_group(K, &group, [side * 16, 0], true, false, false)
            .unwrap();
        *time = start.elapsed();
        assert_eq!(count, (side * side) as usize);
        let cells = edited.layer(K, 0).unwrap()["intGridCsv"]
            .as_array()
            .unwrap();
        for y in 0..side {
            for x in 0..side {
                let offset = (y * side * 2 + x) as usize;
                assert_eq!(cells[offset], value(x, y));
                assert_eq!(cells[offset + side as usize], value(side - 1 - x, y));
            }
        }
    }
    times.sort_unstable();
    eprintln!(
        "Large IntGrid selection paste: median {:?}; samples {times:?}",
        times[2]
    );
}

#[test]
#[ignore = "release point array selection edit benchmark"]
fn benchmark_large_point_selection_edit() {
    use std::time::{Duration, Instant};

    let mut source = Project::new();
    source.resize_level(K, 128 * 16, 128 * 16, 0, 0).unwrap();
    source.add_layer("Actors", "Entities", 16).unwrap();
    let def = source.add_entity_def("Actor", 16, 16).unwrap();
    let field = source
        .add_field_definition(Some(def), "Path", "Point", true)
        .unwrap();
    let entities = (0..4_000)
        .map(|index| {
            let (x, y) = (index % 64, index / 64);
            json!({
                "iid": format!("entity-{index}"), "defUid": def, "px": [x * 16, 100 * 16],
                "fieldInstances": [{
                    "defUid": field, "realEditorValues": [
                        {"id":"V_String","params":[format!("127,{y}")]},
                        {"id":"V_String","params":[format!("{x},{y}")]}
                    ]
                }]
            })
        })
        .collect();
    source.layer_mut(K, 0).unwrap()["entityInstances"] = Value::Array(entities);
    source.refresh_derived_data().unwrap();
    let group = source
        .copy_selection_group(K, &[0], [0, 0, 128 * 16, 64 * 16])
        .unwrap();
    assert_eq!(group["elementCount"], 8_000);
    assert_eq!(
        group["layers"][0]["clipboard"]["entityInstances"],
        json!([])
    );
    let mut move_times = [Duration::ZERO; 5];
    let mut delete_times = move_times;
    for (move_time, delete_time) in move_times.iter_mut().zip(&mut delete_times) {
        let mut moved = source.clone();
        let start = Instant::now();
        let result = moved
            .move_selection_group_with_result(K, &group, [16, 0], false, false)
            .unwrap();
        *move_time = start.elapsed();
        let points = result["layers"][0]["points"].as_array().unwrap();
        assert_eq!(points.len(), 4_000);
        let mut deleted = source.clone();
        let start = Instant::now();
        assert_eq!(deleted.delete_selection_group(K, &group).unwrap(), 8_000);
        *delete_time = start.elapsed();
        let moved_entities = moved.layer(K, 0).unwrap()["entityInstances"]
            .as_array()
            .unwrap();
        let deleted_entities = deleted.layer(K, 0).unwrap()["entityInstances"]
            .as_array()
            .unwrap();
        assert_eq!(
            (moved_entities.len(), deleted_entities.len()),
            (4_000, 4_000)
        );
        for (index, ((entity, deleted), point)) in moved_entities
            .iter()
            .zip(deleted_entities)
            .zip(points)
            .enumerate()
        {
            let id = format!("entity-{index}");
            let value = json!({"cx":index % 64 + 1,"cy":index / 64});
            assert_eq!(entity["iid"], id);
            assert_eq!(deleted["iid"], id);
            assert_eq!(entity["px"], json!([index % 64 * 16, 100 * 16]));
            assert_eq!(deleted["px"], entity["px"]);
            assert_eq!(entity["fieldInstances"][0]["__value"], json!([value]));
            assert_eq!(deleted["fieldInstances"][0]["__value"], json!([]));
            assert_eq!(point["entityIid"], id);
            assert_eq!(point["arrayIndex"], 0);
            assert_eq!(point["value"], value);
        }
    }
    for (name, times) in [("move", &mut move_times), ("delete", &mut delete_times)] {
        times.sort_unstable();
        eprintln!(
            "Large point selection {name}: median {:?}; samples {times:?}",
            times[2]
        );
    }
}

#[test]
fn deleting_interleaved_points_keeps_each_path_order_and_rolls_back_missing_fields() {
    let mut project = Project::new();
    project.add_layer("Actors", "Entities", 16).unwrap();
    let def = project.add_entity_def("Actor", 16, 16).unwrap();
    let uid = project
        .add_field_definition(Some(def), "Path", "Point", true)
        .unwrap();
    for i in 0..2 {
        project.add_entity(K, 0, def, 8 + i * 16, 8).unwrap();
        let iid = project.layer(K, 0).unwrap()["entityInstances"][i as usize]["iid"]
            .as_str()
            .unwrap()
            .to_owned();
        let path = (0..5)
            .map(|y| json!({"cx": if y%2==0 {3} else {5+i}, "cy": y}))
            .collect();
        project
            .set_field_value(K, Some(&iid), uid, Value::Array(path))
            .unwrap();
    }
    project.set_external_levels(true).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("points.ldtk");
    project.save(&path).unwrap();
    let mut project = Project::load(&path).unwrap();
    assert!(project.level_revision(K).is_some());
    let mut selection = project
        .copy_selection_group(K, &[0], [48, 0, 16, 80])
        .unwrap();
    let points = selection["layers"][0]["points"].as_array_mut().unwrap();
    points.sort_by_key(|p| p["arrayIndex"].as_u64());
    assert_eq!(points.len(), 6);
    let before = project.level(K).unwrap().clone();
    let mut stale = selection.clone();
    stale["layers"][0]["points"][1]["fieldDefUid"] = json!(-1);
    // Delete refreshes the selection first, so a stale point is dropped.
    let mut refreshed = project.clone();
    assert_eq!(refreshed.delete_selection_group(K, &stale).unwrap(), 5);
    assert_eq!(
        refreshed.layer(K, 0).unwrap()["entityInstances"][1]["fieldInstances"][0]["__value"][0],
        json!({"cx":3,"cy":0})
    );
    // Pasting the stale clipboard must roll back the other insertions.
    assert!(
        project
            .paste_selection_group(K, &stale, [64, 0], false, false, false)
            .is_err()
    );
    assert_eq!(*project.level(K).unwrap(), before);
    assert_eq!(project.delete_selection_group(K, &selection).unwrap(), 6);
    for i in 0..2 {
        let field = &project.layer(K, 0).unwrap()["entityInstances"][i]["fieldInstances"][0];
        assert_eq!(
            field["__value"],
            json!([{"cx":5+i,"cy":1},{"cx":5+i,"cy":3}])
        );
        assert_eq!(field["realEditorValues"].as_array().unwrap().len(), 2);
    }
}

#[test]
#[ignore = "manual long path prefix deletion benchmark"]
fn benchmark_partial_path_delete() {
    use std::time::{Duration, Instant};
    let mut project = Project::new();
    project.add_layer("Actors", "Entities", 16).unwrap();
    let def = project.add_entity_def("Actor", 16, 16).unwrap();
    let uid = project
        .add_field_definition(Some(def), "Path", "Point", true)
        .unwrap();
    project.add_entity(K, 0, def, 8, 8).unwrap();
    let iid = project.layer(K, 0).unwrap()["entityInstances"][0]["iid"]
        .as_str()
        .unwrap()
        .to_owned();
    for half in [1024, 8192] {
        let points = (0..2 * half)
            .map(|i| json!({"cx":if i < half { 3 } else { 4 }, "cy":i%4}))
            .collect();
        project
            .set_field_value(K, Some(&iid), uid, Value::Array(points))
            .unwrap();
        let selection = project
            .copy_selection_group(K, &[0], [48, 0, 16, 64])
            .unwrap();
        assert_eq!(selection["elementCount"], half);
        let mut times = [Duration::ZERO; 5];
        for time in &mut times {
            let mut edited = project.clone();
            let start = Instant::now();
            assert_eq!(edited.delete_selection_group(K, &selection).unwrap(), half);
            *time = start.elapsed();
            let kept =
                edited.layer(K, 0).unwrap()["entityInstances"][0]["fieldInstances"][0]["__value"]
                    .as_array()
                    .unwrap();
            assert_eq!(kept.len(), half);
            for (i, point) in kept.iter().enumerate() {
                assert_eq!(point["cx"], 4);
                assert_eq!(point["cy"], i % 4);
            }
        }
        times.sort_unstable();
        eprintln!("Delete first {half} points: median {:?}", times[2]);
    }
}

#[test]
#[ignore = "manual entity and point clipboard capture performance comparison"]
fn benchmark_large_entity_selection_capture() {
    use std::time::{Duration, Instant};

    let mut project = Project::new();
    project.resize_level(K, 128 * 16, 128 * 16, 0, 0).unwrap();
    project.add_layer("Actors", "Entities", 16).unwrap();
    let entities = (0..4_000)
        .map(|i| {
            let (x, y) = (i % 64, i / 64);
            let points: Vec<_> = (0..12)
                .map(|point| json!({"cx":x, "cy":100 + point}))
                .collect();
            json!({
                "iid":format!("actor-{i}"), "px":[x * 16, y * 16], "__pivot":[0, 0],
                "fieldInstances":[
                    {"defUid":10,"__type":"Array<Point>","__value":points},
                    {"defUid":11,"__type":"Point","__value":{"cx":x,"cy":y}}
                ]
            })
        })
        .collect();
    project.layer_mut(K, 0).unwrap()["entityInstances"] = Value::Array(entities);
    let mut times = [Duration::ZERO; 5];
    for time in &mut times {
        let start = Instant::now();
        let group = project
            .copy_selection_group(K, &[0], [0, 0, 64 * 16, 64 * 16])
            .unwrap();
        *time = start.elapsed();
        assert_eq!(group["elementCount"], 8_000);
        let selected = group["layers"][0]["clipboard"]["entityInstances"]
            .as_array()
            .unwrap();
        let originals = project.layer(K, 0).unwrap()["entityInstances"]
            .as_array()
            .unwrap();
        assert_eq!(selected, originals);
        for (i, point) in group["layers"][0]["points"]
            .as_array()
            .unwrap()
            .iter()
            .enumerate()
        {
            assert_eq!(point["entityIid"], originals[i]["iid"]);
            assert_eq!(point["fieldDefUid"], 11);
            assert_eq!(point["isArray"], false);
            assert_eq!(point["value"], json!({"cx":i % 64,"cy":i / 64}));
        }
    }
    times.sort_unstable();
    eprintln!(
        "Large entity selection capture: median {:?}; samples {times:?}",
        times[2]
    );
}

#[test]
#[ignore = "release entity-and-point selection refresh benchmark"]
fn benchmark_large_entity_selection_refresh() {
    use std::time::{Duration, Instant};

    let mut project = Project::new();
    project.resize_level(K, 128 * 16, 64 * 16, 0, 0).unwrap();
    project.add_layer("Actors", "Entities", 16).unwrap();
    let entities = (0..8_000)
        .map(|index| {
            let (x, y) = (index % 128, index / 128);
            json!({
                "iid": format!("entity-{index}"),
                "px": [x * 16, y * 16],
                "fieldInstances": [{
                    "defUid": 24, "__type": "Point", "__value": {"cx": x, "cy": y}
                }]
            })
        })
        .collect();
    project.layer_mut(K, 0).unwrap()["entityInstances"] = Value::Array(entities);
    let selection = project.select_all_group(K, &[0]).unwrap();
    assert_eq!(selection["elementCount"], 16_000);
    let entities = project.layer_mut(K, 0).unwrap()["entityInstances"]
        .as_array_mut()
        .unwrap();
    entities[0]["fieldInstances"][0]["__value"]["cx"] = json!(1);
    entities.reverse();
    let mut expected = selection.clone();
    expected["layers"][0]["clipboard"]["entityInstances"][0]["fieldInstances"][0]["__value"]["cx"] =
        json!(1);
    expected["layers"][0]["points"][0]["value"]["cx"] = json!(1);

    let mut times = [Duration::ZERO; 7];
    for elapsed in &mut times {
        let start = Instant::now();
        let refreshed = project.refresh_selection_group(K, &selection).unwrap();
        *elapsed = start.elapsed();
        assert_eq!(refreshed, expected);
    }
    times.sort_unstable();
    eprintln!(
        "Large entity selection refresh: median {:?}; samples {times:?}",
        times[3]
    );
}

#[test]
#[ignore = "release tile clipboard and group move benchmark"]
fn benchmark_large_tile_selection() {
    use std::time::{Duration, Instant};

    let mut source = Project::new();
    source.resize_level(K, 128 * 16, 96 * 16, 0, 0).unwrap();
    let layer = source.add_layer("Art", "Tiles", 16).unwrap();
    let atlas = source
        .add_tileset(std::path::Path::new("atlas.png"), 16, 32, 32)
        .unwrap();
    source.assign_tileset(layer, atlas).unwrap();
    let tile =
        |x, y, tag| json!({"px":[x*16,y*16],"src":[0,0],"t":0,"f":0,"a":1,"d":[y*128+x],"tag":tag});
    let original = (0..96)
        .flat_map(|y| (0..128).map(move |x| tile(x, y, x)))
        .collect::<Vec<_>>();
    source.layer_mut(K, 0).unwrap()["gridTiles"] = Value::Array(original.clone());
    let group = source
        .copy_selection_group(K, &[0], [0, 0, 64 * 16, 96 * 16])
        .unwrap();
    let clip = &group["layers"][0]["clipboard"];
    let expected = (0..96)
        .flat_map(|y| (0..64).map(move |x| tile(x + 64, y, x)))
        .collect::<Vec<_>>();
    let mut paste_times = [Duration::ZERO; 5];
    let mut move_times = paste_times;
    let mut drag_times = paste_times;
    let geometry = json!([{"layerDefUid":layer,"origin":[0.,0.],"scale":1.}]);
    for (paste_time, move_time) in paste_times.iter_mut().zip(&mut move_times) {
        let mut pasted = source.clone();
        let start = Instant::now();
        assert_eq!(
            pasted
                .paste_region(K, 0, clip, 64, 0, false, false, true)
                .unwrap(),
            expected.len()
        );
        *paste_time = start.elapsed();
        let tiles = pasted.layer(K, 0).unwrap()["gridTiles"].as_array().unwrap();
        let kept = original
            .iter()
            .filter(|tile| tile["px"][0].as_i64().unwrap() < 64 * 16);
        assert!(tiles.iter().eq(kept.chain(&expected)));

        let mut moved = source.clone();
        let start = Instant::now();
        let next = moved
            .move_selection_group_with_result(K, &group, [64 * 16, 0], false, false)
            .unwrap();
        *move_time = start.elapsed();
        assert_eq!(next["elementCount"], expected.len());
        assert_eq!(
            moved.layer(K, 0).unwrap()["gridTiles"].as_array().unwrap(),
            &expected
        );
    }
    for drag_time in &mut drag_times {
        let mut dragged = source.clone();
        let start = Instant::now();
        let (next, _) = dragged
            .drag_selection_group_with_report(
                K,
                &group,
                [64. * 16., 0.],
                &geometry,
                false,
                false,
                None,
            )
            .unwrap();
        *drag_time = start.elapsed();
        assert_eq!(next["elementCount"], expected.len());
        assert_eq!(
            dragged.layer(K, 0).unwrap()["gridTiles"]
                .as_array()
                .unwrap(),
            &expected
        );
    }
    for (name, times) in [
        ("stack paste", &mut paste_times),
        ("group move", &mut move_times),
        ("editor drag", &mut drag_times),
    ] {
        times.sort_unstable();
        eprintln!(
            "Large tile selection {name}: median {:?}; samples {times:?}",
            times[2]
        );
    }
}

#[test]
fn dragging_tile_stacks_counts_live_cells_once_and_preserves_draw_order() {
    let mut p = Project::new();
    let layer = p.add_layer("Art", "Tiles", 16).unwrap();
    let atlas = p
        .add_tileset(std::path::Path::new("art.png"), 16, 32, 32)
        .unwrap();
    p.assign_tileset(layer, atlas).unwrap();
    let tile = |x, id| json!({"px":[x*16,0],"src":[id*16,0],"t":id,"f":0,"d":[x],"tag":id});
    p.layer_mut(K, 0).unwrap()["gridTiles"] = json!([tile(0, 0), tile(1, 0), tile(0, 1)]);
    let geometry = json!([{"layerDefUid":layer,"origin":[0.,0.],"scale":1.}]);
    let mut group = p.copy_selection_group(K, &[0], [0, 0, 32, 16]).unwrap();
    assert_eq!(group["elementCount"], 2);
    group["extension"] = json!({"keep":true});
    group["layers"][0]["extension"] = json!(123);
    // Captured counts and tile instances can both be stale by the next drag.
    group["elementCount"] = json!(0);
    p.layer_mut(K, 0).unwrap()["gridTiles"][2]["tag"] = json!("updated");
    let before = group.clone();
    let (moved, _) = p
        .drag_selection_group_with_report(K, &group, [32., 0.], &geometry, false, false, None)
        .unwrap();
    assert_eq!(group, before);
    assert_eq!(moved["extension"], group["extension"]);
    assert_eq!(moved["layers"][0]["extension"], 123);
    assert_eq!(moved["elementCount"], 2);
    let mut top = tile(2, 1);
    top["tag"] = json!("updated");
    assert_eq!(
        p.layer(K, 0).unwrap()["gridTiles"],
        json!([tile(2, 0), tile(3, 0), top])
    );
    p.layer_mut(K, 0).unwrap()["gridTiles"]
        .as_array_mut()
        .unwrap()
        .remove(1);
    let refreshed = p
        .refresh_selection_group_geometry(K, &moved, &geometry)
        .unwrap();
    assert_eq!(refreshed["elementCount"], 1);
    assert_eq!(
        refreshed["layers"][0]["clipboard"]["gridTiles"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    // A tile-only clipboard may omit the empty list of entity points.
    let mut clip = refreshed;
    clip["layers"][0].as_object_mut().unwrap().remove("points");
    let copied = p
        .paste_selection_group_with_geometry(K, &clip, [64., 0.], &geometry, false, false, false)
        .unwrap();
    assert_eq!(copied["elementCount"], 1);
    assert_eq!(copied["layers"][0]["points"], json!([]));
}

#[test]
fn moving_selected_entities_preserves_depth_and_removes_only_out_of_bounds_entities() {
    let mut p = Project::new();
    let layer = p.add_layer("Actors", "Entities", 16).unwrap();
    p.update_layer_properties(layer, &json!({"entityDepthSorting":"Manual"}))
        .unwrap();
    let actor = p.add_entity_def("Actor", 16, 16).unwrap();
    for x in [32, 80, 128] {
        assert!(p.add_entity(K, 0, actor, x, 32).unwrap());
    }
    let before = p.layer(K, 0).unwrap()["entityInstances"].clone();
    let geometries = json!([{"layerDefUid":layer,"origin":[0.,0.],"scale":1.}]);
    let regions = json!([{"layerIndex":0,"rect":[2,2,1,1],"geometry":geometries[0]}]);
    let group = p
        .copy_selection_group_from_regions(K, &regions, [32, 32, 16, 16])
        .unwrap();
    assert_eq!(group["elementCount"], 1);

    let moved = p
        .drag_selection_group_with_geometry(K, &group, [48., 0.], &geometries, false, true, None)
        .unwrap();
    let mut expected = before.clone();
    expected[0]["px"] = json!([80, 32]);
    expected[0]["__grid"] = json!([5, 2]);
    expected[0]["__worldX"] = json!(80);
    assert_eq!(p.layer(K, 0).unwrap()["entityInstances"], expected);

    let outside = p
        .drag_selection_group_with_geometry(K, &moved, [-128., 0.], &geometries, false, true, None)
        .unwrap();
    assert_eq!(outside["elementCount"], 0);
    assert_eq!(
        p.layer(K, 0).unwrap()["entityInstances"]
            .as_array()
            .unwrap(),
        &before.as_array().unwrap()[1..]
    );
}

#[test]
fn moving_a_selection_outside_drops_an_entity_and_its_selected_points_together() {
    let mut p = Project::new();
    let layer = p.add_layer("Actors", "Entities", 16).unwrap();
    let actor = p.add_entity_def("Actor", 16, 16).unwrap();
    let point = p
        .add_field_definition(Some(actor), "Target", "Point", false)
        .unwrap();
    p.add_entity(K, 0, actor, 32, 32).unwrap();
    let iid = p.layer(K, 0).unwrap()["entityInstances"][0]["iid"]
        .as_str()
        .unwrap()
        .to_owned();
    p.set_field_value(K, Some(&iid), point, json!({"cx":3,"cy":3}))
        .unwrap();
    let group = p.select_all_group(K, &[0]).unwrap();
    assert_eq!(group["elementCount"], 2);
    let geometries = json!([{"layerDefUid":layer,"origin":[0.,0.],"scale":1.}]);
    let (next, report) = p
        .drag_selection_group_with_report(K, &group, [-64., 0.], &geometries, false, false, None)
        .unwrap();
    assert_eq!(report.out_of_bounds, ["Actor"]);
    assert_eq!(next["elementCount"], 0);
    assert_eq!(p.layer(K, 0).unwrap()["entityInstances"], json!([]));
}

#[test]
fn drag_notices_prefer_instance_then_definition_names_and_resolve_point_fields() {
    let mut p = Project::new();
    let layer = p.add_layer("Actors", "Entities", 16).unwrap();
    let actor = p.add_entity_def("Actor", 16, 16).unwrap();
    let point = p
        .add_field_definition(Some(actor), "Target", "Point", false)
        .unwrap();
    let def = &mut p.json["defs"]["entities"][0];
    ldtk_core::set_display_name(def, "角色").unwrap();
    ldtk_core::set_display_name(&mut def["fieldDefs"][0], "目标点").unwrap();
    p.add_entity(K, 0, actor, 128, 128).unwrap();
    let iid = p.layer(K, 0).unwrap()["entityInstances"][0]["iid"]
        .as_str()
        .unwrap()
        .to_owned();
    p.set_field_value(K, Some(&iid), point, json!({"cx":1,"cy":1}))
        .unwrap();
    let geometries = json!([{"layerDefUid":layer,"origin":[0.,0.],"scale":1.}]);
    let drag = |p: &mut Project, x| {
        let group = p.copy_selection_group(K, &[0], [x, x, 16, 16]).unwrap();
        p.drag_selection_group_with_report(K, &group, [-192., 0.], &geometries, false, false, None)
            .unwrap()
            .1
            .out_of_bounds
    };
    assert_eq!(drag(&mut p, 16), ["目标点"]);
    assert_eq!(drag(&mut p.clone(), 128), ["角色"]);
    ldtk_core::set_display_name(
        &mut p.layer_mut(K, 0).unwrap()["entityInstances"][0],
        "矿工",
    )
    .unwrap();
    assert_eq!(drag(&mut p, 128), ["矿工"]);
}

#[test]
fn limited_copy_drag_moves_the_original_and_its_point_for_every_policy() {
    for policy in ["PreventAdding", "DiscardOldOnes", "MoveLastOne"] {
        let mut p = Project::new();
        let layer = p.add_layer("Actors", "Entities", 16).unwrap();
        let def = p.add_entity_def("Actor", 16, 16).unwrap();
        let point = p
            .add_field_definition(Some(def), "Target", "Point", false)
            .unwrap();
        p.update_entity_definition(
            def,
            &json!({"maxCount":1,"limitBehavior":policy,"limitScope":"PerLevel"}),
        )
        .unwrap();
        p.add_entity(K, 0, def, 32, 32).unwrap();
        let id = p.layer(K, 0).unwrap()["entityInstances"][0]["iid"]
            .as_str()
            .unwrap()
            .to_owned();
        p.set_field_value(K, Some(&id), point, json!({"cx":6,"cy":6}))
            .unwrap();
        let geometries = json!([{"layerDefUid":layer,"origin":[0.,0.],"scale":1.}]);
        let regions = json!([{"layerIndex":0,"rect":[2,2,1,1],"geometry":geometries[0]}]);
        let group = p
            .copy_selection_group_from_regions(K, &regions, [32, 32, 16, 16])
            .unwrap();
        let (next, report) = p
            .drag_selection_group_with_report(K, &group, [32., 16.], &geometries, true, false, None)
            .unwrap();
        assert_eq!(report.copy_limits, [(1, "Actor".to_owned())]);
        let entities = p.layer(K, 0).unwrap()["entityInstances"]
            .as_array()
            .unwrap();
        assert_eq!(entities.len(), 1);
        assert_eq!(entities[0]["iid"], id);
        assert_eq!(entities[0]["px"], json!([64, 48]));
        assert_eq!(
            entities[0]["fieldInstances"][0]["__value"],
            json!({"cx":8,"cy":7})
        );
        assert_eq!(
            next["layers"][0]["clipboard"]["entityInstances"][0]["iid"],
            id
        );
    }
}

#[test]
fn copy_drag_uses_the_available_slots_in_selection_order_and_moves_the_rest() {
    let mut p = Project::new();
    let layer = p.add_layer("Actors", "Entities", 16).unwrap();
    let def = p.add_entity_def("Actor", 16, 16).unwrap();
    p.update_entity_definition(def, &json!({"maxCount":3,"limitScope":"PerLevel"}))
        .unwrap();
    for x in [32, 96] {
        assert!(p.add_entity(K, 0, def, x, 32).unwrap());
    }
    let original = p.layer(K, 0).unwrap()["entityInstances"].clone();
    let group = p.select_all_group(K, &[0]).unwrap();
    let geometries = json!([{"layerDefUid":layer,"origin":[0.,0.],"scale":1.}]);
    let (next, report) = p
        .drag_selection_group_with_report(K, &group, [32., 16.], &geometries, true, false, None)
        .unwrap();
    assert_eq!(report.copy_limits, [(3, "Actor".to_owned())]);
    let entities = p.layer(K, 0).unwrap()["entityInstances"]
        .as_array()
        .unwrap();
    assert_eq!(entities.len(), 3);
    assert_eq!(entities[0], original[0]);
    assert_eq!(entities[1]["iid"], original[1]["iid"]);
    assert_eq!(entities[1]["px"], json!([128, 48]));
    assert_ne!(entities[2]["iid"], original[0]["iid"]);
    assert_eq!(entities[2]["px"], json!([64, 48]));
    assert_eq!(next["elementCount"], 2);
}

#[test]
fn mixed_grid_move_keeps_layer_cells_and_identity_and_zero_holes_do_not_erase_destinations() {
    let mut p = Project::new();
    p.add_layer("Small", "IntGrid", 8).unwrap();
    p.add_layer("Large", "IntGrid", 16).unwrap();
    p.paint_int_grid(K, 0, 0, 0, 1).unwrap();
    p.paint_int_grid(K, 1, 0, 0, 1).unwrap();
    p.paint_int_grid(K, 0, 2, 0, 1).unwrap();
    let group = p.copy_selection_group(K, &[0, 1], [0, 0, 32, 16]).unwrap();
    assert_eq!(group["compatibleGrids"], true);
    p.move_selection_group(K, &group, [32, 0], false, false)
        .unwrap();
    assert_eq!(p.layer(K, 0).unwrap()["intGridCsv"][2], 1);
    assert_eq!(p.layer(K, 1).unwrap()["intGridCsv"][4], 1);
}
#[test]
fn nonmultiple_grid_group_can_copy_but_move_is_rejected_atomically() {
    let mut p = Project::new();
    p.add_layer("Small", "IntGrid", 12).unwrap();
    p.add_layer("Large", "IntGrid", 16).unwrap();
    p.paint_int_grid(K, 0, 0, 0, 1).unwrap();
    p.paint_int_grid(K, 1, 0, 0, 1).unwrap();
    let group = p.copy_selection_group(K, &[0, 1], [0, 0, 48, 48]).unwrap();
    assert_eq!(group["compatibleGrids"], false);
    let before = p.json.clone();
    assert!(
        p.move_selection_group(K, &group, [48, 0], false, false)
            .is_err()
    );
    assert_eq!(p.json, before);
}
#[test]
fn group_copy_remaps_references_between_selected_entities_in_different_layers() {
    let mut p = Project::new();
    p.add_layer("One", "Entities", 16).unwrap();
    p.add_layer("Two", "Entities", 16).unwrap();
    let def = p.add_entity_def("Actor", 16, 16).unwrap();
    let field = p
        .add_field_definition(Some(def), "Link", "EntityRef", false)
        .unwrap();
    p.add_entity(K, 0, def, 16, 16).unwrap();
    p.add_entity(K, 1, def, 16, 16).unwrap();
    let a = p.layer(K, 0).unwrap()["entityInstances"][0]["iid"]
        .as_str()
        .unwrap()
        .to_owned();
    let b = p.layer(K, 1).unwrap()["entityInstances"][0]["iid"]
        .as_str()
        .unwrap()
        .to_owned();
    p.set_field_value(K, Some(&a), field, json!(b)).unwrap();
    let group = p.copy_selection_group(K, &[0, 1], [0, 0, 32, 32]).unwrap();
    p.paste_selection_group(K, &group, [32, 0], false, false, false)
        .unwrap();
    let copied_a = &p.layer(K, 0).unwrap()["entityInstances"][1];
    let copied_b = &p.layer(K, 1).unwrap()["entityInstances"][1];
    assert_ne!(copied_a["iid"], a);
    assert_ne!(copied_b["iid"], b);
    assert_eq!(
        copied_a["fieldInstances"][0]["__value"]["entityIid"],
        copied_b["iid"]
    );
}
#[test]
fn independently_selected_point_moves_without_moving_its_owner() {
    let mut p = Project::new();
    p.add_layer("Actors", "Entities", 16).unwrap();
    let def = p.add_entity_def("Actor", 16, 16).unwrap();
    let f = p
        .add_field_definition(Some(def), "Path", "Point", true)
        .unwrap();
    p.add_entity(K, 0, def, 128, 128).unwrap();
    let id = p.layer(K, 0).unwrap()["entityInstances"][0]["iid"]
        .as_str()
        .unwrap()
        .to_owned();
    p.set_field_value(K, Some(&id), f, json!([{"cx":1,"cy":1},{"cx":8,"cy":8}]))
        .unwrap();
    let group = p.copy_selection_group(K, &[0], [16, 16, 16, 16]).unwrap();
    assert_eq!(
        group["layers"][0]["clipboard"]["entityInstances"],
        json!([])
    );
    p.move_selection_group(K, &group, [16, 0], false, false)
        .unwrap();
    let e = &p.layer(K, 0).unwrap()["entityInstances"][0];
    assert_eq!(e["px"], json!([128, 128]));
    assert_eq!(
        e["fieldInstances"][0]["__value"],
        json!([{"cx":2,"cy":1},{"cx":8,"cy":8}])
    );
}
#[test]
fn mixed_cut_cleans_refs_and_select_all_includes_outside_allowed_entities() {
    let mut p = Project::new();
    p.add_layer("Actors", "Entities", 16).unwrap();
    let def = p.add_entity_def("Actor", 16, 16).unwrap();
    p.update_entity_definition(def, &json!({"allowOutOfBounds":true}))
        .unwrap();
    p.add_entity(K, 0, def, 16, 16).unwrap();
    p.move_entity(K, 0, 0, -16, -16).unwrap();
    let group = p.select_all_group(K, &[0]).unwrap();
    assert_eq!(
        group["layers"][0]["clipboard"]["entityInstances"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(p.delete_selection_group(K, &group).unwrap(), 1);
    assert_eq!(p.layer(K, 0).unwrap()["entityInstances"], json!([]));
    let _ = Value::Null;
}
#[test]
fn refreshing_or_moving_a_group_preserves_fields_edited_after_selection() {
    let mut p = Project::new();
    p.add_layer("Actors", "Entities", 16).unwrap();
    let def = p.add_entity_def("Actor", 16, 16).unwrap();
    let f = p
        .add_field_definition(Some(def), "Count", "Int", false)
        .unwrap();
    p.add_entity(K, 0, def, 16, 16).unwrap();
    let id = p.layer(K, 0).unwrap()["entityInstances"][0]["iid"]
        .as_str()
        .unwrap()
        .to_owned();
    let group = p.copy_selection_group(K, &[0], [0, 0, 32, 32]).unwrap();
    p.set_field_value(K, Some(&id), f, json!(23)).unwrap();
    p.layer_mut(K, 0).unwrap()["entityInstances"][0]["future"] = json!({"keep":true});
    let refreshed = p.refresh_selection_group(K, &group).unwrap();
    assert_eq!(
        refreshed["layers"][0]["clipboard"]["entityInstances"][0]["fieldInstances"][0]["__value"],
        23
    );
    p.move_selection_group(K, &group, [16, 0], false, false)
        .unwrap();
    let e = &p.layer(K, 0).unwrap()["entityInstances"][0];
    assert_eq!(e["iid"], id);
    assert_eq!(e["fieldInstances"][0]["__value"], 23);
    assert_eq!(e["future"], json!({"keep":true}));
}
#[test]
fn selection_group_flips_tiles_and_preserves_extensions() {
    let mut p = Project::new();
    let layer = p.add_layer("Art", "Tiles", 16).unwrap();
    let ts = p
        .add_tileset(std::path::Path::new("atlas.png"), 16, 32, 32)
        .unwrap();
    p.assign_tileset(layer, ts).unwrap();
    p.paint_tile(K, 0, 0, 0, 0, [0, 0], 0, false).unwrap();
    p.layer_mut(K, 0).unwrap()["gridTiles"][0]["future"] = json!(42);
    let group = p.copy_selection_group(K, &[0], [0, 0, 32, 16]).unwrap();
    p.paste_selection_group(K, &group, [32, 0], true, false, false)
        .unwrap();
    assert!(
        p.layer(K, 0).unwrap()["gridTiles"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["px"] == json!([48, 0]) && t["f"] == 1 && t["future"] == 42)
    );
}
#[test]
fn selected_points_outside_new_bounds_are_removed_without_corrupting_other_indices() {
    let mut p = Project::new();
    p.add_layer("Actors", "Entities", 16).unwrap();
    let e = p.add_entity_def("Actor", 16, 16).unwrap();
    let f = p
        .add_field_definition(Some(e), "Path", "Point", true)
        .unwrap();
    p.add_entity(K, 0, e, 16, 16).unwrap();
    let id = p.layer(K, 0).unwrap()["entityInstances"][0]["iid"]
        .as_str()
        .unwrap()
        .to_owned();
    p.set_field_value(K, Some(&id), f, json!([{"cx":14,"cy":0},{"cx":15,"cy":0}]))
        .unwrap();
    let group = p.copy_selection_group(K, &[0], [224, 0, 32, 16]).unwrap();
    p.move_selection_group(K, &group, [16, 0], false, false)
        .unwrap();
    assert_eq!(
        p.layer(K, 0).unwrap()["entityInstances"][0]["fieldInstances"][0]["__value"],
        json!([{"cx":15,"cy":0}])
    );
}
#[test]
fn selection_group_uses_layer_offsets_and_empty_space_policy() {
    let mut p = Project::new();
    p.add_layer("Cells", "IntGrid", 16).unwrap();
    p.layer_mut(K, 0).unwrap()["pxOffsetX"] = json!(4);
    p.layer_mut(K, 0).unwrap()["pxOffsetY"] = json!(8);
    p.refresh_derived_data().unwrap();
    p.paint_int_grid(K, 0, 0, 0, 1).unwrap();
    p.paint_int_grid(K, 0, 3, 0, 1).unwrap();
    let mut group = p.copy_selection_group(K, &[0], [4, 8, 32, 16]).unwrap();
    p.paste_selection_group(K, &group, [36, 8], false, false, false)
        .unwrap();
    assert_eq!(p.layer(K, 0).unwrap()["intGridCsv"][3], 1);
    group["emptySpace"] = json!(true);
    p.paste_selection_group(K, &group, [36, 8], false, false, false)
        .unwrap();
    assert_eq!(p.layer(K, 0).unwrap()["intGridCsv"][3], 0);
    assert_eq!(p.layer(K, 0).unwrap()["intGridCsv"][2], 1);
}
#[test]
fn malformed_or_missing_layer_group_paste_is_atomic() {
    let mut p = Project::new();
    p.add_layer("Cells", "IntGrid", 16).unwrap();
    p.paint_int_grid(K, 0, 0, 0, 1).unwrap();
    let mut group = p.select_all_group(K, &[0]).unwrap();
    group["layers"][0]["layerDefUid"] = json!(9999);
    let before = p.json.clone();
    assert!(
        p.paste_selection_group(K, &group, [16, 0], false, false, false)
            .is_err()
    );
    assert_eq!(p.json, before);
}
#[test]
fn an_empty_group_never_erases_arrival_data_even_with_empty_space_selection() {
    let mut p = Project::new();
    p.add_layer("Cells", "IntGrid", 16).unwrap();
    p.paint_int_grid(K, 0, 1, 0, 1).unwrap();
    let mut group = p.copy_selection_group(K, &[0], [0, 0, 16, 16]).unwrap();
    group["emptySpace"] = json!(true);
    assert_eq!(
        p.paste_selection_group(K, &group, [16, 0], false, false, false)
            .unwrap(),
        0
    );
    assert_eq!(p.layer(K, 0).unwrap()["intGridCsv"][1], 1);
}
#[test]
fn result_groups_can_move_repeatedly_without_collecting_other_cells() {
    let mut p = Project::new();
    p.add_layer("Cells", "IntGrid", 16).unwrap();
    p.paint_int_grid(K, 0, 0, 0, 1).unwrap();
    p.paint_int_grid(K, 0, 1, 1, 1).unwrap();
    let group = p.copy_selection_group(K, &[0], [0, 0, 16, 16]).unwrap();
    let group = p
        .move_selection_group_with_result(K, &group, [16, 0], false, false)
        .unwrap();
    assert_eq!(group["origin"], json!([16, 0]));
    let group = p
        .move_selection_group_with_result(K, &group, [16, 0], false, false)
        .unwrap();
    assert_eq!(group["origin"], json!([32, 0]));
    assert_eq!(p.layer(K, 0).unwrap()["intGridCsv"][2], 1);
    assert_eq!(p.layer(K, 0).unwrap()["intGridCsv"][17], 1);
    assert_eq!(p.layer(K, 0).unwrap()["intGridCsv"][1], 0);
}
fn project_with_two_path_points() -> Project {
    let mut p = Project::new();
    p.add_layer("Actors", "Entities", 16).unwrap();
    let e = p.add_entity_def("Actor", 16, 16).unwrap();
    let f = p
        .add_field_definition(Some(e), "Path", "Point", true)
        .unwrap();
    p.add_entity(K, 0, e, 128, 128).unwrap();
    let id = p.layer(K, 0).unwrap()["entityInstances"][0]["iid"]
        .as_str()
        .unwrap()
        .to_owned();
    p.set_field_value(K, Some(&id), f, json!([{"cx":0,"cy":0},{"cx":1,"cy":0}]))
        .unwrap();
    p
}

#[test]
fn copied_owner_and_points_keep_extra_metadata_through_another_move() {
    let mut project = project_with_two_path_points();
    project.layer_mut(K, 0).unwrap()["entityInstances"][0]["custom"] = json!({"label":"矿工"});
    let mut group = project
        .copy_selection_group(K, &[0], [0, 0, 160, 160])
        .unwrap();
    group["layers"][0]["points"][1]["extension"] = json!({"keep":true});
    let pasted = project
        .paste_selection_group_with_result(K, &group, [16, 0], false, false, false)
        .unwrap();
    let moved = project
        .move_selection_group_with_result(K, &pasted, [16, 0], false, false)
        .unwrap();
    let original = &group["layers"][0]["clipboard"]["entityInstances"][0];
    assert_eq!(original["px"], json!([128, 128]));
    for (result, x) in [(&pasted, 2), (&moved, 3)] {
        let layer = &result["layers"][0];
        let owner = &layer["clipboard"]["entityInstances"][0];
        assert_ne!(owner["iid"], original["iid"]);
        assert_eq!(owner["custom"], json!({"label":"矿工"}));
        let point = &layer["points"][1];
        assert_eq!(point["entityIid"], owner["iid"]);
        assert_eq!(point["extension"], json!({"keep":true}));
        assert_eq!(point["value"], json!({"cx":x,"cy":0}));
        assert_eq!(owner["fieldInstances"][0]["__value"][1], point["value"]);
    }
}

#[test]
fn pasted_point_result_tracks_inserted_indices_and_can_move_again() {
    let mut p = project_with_two_path_points();
    let group = p.copy_selection_group(K, &[0], [0, 0, 32, 16]).unwrap();
    let group = p
        .paste_selection_group_with_result(K, &group, [16, 0], false, false, false)
        .unwrap();
    let indices: Vec<_> = group["layers"][0]["points"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["arrayIndex"].as_u64().unwrap())
        .collect();
    assert_eq!(indices, vec![0, 2]);
    p.move_selection_group_with_result(K, &group, [16, 0], false, false)
        .unwrap();
    assert_eq!(
        p.layer(K, 0).unwrap()["entityInstances"][0]["fieldInstances"][0]["__value"],
        json!([{"cx":2,"cy":0},{"cx":0,"cy":0},{"cx":3,"cy":0},{"cx":1,"cy":0}])
    );
}

#[test]
fn cut_path_points_keep_their_slots_across_layers_and_history() {
    let mut p = Project::new();
    p.add_layer("Actors", "Entities", 16).unwrap();
    p.add_layer("Paths", "Entities", 16).unwrap();
    let actor = p.add_entity_def("Actor", 16, 16).unwrap();
    let path = p
        .add_field_definition(Some(actor), "Path", "Point", true)
        .unwrap();
    for x in [8, 24] {
        p.add_entity(K, 0, actor, x, 8).unwrap();
    }
    p.add_entity(K, 1, actor, 128, 128).unwrap();
    let owner = p.layer(K, 1).unwrap()["entityInstances"][0]["iid"]
        .as_str()
        .unwrap()
        .to_owned();
    let points = |xs: [i32; 5]| json!(xs.map(|cx| json!({"cx":cx,"cy":0})));
    p.set_field_value(K, Some(&owner), path, points([7, 0, 1, 5, 6]))
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("Paths.ldtk");
    p.set_external_levels(true).unwrap();
    p.save(&file).unwrap();
    let (mut p, snapshot) = Project::load_with_snapshot(&file).unwrap();
    let geo = json!([0, 1].map(
        |i| json!({"layerDefUid":p.layer(K,i).unwrap()["layerDefUid"],"origin":[0.,0.],"scale":1.})
    ));
    let group = p.copy_selection_group(K, &[0, 1], [0, 0, 32, 16]).unwrap();
    let group = p.refresh_selection_group_geometry(K, &group, &geo).unwrap();
    assert_eq!(group["elementCount"], 4);
    let mut history = ldtk_core::History::default();
    let before = p.level(K).unwrap().clone();
    history.begin(&p, K);
    p.delete_selection_group(K, &group).unwrap();
    assert!(history.commit(&p));
    let cut = p.level(K).unwrap().clone();
    history.begin(&p, K);
    let pasted = p
        .paste_cut_selection_group_with_geometry(K, &group, [32., 0.], &geo, false)
        .unwrap();
    assert!(history.commit(&p));
    let after = p.level(K).unwrap().clone();
    let values = |p: &Project| {
        p.layer(K, 1).unwrap()["entityInstances"][0]["fieldInstances"][0]["__value"].clone()
    };
    assert_eq!(values(&p), points([7, 2, 3, 5, 6]));
    for (redo, expected) in [
        (false, &cut),
        (false, &before),
        (true, &cut),
        (true, &after),
    ] {
        assert!(history.try_level_change(&mut p, K, redo).unwrap());
        assert_eq!(p.level(K).unwrap(), expected);
    }
    p.move_selection_group_with_geometry(K, &pasted, [16., 0.], &geo, false, false)
        .unwrap();
    assert_eq!(values(&p), points([7, 3, 4, 5, 6]));
    p.save_with_snapshot_and_progress(&file, Some(&snapshot), |_, _, _, _| {})
        .unwrap();
    assert_eq!(values(&Project::load(&file).unwrap()), values(&p));
}

#[test]
fn copied_path_points_stay_selected_for_the_next_drag_and_undo() {
    for drag_copy in [false, true] {
        let mut p = project_with_two_path_points();
        let uid = &p.layer(K, 0).unwrap()["layerDefUid"];
        let geo = json!([{"layerDefUid":uid,"origin":[0.,0.],"scale":1.}]);
        let regions = json!([{"layerIndex":0,"rect":[0,0,2,1],"geometry":geo[0]}]);
        let group = p
            .copy_selection_group_from_regions(K, &regions, [0, 0, 32, 16])
            .unwrap();
        let mut history = ldtk_core::History::default();
        let before = p.level(K).unwrap().clone();
        history.begin(&p, K);
        let copied = if drag_copy {
            p.drag_selection_group_with_geometry(K, &group, [48., 0.], &geo, true, false, None)
        } else {
            p.paste_selection_group_with_geometry(K, &group, [48., 0.], &geo, false, false, false)
        }
        .unwrap();
        assert!(history.commit(&p));
        assert_eq!(copied["elementCount"], 2);
        assert_eq!(copied["layers"][0]["points"][1]["arrayIndex"], 2);
        let pasted = p.level(K).unwrap().clone();
        history.begin(&p, K);
        p.drag_selection_group_with_geometry(K, &copied, [16., 0.], &geo, false, false, None)
            .unwrap();
        assert!(history.commit(&p));
        assert_eq!(
            p.layer(K, 0).unwrap()["entityInstances"][0]["fieldInstances"][0]["__value"],
            json!([{"cx":4,"cy":0},{"cx":0,"cy":0},{"cx":5,"cy":0},{"cx":1,"cy":0}])
        );
        let moved = p.level(K).unwrap().clone();
        for (redo, expected) in [
            (false, &pasted),
            (false, &before),
            (true, &pasted),
            (true, &moved),
        ] {
            assert!(history.try_level_change(&mut p, K, redo).unwrap());
            assert_eq!(p.level(K).unwrap(), expected);
        }
    }
}

#[test]
#[ignore = "release selection paste with long point paths"]
fn benchmark_paste_entity_with_path() {
    use std::time::{Duration, Instant};

    let mut p = Project::new();
    p.add_layer("Actors", "Entities", 16).unwrap();
    let actor = p.add_entity_def("Actor", 16, 16).unwrap();
    let field = p
        .add_field_definition(Some(actor), "Path", "Point", true)
        .unwrap();
    p.add_entity(K, 0, actor, 8, 8).unwrap();
    let iid = p.layer(K, 0).unwrap()["entityInstances"][0]["iid"]
        .as_str()
        .unwrap()
        .to_owned();
    for size in [512, 2048] {
        let path = (0..size)
            .map(|i| json!({"cx":i % 8, "cy":i / 8 % 8}))
            .collect();
        p.set_field_value(K, Some(&iid), field, Value::Array(path))
            .unwrap();
        let group = p.copy_selection_group(K, &[0], [0, 0, 128, 128]).unwrap();
        let mut times = [Duration::ZERO; 5];
        for time in &mut times {
            let mut edited = p.clone();
            let start = Instant::now();
            let result = edited
                .paste_selection_group_with_result(K, &group, [128, 0], true, false, false)
                .unwrap();
            *time = start.elapsed();
            let points = result["layers"][0]["points"].as_array().unwrap();
            assert_eq!(points.len(), size);
            for (i, point) in points.iter().enumerate() {
                assert_eq!(point["arrayIndex"], i);
                assert_eq!(point["value"], json!({"cx":15 - i % 8, "cy":i / 8 % 8}));
            }
        }
        times.sort_unstable();
        eprintln!(
            "Paste {size} points: median {:?}; samples {times:?}",
            times[2]
        );
    }
}

fn cut_link_fixture(
    symmetric: bool,
    incoming: bool,
) -> (Project, LevelKey, Vec<String>, Value, Value, i64) {
    let mut p = Project::new();
    let dest = p.add_level(None, "Dest", 160, 80).unwrap();
    let layer = p.add_layer("Actors", "Entities", 16).unwrap();
    let actor = p.add_entity_def("Actor", 16, 16).unwrap();
    let link = p
        .add_field_definition(Some(actor), "Target", "EntityRef", false)
        .unwrap();
    p.update_field_definition(
        link,
        &json!({"symmetricalRef":symmetric, "allowOutOfLevelRef":symmetric}),
    )
    .unwrap();
    for x in [8, 56, 88] {
        p.add_entity(K, 0, actor, x, 8).unwrap();
    }
    let ids: Vec<_> = p
        .iter_entities()
        .map(|e| e.entity["iid"].as_str().unwrap().to_owned())
        .collect();
    let (from, to) = if incoming { (1, 0) } else { (0, 1) };
    p.set_field_value(K, Some(&ids[from]), link, json!(ids[to]))
        .unwrap();
    p.set_external_levels(true).unwrap();
    let geometry = json!([{"layerDefUid":layer,"origin":[0,0],"scale":1.}]);
    let group = p.copy_selection_group(K, &[0], [0, 0, 16, 16]).unwrap();
    let group = p
        .refresh_selection_group_geometry(K, &group, &geometry)
        .unwrap();
    (p, dest, ids, group, geometry, link)
}

fn cut_target(p: &Project, id: &str) -> Value {
    p.entity_by_iid(id).unwrap().entity["fieldInstances"][0]["__value"]["entityIid"].clone()
}

#[test]
fn cut_rejects_disallowed_cross_level_links_in_both_directions() {
    for incoming in [false, true] {
        let (mut p, dest, ids, group, geometry, _) = cut_link_fixture(false, incoming);
        let cut = p.cut_group_for_paste(K, &group).unwrap();
        assert!(
            cut.paste(&mut p, dest, &group, [96., 0.], &geometry, false)
                .is_err()
        );
        assert!(p.entity_by_iid(&ids[0]).is_none());
        cut.paste(&mut p, K, &group, [96., 0.], &geometry, false)
            .unwrap();
        let (from, to) = if incoming { (1, 0) } else { (0, 1) };
        assert_eq!(cut_target(&p, &ids[from]), ids[to]);
    }
}

#[test]
fn cut_preserves_a_new_symmetric_partner_without_a_stale_backlink() {
    let (mut p, dest, ids, group, geometry, field) = cut_link_fixture(true, false);
    let cut = p.cut_group_for_paste(K, &group).unwrap();
    p.set_field_value(K, Some(&ids[1]), field, json!(ids[2]))
        .unwrap();
    cut.paste(&mut p, dest, &group, [96., 0.], &geometry, false)
        .unwrap();
    assert!(cut_target(&p, &ids[0]).is_null());
    assert_eq!(cut_target(&p, &ids[1]), ids[2]);
    assert_eq!(cut_target(&p, &ids[2]), ids[1]);
}

#[test]
fn cut_entity_rejects_clipped_attached_points_and_can_retry() {
    for array in [false, true] {
        let mut p = Project::new();
        p.resize_level(K, 128, 64, 0, 0).unwrap();
        let layer = p.add_layer("Actors", "Entities", 16).unwrap();
        let actor = p.add_entity_def("Actor", 16, 16).unwrap();
        let field = p
            .add_field_definition(Some(actor), "Path", "Point", array)
            .unwrap();
        p.add_entity(K, 0, actor, 24, 8).unwrap();
        let iid = p.layer(K, 0).unwrap()["entityInstances"][0]["iid"]
            .as_str()
            .unwrap()
            .to_owned();
        let points = |dx| {
            let end = json!({"cx":6 + dx,"cy":0});
            if array {
                json!([{"cx":1 + dx,"cy":0}, null, end])
            } else {
                end
            }
        };
        p.set_field_value(K, Some(&iid), field, points(0)).unwrap();
        // The far endpoint belongs to the actor even outside the marquee.
        let group = p.copy_selection_group(K, &[0], [16, 0, 16, 16]).unwrap();
        let geo = json!([{"layerDefUid":layer,"origin":[0,0],"scale":1.}]);
        p.delete_selection_group(K, &group).unwrap();
        let cut = p.level(K).unwrap().clone();
        let failed = p.paste_cut_selection_group_with_geometry(K, &group, [48., 0.], &geo, false);
        assert!(failed.is_err(), "array={array}");
        assert_eq!(p.level(K).unwrap(), &cut);
        p.paste_cut_selection_group_with_geometry(K, &group, [32., 0.], &geo, false)
            .unwrap();
        let moved = &p.layer(K, 0).unwrap()["entityInstances"][0];
        assert_eq!(moved["iid"], iid);
        assert_eq!(moved["fieldInstances"][0]["__value"], points(1));
    }
}

#[test]
fn copied_path_indices_skip_clipped_points_but_keep_null_slots() {
    let mut source = Project::new();
    source.resize_level(K, 128, 64, 0, 0).unwrap();
    let layer = source.add_layer("Actors", "Entities", 16).unwrap();
    let actor = source.add_entity_def("Actor", 16, 16).unwrap();
    let field = source
        .add_field_definition(Some(actor), "Path", "Point", true)
        .unwrap();
    source.add_entity(K, 0, actor, 56, 8).unwrap();
    let iid = source.layer(K, 0).unwrap()["entityInstances"][0]["iid"]
        .as_str()
        .unwrap()
        .to_owned();
    let pt = |x| json!({"cx":x,"cy":0});
    let original = json!([pt(0), null, pt(2), pt(1), pt(3), pt(6)]);
    source
        .set_field_value(K, Some(&iid), field, original.clone())
        .unwrap();
    let group = source
        .copy_selection_group(K, &[0], [0, 0, 64, 16])
        .unwrap();
    let geometry = json!([{"layerDefUid":layer,"origin":[0,0],"scale":1.}]);
    for use_geometry in [false, true] {
        let mut p = source.clone();
        let pasted = if use_geometry {
            p.paste_selection_group_with_geometry(
                K,
                &group,
                [96., 0.],
                &geometry,
                true,
                false,
                false,
            )
        } else {
            p.paste_selection_group_with_result(K, &group, [96, 0], true, false, false)
        }
        .unwrap();
        let copied = &p.layer(K, 0).unwrap()["entityInstances"][1];
        assert_eq!(
            copied["fieldInstances"][0]["__value"],
            json!([null, pt(7), pt(6), pt(3)])
        );
        let points = pasted["layers"][0]["points"].as_array().unwrap();
        assert_eq!(points.len(), 2);
        for (index, point) in points.iter().enumerate() {
            assert_eq!(point["entityIid"], copied["iid"]);
            assert_eq!(point["arrayIndex"], index + 1);
            assert_eq!(point["value"], pt(7 - index));
        }
        if use_geometry {
            p.move_selection_group_with_geometry(K, &pasted, [-16., 0.], &geometry, false, false)
        } else {
            p.move_selection_group_with_result(K, &pasted, [-16, 0], false, false)
        }
        .unwrap();
        let actors = &p.layer(K, 0).unwrap()["entityInstances"];
        assert_eq!(actors[0]["fieldInstances"][0]["__value"], original);
        assert_eq!(
            actors[1]["fieldInstances"][0]["__value"],
            json!([null, pt(6), pt(5), pt(3)])
        );
    }
}

#[test]
fn pasted_entity_result_tracks_new_iid_and_preserves_original_on_next_move() {
    let mut p = Project::new();
    p.add_layer("Actors", "Entities", 16).unwrap();
    let e = p.add_entity_def("Actor", 16, 16).unwrap();
    p.add_entity(K, 0, e, 16, 16).unwrap();
    let original = p.layer(K, 0).unwrap()["entityInstances"][0]["iid"].clone();
    let group = p.copy_selection_group(K, &[0], [0, 0, 32, 32]).unwrap();
    let group = p
        .paste_selection_group_with_result(K, &group, [32, 0], false, false, false)
        .unwrap();
    assert_ne!(
        group["layers"][0]["clipboard"]["entityInstances"][0]["iid"],
        original
    );
    p.move_selection_group_with_result(K, &group, [16, 0], false, false)
        .unwrap();
    assert_eq!(
        p.layer(K, 0).unwrap()["entityInstances"][0]["px"],
        json!([16, 16])
    );
    assert_eq!(
        p.layer(K, 0).unwrap()["entityInstances"][1]["px"],
        json!([64, 16])
    );
}
#[test]
fn explicit_layer_geometry_uses_scaled_grids_and_source_entity_point_deltas() {
    let mut p = Project::new();
    p.add_layer("Grid", "IntGrid", 16).unwrap();
    p.add_layer("Actors", "Entities", 16).unwrap();
    let def = p.add_entity_def("Actor", 16, 16).unwrap();
    let field = p
        .add_field_definition(Some(def), "Path", "Point", true)
        .unwrap();
    p.paint_int_grid(K, 1, 0, 0, 1).unwrap();
    p.add_entity(K, 0, def, 8, 8).unwrap();
    let id = p.layer(K, 0).unwrap()["entityInstances"][0]["iid"]
        .as_str()
        .unwrap()
        .to_owned();
    p.set_field_value(K, Some(&id), field, json!([{"cx":0,"cy":0}]))
        .unwrap();
    let geometry = json!([{"layerDefUid":p.layer(K,0).unwrap()["layerDefUid"],"origin":[100.,50.],"scale":0.5},{"layerDefUid":p.layer(K,1).unwrap()["layerDefUid"],"origin":[100.,50.],"scale":1.}]);
    let regions = json!([{"layerIndex":0,"rect":[0,0,2,2],"geometry":geometry[0]},{"layerIndex":1,"rect":[0,0,1,1],"geometry":geometry[1]}]);
    let group = p
        .copy_selection_group_from_regions(K, &regions, [100, 50, 16, 16])
        .unwrap();
    assert_eq!(group["scaledGridSize"], 16.);
    let next = p
        .move_selection_group_with_geometry(K, &group, [16., 0.], &geometry, false, false)
        .unwrap();
    assert_eq!(p.layer(K, 1).unwrap()["intGridCsv"][1], 1);
    assert_eq!(
        p.layer(K, 0).unwrap()["entityInstances"][0]["px"],
        json!([24, 8])
    );
    assert_eq!(
        p.layer(K, 0).unwrap()["entityInstances"][0]["fieldInstances"][0]["__value"][0]["cx"],
        2
    );
    p.move_selection_group_with_geometry(K, &next, [16., 0.], &geometry, false, false)
        .unwrap();
    assert_eq!(
        p.layer(K, 0).unwrap()["entityInstances"][0]["px"],
        json!([40, 8])
    );
    assert_eq!(p.layer(K, 1).unwrap()["intGridCsv"][2], 1);
}
#[test]
fn scaled_group_copy_keeps_cross_layer_refs_and_live_point_selection() {
    let mut p = Project::new();
    p.add_layer("A", "Entities", 16).unwrap();
    p.add_layer("B", "Entities", 16).unwrap();
    let def = p.add_entity_def("Actor", 16, 16).unwrap();
    let link = p
        .add_field_definition(Some(def), "Link", "EntityRef", false)
        .unwrap();
    let point = p
        .add_field_definition(Some(def), "Path", "Point", true)
        .unwrap();
    p.add_entity(K, 0, def, 8, 8).unwrap();
    p.add_entity(K, 1, def, 8, 8).unwrap();
    let a = p.layer(K, 0).unwrap()["entityInstances"][0]["iid"]
        .as_str()
        .unwrap()
        .to_owned();
    let b = p.layer(K, 1).unwrap()["entityInstances"][0]["iid"]
        .as_str()
        .unwrap()
        .to_owned();
    p.set_field_value(K, Some(&a), link, json!(b)).unwrap();
    p.set_field_value(K, Some(&a), point, json!([{"cx":0,"cy":0}]))
        .unwrap();
    let geometries = json!([{"layerDefUid":p.layer(K,0).unwrap()["layerDefUid"],"origin":[0,0],"scale":0.5},{"layerDefUid":p.layer(K,1).unwrap()["layerDefUid"],"origin":[0,0],"scale":1.}]);
    let regions = json!([{"layerIndex":0,"rect":[0,0,1,1],"geometry":geometries[0]},{"layerIndex":1,"rect":[0,0,1,1],"geometry":geometries[1]}]);
    let group = p
        .copy_selection_group_from_regions(K, &regions, [0, 0, 16, 16])
        .unwrap();
    let pasted = p
        .paste_selection_group_with_geometry(K, &group, [16., 0.], &geometries, false, false, false)
        .unwrap();
    assert_eq!(
        p.layer(K, 0).unwrap()["entityInstances"][1]["fieldInstances"][0]["__value"]["entityIid"],
        p.layer(K, 1).unwrap()["entityInstances"][1]["iid"]
    );
    assert_eq!(pasted["layers"][0]["points"].as_array().unwrap().len(), 1);
    p.move_selection_group_with_geometry(K, &pasted, [16., 0.], &geometries, false, false)
        .unwrap();
    assert_eq!(
        p.layer(K, 0).unwrap()["entityInstances"][1]["fieldInstances"][1]["__value"][0]["cx"],
        4
    );
    assert_eq!(
        p.layer(K, 0).unwrap()["entityInstances"][0]["fieldInstances"][1]["__value"][0]["cx"],
        0
    );
}

#[test]
fn empty_large_grid_layers_clear_arrival_rects_and_follow_repeated_moves() {
    let mut p = Project::new();
    p.add_layer("Large", "IntGrid", 32).unwrap();
    p.add_layer("Small", "IntGrid", 8).unwrap();
    p.paint_int_grid(K, 0, 0, 0, 1).unwrap();
    p.paint_int_grid(K, 1, 1, 0, 1).unwrap();
    p.paint_int_grid(K, 1, 2, 0, 1).unwrap();
    let geometry = json!([
        {"layerDefUid":p.layer(K,0).unwrap()["layerDefUid"],"origin":[0.,0.],"scale":1.,"visible":true},
        {"layerDefUid":p.layer(K,1).unwrap()["layerDefUid"],"origin":[0.,0.],"scale":1.,"visible":true}
    ]);
    let regions = json!([
        {"layerIndex":0,"rect":[0,0,4,4],"geometry":geometry[0]},
        {"layerIndex":1,"rect":[0,0,1,1],"geometry":geometry[1]}
    ]);
    let mut group = p
        .copy_selection_group_from_regions(K, &regions, [0, 0, 32, 32])
        .unwrap();
    group["emptySpace"] = json!(true);
    assert_eq!(group["scaledGridSize"], 8.);
    for (x, next_cell) in [(32., 1), (64., 2)] {
        group = p
            .move_selection_group_with_geometry(K, &group, [32., 0.], &geometry, false, false)
            .unwrap();
        assert_eq!(
            p.layer(K, 1).unwrap()["intGridCsv"][next_cell],
            0,
            "empty large layer must clear the moved world rectangle at {x}"
        );
        assert_eq!(group["originalRects"][0]["leftPx"], x);
    }
    assert_eq!(p.layer(K, 0).unwrap()["intGridCsv"][8], 1);
}

#[test]
fn geometry_copy_clears_visible_unselectable_layers_but_not_hidden_layers() {
    let mut p = Project::new();
    let tiles = p.add_layer("Art", "Tiles", 16).unwrap();
    let ts = p
        .add_tileset(std::path::Path::new("art.png"), 16, 32, 32)
        .unwrap();
    p.assign_tileset(tiles, ts).unwrap();
    p.add_layer("Hidden", "IntGrid", 16).unwrap();
    let inactive = p.add_layer("Inactive", "IntGrid", 16).unwrap();
    p.add_layer("Small", "IntGrid", 8).unwrap();
    let def = &mut p.json["defs"]["layers"][1];
    assert_eq!(def["uid"], inactive);
    def["canSelectWhenInactive"] = json!(false);
    def["tilesetDefUid"] = json!(ts);
    def["autoRuleGroups"] = json!([{"uid":800,"rules":[
        {"uid":801,"size":1,"pattern":[1],"tileRectsIds":[[1]],"chance":1}
    ]}]);
    p.paint_int_grid(K, 0, 0, 0, 1).unwrap();
    p.paint_int_grid(K, 1, 2, 0, 1).unwrap();
    assert_eq!(
        p.layer(K, 1).unwrap()["autoLayerTiles"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    p.paint_int_grid(K, 2, 2, 0, 1).unwrap();
    p.paint_tile(K, 3, 2, 0, 0, [0, 0], 0, false).unwrap();
    let geometry = json!((0..4).map(|i| json!({"layerDefUid":p.layer(K,i).unwrap()["layerDefUid"],"origin":[100.,50.],"scale":0.5,"visible":i!=2})).collect::<Vec<_>>());
    // Only the active layer contributes selected objects. Arrival cleanup is
    // separately defined over visible layers, using raw offsets/grid in source.
    let regions = json!([{"layerIndex":0,"rect":[0,0,4,2],"geometry":geometry[0]}]);
    let mut group = p
        .copy_selection_group_from_regions(K, &regions, [0, 0, 32, 16])
        .unwrap();
    group["emptySpace"] = json!(true);
    p.paste_selection_group_with_geometry(K, &group, [32., 0.], &geometry, false, false, false)
        .unwrap();
    assert_eq!(p.layer(K, 1).unwrap()["intGridCsv"][2], 0);
    assert_eq!(p.layer(K, 1).unwrap()["autoLayerTiles"], json!([]));
    assert_eq!(p.layer(K, 2).unwrap()["intGridCsv"][2], 1);
    assert!(
        p.layer(K, 3).unwrap()["gridTiles"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        p.layer(K, 0).unwrap()["intGridCsv"][0],
        1,
        "copy retains original material"
    );
}

#[test]
#[ignore = "release multi-rectangle arrival cleanup benchmark"]
fn benchmark_disjoint_arrival_cleanup() {
    use std::time::{Duration, Instant};

    let mut p = Project::new();
    let side = 128;
    p.resize_level(K, side * 16, side * 16, 0, 0).unwrap();
    let art = p.add_layer("Art", "Tiles", 16).unwrap();
    let atlas = p
        .add_tileset(std::path::Path::new("art.png"), 16, 32, 32)
        .unwrap();
    p.assign_tileset(art, atlas).unwrap();
    let grid = p.add_layer("Grid", "IntGrid", 16).unwrap();
    let geometry = json!([
        {"layerDefUid":grid,"origin":[0.,0.],"scale":1.},
        {"layerDefUid":art,"origin":[0.,0.],"scale":1.}
    ]);
    let mut previous = None;
    let cells = (0..side)
        .map(|n| [n % (side / 2) * 2, n / (side / 2) * 2])
        .collect::<Vec<_>>();
    for &[x, y] in &cells {
        p.paint_int_grid(K, 0, x, y, 1).unwrap();
        let regions = json!([{"layerIndex":0,"rect":[x,y,1,1],"geometry":geometry[0]}]);
        let mut group = p
            .copy_selection_group_from_regions(K, &regions, [x * 16, y * 16, 16, 16])
            .unwrap();
        group["emptySpace"] = json!(true);
        previous = Some(match previous {
            Some(previous) => p
                .append_selection_group(K, &previous, group, &geometry)
                .unwrap(),
            None => group,
        });
    }
    let group = previous.unwrap();
    let mut tiles = Vec::new();
    let mut expected = Vec::new();
    for y in 0..side {
        for x in 0..side {
            let tile = json!({"px":[x*16,y*16],"src":[0,0],"t":0,"f":0,"a":1,"d":[y*side+x]});
            if !cells.contains(&[x, y - 64]) {
                expected.push(tile.clone());
            }
            tiles.push(tile);
        }
    }
    p.layer_mut(K, 1).unwrap()["gridTiles"] = Value::Array(tiles);
    let mut times = [Duration::ZERO; 7];
    for time in &mut times {
        let mut edited = p.clone();
        let start = Instant::now();
        let pasted = edited
            .paste_selection_group_with_geometry(
                K,
                &group,
                [0., 64. * 16.],
                &geometry,
                false,
                false,
                false,
            )
            .unwrap();
        *time = start.elapsed();
        assert_eq!(
            pasted["originalRects"].as_array().unwrap().len(),
            cells.len()
        );
        assert_eq!(
            edited.layer(K, 1).unwrap()["gridTiles"].as_array().unwrap(),
            &expected
        );
    }
    times.sort_unstable();
    eprintln!(
        "Disjoint arrival cleanup: median {:?}; samples {times:?}",
        times[3]
    );
}

#[test]
fn overlapping_arrival_rectangles_only_remove_covered_tile_stacks() {
    let mut p = Project::new();
    let art = p.add_layer("Art", "Tiles", 16).unwrap();
    let atlas = p
        .add_tileset(std::path::Path::new("art.png"), 16, 32, 32)
        .unwrap();
    p.assign_tileset(art, atlas).unwrap();
    let grid = p.add_layer("Grid", "IntGrid", 16).unwrap();
    p.layer_mut(K, 1).unwrap()["pxOffsetX"] = json!(4);
    p.refresh_derived_data().unwrap();
    p.paint_int_grid(K, 0, 0, 0, 1).unwrap();
    let tile = |x, y, tag| json!({"px":[x*16,y*16],"src":[0,0],"t":0,"f":0,"d":[y*16+x],"tag":tag});
    p.layer_mut(K, 1).unwrap()["gridTiles"] = json!([
        tile(3, 1, "gap-a"),
        tile(0, 1, "bottom"),
        tile(4, 1, "covered"),
        tile(2, 0, "above"),
        tile(1, 1, "overlap"),
        tile(0, 1, "top"),
        tile(3, 1, "gap-b"),
        tile(2, 1, "right"),
        tile(4, 2, "below")
    ]);
    let geometry = json!([
        {"layerDefUid":grid,"origin":[0.,0.],"scale":1.},
        {"layerDefUid":art,"origin":[100.,100.],"scale":0.5}
    ]);
    let mut group = p.copy_selection_group(K, &[0], [0, 0, 96, 16]).unwrap();
    group["emptySpace"] = json!(true);
    group["originalRects"] = json!([
        {"leftPx":4,"rightPx":35,"topPx":0,"bottomPx":15},
        {"leftPx":20,"rightPx":51,"topPx":0,"bottomPx":15},
        {"leftPx":68,"rightPx":83,"topPx":0,"bottomPx":15}
    ]);
    for with_large_off_layer_rect in [false, true] {
        let mut edited = p.clone();
        if with_large_off_layer_rect {
            // Keep off-layer data in the clipboard without enumerating its area.
            group["originalRects"].as_array_mut().unwrap().push(json!({
                "leftPx":-1e20,"rightPx":1e20,"topPx":-1e20,"bottomPx":-80.
            }));
        }
        let original = group.clone();
        let pasted = edited
            .paste_selection_group_with_geometry(
                K,
                &group,
                [0., 16.],
                &geometry,
                false,
                false,
                false,
            )
            .unwrap();
        assert_eq!(group, original);
        assert_eq!(
            pasted["originalRects"].as_array().unwrap().len(),
            3 + usize::from(with_large_off_layer_rect)
        );
        assert_eq!(pasted["originalRects"][0]["topPx"], 16.);
        assert_eq!(
            edited.layer(K, 1).unwrap()["gridTiles"],
            json!([
                tile(3, 1, "gap-a"),
                tile(2, 0, "above"),
                tile(3, 1, "gap-b"),
                tile(4, 2, "below")
            ])
        );
    }
}

#[test]
fn disjoint_original_rectangles_do_not_clear_the_gap_between_them() {
    let mut p = Project::new();
    p.add_layer("Grid", "IntGrid", 8).unwrap();
    for x in [0, 3, 4, 5, 6, 7] {
        p.paint_int_grid(K, 0, x, 0, 1).unwrap();
    }
    let geometry =
        json!([{"layerDefUid":p.layer(K,0).unwrap()["layerDefUid"],"origin":[0.,0.],"scale":1.}]);
    let regions = json!([{"layerIndex":0,"rect":[0,0,4,1],"geometry":geometry[0]}]);
    let mut group = p
        .copy_selection_group_from_regions(K, &regions, [0, 0, 32, 8])
        .unwrap();
    group["emptySpace"] = json!(true);
    group["originalRects"] = json!([
        {"leftPx":0.,"rightPx":7.,"topPx":0.,"bottomPx":7.},
        {"leftPx":24.,"rightPx":31.,"topPx":0.,"bottomPx":7.}
    ]);
    p.move_selection_group_with_geometry(K, &group, [32., 0.], &geometry, false, false)
        .unwrap();
    assert_eq!(p.layer(K, 0).unwrap()["intGridCsv"][5], 1);
    assert_eq!(p.layer(K, 0).unwrap()["intGridCsv"][6], 1);
}

#[test]
fn a_rectangle_without_elements_does_not_move_or_clear_arrival_with_geometry() {
    let mut p = Project::new();
    p.add_layer("Grid", "IntGrid", 16).unwrap();
    p.paint_int_grid(K, 0, 2, 0, 1).unwrap();
    let geometry =
        json!([{"layerDefUid":p.layer(K,0).unwrap()["layerDefUid"],"origin":[0.,0.],"scale":1.}]);
    let regions = json!([{"layerIndex":0,"rect":[0,0,1,1],"geometry":geometry[0]}]);
    let mut group = p
        .copy_selection_group_from_regions(K, &regions, [0, 0, 16, 16])
        .unwrap();
    group["emptySpace"] = json!(true);
    let before = p.json.clone();
    let next = p
        .move_selection_group_with_geometry(K, &group, [32., 0.], &geometry, false, false)
        .unwrap();
    assert_eq!(p.json, before);
    assert_eq!(next["origin"], group["origin"]);
    assert_eq!(next["originalRects"], group["originalRects"]);
}

#[test]
fn arrival_cleanup_uses_raw_offsets_and_source_half_open_truncation() {
    let mut p = Project::new();
    p.add_layer("Inactive", "IntGrid", 16).unwrap();
    p.add_layer("Active", "IntGrid", 8).unwrap();
    p.layer_mut(K, 1).unwrap()["pxOffsetX"] = json!(4);
    p.refresh_derived_data().unwrap();
    p.paint_int_grid(K, 0, 0, 0, 1).unwrap();
    p.paint_int_grid(K, 1, 0, 0, 1).unwrap();
    p.paint_int_grid(K, 1, 1, 0, 1).unwrap();
    let geometry = json!([
        {"layerDefUid":p.layer(K,0).unwrap()["layerDefUid"],"origin":[0.,0.],"scale":1.},
        {"layerDefUid":p.layer(K,1).unwrap()["layerDefUid"],"origin":[500.,500.],"scale":0.25}
    ]);
    let mut group = p
        .copy_selection_group_from_regions(
            K,
            &json!([{"layerIndex":0,"rect":[0,0,2,2],"geometry":geometry[0]}]),
            [0, 0, 16, 16],
        )
        .unwrap();
    group["emptySpace"] = json!(true);
    p.move_selection_group_with_geometry(K, &group, [16., 0.], &geometry, false, false)
        .unwrap();
    // Source loops trunc((16-4)/16)..trunc((31+1-4)/16) = 0..1.
    assert_eq!(p.layer(K, 1).unwrap()["intGridCsv"][0], 0);
    assert_eq!(p.layer(K, 1).unwrap()["intGridCsv"][1], 1);
}

#[test]
fn smart_grid_uses_first_actual_element_even_for_equal_or_subpixel_scaled_grids() {
    let mut p = Project::new();
    p.add_layer("Large", "IntGrid", 32).unwrap();
    p.add_layer("Small", "IntGrid", 16).unwrap();
    for i in 0..2 {
        p.paint_int_grid(K, i, 0, 0, 1).unwrap();
    }
    let geometry = json!([
        {"layerDefUid":p.layer(K,0).unwrap()["layerDefUid"],"origin":[0.,0.],"scale":1.},
        {"layerDefUid":p.layer(K,1).unwrap()["layerDefUid"],"origin":[0.,0.],"scale":0.5}
    ]);
    for (order, raw) in [([0, 1], 16), ([1, 0], 32)] {
        let regions =
            json!(order.map(|i| json!({"layerIndex":i,"rect":[0,0,1,1],"geometry":geometry[i]})));
        let group = p
            .copy_selection_group_from_regions(K, &regions, [0, 0, 32, 32])
            .unwrap();
        assert_eq!(group["gridSize"], raw);
        assert_eq!(group["scaledGridSize"], 16.);
    }
    let mut tiny = Project::new();
    tiny.add_layer("Tiny", "IntGrid", 1).unwrap();
    tiny.paint_int_grid(K, 0, 0, 0, 1).unwrap();
    let regions =
        json!([{"layerIndex":0,"rect":[0,0,1,1],"geometry":{"origin":[0.,0.],"scale":0.25}}]);
    let group = tiny
        .copy_selection_group_from_regions(K, &regions, [0, 0, 1, 1])
        .unwrap();
    assert_eq!(group["scaledGridSize"], 0.25);
}
