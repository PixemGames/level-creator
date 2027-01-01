use super::*;
use std::time::{Duration, Instant};

#[test]
fn texture_cleanup_waits_for_the_next_frame_and_the_last_handle() {
    let ctx = egui::Context::default();
    ctx.add_plugin(TextureCleanup::default());
    let cleanup = ctx.plugin::<TextureCleanup>();
    let texture = || {
        ctx.load_texture(
            "atlas",
            egui::ColorImage::filled([4, 4], Color32::WHITE),
            egui::TextureOptions::NEAREST,
        )
    };
    let mut atlases = vec![texture(), texture(), texture()];
    let held = atlases[0].clone();
    let _ = ctx.run(Default::default(), |_| {});
    assert!(!cleanup.lock().pending);
    let output = ctx.run(Default::default(), |ctx| {
        if ctx.current_pass_index() == 0 {
            atlases.clear();
            ctx.request_discard("repeat layout");
        } else {
            assert!(cleanup.lock().pending);
        }
    });
    assert_eq!(output.platform_output.num_completed_passes, 2);
    assert_eq!(output.textures_delta.free.len(), 2);
    assert!(cleanup.lock().pending);
    let _ = ctx.run(Default::default(), |_| assert!(!cleanup.lock().pending));
    drop(held);
    let output = ctx.run(Default::default(), |_| {});
    assert_eq!(output.textures_delta.free.len(), 1);
    assert!(cleanup.lock().pending);
    let _ = ctx.run(Default::default(), |_| {});
    assert!(!cleanup.lock().pending);
}

pub(super) fn options(hidden: &HashSet<i64>, selected: LevelKey) -> RenderOptions<'_> {
    RenderOptions {
        selected,
        active_layer: 0,
        world: false,
        world_multi_selection: false,
        world_hover: None,
        grid: true,
        details: true,
        single_layer: false,
        hidden,
        modified_levels: None,
        render_auto: true,
        tile_tags: false,
        ui_scale: 1.,
        single_layer_intensity: 0.75,
        fields_table: false,
        world_depth: None,
        nearby_dist: 64.,
        parallax: true,
        rulers: true,
        guides: true,
        async_paint: None,
        tile_animation: None,
        tile_groups: None,
    }
}
fn frame(
    ctx: &egui::Context,
    project: &Project,
    view: &Viewport,
    options: &RenderOptions<'_>,
    assets: &mut Assets,
) -> (usize, egui::FullOutput) {
    let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(1000., 700.));
    let mut count = 0;
    let output = ctx.run(
        egui::RawInput {
            screen_rect: Some(rect),
            ..Default::default()
        },
        |ctx| {
            assets.poll(ctx);
            let painter = ctx.layer_painter(egui::LayerId::background());
            count = draw(&painter, rect, project, view, options, None, assets);
        },
    );
    (count, output)
}

#[test]
#[ignore = "manual zoomed tile frame performance comparison"]
fn benchmark_zoomed_dense_tile_frame() {
    exercise_dense_tile_frames(false, [0.; 2]);
}

#[test]
#[ignore = "manual tile frame control with varying atlas coordinates and opacity"]
fn benchmark_varied_tile_styles_frame() {
    exercise_dense_tile_frames(true, [0.; 2]);
}

#[test]
#[ignore = "manual frame comparison with nonzero tile pivots"]
fn benchmark_shifted_tile_frame() {
    exercise_dense_tile_frames(true, [0.25, 0.75]);
}

fn exercise_dense_tile_frames(varied: bool, pivot: [f32; 2]) {
    use serde_json::json;
    use std::hash::{DefaultHasher, Hash, Hasher};

    let mut project = Project::new();
    let key = project.level_keys()[0];
    project.resize_level(key, 160 * 16, 160 * 16, 0, 0).unwrap();
    project.add_layer("Ground", "Tiles", 16).unwrap();
    project.json["defs"]["layers"][0]["tilesetDefUid"] = json!(100);
    project.json["defs"]["layers"][0]["tilePivotX"] = json!(pivot[0]);
    project.json["defs"]["layers"][0]["tilePivotY"] = json!(pivot[1]);
    project.json["defs"]["tilesets"] = json!([{
        "uid":100,"relPath":null,"embedAtlas":"LdtkIcons","tileGridSize":16
    }]);
    project.layer_mut(key, 0).unwrap()["gridTiles"] = (0..160 * 160)
        .map(|i| {
            let mut tile = json!({"px":[i % 160 * 16,i / 160 * 16],"src":[0,0],"t":0,"f":i % 4});
            if varied {
                tile["src"] = json!([i % 16 * 16, (i / 16) % 4 * 16]);
                tile["a"] = json!([0.25, 0.75, 1.0][i as usize % 3]);
            }
            tile
        })
        .collect::<Vec<_>>()
        .into();
    let ctx = egui::Context::default();
    let mut assets = Assets::default();
    let texture = assets.embedded(&ctx).unwrap().id();
    let hidden = HashSet::new();
    let mut options = options(&hidden, key);
    options.grid = false;
    options.details = false;
    options.tile_tags = varied;
    let view = Viewport {
        center: [1280., 1280.],
        zoom: 4.,
    };
    let (expected_count, expected) = frame(&ctx, &project, &view, &options, &mut assets);
    let mesh = |output: &egui::FullOutput| {
        output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Mesh(mesh) if mesh.texture_id == texture => Some(mesh.clone()),
                _ => None,
            })
            .unwrap()
    };
    let expected = mesh(&expected);
    assert_eq!(expected.vertices.len(), expected_count * 4);
    if pivot == [0.; 2] {
        assert_eq!(expected_count, 192);
        for (index, quad) in expected.vertices.as_chunks::<4>().0.iter().enumerate() {
            let min = egui::pos2(
                -12. + (index % 16) as f32 * 64.,
                -34. + (index / 16) as f32 * 64.,
            );
            assert_eq!(quad[0].pos, min);
            assert_eq!(quad[3].pos, min + egui::vec2(64., 64.));
        }
    }
    let mut hasher = DefaultHasher::new();
    format!("{expected:?}").hash(&mut hasher);
    let mut times = [Duration::ZERO; 5];
    for time in &mut times {
        let start = Instant::now();
        let (count, output) = frame(&ctx, &project, &view, &options, &mut assets);
        *time = start.elapsed();
        assert_eq!(count, expected_count);
        assert_eq!(mesh(&output), expected);
    }
    times.sort_unstable();
    eprintln!(
        "Zoomed dense tile frame: median {:?}; mesh {:016x}; cells {expected_count}; samples {times:?}",
        times[2],
        hasher.finish()
    );

    let view = Viewport {
        center: [1280., 1280.],
        zoom: 0.25,
    };
    let (count, expected) = frame(&ctx, &project, &view, &options, &mut assets);
    let expected = mesh(&expected);
    assert_eq!(count, 160 * 160);
    let mut hasher = DefaultHasher::new();
    format!("{expected:?}").hash(&mut hasher);
    for time in &mut times {
        let start = Instant::now();
        let (actual_count, output) = frame(&ctx, &project, &view, &options, &mut assets);
        *time = start.elapsed();
        assert_eq!(actual_count, count);
        assert_eq!(mesh(&output), expected);
    }
    times.sort_unstable();
    eprintln!(
        "Full dense tile frame: median {:?}; mesh {:016x}; samples {times:?}",
        times[2],
        hasher.finish()
    );
}

#[test]
#[ignore = "manual cropped repeating background performance comparison"]
fn benchmark_cropped_repeating_background() {
    use serde_json::json;
    use std::hash::{DefaultHasher, Hash, Hasher};

    let mut project = Project::new();
    let key = project.level_keys()[0];
    project.resize_level(key, 4096, 4096, 0, 0).unwrap();
    let level = project.level_mut(key).unwrap();
    level["bgRelPath"] = json!("background.png");
    level["bgPos"] = json!("Repeat");
    level["bgPivotX"] = json!(0.31);
    level["bgPivotY"] = json!(0.67);
    let ctx = egui::Context::default();
    let mut assets = Assets::default();
    let path = asset_path(&project, "background.png");
    assets
        .store_file_image(
            &ctx,
            &path,
            image::RgbaImage::from_pixel(17, 13, image::Rgba([31, 61, 121, 255])),
        )
        .unwrap();
    let texture = assets.texture(&ctx, &path).unwrap().id();
    let hidden = HashSet::new();
    let mut options = options(&hidden, key);
    options.grid = false;
    options.details = false;

    for (name, view) in [
        (
            "center",
            Viewport {
                center: [1920., 2048.],
                zoom: 4.,
            },
        ),
        (
            "edge",
            Viewport {
                center: [4000., 3980.],
                zoom: 1.375,
            },
        ),
    ] {
        let checksum = |output: &egui::FullOutput| {
            let (clip, mesh) = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Mesh(mesh) if mesh.texture_id == texture => {
                        Some((shape.clip_rect, mesh))
                    }
                    _ => None,
                })
                .unwrap();
            let mut hasher = DefaultHasher::new();
            let mut count = 0;
            for quad in mesh.vertices.as_chunks::<4>().0 {
                let bounds = Rect::from_min_max(quad[0].pos, quad[3].pos).intersect(clip);
                if bounds.is_positive() {
                    format!("{quad:?}").hash(&mut hasher);
                    count += 1;
                }
            }
            assert!(count > 100);
            (count, hasher.finish(), mesh.vertices.len() / 4)
        };
        let (_, first) = frame(&ctx, &project, &view, &options, &mut assets);
        let (visible, hash, total) = checksum(&first);
        drop(first);
        let mut times = [Duration::ZERO; 5];
        for time in &mut times {
            let start = Instant::now();
            let (_, output) = frame(&ctx, &project, &view, &options, &mut assets);
            *time = start.elapsed();
            assert_eq!(checksum(&output), (visible, hash, total));
        }
        times.sort_unstable();
        eprintln!(
            "Repeating background {name}: median {:?}; quads {visible}/{total} {hash:016x}; samples {times:?}",
            times[2]
        );
    }
}

#[test]
#[ignore = "manual large-world canvas performance comparison"]
fn benchmark_many_level_canvas_frames() {
    use serde_json::json;
    use std::hash::{DefaultHasher, Hash, Hasher};

    let mut project = Project::new();
    let selected = project.level_keys()[0];
    let template = project.level(selected).unwrap().clone();
    project.json["worldLayout"] = json!("Free");
    project.json["levels"] = (0..8192)
        .map(|i| {
            let mut level = template.clone();
            level["uid"] = json!(i + 1);
            level["iid"] = json!(format!("level-{i}"));
            level["identifier"] = json!(format!("Level_{i}"));
            level["worldX"] = json!(i % 128 * 256);
            level["worldY"] = json!(i / 128 * 256);
            level["worldDepth"] = json!(i * 7 % 9 - 4);
            level["__bgColor"] = json!(format!("#{:06x}", i * 733));
            level
        })
        .collect::<Vec<_>>()
        .into();
    let view = Viewport {
        center: [290., 210.],
        zoom: 1.,
    };
    let hidden = HashSet::new();
    let ctx = egui::Context::default();
    let mut assets = Assets::default();
    let mut options = options(&hidden, selected);
    options.world_depth = Some(-4);
    options.world_hover = Some(LevelKey {
        world: None,
        level: 9,
    });

    for world in [false, true] {
        options.world = world;
        let (_, expected) = frame(&ctx, &project, &view, &options, &mut assets);
        assert!(expected.shapes.len() > 8);
        let mut hasher = DefaultHasher::new();
        format!("{:?}", expected.shapes).hash(&mut hasher);
        let mut times = [Duration::ZERO; 10];
        for time in &mut times {
            let start = Instant::now();
            let (_, output) = frame(&ctx, &project, &view, &options, &mut assets);
            *time = start.elapsed();
            assert_eq!(output.shapes, expected.shapes);
        }
        times.sort_unstable();
        let scene = if world { "world" } else { "level" };
        eprintln!(
            "Many-level {scene} canvas: median {:?}; shapes {} {:016x}; samples {times:?}",
            times[times.len() / 2],
            expected.shapes.len(),
            hasher.finish()
        );
    }
}

#[test]
#[ignore = "manual entity depth sorting performance comparison"]
fn benchmark_entity_depth_sort() {
    use serde_json::json;

    let depth = |i: usize| ((i * 5129) % 991) as i64 - 540;
    let entities: Vec<_> = (0..8192).map(|i| json!({"px":[0,depth(i)]})).collect();
    for direction in ["YAscending", "YDescending"] {
        let def = json!({"entityDepthSorting":direction});
        let descending = direction == "YDescending";
        let mut expected: Vec<_> = (0..entities.len()).collect();
        expected.sort_unstable_by_key(|&i| (if descending { -depth(i) } else { depth(i) }, i));
        let mut times = [Duration::ZERO; 10];
        for time in &mut times {
            let start = Instant::now();
            let order = entity_order(&entities, &def);
            *time = start.elapsed();
            assert_eq!(order, expected);
        }
        times.sort_unstable();
        eprintln!(
            "Entity sort {direction}: median {:?}; samples {times:?}",
            times[times.len() / 2]
        );
    }
}

#[test]
#[ignore = "manual cropped World IntGrid performance comparison"]
fn benchmark_cropped_world_intgrid() {
    use serde_json::json;
    use std::hash::{DefaultHasher, Hash, Hasher};

    let mut project = Project::new();
    let key = project.level_keys()[0];
    let side = 512;
    project
        .resize_level(key, side * 16, side * 16, 0, 0)
        .unwrap();
    project.add_layer("Collision", "IntGrid", 16).unwrap();
    project.add_layer("Decoration", "IntGrid", 16).unwrap();
    for index in 0..2 {
        project.json["defs"]["layers"][index]["intGridValues"] =
            json!([{"value":1,"color":"#123456"},{"value":2,"color":"#AB4567"}]);
        let layer = project.layer_mut(key, index).unwrap();
        layer["__pxTotalOffsetX"] = json!(-9);
        layer["__pxTotalOffsetY"] = json!(5);
        layer["intGridCsv"] = (0..side * side - 5)
            .map(|i| json!((i + index as i32) % 3))
            .collect::<Vec<_>>()
            .into();
    }

    let ctx = egui::Context::default();
    let mut assets = Assets::default();
    let hidden = HashSet::new();
    let mut options = options(&hidden, key);
    options.world = true;
    options.details = false;
    options.grid = false;
    let views = [
        Viewport {
            center: [4000., 4000.],
            zoom: 2.,
        },
        Viewport {
            center: [8070., 8050.],
            zoom: 1.25,
        },
        Viewport {
            center: [4096., 4096.],
            zoom: 0.16,
        },
    ];
    for (index, view) in views.iter().enumerate() {
        let (count, expected) = frame(&ctx, &project, view, &options, &mut assets);
        let expected_range = if index < 2 {
            500..2000
        } else {
            80_000..120_000
        };
        assert!(
            expected_range.contains(&count),
            "unexpected visible cell count {count}"
        );
        let mut hasher = DefaultHasher::new();
        format!("{:?}", expected.shapes).hash(&mut hasher);
        let mut times = [Duration::ZERO; 5];
        for time in &mut times {
            let start = Instant::now();
            let (actual_count, output) = frame(&ctx, &project, view, &options, &mut assets);
            *time = start.elapsed();
            assert_eq!(actual_count, count);
            assert_eq!(output.shapes, expected.shapes);
        }
        times.sort_unstable();
        eprintln!(
            "World IntGrid view {index}: median {:?}; cells {count} {:016x}; samples {times:?}",
            times[2],
            hasher.finish()
        );
    }
}

#[test]
#[ignore = "manual editing IntGrid frame performance comparison"]
fn benchmark_editing_intgrid_frames() {
    use serde_json::json;
    use std::hash::{DefaultHasher, Hash, Hasher};

    let mut project = Project::new();
    let key = project.level_keys()[0];
    let side = 160;
    project
        .resize_level(key, side * 16, side * 16, 0, 0)
        .unwrap();
    let uid = project.add_layer("Terrain", "IntGrid", 16).unwrap();
    let def = &mut project.json["defs"]["layers"][0];
    def["intGridValues"] = json!([{"value":1,"color":"#123456"},{"value":2,"color":"#AB4567"}]);
    def["displayOpacity"] = json!(0.75);
    def["parallaxFactorX"] = json!(0.15);
    def["parallaxFactorY"] = json!(0.07);
    def["parallaxScaling"] = json!(true);
    let layer = project.layer_mut(key, 0).unwrap();
    layer["__pxTotalOffsetX"] = json!(-9);
    layer["__pxTotalOffsetY"] = json!(5);
    layer["intGridCsv"] = (0..side * side - 5)
        .map(|i| json!(i % 3))
        .collect::<Vec<_>>()
        .into();

    let ctx = egui::Context::default();
    let mut assets = Assets::default();
    let hidden = HashSet::new();
    let mut options = options(&hidden, key);
    options.details = true;
    options.grid = false;
    options.rulers = false;
    let preview = AsyncPaintPreview {
        level: key,
        deadline: f64::INFINITY,
        layers: [(
            uid,
            AsyncLayerPreview {
                old_intgrid: [([47, 51], 2), ([50, 51], 0), ([85, 74], 2)].into(),
                ..Default::default()
            },
        )]
        .into(),
        hint_grid: None,
        hints: Default::default(),
    };
    for (case, zoom, pending) in [
        ("full", 0.25, false),
        ("zoomed", 2.5, false),
        ("preview", 0.25, true),
    ] {
        options.async_paint = pending.then_some(&preview);
        let view = Viewport {
            center: [1280.25, 1280.5],
            zoom,
        };
        let (count, expected) = frame(&ctx, &project, &view, &options, &mut assets);
        assert!(count > if zoom > 1. { 300 } else { 16_000 });
        let mut hasher = DefaultHasher::new();
        format!("{:?}", expected.shapes).hash(&mut hasher);
        let mut times = [Duration::ZERO; 7];
        for time in &mut times {
            let start = Instant::now();
            let (actual_count, output) = frame(&ctx, &project, &view, &options, &mut assets);
            *time = start.elapsed();
            assert_eq!(actual_count, count);
            assert_eq!(output.shapes, expected.shapes);
        }
        times.sort_unstable();
        eprintln!(
            "Editing IntGrid {case}: median {:?}; cells {count}; shapes {:016x}",
            times[3],
            hasher.finish()
        );
    }
}

#[test]
fn editing_intgrid_preview_merges_overrides_in_paint_order() {
    use serde_json::json;

    let mut project = Project::new();
    let key = project.level_keys()[0];
    project.resize_level(key, 48, 32, 0, 0).unwrap();
    let uid = project.add_layer("Terrain", "IntGrid", 16).unwrap();
    project.json["defs"]["layers"][0]["intGridValues"] = json!([
        {"value":1,"color":"#ff0000"},{"value":2,"color":"#00ff00"},
        {"value":256,"color":"#0000ff"},{"value":-3,"color":"#ffff00"}
    ]);
    project.layer_mut(key, 0).unwrap()["intGridCsv"] = json!([1, 1, 1, 1, 1, 1]);
    let preview = AsyncPaintPreview {
        level: key,
        deadline: f64::INFINITY,
        hint_grid: None,
        hints: Default::default(),
        layers: [(
            uid,
            AsyncLayerPreview {
                old_intgrid: [([1, 0], 2), ([2, 0], 256), ([0, 1], 0), ([1, 1], -3)].into(),
                old_intgrid_cells: Some(vec![
                    json!(256),
                    json!(-3),
                    json!(0),
                    json!(1),
                    json!(1),
                    json!(2),
                ]),
                ..Default::default()
            },
        )]
        .into(),
    };
    let hidden = HashSet::new();
    let mut options = options(&hidden, key);
    options.async_paint = Some(&preview);
    options.grid = false;
    options.rulers = false;
    let view = Viewport {
        center: [24., 16.],
        zoom: 1.,
    };
    let (count, output) = frame(
        &egui::Context::default(),
        &project,
        &view,
        &options,
        &mut Assets::default(),
    );
    assert_eq!(count, 5);
    let colors = [Color32::BLUE, Color32::GREEN, Color32::YELLOW, Color32::RED];
    let fills: Vec<_> = output
        .shapes
        .iter()
        .filter_map(|shape| match &shape.shape {
            egui::Shape::Rect(rect) if colors.contains(&rect.fill) => Some(rect.fill),
            _ => None,
        })
        .collect();
    assert_eq!(
        fills,
        [
            Color32::BLUE,
            Color32::GREEN,
            Color32::BLUE,
            Color32::YELLOW,
            Color32::GREEN,
        ]
    );
}

#[test]
fn world_intgrid_overlap_starts_at_the_inclusive_viewport_edge() {
    use serde_json::json;

    let mut project = Project::new();
    let key = project.level_keys()[0];
    project.resize_level(key, 16, 16, 0, 0).unwrap();
    project.add_layer("Bottom", "IntGrid", 16).unwrap();
    project.add_layer("Top", "IntGrid", 16).unwrap();
    for (index, color) in ["#ff0000", "#00ff00"].into_iter().enumerate() {
        project.json["defs"]["layers"][index]["intGridValues"] = json!([{"value":1,"color":color}]);
        project.layer_mut(key, index).unwrap()["intGridCsv"] = json!([1]);
    }
    let ctx = egui::Context::default();
    let mut assets = Assets::default();
    let hidden = HashSet::new();
    let mut options = options(&hidden, key);
    options.world = true;
    options.details = false;
    options.grid = false;
    let view = Viewport {
        center: [8., 8.],
        zoom: 1.,
    };
    for (offset, visible, hidden) in [
        (-509, Color32::GREEN, Color32::RED),
        (-508, Color32::RED, Color32::GREEN),
    ] {
        project.layer_mut(key, 0).unwrap()["__pxTotalOffsetX"] = json!(offset);
        let (count, output) = frame(&ctx, &project, &view, &options, &mut assets);
        assert_eq!(count, 1);
        let has_fill = |fill| {
            output
                .shapes
                .iter()
                .any(|shape| matches!(&shape.shape, egui::Shape::Rect(rect) if rect.fill == fill))
        };
        assert!(has_fill(visible), "missing {visible:?} at offset {offset}");
        assert!(
            !has_fill(hidden),
            "unexpected {hidden:?} at offset {offset}"
        );
    }
}

#[test]
#[ignore = "manual world tileset preview performance comparison"]
fn benchmark_world_tileset_layers() {
    use serde_json::json;
    use std::hash::{DefaultHasher, Hash, Hasher};

    let mut project = Project::new();
    let key = project.level_keys()[0];
    let side = 256;
    project
        .resize_level(key, side * 16, side * 16, 0, 0)
        .unwrap();
    project.add_layer("Generated", "AutoLayer", 16).unwrap();
    project.add_layer("HandPainted", "Tiles", 16).unwrap();
    project.json["defs"]["tilesets"] = json!([{
        "uid":100,"tileGridSize":16,"embedAtlas":"LdtkIcons","relPath":null,
        "cachedPixelData":{"averageColors":"fabc08abfb41"}
    }]);
    for (index, field) in ["gridTiles", "autoLayerTiles"].into_iter().enumerate() {
        let layer = project.layer_mut(key, index).unwrap();
        layer["__tilesetDefUid"] = json!(100);
        layer["__pxTotalOffsetX"] = json!(index as i32 * 12 - 8);
        let mut tiles = Vec::new();
        for cell in 0..side * side {
            let px = [cell % side * 16, cell / side * 16];
            tiles.push(json!({"px":px,"src":[0,0],"f":0,"t":index * 2,"d":[cell],"a":1.0}));
            if index == 0 && cell % 5 == 0 {
                tiles.push(json!({"px":px,"src":[16,0],"f":0,"t":1,"d":[cell],"a":1.0}));
            }
        }
        tiles.push(json!({"t":2,"px":[-16,-16]}));
        layer[field] = tiles.into();
    }

    let ctx = egui::Context::default();
    let mut assets = Assets::default();
    let hidden = HashSet::new();
    let mut options = options(&hidden, key);
    options.world = true;
    options.details = false;
    options.grid = false;
    let views = [
        Viewport {
            center: [2040., 2300.],
            zoom: 2.,
        },
        Viewport {
            center: [2048., 2048.],
            zoom: 0.125,
        },
    ];
    for (index, view) in views.iter().enumerate() {
        let (count, expected) = frame(&ctx, &project, view, &options, &mut assets);
        assert!(count > 500);
        let mut hasher = DefaultHasher::new();
        format!("{:?}", expected.shapes).hash(&mut hasher);
        let mut times = [Duration::ZERO; 5];
        for time in &mut times {
            let start = Instant::now();
            let (actual_count, output) = frame(&ctx, &project, view, &options, &mut assets);
            *time = start.elapsed();
            assert_eq!(actual_count, count);
            assert_eq!(output.shapes, expected.shapes);
        }
        times.sort_unstable();
        eprintln!(
            "World tileset view {index}: median {:?}; cells {count} {:016x}; samples {times:?}",
            times[2],
            hasher.finish()
        );
    }
}

#[test]
#[ignore = "manual tile-tag frame performance comparison"]
fn benchmark_large_tile_tag_frame() {
    use serde_json::json;
    use std::hash::{DefaultHasher, Hash, Hasher};

    let mut project = Project::new();
    let key = project.level_keys()[0];
    project.resize_level(key, 64 * 16, 64 * 16, 0, 0).unwrap();
    project.add_layer("Ground", "Tiles", 16).unwrap();
    let layers = &mut project.json["defs"]["layers"];
    layers[0]["tilesetDefUid"] = json!(100);
    let values = (0..24)
        .map(|i| json!({"id":format!("Tag{i}"),"color":"#AB00CD"}))
        .collect::<Vec<_>>();
    let tags = (0..24)
        .map(|i| {
            let tile_ids = (0..16)
                .filter(|tile| (tile + i) % 6 == 0)
                .collect::<Vec<_>>();
            json!({"enumValueId":format!("Tag{i}"),"tileIds":tile_ids})
        })
        .collect::<Vec<_>>();
    project.json["defs"]["enums"] = json!([{"uid":101,"values":values}]);
    project.json["defs"]["tilesets"] = json!([{
        "uid":100,"relPath":null,"embedAtlas":"LdtkIcons","tileGridSize":16,
        "tagsSourceEnumUid":101,"enumTags":tags
    }]);
    project.layer_mut(key, 0).unwrap()["gridTiles"] = (0..64 * 64)
        .map(|i| json!({"px":[i % 64 * 16,i / 64 * 16],"src":[i % 16 * 16,0],"t":i % 16,"f":0}))
        .collect::<Vec<_>>()
        .into();
    let ctx = egui::Context::default();
    let mut assets = Assets::default();
    let hidden = HashSet::new();
    let mut options = options(&hidden, key);
    options.grid = false;
    options.details = false;
    options.tile_tags = true;
    let view = Viewport {
        center: [512., 512.],
        zoom: 0.5,
    };
    let _ = frame(&ctx, &project, &view, &options, &mut assets);
    let mut times = [Duration::ZERO; 5];
    for time in &mut times {
        let start = Instant::now();
        let (count, output) = frame(&ctx, &project, &view, &options, &mut assets);
        *time = start.elapsed();
        assert_eq!(count, 4_096);
        let tags = output.shapes.iter().filter(|shape| {
            matches!(&shape.shape, egui::Shape::Rect(rect) if rect.stroke.color == Color32::from_rgb(171, 0, 205))
        }).count();
        assert_eq!(tags, 4_096 * 4);
    }
    times.sort_unstable();
    eprintln!(
        "Large tile tag frame: median {:?}; samples {times:?}",
        times[2]
    );

    let view = Viewport {
        center: [512., 512.],
        zoom: 4.,
    };
    let (count, output) = frame(&ctx, &project, &view, &options, &mut assets);
    let shapes = output.shapes.len();
    assert_eq!(count, 192);
    let painted = ctx.tessellate(output.shapes, output.pixels_per_point);
    let mut hasher = DefaultHasher::new();
    for primitive in &painted {
        let egui::epaint::Primitive::Mesh(mesh) = &primitive.primitive else {
            panic!("headless tile tag fixture should use only meshes");
        };
        format!("{:?} {mesh:?}", primitive.clip_rect).hash(&mut hasher);
    }
    for time in &mut times {
        let start = Instant::now();
        let (actual_count, output) = frame(&ctx, &project, &view, &options, &mut assets);
        *time = start.elapsed();
        assert_eq!(actual_count, count);
        assert_eq!(output.shapes.len(), shapes);
    }
    times.sort_unstable();
    eprintln!(
        "Cropped tile tag frame: median {:?}; tessellation {:016x}, shapes {shapes}; samples {times:?}",
        times[2],
        hasher.finish()
    );
}

#[test]
fn classic_tiles_with_an_unavailable_atlas_mark_each_occupied_cell_in_level_view() {
    let mut project = Project::new();
    let key = project.level_keys()[0];
    project.resize_level(key, 64, 48, 0, 0).unwrap();
    project.add_layer("Ground", "Tiles", 16).unwrap();
    let def = &mut project.json["defs"]["layers"][0];
    def["tilePivotX"] = serde_json::json!(0.5);
    def["tilePivotY"] = serde_json::json!(0.25);
    let layer = project.layer_mut(key, 0).unwrap();
    layer["__pxTotalOffsetX"] = serde_json::json!(7);
    layer["__pxTotalOffsetY"] = serde_json::json!(11);
    layer["gridTiles"] = serde_json::json!([
        {"px":[0,0],"src":[0,0],"t":0,"f":0,"d":[0]},
        {"px":[0,0],"src":[16,0],"t":1,"f":1,"d":[0]},
        {"px":[32,16],"src":[48,0],"t":3,"f":3,"d":[6]}
    ]);
    let ctx = egui::Context::default();
    let mut assets = Assets::default();
    let hidden = HashSet::new();
    let mut draw_options = options(&hidden, key);
    draw_options.grid = false;
    draw_options.details = false;
    let view = Viewport {
        center: [32., 24.],
        zoom: 1.,
    };
    let (_, output) = frame(&ctx, &project, &view, &draw_options, &mut assets);
    let marker = output
        .textures_delta
        .set
        .iter()
        .find_map(|(id, delta)| {
            let egui::ImageData::Color(image) = &delta.image;
            (image.size == [16, 16]
                && image.pixels[0] == Color32::from_rgb(136, 0, 0)
                && image.pixels[7 * 16 + 7] == Color32::RED)
                .then_some(*id)
        })
        .expect("missing atlas marker texture");
    let quads = output
        .shapes
        .iter()
        .filter_map(|shape| match &shape.shape {
            egui::Shape::Mesh(mesh) if mesh.texture_id == marker => Some(
                mesh.vertices
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|quad| quad[0].pos),
            ),
            _ => None,
        })
        .flatten()
        .collect::<Vec<_>>();
    assert_eq!(quads, [egui::pos2(476., 334.), egui::pos2(508., 350.)]);
    draw_options.world = true;
    let (_, output) = frame(&ctx, &project, &view, &draw_options, &mut assets);
    assert!(!output.shapes.iter().any(|shape| {
        matches!(&shape.shape, egui::Shape::Mesh(mesh) if mesh.texture_id == marker)
    }));
}

#[test]
fn bundled_examples_render_without_mutating_document() {
    check_rendered_examples("examples/original");
}

#[test]
#[ignore = "requires original sample resources under .reference/ldtk"]
fn official_examples_render_real_meshes_without_mutating_document() {
    check_rendered_examples(".reference/ldtk/app/extraFiles/samples");
}

fn check_rendered_examples(folder: &str) {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(folder);
    for name in [
        "Entities.ldtk",
        "AutoLayers_3_Mosaic.ldtk",
        "AutoLayers_7_Biomes.ldtk",
        "Typical_TopDown_example.ldtk",
    ] {
        let project = Project::load(root.join(name)).unwrap();
        let before = project.json.clone();
        let key = project.level_keys()[0];
        let ctx = egui::Context::default();
        let mut assets = Assets::default();
        let hidden = HashSet::new();
        let draw_options = options(&hidden, key);
        let mut view = Viewport::default();
        view.fit(bounds(&project, key, false), [1000., 700.], 1.0);
        let start = Instant::now();
        let mut count = 0;
        let mut primitives = 0;
        while start.elapsed() < Duration::from_secs(5) {
            let (tiles, out) = frame(&ctx, &project, &view, &draw_options, &mut assets);
            count = count.max(tiles);
            primitives = ctx.tessellate(out.shapes, out.pixels_per_point).len();
            if assets.stats().pending == 0 && count > 0 {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(assets.errors.is_empty(), "{name}: {:?}", assets.errors);
        assert!(count > 0, "no tile output for {name}");
        assert!(primitives > 0);
        assert_eq!(project.json, before);
        let mut world_options = options(&hidden, key);
        world_options.world = true;
        let mut world_view = Viewport::default();
        world_view.fit(bounds(&project, key, true), [1000., 700.], 1.0);
        let (_, world_output) = frame(&ctx, &project, &world_view, &world_options, &mut assets);
        assert!(
            !ctx.tessellate(world_output.shapes, world_output.pixels_per_point)
                .is_empty()
        );
        assert_eq!(project.json, before);
        assert!(assets.stats().textures > 0);
        eprintln!(
            "{name}: {count} visible cells, {primitives} mesh batches, {} resident textures",
            assets.stats().textures
        );
    }
}
#[test]
fn entity_preview_uses_actual_tile_mesh_opacity() {
    let mut project = Project::new();
    project.json["defs"]["tilesets"] =
        serde_json::json!([{"uid":1,"relPath":null,"embedAtlas":"LdtkIcons","tileGridSize":16}]);
    let def = serde_json::json!({"uid":2,"identifier":"Icon","width":32,"height":32,"pivotX":0.5,"pivotY":1,"tileRect":{"tilesetUid":1,"x":0,"y":0,"w":16,"h":16},"renderMode":"Tile","tileRenderMode":"Repeat","tileOpacity":0.5,"fillOpacity":0,"lineOpacity":0});
    project.json["defs"]["entities"] = serde_json::json!([def]);
    let ctx = egui::Context::default();
    let mut assets = Assets::default();
    let texture = assets.embedded(&ctx).unwrap();
    let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(64., 64.));
    let output = ctx.run(
        egui::RawInput {
            screen_rect: Some(rect),
            ..Default::default()
        },
        |ctx| {
            entity_preview(
                ctx,
                &ctx.layer_painter(egui::LayerId::background()),
                rect,
                &SceneIndex::new(&project),
                &project.json["defs"]["entities"][0],
                &mut assets,
            )
        },
    );
    let vertices = output
        .shapes
        .iter()
        .filter_map(|s| {
            if let egui::Shape::Mesh(m) = &s.shape {
                (m.texture_id == texture.id()).then_some(m.vertices.as_slice())
            } else {
                None
            }
        })
        .flatten()
        .collect::<Vec<_>>();
    assert_eq!(vertices.len(), 16);
    assert!(vertices.iter().all(|v| (126..=128).contains(&v.color.a())));
}
#[test]
#[ignore = "release renderer timing on original large fixture"]
fn original_large_project_frame_cost() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join(".reference/ldtk/tests/lotsOfEntities.ldtk");
    let project = Project::load(path).unwrap();
    let ctx = egui::Context::default();
    let key = project.level_keys()[0];
    let hidden = HashSet::new();
    let options = options(&hidden, key);
    let mut assets = Assets::default();
    let mut view = Viewport::default();
    view.fit(bounds(&project, key, false), [1000., 700.], 1.0);
    for _ in 0..20 {
        frame(&ctx, &project, &view, &options, &mut assets);
        std::thread::sleep(Duration::from_millis(5));
    }
    let started = Instant::now();
    let mut count = 0;
    for _ in 0..30 {
        count = frame(&ctx, &project, &view, &options, &mut assets).0;
    }
    eprintln!(
        "Original lotsOfEntities 30 frames: {:?}; last frame {count} visible cells",
        started.elapsed()
    );
    assert!(assets.errors.is_empty());
}

#[test]
fn editing_coordinates_match_scaled_and_unscaled_camera_layer_offsets() {
    let mut project = Project::new();
    project.json["defs"]["layers"] = serde_json::json!([{"uid":1,"parallaxFactorX":0.5,"parallaxFactorY":0.25,"parallaxScaling":false}]);
    project.json["levels"] = serde_json::json!([{"pxWid":200,"pxHei":100,"layerInstances":[{"layerDefUid":1,"pxOffsetX":20,"pxOffsetY":-10,"__pxTotalOffsetX":24,"__pxTotalOffsetY":-8}]}]);
    let key = LevelKey {
        world: None,
        level: 0,
    };
    let view = Viewport {
        center: [140., 80.],
        zoom: 3.,
    };
    assert_eq!(
        layer_to_world(&project, key, 0, &view, [10., 20.]),
        [59., 18.25]
    );
    assert_eq!(
        world_to_layer(&project, key, 0, &view, [59., 18.25]),
        [10., 20.]
    );
    project.json["defs"]["layers"][0]["parallaxScaling"] = serde_json::json!(true);
    assert_eq!(
        layer_to_world(&project, key, 0, &view, [10., 20.]),
        [87., 26.]
    );
    assert_eq!(
        world_to_layer(&project, key, 0, &view, [87., 26.]),
        [10., 20.]
    );
}
#[test]
fn neighbor_distance_uses_axis_gap_not_euclidean_or_contact_only() {
    assert_eq!(
        level_bounds_distance([0., 0., 100., 100.], [100., 0., 200., 100.]),
        0.
    );
    assert_eq!(
        level_bounds_distance([0., 0., 100., 100.], [130., 140., 200., 200.]),
        40.
    );
    assert_eq!(
        level_bounds_distance([0., 0., 100., 100.], [-400., 20., -301., 100.]),
        301.
    );
}
#[test]
fn selection_ghost_mirrors_cells_about_group_bounds_and_preserves_project() {
    let mut project = Project::new();
    project.json["defs"]["layers"] =
        serde_json::json!([{"uid":1,"intGridValues":[{"value":1,"color":"#ff0000"}]}]);
    project.json["levels"] = serde_json::json!([{"pxWid":200,"pxHei":100,"layerInstances":[{"layerDefUid":1,"__type":"IntGrid","__gridSize":16,"__pxTotalOffsetX":8,"__pxTotalOffsetY":0}]}]);
    let group = serde_json::json!({"origin":[40,16],"size":[32,16],"layers":[{"layerDefUid":1,"origin":[40,16],"rect":[2,1,2,1],"clipboard":{"gridSize":16,"width":2,"height":1,"intGridCsv":[1,0]}}]});
    let before = project.json.clone();
    let ctx = egui::Context::default();
    let mut assets = Assets::default();
    let key = LevelKey {
        world: None,
        level: 0,
    };
    let canvas = Rect::from_min_size(Pos2::ZERO, egui::vec2(200., 100.));
    let view = Viewport {
        center: [100., 50.],
        zoom: 1.,
    };
    let out = ctx.run(
        egui::RawInput {
            screen_rect: Some(canvas),
            ..Default::default()
        },
        |ctx| {
            draw_group_ghost(
                ctx,
                &ctx.layer_painter(egui::LayerId::background()),
                canvas,
                &project,
                &view,
                key,
                &group,
                [16., 0.],
                [true, false],
                GhostMode::Move,
                &mut assets,
            )
        },
    );
    let rects = out
        .shapes
        .iter()
        .filter_map(|s| {
            if let egui::Shape::Rect(r) = &s.shape {
                Some(r)
            } else {
                None
            }
        })
        .collect::<Vec<_>>();
    assert_eq!(rects.len(), 1);
    assert_eq!(
        rects[0].rect,
        Rect::from_min_size(egui::pos2(72., 16.), egui::vec2(16., 16.))
    );
    assert_eq!(rects[0].fill.a(), 255);
    assert_eq!(project.json, before);
}

#[test]
fn intgrid_ghost_skips_offscreen_cells_and_keeps_brush_strokes_at_the_edge() {
    let mut project = Project::new();
    let uid = project.add_layer("Terrain", "IntGrid", 16).unwrap();
    let key = project.level_keys()[0];
    let group = serde_json::json!({"origin":[-48.75,16],"size":[144,16],"layers":[{
        "layerDefUid":uid,"origin":[-48.75,16],"rect":[-4,1,9,1],
        "clipboard":{"gridSize":16,"width":9,"height":1,"intGridCsv":[1,1,1,1,1,1,1,1,1]}
    }]});
    let canvas = Rect::from_min_size(Pos2::ZERO, egui::vec2(64., 64.));
    let view = Viewport {
        center: [32., 32.],
        zoom: 1.,
    };
    let ctx = egui::Context::default();
    let mut assets = Assets::default();
    for (mode, expected) in [
        (GhostMode::Move, 5),
        (GhostMode::Copy, 5),
        (GhostMode::Brush, 12),
    ] {
        let output = ctx.run(
            egui::RawInput {
                screen_rect: Some(canvas),
                ..Default::default()
            },
            |ctx| {
                draw_group_ghost(
                    ctx,
                    &ctx.layer_painter(egui::LayerId::background()),
                    canvas,
                    &project,
                    &view,
                    key,
                    &group,
                    [0.; 2],
                    [false; 2],
                    mode,
                    &mut assets,
                );
            },
        );
        let rects: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Rect(rect) => Some(rect),
                _ => None,
            })
            .collect();
        assert_eq!(rects.len(), expected, "{mode:?}");
        let edge = rects.iter().find(|r| r.rect.right() == -0.75);
        assert_eq!(edge.is_some(), mode == GhostMode::Brush);
        if let Some(edge) = edge {
            assert_eq!(edge.stroke.width, 2.);
            assert!(edge.visual_bounding_rect().intersects(canvas));
        }
    }
}

#[test]
#[ignore = "manual large IntGrid selection preview performance comparison"]
fn benchmark_cropped_intgrid_selection_preview() {
    use serde_json::json;
    use std::hash::{DefaultHasher, Hash, Hasher};

    let mut project = Project::new();
    let uid = project.add_layer("Terrain", "IntGrid", 16).unwrap();
    let key = project.level_keys()[0];
    let side = 256;
    project.json["defs"]["layers"][0]["intGridValues"] =
        json!([{"value":1,"color":"#123456"},{"value":2,"color":"#AB4567"}]);
    let group = json!({
        "geometryAware":true,"scaledGridSize":16,"origin":[8,5],"size":[4096,4096],
        "layers":[{
            "layerDefUid":uid,"origin":[8,5],"geometry":{"scale":1},"rect":[0,0,side,side],
            "clipboard":{"gridSize":16,"width":side,"height":side,
                "intGridCsv":(0..(side * side - 5)).map(|index| index % 3).collect::<Vec<_>>()}
        }]
    });
    let canvas = Rect::from_min_size(Pos2::ZERO, egui::vec2(1000., 700.));
    let ctx = egui::Context::default();
    let mut assets = Assets::default();
    for (case, zoom, mode, flips) in [
        ("cropped", 4., GhostMode::Move, [true, false]),
        ("brush", 4., GhostMode::Brush, [false, true]),
        ("full", 0.16, GhostMode::Copy, [false; 2]),
    ] {
        let view = Viewport {
            center: [2048., 2048.],
            zoom,
        };
        let mut draw = || {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(canvas),
                    ..Default::default()
                },
                |ctx| {
                    draw_group_ghost(
                        ctx,
                        &ctx.layer_painter(egui::LayerId::background()),
                        canvas,
                        &project,
                        &view,
                        key,
                        &group,
                        [16., -16.],
                        flips,
                        mode,
                        &mut assets,
                    );
                },
            )
        };
        let expected = draw();
        let shape_count = expected.shapes.len();
        let primitives = ctx.tessellate(expected.shapes, expected.pixels_per_point);
        assert!(!primitives.is_empty());
        let mut hasher = DefaultHasher::new();
        format!("{primitives:?}").hash(&mut hasher);
        let mut times = [Duration::ZERO; 7];
        for time in &mut times {
            let start = Instant::now();
            let output = draw();
            *time = start.elapsed();
            assert_eq!(output.shapes.len(), shape_count);
        }
        times.sort_unstable();
        eprintln!(
            "IntGrid selection {case}: median {:?}; shapes {shape_count}; mesh {:016x}",
            times[3],
            hasher.finish()
        );
    }
}

#[test]
fn neighbor_distances_match_64_installed_original_js_vectors() {
    let oracle: Value =
        serde_json::from_str(include_str!("../docs/status/renderer-oracle.json")).unwrap();
    for case in values(&oracle["distances"]) {
        let a = std::array::from_fn(|i| case["a"][i].as_f64().unwrap() as f32);
        let b = std::array::from_fn(|i| case["b"][i].as_f64().unwrap() as f32);
        assert_eq!(
            level_bounds_distance(a, b),
            case["expected"].as_f64().unwrap() as f32
        );
    }
}

#[test]
fn panning_moves_parallax_tiles_but_clips_them_to_the_fixed_level_edges() {
    use serde_json::json;
    let mut project = Project::new();
    project.json["defs"]["layers"] = json!([{
        "uid":1, "type":"Tiles", "gridSize":32, "parallaxFactorX":0.5, "parallaxFactorY":0.25
    }]);
    project.json["defs"]["tilesets"] = json!([{"uid":2,"relPath":"sky.png","tileGridSize":32}]);
    project.json["levels"] = json!([{
        "pxWid":32, "pxHei":32, "worldX":320, "worldY":-64,
        "layerInstances":[{
            "layerDefUid":1,"__type":"Tiles","__gridSize":32,"__cWid":1,"__cHei":1,
            "__tilesetDefUid":2, "gridTiles":[{"px":[0,0],"src":[0,0],"t":0,"f":0,"a":1}]
        }]
    }]);
    let ctx = egui::Context::default();
    let path = asset_path(&project, "sky.png");
    let mut assets = Assets::default();
    assets
        .store_file_image(
            &ctx,
            &path,
            image::RgbaImage::from_pixel(32, 32, image::Rgba([255; 4])),
        )
        .unwrap();
    let texture = assets.texture(&ctx, &path).unwrap().id();
    let hidden = HashSet::new();
    let mut options = options(&hidden, project.level_keys()[0]);
    options.grid = false;
    options.details = false;
    for (center, scaling, shift, side) in [
        ([24., 24.], false, [4., 2.], 32.),
        ([8., 8.], false, [-4., -2.], 32.),
        ([40., -8.], true, [20., -2.], 16.),
    ] {
        project.json["defs"]["layers"][0]["parallaxScaling"] = json!(scaling);
        let view = Viewport { center, zoom: 1.5 };
        let (_, out) = frame(&ctx, &project, &view, &options, &mut assets);
        let (tile, clip) = out
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Mesh(mesh) if mesh.texture_id == texture => {
                    Some((mesh.calc_bounds(), s.clip_rect))
                }
                _ => None,
            })
            .expect("partially visible parallax tile");
        let origin = egui::pos2(500., 350.) - egui::Vec2::from(center) * view.zoom;
        let level = Rect::from_min_size(origin, egui::Vec2::splat(32. * view.zoom));
        let moved = Rect::from_min_size(
            origin + egui::Vec2::from(shift) * view.zoom,
            egui::Vec2::splat(side * view.zoom),
        );
        assert_eq!(tile, moved);
        assert_eq!(tile.intersect(clip), moved.intersect(level));
    }
}

fn linked_levels() -> (Project, LevelKey, LevelKey) {
    use serde_json::json;
    let mut project = Project::new();
    project.json["worldLayout"] = json!("Free");
    let target = project.level_keys()[0];
    let source = project.add_level(None, "West", 256, 256).unwrap();
    project.add_layer("Targets", "Entities", 16).unwrap();
    project.add_layer("Sources", "Entities", 16).unwrap();
    for (key, x) in [(source, -768), (target, -512)] {
        let level = project.level_mut(key).unwrap();
        level["worldX"] = json!(x);
        level["worldY"] = json!(-64);
    }
    project.json["defs"]["entities"] = json!([
        {"uid":101,"identifier":"Source","fieldDefs":[{
            "uid":103,"__type":"EntityRef","editorAlwaysShow":true,
            "editorDisplayMode":"RefLinkBetweenCenters","editorLinkStyle":"StraightArrow"
        }]},
        {"uid":102,"identifier":"Target"}
    ]);
    project.layer_mut(source, 0).unwrap()["entityInstances"] = json!([{
        "iid":"from","defUid":101,"px":[192,64],
        "fieldInstances":[{"defUid":103,"__value":{"entityIid":"to"}}]
    }]);
    project.layer_mut(target, 1).unwrap()["entityInstances"] = json!([{
        "iid":"to","defUid":102,"px":[32,64]
    }]);
    (project, source, target)
}

fn link_segments(
    project: &Project,
    selected: LevelKey,
    hidden: &HashSet<i64>,
    zoom: f32,
) -> Vec<[Pos2; 2]> {
    let ctx = egui::Context::default();
    let mut opts = options(hidden, selected);
    opts.grid = false;
    opts.guides = false;
    opts.rulers = false;
    // Keep the camera on the shared edge when switching levels.
    let level = project.level_summary(selected).unwrap();
    let view = Viewport {
        center: [-512. - number(level, "worldX", 0.), 64.],
        zoom,
    };
    let (_, out) = frame(&ctx, project, &view, &opts, &mut Assets::default());
    out.shapes
        .iter()
        .filter_map(|shape| match shape.shape {
            egui::Shape::LineSegment { points, .. } => Some(points),
            _ => None,
        })
        .collect()
}

#[test]
fn cross_level_links_apply_each_endpoint_layer_offset_once() {
    let (mut project, source, target) = linked_levels();
    let layer = project.layer_mut(target, 1).unwrap();
    layer["pxOffsetX"] = 32.into();
    layer["__pxTotalOffsetX"] = 32.into();
    let hidden = HashSet::new();
    for zoom in [0.25, 1., 1.375, 2.] {
        let outgoing = link_segments(&project, source, &hidden, zoom);
        assert_eq!(
            outgoing[0][0],
            egui::pos2(500. - 56. * zoom, 350. + 8. * zoom)
        );
        let incoming = link_segments(&project, target, &hidden, zoom);
        assert_eq!(incoming[0][0], outgoing[0][0]);
        assert_eq!(incoming, outgoing);
    }
}

#[test]
fn cross_level_links_require_both_endpoint_layers_to_be_visible() {
    let (mut project, source, target) = linked_levels();
    for (selected, remote, index) in [(target, source, 0), (source, target, 1)] {
        let uid = project.layer(remote, index).unwrap()["layerDefUid"]
            .as_i64()
            .unwrap();
        let visible = HashSet::new();
        assert!(!link_segments(&project, selected, &visible, 1.).is_empty());
        assert!(link_segments(&project, selected, &HashSet::from([uid]), 1.).is_empty());
        project.layer_mut(remote, index).unwrap()["visible"] = false.into();
        assert!(link_segments(&project, selected, &visible, 1.).is_empty());
        project.layer_mut(remote, index).unwrap()["visible"] = true.into();
    }
}

#[test]
fn offset_tiles_follow_the_layer_mask_in_level_view_and_the_grid_in_world_view() {
    let mut project = Project::new();
    project.json["defs"]["layers"] = serde_json::json!([
        {"uid":1,"type":"Tiles","gridSize":16,"renderInWorldView":true}
    ]);
    project.json["defs"]["tilesets"] = serde_json::json!([
        {"uid":2,"relPath":"offset-tiles.png","tileGridSize":16}
    ]);
    project.json["levels"] = serde_json::json!([{
        "pxWid":32,"pxHei":35,"worldX":0,"worldY":0,
        "layerInstances":[{
            "layerDefUid":1,"__type":"Tiles","__gridSize":16,"__cWid":3,"__cHei":2,
            "__tilesetDefUid":2,"pxOffsetX":-4,"pxOffsetY":4,
            "__pxTotalOffsetX":-4,"__pxTotalOffsetY":4,
            "gridTiles":[{"px":[32,16],"src":[0,0],"t":0,"f":0,"d":[5],"a":1}]
        }]
    }]);
    let ctx = egui::Context::default();
    let path = asset_path(&project, "offset-tiles.png");
    let mut assets = Assets::default();
    assets
        .store_file_image(
            &ctx,
            &path,
            image::RgbaImage::from_pixel(16, 16, image::Rgba([255, 0, 255, 255])),
        )
        .unwrap();
    let texture = assets.texture(&ctx, &path).unwrap().id();
    let hidden = HashSet::new();
    let mut options = options(&hidden, project.level_keys()[0]);
    options.details = false;
    options.grid = false;
    let view = Viewport {
        center: [16., 17.],
        zoom: 1.,
    };
    let tile_bounds = |out: &egui::FullOutput, world: bool| {
        out.shapes
            .iter()
            .find_map(|shape| {
                let tile = match &shape.shape {
                    egui::Shape::Mesh(mesh) if !world && mesh.texture_id == texture => {
                        mesh.calc_bounds()
                    }
                    egui::Shape::Rect(rect)
                        if world && rect.fill == Color32::from_rgb(255, 0, 255) =>
                    {
                        rect.rect
                    }
                    _ => return None,
                };
                Some(tile.intersect(shape.clip_rect))
            })
            .expect("offset tile")
    };
    let mut bounds = Vec::new();
    for world in [false, true] {
        options.world = world;
        let (count, out) = frame(&ctx, &project, &view, &options, &mut assets);
        assert_eq!(count, 1);
        bounds.push(tile_bounds(&out, world));
    }
    assert_eq!(
        bounds,
        [
            Rect::from_min_max(egui::pos2(512., 353.), egui::pos2(520., 364.)),
            Rect::from_min_max(egui::pos2(512., 353.), egui::pos2(528., 369.)),
        ]
    );

    let mut neighbor = project.json["levels"][0].clone();
    neighbor["worldX"] = 32.into();
    project.json["worldLayout"] = "Free".into();
    project.json["levels"][0]["layerInstances"] = serde_json::json!([]);
    project.json["levels"]
        .as_array_mut()
        .unwrap()
        .push(neighbor);
    options.world = false;
    let (count, out) = frame(&ctx, &project, &view, &options, &mut assets);
    assert_eq!(count, 1);
    assert_eq!(
        tile_bounds(&out, false),
        Rect::from_min_max(egui::pos2(544., 353.), egui::pos2(560., 369.))
    );
}

#[test]
fn world_simplification_does_not_reveal_tiles_under_transparent_stack_top() {
    let mut project = Project::new();
    project.json["defs"]["layers"] = serde_json::json!([{"uid":1,"renderInWorldView":true},{"uid":2,"renderInWorldView":true,"intGridValues":[{"value":1,"color":"#00ff00"}]}]);
    project.json["defs"]["tilesets"] = serde_json::json!([{"uid":3,"embedAtlas":"LdtkIcons","tileGridSize":16,"cachedPixelData":{"averageColors":"ff000fff"}}]);
    project.json["levels"] = serde_json::json!([{"pxWid":16,"pxHei":16,"layerInstances":[{"layerDefUid":1,"__type":"Tiles","__gridSize":16,"__cWid":1,"__cHei":1,"__tilesetDefUid":3,"gridTiles":[{"px":[0,0],"t":0},{"px":[0,0],"t":1}]},{"layerDefUid":2,"__type":"IntGrid","__gridSize":16,"__cWid":1,"intGridCsv":[1]}]}]);
    let ctx = egui::Context::default();
    let mut assets = Assets::default();
    let key = LevelKey {
        world: None,
        level: 0,
    };
    let hidden = HashSet::new();
    let mut options = options(&hidden, key);
    options.world = true;
    options.details = false;
    options.grid = false;
    let view = Viewport {
        center: [8., 8.],
        zoom: 4.,
    };
    for offscreen in [0, 128] {
        project.layer_mut(key, 0).unwrap()["gridTiles"]
            .as_array_mut()
            .unwrap()
            .extend((0..offscreen).map(|i| serde_json::json!({"t":0,"px":[-2048-i*16,0]})));
        let (count, out) = frame(&ctx, &project, &view, &options, &mut assets);
        assert_eq!(count, 1);
        assert!(
            out.shapes
                .iter()
                .any(|s| { matches!(&s.shape, egui::Shape::Rect(r) if r.fill == Color32::GREEN) }),
            "transparent topmost stack must expose next layer, not earlier tiles in same stack"
        );
    }
}

#[test]
fn world_and_neighbor_views_skip_distant_tiles_without_changing_stacks_or_edges() {
    use serde_json::json;

    let mut project = Project::new();
    project.json["worldLayout"] = json!("Free");
    project.json["defs"]["tilesets"] = json!([{"uid":3,"tileGridSize":16,"embedAtlas":"LdtkIcons","cachedPixelData":{"averageColors":"f00fff000000"}}]);
    project.json["defs"]["layers"] = json!([{"uid":1,"tilePivotX":0.5}, {"uid":2}]);
    let mut layers = vec![];
    for (uid, kind, field) in [
        (1, "Tiles", "gridTiles"),
        (2, "AutoLayer", "autoLayerTiles"),
    ] {
        let tile = |x, id| json!({"px":[x, uid * 16], "src":[id * 16,0], "t":id, "f":1});
        let mut tiles = vec![tile(-1, 0)];
        tiles.extend((0..4096).map(|i| tile(512 + i % 64 * 16, 0)));
        // Cross-group stack and anchors either side of the neighbor's half-open edge.
        tiles.extend([tile(-1, 2), tile(63, 1), tile(64, 0)]);
        layers.push(json!({"layerDefUid":uid,"__type":kind,"__gridSize":16,"__cWid":128,"__cHei":8,"__tilesetDefUid":3,field:tiles}));
    }
    project.json["levels"] = json!([
        {"worldX":0,"worldY":0,"pxWid":128,"pxHei":128,"layerInstances":[]},
        {"worldX":128,"worldY":0,"pxWid":2048,"pxHei":128,"layerInstances":layers}
    ]);
    let ctx = egui::Context::default();
    let mut assets = Assets::default();
    let hidden = HashSet::new();
    let view = Viewport {
        center: [128., 64.],
        zoom: 4.,
    };
    for world in [true, false] {
        let mut options = options(&hidden, project.level_keys()[0]);
        options.world = world;
        options.grid = false;
        options.details = false;
        let (count, reference) = frame(&ctx, &project, &view, &options, &mut assets);
        assert!(count > 0);
        let index = tile_groups::TileGroups::default();
        options.tile_groups = Some(&index);
        for warm in [false, true] {
            TILE_ANCHOR_READS.with(|n| n.set(0));
            let (actual, output) = frame(&ctx, &project, &view, &options, &mut assets);
            assert_eq!(actual, count);
            assert_eq!(output.shapes, reference.shapes);
            let reads = TILE_ANCHOR_READS.with(|n| n.get());
            if warm {
                assert!(reads < 1024, "world={world}: read {reads} tile anchors");
            }
        }
    }
}

#[test]
fn world_view_excludes_entity_layers_even_when_enabled() {
    let mut project = Project::new();
    project.json["defs"]["layers"] = serde_json::json!([
        {"uid":1,"type":"Entities","renderInWorldView":true}
    ]);
    project.json["defs"]["entities"] = serde_json::json!([
        {"uid":2,"color":"#FF0000","fillOpacity":1.,"lineOpacity":0.}
    ]);
    project.json["levels"] = serde_json::json!([{
        "pxWid":32,"pxHei":32,
        "layerInstances":[{
            "layerDefUid":1,"__type":"Entities","__gridSize":16,
            "entityInstances":[{"defUid":2,"px":[0,0],"width":16,"height":16}]
        }]
    }]);
    let key = project.level_keys()[0];
    let hidden = HashSet::new();
    let mut options = options(&hidden, key);
    let ctx = egui::Context::default();
    let view = Viewport {
        center: [16., 16.],
        zoom: 4.,
    };
    let mut assets = Assets::default();
    let has_entity = |output: egui::FullOutput| {
        output.shapes.iter().any(
            |shape| matches!(&shape.shape, egui::Shape::Rect(rect) if rect.fill == Color32::RED),
        )
    };

    assert!(has_entity(
        frame(&ctx, &project, &view, &options, &mut assets).1
    ));
    options.world = true;
    assert!(!has_entity(
        frame(&ctx, &project, &view, &options, &mut assets).1
    ));
}

#[test]
fn tiles_only_hides_entities_and_plain_int_grid_but_keeps_automatic_layers() {
    let mut project = Project::new();
    project.json["defs"]["layers"] = serde_json::json!([
        {"uid":1,"type":"Entities"},
        {"uid":2,"type":"IntGrid","intGridValues":[{"value":1,"color":"#00ff00"}]},
        {"uid":3,"type":"IntGrid","tilesetDefUid":4,"intGridValues":[{"value":1,"color":"#ff0000"}]}
    ]);
    project.json["defs"]["tilesets"] = serde_json::json!([
        {"uid":4,"relPath":"auto.png","tileGridSize":16}
    ]);
    project.json["defs"]["entities"] = serde_json::json!([
        {"uid":5,"color":"#ff00ff","width":16,"height":16,"renderMode":"Rectangle"}
    ]);
    project.json["levels"] = serde_json::json!([{
        "pxWid":48,"pxHei":16,
        "layerInstances":[
            {"layerDefUid":1,"__type":"Entities","__gridSize":16,
             "entityInstances":[{"defUid":5,"px":[8,8],"width":16,"height":16}]},
            {"layerDefUid":2,"__type":"IntGrid","__gridSize":16,"__cWid":3,"__cHei":1,"intGridCsv":[0,1,0]},
            {"layerDefUid":3,"__type":"IntGrid","__gridSize":16,"__cWid":3,"__cHei":1,"__tilesetDefUid":4,
             "intGridCsv":[0,0,1],"autoLayerTiles":[{"px":[32,0],"src":[0,0],"t":0,"f":0,"a":1}]}
        ]
    }]);
    let ctx = egui::Context::default();
    let mut assets = Assets::default();
    let path = asset_path(&project, "auto.png");
    assets
        .store_file_image(
            &ctx,
            &path,
            image::RgbaImage::from_pixel(16, 16, image::Rgba([255, 255, 255, 255])),
        )
        .unwrap();
    let texture = assets.texture(&ctx, &path).unwrap().id();
    let hidden = HashSet::new();
    let mut options = options(&hidden, project.level_keys()[0]);
    options.active_layer = 2;
    let view = Viewport {
        center: [24., 8.],
        zoom: 1.,
    };
    let has_fill = |output: &egui::FullOutput, color| {
        output
            .shapes
            .iter()
            .any(|shape| matches!(&shape.shape, egui::Shape::Rect(rect) if rect.fill == color))
    };
    let has_tiles = |output: &egui::FullOutput| {
        output.shapes.iter().any(
            |shape| matches!(&shape.shape, egui::Shape::Mesh(mesh) if mesh.texture_id == texture),
        )
    };
    let (_, all) = frame(&ctx, &project, &view, &options, &mut assets);
    assert!(has_fill(&all, Color32::GREEN));
    assert!(has_fill(&all, Color32::from_rgb(255, 0, 255)));
    options.details = false;
    options.grid = false;
    options.rulers = false;
    let (_, only_tiles) = frame(&ctx, &project, &view, &options, &mut assets);
    assert!(!has_fill(&only_tiles, Color32::GREEN));
    assert!(!has_fill(&only_tiles, Color32::from_rgb(255, 0, 255)));
    assert!(has_tiles(&only_tiles));

    options.render_auto = false;
    let (_, underlying) = frame(&ctx, &project, &view, &options, &mut assets);
    assert!(has_fill(&underlying, Color32::RED));
    assert!(!has_tiles(&underlying));

    options.render_auto = true;
    project.json["defs"]["tilesets"][0]["relPath"] = "missing-auto.png".into();
    let (_, missing) = frame(&ctx, &project, &view, &options, &mut assets);
    assert!(has_fill(&missing, Color32::RED));
    assert!(!has_tiles(&missing));
}

#[test]
fn world_view_regenerates_missing_average_cache_from_original_pixels() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("atlas.png");
    image::save_buffer(
        &path,
        &[
            255, 0, 0, 255, 0, 0, 255, 255, 255, 0, 0, 255, 0, 0, 255, 255,
        ],
        2,
        2,
        image::ColorType::Rgba8,
    )
    .unwrap();
    let mut project = Project::new();
    project.path = Some(temp.path().join("fixture.ldtk"));
    project.json["defs"]["layers"] = serde_json::json!([{"uid":1,"renderInWorldView":true}]);
    project.json["defs"]["tilesets"] =
        serde_json::json!([{"uid":2,"relPath":"atlas.png","tileGridSize":2}]);
    project.json["levels"] = serde_json::json!([{"pxWid":16,"pxHei":16,"layerInstances":[{"layerDefUid":1,"__type":"Tiles","__gridSize":16,"__tilesetDefUid":2,"gridTiles":[{"px":[0,0],"src":[0,0],"t":0}]}]}]);
    let before = project.json.clone();
    let ctx = egui::Context::default();
    let mut assets = Assets::default();
    let hidden = HashSet::new();
    let mut options = options(
        &hidden,
        LevelKey {
            world: None,
            level: 0,
        },
    );
    options.world = true;
    options.details = false;
    options.grid = false;
    let view = Viewport {
        center: [8., 8.],
        zoom: 4.,
    };
    let started = Instant::now();
    loop {
        let (count, out) = frame(&ctx, &project, &view, &options, &mut assets);
        if count > 0 {
            assert!(out.shapes.iter().any(
                |s| matches!(&s.shape,egui::Shape::Rect(r) if r.fill==Color32::from_rgb(180,0,180))
            ));
            break;
        }
        assert!(
            started.elapsed() < Duration::from_secs(3),
            "{:?}",
            assets.errors
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(project.json, before);
}
#[test]
#[ignore = "manual external world overview benchmark, set LDTK_BENCH_PROJECT"]
fn benchmark_external_world_overview() {
    let path = std::env::var_os("LDTK_BENCH_PROJECT").expect("path to an external LDtk project");
    let mut project = Project::load(path).unwrap();
    project.migrate_to_current().unwrap();
    project.reconcile_cached_auto_tiles();
    let selected = project.level_keys()[0];
    let world = placements(&project, selected);
    let bounds = world.iter().fold(EMPTY_BOUNDS, |bounds, (_, rect)| {
        union_bounds(bounds, *rect)
    });
    let mut view = Viewport::default();
    view.fit(bounds, [1000., 700.], 1.);
    let hidden = HashSet::new();
    let mut options = options(&hidden, selected);
    let groups = tile_groups::TileGroups::default();
    options.tile_groups = Some(&groups);
    options.world = true;
    options.details = false;
    options.grid = false;
    let ctx = egui::Context::default();
    let mut assets = Assets::default();
    project.external_levels.release_unused();
    project.external_levels.release_unused();
    for _ in 0..2 {
        frame(&ctx, &project, &view, &options, &mut assets);
    }
    let mut times = [Duration::ZERO; 3];
    let mut count = 0;
    for time in &mut times {
        let start = Instant::now();
        count = frame(&ctx, &project, &view, &options, &mut assets).0;
        *time = start.elapsed();
    }
    times.sort_unstable();
    eprintln!(
        "External overview: {} levels, zoom {}, {count} cells, median {:?}",
        world.len(),
        view.zoom,
        times[1]
    );
    assert!(count > 0);
    assert_eq!(project.external_levels.release_unused(), 0);
    assert_eq!(project.external_levels.release_unused(), 0);
}

#[test]
fn indexed_world_preserves_painted_tile_colors_and_stack_order() {
    use serde_json::json;
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("tiles.ldtk");
    let mut p = Project::new();
    let key = p.level_keys()[0];
    p.add_layer("HandPainted", "Tiles", 16).unwrap();
    p.json["defs"]["tilesets"] = json!([{"uid":100,"tileGridSize":16,"embedAtlas":"LdtkIcons","relPath":null,
        "cachedPixelData":{"averageColors":"ff00f00f"}}]);
    p.json["defs"]["layers"][0]["tilesetDefUid"] = json!(100);
    p.json["defs"]["layers"][0]["renderInWorldView"] = json!(true);
    p.layer_mut(key, 0).unwrap()["gridTiles"] = json!([
        {"px":[0,0],"src":[0,0],"t":0,"d":[0],"f":0,"a":1},
        {"px":[0,0],"src":[16,0],"t":1,"d":[0],"f":0,"a":1},
        {"px":[16,0],"src":[0,0],"t":0,"d":[1],"f":0,"a":1}
    ]);
    p.refresh_derived_data().unwrap();
    p.set_external_levels(true).unwrap();
    p.save(&path).unwrap();
    let mut project = Project::load(&path).unwrap();
    assert!(project.world_layers(key).is_some());
    let ctx = egui::Context::default();
    let mut assets = Assets::default();
    let hidden = HashSet::new();
    let mut options = options(&hidden, key);
    options.world = true;
    options.details = false;
    options.grid = false;
    let view = Viewport {
        center: [16., 8.],
        zoom: 2.,
    };
    let mut colors = |project: &Project| {
        let (count, output) = frame(&ctx, project, &view, &options, &mut assets);
        assert_eq!(count, 2);
        output
            .shapes
            .into_iter()
            .filter_map(|s| match s.shape {
                egui::Shape::Rect(r) if r.fill == Color32::RED || r.fill == Color32::BLUE => {
                    Some((r.rect, r.fill))
                }
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let indexed = colors(&project);
    assert_eq!(
        indexed.iter().map(|s| s.1).collect::<Vec<_>>(),
        vec![Color32::RED, Color32::BLUE]
    );
    let groups = tile_groups::TileGroups::default();
    let mut far = options.clone();
    far.tile_groups = Some(&groups);
    let mut far_view = Viewport {
        center: [16., 8.],
        zoom: 0.25,
    };
    let mut far_assets = Assets::default();
    let (count, first) = frame(&ctx, &project, &far_view, &far, &mut far_assets);
    assert_eq!(count, 2);
    let preview = first
        .textures_delta
        .set
        .iter()
        .find(|(_, delta)| {
            let egui::ImageData::Color(image) = &delta.image;
            image.pixels.starts_with(&[Color32::BLUE, Color32::RED])
        })
        .expect("cached preview shows the upper tile and its neighbour")
        .0;
    far_view.center[0] += 10.;
    let (_, pan) = frame(&ctx, &project, &far_view, &far, &mut far_assets);
    assert!(pan.shapes.iter().any(|s| s.shape.texture_id() == preview));
    assert!(pan.textures_delta.set.is_empty());
    // Editing a shared palette does not change any external level revision.
    let mut recolored = project.clone();
    recolored.json["defs"]["tilesets"][0]["cachedPixelData"]["averageColors"] = json!("f0f0f00f");
    let (count, refreshed) = frame(&ctx, &recolored, &far_view, &far, &mut far_assets);
    assert_eq!(count, 2);
    assert!(refreshed.textures_delta.set.iter().any(|(id, delta)| {
        let egui::ImageData::Color(image) = &delta.image;
        *id != preview && image.pixels.starts_with(&[Color32::BLUE, Color32::GREEN])
    }));
    // Overhanging tiles must bypass the fixed-size texture, not silently vanish.
    let mut overhang = project.clone();
    overhang.layer_mut(key, 0).unwrap()["gridTiles"][2]["px"] = json!([-16, 0]);
    let (count, fallback) = frame(&ctx, &overhang, &far_view, &far, &mut far_assets);
    assert_eq!(count, 2);
    assert!(fallback.shapes.iter().any(|s| matches!(
        &s.shape, egui::Shape::Rect(rect) if rect.fill == Color32::RED
    )));
    let mut edited = project.clone();
    edited.layer_mut(key, 0).unwrap()["gridTiles"] = json!([]);
    let (count, changed) = frame(&ctx, &edited, &far_view, &far, &mut far_assets);
    assert_eq!(count, 0);
    assert!(
        !changed
            .shapes
            .iter()
            .any(|s| s.shape.texture_id() == preview)
    );
    project.level_mut(key).unwrap();
    assert!(project.world_layers(key).is_none());
    assert_eq!(indexed, colors(&project));
}

#[test]
#[ignore = "manual multi-level overview style lookup benchmark"]
fn benchmark_shared_overview_styles() {
    use serde_json::json;
    let mut project = Project::new();
    let key = LevelKey::default();
    project.json["worldLayout"] = json!("Free");
    project.resize_level(key, 256, 256, 0, 0).unwrap();
    project.add_layer("Ground", "IntGrid", 16).unwrap();
    project.json["defs"]["layers"][0]["intGridValues"] = (1..=64)
        .map(|i| json!({"value":i,"color":"#00cc33","identifier":format!("Color{i}"),"tile":null,"groupUid":0})).collect();
    project.paint_int_grid(key, 0, 0, 0, 1).unwrap();
    let template = project.level(key).unwrap().clone();
    project.json["levels"] = (0..128)
        .map(|i| {
            let mut level = template.clone();
            level["uid"] = json!(i + 200);
            level["iid"] = json!(format!("level-{i}"));
            level["identifier"] = json!(format!("Level_{i}"));
            level["worldX"] = json!(i % 16 * 256);
            level["worldY"] = json!(i / 16 * 256);
            level["layerInstances"][0]["iid"] = json!(format!("layer-{i}"));
            level["layerInstances"][0]["levelId"] = level["uid"].clone();
            level
        })
        .collect();
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("overview.ldtk");
    project.set_external_levels(true).unwrap();
    project.save(&path).unwrap();
    let project = Project::load(&path).unwrap();
    let hidden = HashSet::new();
    let ctx = egui::Context::default();
    let mut assets = Assets::default();
    let mut options = options(&hidden, key);
    options.world = true;
    options.details = false;
    options.grid = false;
    let groups = tile_groups::TileGroups::default();
    options.tile_groups = Some(&groups);
    let view = Viewport {
        center: [2048., 1024.],
        zoom: 0.125,
    };
    assert_eq!(frame(&ctx, &project, &view, &options, &mut assets).0, 128);
    let mut samples = [Duration::ZERO; 7];
    for sample in &mut samples {
        let start = Instant::now();
        let (count, out) = frame(&ctx, &project, &view, &options, &mut assets);
        *sample = start.elapsed();
        assert_eq!(count, 128);
        assert!(out.textures_delta.set.is_empty());
    }
    samples.sort_unstable();
    eprintln!("128 overview levels: median {:?}", samples[3]);
}

#[test]
#[ignore = "manual external tileset overview cache benchmark"]
fn benchmark_overview_cache_build_and_clip() {
    use serde_json::json;
    let mut project = Project::new();
    let key = LevelKey::default();
    let side = 256;
    project
        .resize_level(key, side * 16, side * 16, 0, 0)
        .unwrap();
    project.json["worldLayout"] = json!("Free");
    project.add_layer("Floor", "Tiles", 16).unwrap();
    project.json["defs"]["tilesets"] = json!([{
        "uid":100, "identifier":"Icons", "tileGridSize":16, "embedAtlas":"LdtkIcons",
        "cachedPixelData":{"averageColors":"fabc"}
    }]);
    project.json["defs"]["layers"][0]["tilesetDefUid"] = json!(100);
    project.json["defs"]["layers"][0]["renderInWorldView"] = json!(true);
    let layer = project.layer_mut(key, 0).unwrap();
    layer["__tilesetDefUid"] = json!(100);
    layer["gridTiles"] = (0..side * side)
        .filter(|i| i % 7 != 0)
        .map(|i| {
            json!({
                "px":[i%side * 16,i/side * 16],"src":[0,0],"f":0,"t":0,"d":[i],"a":1.
            })
        })
        .collect();
    project.set_external_levels(true).unwrap();
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("overview.ldtk");
    project.save(&path).unwrap();
    let project = Project::load(&path).unwrap();
    assert!(project.world_layers(key).is_some());
    let ctx = egui::Context::default();
    let hidden = HashSet::new();
    let mut options = options(&hidden, key);
    options.world = true;
    options.details = false;
    options.grid = false;
    let mut assets = Assets::default();
    let view = Viewport {
        center: [2048., 2048.],
        zoom: 0.125,
    };
    let edge = Viewport {
        center: [3400., 2400.],
        zoom: 0.25,
    };
    let expected = frame(&ctx, &project, &view, &options, &mut assets).0;
    let clipped = frame(&ctx, &project, &edge, &options, &mut assets).0;
    assert!(expected > 50000 && clipped > 0 && clipped < expected);
    let mut cold = [Duration::ZERO; 5];
    let mut warm = cold;
    for (build, hit) in cold.iter_mut().zip(&mut warm) {
        let groups = tile_groups::TileGroups::default();
        let mut cached = options.clone();
        cached.tile_groups = Some(&groups);
        let start = Instant::now();
        let (count, output) = frame(&ctx, &project, &view, &cached, &mut assets);
        *build = start.elapsed();
        assert_eq!(count, expected);
        assert!(output.shapes.len() < 32);
        let start = Instant::now();
        for _ in 0..50 {
            assert_eq!(
                frame(&ctx, &project, &edge, &cached, &mut assets).0,
                clipped
            );
        }
        *hit = start.elapsed();
    }
    cold.sort_unstable();
    warm.sort_unstable();
    eprintln!("Overview build: median {:?}, {expected} cells", cold[2]);
    eprintln!(
        "50 clipped overview frames: median {:?}, {clipped} cells",
        warm[2]
    );
}

#[test]
fn panning_external_world_leaves_editable_tiles_cold_until_entering_a_level() {
    use serde_json::json;
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("map.ldtk");
    let mut project = Project::new();
    project.json["worldLayout"] = json!("Free");
    project.add_layer("Solid", "IntGrid", 16).unwrap();
    project.json["defs"]["layers"][0]["renderInWorldView"] = json!(true);
    project.json["defs"]["layers"][0]["intGridValues"] = json!([{"value":1,"color":"#00ff00"}]);
    project.add_level(None, "Next", 256, 256).unwrap();
    project.add_level(None, "Distant", 256, 256).unwrap();
    let keys = project.level_keys();
    for (index, key) in keys.iter().copied().enumerate() {
        let level = project.level_mut(key).unwrap();
        level["worldX"] = json!(index * 2048);
        level["worldY"] = json!(0);
        project.paint_int_grid(key, 0, 0, 0, 1).unwrap();
    }
    project.set_external_levels(true).unwrap();
    project.save(&path).unwrap();
    let mut project = Project::load(&path).unwrap();
    let ctx = egui::Context::default();
    let mut assets = Assets::default();
    let hidden = HashSet::new();
    let mut options = options(&hidden, keys[0]);
    options.world = true;
    options.details = false;
    options.grid = false;
    for x in [0., 2048., 0.] {
        let view = Viewport {
            center: [x + 128., 128.],
            zoom: 1.,
        };
        assert_eq!(frame(&ctx, &project, &view, &options, &mut assets).0, 1);
        assert_eq!(project.external_levels.release_unused(), 0);
        assert_eq!(project.external_levels.release_unused(), 0);
    }
    let overview = Viewport {
        center: [2048., 128.],
        zoom: 0.1,
    };
    let (count, output) = frame(&ctx, &project, &overview, &options, &mut assets);
    assert_eq!(count, 3);
    assert_eq!(
        output
            .shapes
            .iter()
            .filter(|s| matches!(&s.shape,egui::Shape::Rect(r) if r.fill==Color32::GREEN))
            .count(),
        3
    );
    assert_eq!(project.external_levels.release_unused(), 0);
    assert_eq!(project.external_levels.release_unused(), 0);
    let groups = tile_groups::TileGroups::default();
    options.tile_groups = Some(&groups);
    for color in [Color32::GREEN, Color32::RED] {
        let (count, output) = frame(&ctx, &project, &overview, &options, &mut assets);
        assert_eq!(count, 3);
        assert_eq!(
            output
                .textures_delta
                .set
                .iter()
                .filter(|(_, delta)| {
                    let egui::ImageData::Color(image) = &delta.image;
                    image.pixels[0] == color
                })
                .count(),
            3
        );
        project.json["defs"]["layers"][0]["intGridValues"][0]["color"] = json!("#ff0000");
    }
    let edge = Viewport {
        center: [5016., 0.],
        zoom: 0.1,
    };
    // A tile that just touches the left clip boundary is counted in both paths.
    let mut direct = options.clone();
    direct.tile_groups = None;
    assert_eq!(
        frame(&ctx, &project, &edge, &options, &mut assets).0,
        frame(&ctx, &project, &edge, &direct, &mut assets).0
    );
    assert_eq!(project.external_levels.release_unused(), 0);
    assert_eq!(project.external_levels.release_unused(), 0);
    options.world = false;
    let edit_view = Viewport {
        center: [128., 128.],
        zoom: 1.,
    };
    frame(&ctx, &project, &edit_view, &options, &mut assets);
    assert_eq!(project.external_levels.release_unused(), 0);
    assert_eq!(project.external_levels.release_unused(), 1);
}

#[test]
fn nearby_view_shows_separated_levels_until_300px_and_hides_upper_depth() {
    let mut project = Project::new();
    project.json["worldLayout"] = serde_json::json!("Free");
    project.json["defs"]["layers"] = serde_json::json!([{"uid":1,"renderInWorldView":true,"intGridValues":[{"value":1,"color":"#00ff00"}]}]);
    project.json["levels"] = serde_json::json!([{"worldX":0,"worldY":0,"worldDepth":0,"pxWid":16,"pxHei":16,"layerInstances":[]},{"worldX":48,"worldY":0,"worldDepth":0,"pxWid":16,"pxHei":16,"layerInstances":[{"layerDefUid":1,"__type":"IntGrid","__gridSize":16,"__cWid":1,"intGridCsv":[1]}]}]);
    let ctx = egui::Context::default();
    let mut assets = Assets::default();
    let hidden = HashSet::new();
    let mut options = options(
        &hidden,
        LevelKey {
            world: None,
            level: 0,
        },
    );
    options.details = false;
    options.grid = false;
    let view = Viewport {
        center: [100., 8.],
        zoom: 1.,
    };
    assert_eq!(frame(&ctx, &project, &view, &options, &mut assets).0, 1);
    project.json["levels"][1]["worldX"] = serde_json::json!(316);
    assert_eq!(frame(&ctx, &project, &view, &options, &mut assets).0, 1);
    project.json["levels"][1]["worldX"] = serde_json::json!(317);
    assert_eq!(frame(&ctx, &project, &view, &options, &mut assets).0, 0);
    project.json["levels"][1]["worldX"] = serde_json::json!(48);
    project.json["levels"][1]["worldDepth"] = serde_json::json!(-1);
    assert_eq!(frame(&ctx, &project, &view, &options, &mut assets).0, 0);
}

#[test]
fn linear_world_identifier_plate_rotates_with_its_original_bitmap_text() {
    let mut project = Project::new();
    project.path = Some("Example.ldtk".into());
    project.json["worldLayout"] = serde_json::json!("LinearHorizontal");
    project.json["levels"] = serde_json::json!([{"identifier":"Room","worldX":0,"worldY":0,"pxWid":128,"pxHei":128,"layerInstances":[]}]);
    let ctx = egui::Context::default();
    let mut assets = Assets::default();
    let hidden = HashSet::new();
    let mut options = options(
        &hidden,
        LevelKey {
            world: None,
            level: 0,
        },
    );
    options.world = true;
    let view = Viewport {
        center: [64., 64.],
        zoom: 1.,
    };
    let (_, out) = frame(&ctx, &project, &view, &options, &mut assets);
    let plate = out
        .shapes
        .iter()
        .find_map(|s| {
            if let egui::Shape::Path(p) = &s.shape {
                (p.closed && p.points.len() == 4).then_some(p)
            } else {
                None
            }
        })
        .expect("rotated identifier plate");
    let edge = plate.points[1] - plate.points[0];
    assert!((edge.y.atan2(edge.x) + 0.4).abs() < 0.00001);
    let title = assets
        .builtin(
            &ctx,
            "font-title-90",
            include_bytes!(
                "../assets/bitmap_fonts/noto_sans_display_semicondensed_extralight_90.png"
            ),
        )
        .unwrap();
    assert!(out.shapes.iter().any(|s|matches!(&s.shape,egui::Shape::Mesh(m) if m.texture_id==title.id()&&!m.vertices.is_empty())));
    let stripes = image::load_from_memory(include_bytes!("../assets/img/world-large-stripes.png"))
        .unwrap()
        .into_rgba8();
    assert_eq!(stripes.dimensions(), (234, 234));
    assert!(stripes.pixels().any(|p| p.0[3] == 0));
    assert!(stripes.pixels().any(|p| p.0[3] > 0));
}

#[test]
fn selection_entity_ghost_uses_half_alpha_and_preserves_normal_scene() {
    let mut project = Project::new();
    project.add_layer("Entities", "Entities", 16).unwrap();
    let uid = project.add_entity_def("Actor", 16, 16).unwrap();
    project.json["defs"]["entities"][0]["color"] = serde_json::json!("#ff0000");
    project.json["defs"]["entities"][0]["showName"] = serde_json::json!(true);
    let key = project.level_keys()[0];
    project.add_entity(key, 0, uid, 32, 32).unwrap();
    project.add_entity(key, 0, uid, 80, 32).unwrap();
    let moving = project.layer(key, 0).unwrap()["entityInstances"][0].clone();
    let view = Viewport {
        center: [128., 128.],
        zoom: 1.,
    };
    let hidden = HashSet::new();
    let mut opts = options(&hidden, key);
    opts.grid = false;
    opts.rulers = false;
    opts.guides = false;
    let ctx = egui::Context::default();
    let mut assets = Assets::default();
    let body_count = |out: &egui::FullOutput| {
        out.shapes.iter().filter(|shape|matches!(&shape.shape,egui::Shape::Rect(r) if r.rect.size()==egui::vec2(16.,16.)&&r.fill.r()>0&&r.fill.g()==0&&r.fill.b()==0)).count()
    };
    assert_eq!(
        body_count(&frame(&ctx, &project, &view, &opts, &mut assets).1),
        2
    );
    let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(1000., 700.));
    let group = serde_json::json!({"origin":[0,0],"size":[256,256],"layers":[{"layerDefUid":project.layer(key,0).unwrap()["layerDefUid"],"origin":[0,0],"rect":[0,0,16,16],"clipboard":{"gridSize":16,"entityInstances":[moving]}}]});
    for (mode, alpha) in [
        (GhostMode::Move, 128u8),
        (GhostMode::Copy, 128u8),
        (GhostMode::Brush, 84u8),
    ] {
        let out = ctx.run(
            egui::RawInput {
                screen_rect: Some(rect),
                ..Default::default()
            },
            |ctx| {
                draw_group_ghost(
                    ctx,
                    &ctx.layer_painter(egui::LayerId::background()),
                    rect,
                    &project,
                    &view,
                    key,
                    &group,
                    [16., 0.],
                    [false; 2],
                    mode,
                    &mut assets,
                )
            },
        );
        assert_eq!(body_count(&out), 1);
        let body = out
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Rect(rect)
                    if rect.rect.size() == egui::vec2(16., 16.) && rect.fill.r() > 0 =>
                {
                    Some(rect)
                }
                _ => None,
            })
            .unwrap();
        assert!((alpha - 1..=alpha + 1).contains(&body.fill.a()));
        assert!(
            !out.shapes
                .iter()
                .any(|shape| matches!(shape.shape, egui::Shape::Mesh(_))),
            "moving entity core does not include name/field labels"
        );
    }
}

#[test]
fn brush_and_selection_tile_ghosts_use_source_anchors_and_keep_flipped_uvs() {
    let mut project = Project::new();
    project.json["defs"]["tilesets"] =
        serde_json::json!([{"uid":1,"relPath":null,"embedAtlas":"LdtkIcons","tileGridSize":32}]);
    project.json["defs"]["layers"] =
        serde_json::json!([{"uid":2,"type":"Tiles","tilePivotX":0.25,"tilePivotY":0.75}]);
    project.json["levels"][0]["layerInstances"] = serde_json::json!([{"layerDefUid":2,"__type":"Tiles","__gridSize":16,"__tilesetDefUid":1,"__pxTotalOffsetX":8,"__pxTotalOffsetY":4}]);
    let group = serde_json::json!({"origin":[80,32],"size":[16,16],"layers":[{"layerDefUid":2,"origin":[80,32],"rect":[0,0,1,1],"clipboard":{"gridSize":16,"width":1,"height":1,"gridTiles":[
        {"px":[0,0],"src":[32,0],"t":1,"f":1,"a":1},
        {"px":[10000,0],"src":[32,0],"t":1,"f":1,"a":1}
    ]}}]});
    let ctx = egui::Context::default();
    let mut assets = Assets::default();
    let atlas = assets.embedded(&ctx).unwrap();
    let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(200., 100.));
    let view = Viewport {
        center: [100., 50.],
        zoom: 1.,
    };
    let key = project.level_keys()[0];
    let image_size = atlas.size_vec2();
    for (mode, flips, want, uv_left, uv_right) in [
        (
            GhostMode::Move,
            [false; 2],
            [64., 32., 96., 64.],
            [64., 0.],
            32.,
        ),
        (
            GhostMode::Brush,
            [false; 2],
            [88., 8., 120., 40.],
            [64., 0.],
            32.,
        ),
        (
            GhostMode::Copy,
            [true; 2],
            [80., 16., 112., 48.],
            [32., 32.],
            64.,
        ),
        (
            GhostMode::Brush,
            [true; 2],
            [72., 56., 104., 88.],
            [32., 32.],
            64.,
        ),
    ] {
        let out = ctx.run(
            egui::RawInput {
                screen_rect: Some(rect),
                ..Default::default()
            },
            |ctx| {
                draw_group_ghost(
                    ctx,
                    &ctx.layer_painter(egui::LayerId::background()),
                    rect,
                    &project,
                    &view,
                    key,
                    &group,
                    [0.; 2],
                    flips,
                    mode,
                    &mut assets,
                )
            },
        );
        let mesh = out
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Mesh(mesh) if mesh.texture_id == atlas.id() => Some(mesh),
                _ => None,
            })
            .unwrap();
        assert_eq!(
            mesh.calc_bounds(),
            Rect::from_min_max(egui::pos2(want[0], want[1]), egui::pos2(want[2], want[3]))
        );
        assert_eq!(mesh.vertices.len(), 4);
        assert_eq!(
            mesh.vertices[0].uv,
            egui::pos2(uv_left[0] / image_size.x, uv_left[1] / image_size.y)
        );
        assert_eq!(mesh.vertices[1].uv.x, uv_right / image_size.x);
        assert!(
            mesh.vertices
                .iter()
                .all(|vertex| vertex.color == Color32::WHITE)
        );
    }
}

#[test]
#[ignore = "manual large tile selection preview performance comparison"]
fn benchmark_tile_selection_preview() {
    use serde_json::json;
    use std::hash::{DefaultHasher, Hash, Hasher};

    let mut project = Project::new();
    let uid = project.add_layer("Ground", "Tiles", 16).unwrap();
    let key = project.level_keys()[0];
    project.json["defs"]["tilesets"] =
        json!([{"uid":100,"relPath":null,"embedAtlas":"LdtkIcons","tileGridSize":32}]);
    project.json["defs"]["layers"][0]["tilePivotX"] = json!(0.25);
    project.json["defs"]["layers"][0]["tilePivotY"] = json!(0.75);
    let layer = project.layer_mut(key, 0).unwrap();
    layer["__tilesetDefUid"] = json!(100);
    layer["__pxTotalOffsetX"] = json!(-9);
    layer["__pxTotalOffsetY"] = json!(5);
    let side = 160;
    let tiles = (0..side * side)
        .map(|index| {
            json!({
                "px":[index % side * 16,index / side * 16],
                "src":[(index % 3) * 32,0],"t":index % 3,"f":index % 4,
                "a":0.75,"d":[index],
            })
        })
        .collect::<Vec<_>>();
    let group = json!({
        "geometryAware":true,"scaledGridSize":16,"origin":[8,5],"size":[side*16,side*16],
        "layers":[{
            "layerDefUid":uid,"origin":[8,5],"geometry":{"scale":1},"rect":[0,0,side,side],
            "clipboard":{"gridSize":16,"width":side,"height":side,"gridTiles":tiles}
        }]
    });
    let canvas = Rect::from_min_size(Pos2::ZERO, egui::vec2(1000., 700.));
    let ctx = egui::Context::default();
    let mut assets = Assets::default();
    let atlas = assets.embedded(&ctx).unwrap();
    for (case, zoom, mode, flips) in [
        ("cropped", 4., GhostMode::Move, [true, false]),
        ("brush", 4., GhostMode::Brush, [false, true]),
        ("full", 0.25, GhostMode::Copy, [false; 2]),
    ] {
        let view = Viewport {
            center: [1280., 1280.],
            zoom,
        };
        let mut draw = || {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(canvas),
                    ..Default::default()
                },
                |ctx| {
                    draw_group_ghost(
                        ctx,
                        &ctx.layer_painter(egui::LayerId::background()),
                        canvas,
                        &project,
                        &view,
                        key,
                        &group,
                        [16., -16.],
                        flips,
                        mode,
                        &mut assets,
                    )
                },
            )
        };
        let expected = draw();
        let mesh = expected
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Mesh(mesh) if mesh.texture_id == atlas.id() => Some(mesh),
                _ => None,
            })
            .unwrap();
        let count = mesh.vertices.len() / 4;
        assert!(count > 100);
        let mut hasher = DefaultHasher::new();
        format!("{mesh:?}").hash(&mut hasher);
        let mut times = [Duration::ZERO; 7];
        for time in &mut times {
            let start = Instant::now();
            let output = draw();
            *time = start.elapsed();
            assert_eq!(output.shapes, expected.shapes);
        }
        times.sort_unstable();
        eprintln!(
            "Tile selection {case}: median {:?}; quads {count}; mesh {:016x}",
            times[3],
            hasher.finish()
        );
    }
}

#[test]
fn geometry_aware_ghost_flip_mirrors_inside_each_entry_and_brush_grid_is_outline_only() {
    let mut project = Project::new();
    project.json["defs"]["layers"] =
        serde_json::json!([{"uid":1,"intGridValues":[{"value":1,"color":"#ff0000"}]}]);
    project.json["levels"][0]["layerInstances"] = serde_json::json!([{"layerDefUid":1,"__type":"IntGrid","__gridSize":16,"__pxTotalOffsetX":8,"__pxTotalOffsetY":0}]);
    let group = serde_json::json!({"geometryAware":true,"scaledGridSize":16,"origin":[0,0],"size":[200,100],"layers":[{"layerDefUid":1,"origin":[40,16],"geometry":{"scale":1},"rect":[2,1,2,1],"clipboard":{"gridSize":16,"width":2,"height":1,"intGridCsv":[1,0]}}]});
    let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(200., 100.));
    let view = Viewport {
        center: [100., 50.],
        zoom: 1.,
    };
    let key = project.level_keys()[0];
    let ctx = egui::Context::default();
    let mut assets = Assets::default();
    for mode in [GhostMode::Move, GhostMode::Brush] {
        let out = ctx.run(
            egui::RawInput {
                screen_rect: Some(rect),
                ..Default::default()
            },
            |ctx| {
                draw_group_ghost(
                    ctx,
                    &ctx.layer_painter(egui::LayerId::background()),
                    rect,
                    &project,
                    &view,
                    key,
                    &group,
                    [16., 0.],
                    [true, false],
                    mode,
                    &mut assets,
                )
            },
        );
        let rects = out
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Rect(rect) => Some(rect),
                _ => None,
            })
            .collect::<Vec<_>>();
        let outer = rects.last().unwrap();
        assert_eq!(outer.rect.min, egui::pos2(72., 16.));
        if mode == GhostMode::Brush {
            assert_eq!(rects.len(), 2);
            assert!(rects.iter().all(|r| r.fill == Color32::TRANSPARENT));
            assert_eq!(outer.stroke.width, 2.);
        } else {
            assert_eq!(outer.fill, Color32::RED);
        }
    }
}

#[test]
fn preview_154_point_path_loop_counts_null_slots_when_returning_to_the_entity() {
    let mut project = Project::new();
    project.add_layer("Actors", "Entities", 16).unwrap();
    let actor = project.add_entity_def("Actor", 16, 16).unwrap();
    let field = project
        .add_field_definition(Some(actor), "Path", "Point", true)
        .unwrap();
    project
        .update_field_definition(
            field,
            &serde_json::json!({
                "canBeNull":true,"editorAlwaysShow":true,"editorDisplayMode":"PointPathLoop",
                "editorLinkStyle":"DashedLine","editorDisplayColor":"#CC1166"
            }),
        )
        .unwrap();
    let key = project.level_keys()[0];
    project.add_entity(key, 0, actor, 16, 16).unwrap();
    let iid = project.layer(key, 0).unwrap()["entityInstances"][0]["iid"]
        .as_str()
        .unwrap()
        .to_owned();
    let hidden = HashSet::new();
    let mut draw_options = options(&hidden, key);
    draw_options.guides = false;
    draw_options.grid = false;
    let view = Viewport {
        center: [128., 128.],
        zoom: 1.,
    };
    let ctx = egui::Context::default();
    let mut assets = Assets::default();
    let clip = [1000., 700.];
    let start = view.to_screen([24., 24.], [0., 0.], clip);
    let end = view.to_screen([72., 24.], [0., 0.], clip);
    for value in [
        serde_json::json!([{"cx":4,"cy":1}]),
        serde_json::json!([null,{"cx":4,"cy":1}]),
    ] {
        let has_loop = value.as_array().unwrap().len() > 1;
        project
            .set_field_editor_value(key, Some(&iid), field, value)
            .unwrap();
        let (_, output) = frame(&ctx, &project, &view, &draw_options, &mut assets);
        let direction = |forward: bool| {
            output.shapes.iter().any(|item| {
                let egui::Shape::LineSegment { points, stroke } = &item.shape else {
                    return false;
                };
                stroke.color.r() > 130
                    && stroke.color.b() > 55
                    && stroke.color.g() < 35
                    && points
                        .iter()
                        .all(|p| p.y == start[1] && (start[0]..=end[0]).contains(&p.x))
                    && (if forward {
                        points[1].x > points[0].x
                    } else {
                        points[1].x < points[0].x
                    })
            })
        };
        assert!(direction(true), "point path didn't reach its visible point");
        assert_eq!(
            direction(false),
            has_loop,
            "return segment for {has_loop} loop slots"
        );
    }
}

#[test]
#[ignore = "manual drag preview benchmark for long point paths"]
fn benchmark_point_path_ghost() {
    use serde_json::{Value, json};
    let mut project = Project::new();
    project.add_layer("Actors", "Entities", 16).unwrap();
    let uid = project.add_entity_def("Actor", 16, 16).unwrap();
    let key = project.level_keys()[0];
    project.add_entity(key, 0, uid, 16, 16).unwrap();
    project.json["defs"]["entities"][0]["fieldDefs"] = json!([
        {"uid":99,"type":"F_Point","isArray":true,"editorDisplayMode":"PointPath"}
    ]);
    let layer = project.layer_mut(key, 0).unwrap();
    let actor = &mut layer["entityInstances"][0];
    let path: Vec<_> = (0..1024)
        .map(|i| json!({"cx": i % 16, "cy": i / 16}))
        .collect();
    actor["fieldInstances"] = json!([{"defUid":99,"__type":"Array<Point>","__value":path}]);
    let points: Value = path
        .iter()
        .enumerate()
        .map(|(i, value)| {
            json!({
                "entityIid":actor["iid"], "fieldDefUid":99, "arrayIndex":i, "value":value
            })
        })
        .collect();
    let group = json!({"origin":[0,0],"size":[256,1024],"layers":[{
        "layerDefUid":layer["layerDefUid"], "clipboard":{"gridSize":16}, "points":points
    }]});
    let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(320., 1088.));
    let view = Viewport {
        center: [160., 544.],
        zoom: 1.,
    };
    let ctx = egui::Context::default();
    let mut assets = Assets::default();
    let mut times = [Duration::ZERO; 5];
    for elapsed in &mut times {
        let start = Instant::now();
        let out = ctx.run(
            egui::RawInput {
                screen_rect: Some(rect),
                ..Default::default()
            },
            |ctx| {
                draw_group_ghost(
                    ctx,
                    &ctx.layer_painter(egui::LayerId::background()),
                    rect,
                    &project,
                    &view,
                    key,
                    &group,
                    [16., 16.],
                    [false; 2],
                    GhostMode::Move,
                    &mut assets,
                );
            },
        );
        *elapsed = start.elapsed();
        let lines = out
            .shapes
            .iter()
            .filter(|item| matches!(item.shape, egui::Shape::LineSegment { .. }))
            .count();
        assert_eq!(lines, path.len() * 2 - 1);
    }
    times.sort_unstable();
    eprintln!(
        "Path drag preview: median {:?}, samples {times:?}",
        times[2]
    );
}

#[test]
fn point_ghosts_draw_selected_circles_and_move_links_but_copy_has_no_links() {
    let mut project = Project::new();
    project.add_layer("Entities", "Entities", 16).unwrap();
    let uid = project.add_entity_def("Actor", 16, 16).unwrap();
    project.json["defs"]["entities"][0]["pivotX"] = serde_json::json!(0);
    project.json["defs"]["entities"][0]["pivotY"] = serde_json::json!(0);
    project.json["defs"]["entities"][0]["fieldDefs"] = serde_json::json!([{"uid":99,"type":"F_Point","isArray":true,"editorDisplayMode":"PointPath"}]);
    let key = project.level_keys()[0];
    project.add_entity(key, 0, uid, 16, 16).unwrap();
    project.layer_mut(key, 0).unwrap()["entityInstances"][0]["fieldInstances"] = serde_json::json!([{"defUid":99,"__type":"Array<Point>","__value":[{"cx":2,"cy":1},{"cx":4,"cy":1}]}]);
    let entity = project.layer(key, 0).unwrap()["entityInstances"][0].clone();
    let group = serde_json::json!({"origin":[0,0],"size":[256,256],"layers":[{"layerDefUid":project.layer(key,0).unwrap()["layerDefUid"],"origin":[0,0],"rect":[0,0,16,16],"clipboard":{"gridSize":16,"entityInstances":[entity]},"points":[{"entityIid":entity["iid"],"fieldDefUid":99,"arrayIndex":0,"value":{"cx":2,"cy":1}}]}]});
    let before = project.json.clone();
    let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(256., 256.));
    let view = Viewport {
        center: [128., 128.],
        zoom: 1.,
    };
    let ctx = egui::Context::default();
    let mut assets = Assets::default();
    for mode in [GhostMode::Move, GhostMode::Copy] {
        let out = ctx.run(
            egui::RawInput {
                screen_rect: Some(rect),
                ..Default::default()
            },
            |ctx| {
                draw_group_ghost(
                    ctx,
                    &ctx.layer_painter(egui::LayerId::background()),
                    rect,
                    &project,
                    &view,
                    key,
                    &group,
                    [16., 0.],
                    [false; 2],
                    mode,
                    &mut assets,
                )
            },
        );
        let circles = out
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Circle(circle) => Some(circle),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(circles.len(), 2);
        assert_eq!(circles[0].center, egui::pos2(56., 24.));
        assert_eq!(circles[0].radius, 8.);
        assert_eq!(circles[1].radius, 4.8);
        let lines = out
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::LineSegment { points, .. } => Some(*points),
                _ => None,
            })
            .collect::<Vec<_>>();
        if mode == GhostMode::Move {
            assert_eq!(lines.len(), 3);
            assert!(lines.contains(&[egui::pos2(40., 24.), egui::pos2(56., 24.)]));
            assert!(lines.contains(&[egui::pos2(56., 24.), egui::pos2(72., 24.)]));
        } else {
            assert!(lines.is_empty());
        }
    }
    assert_eq!(project.json, before);
}

#[test]
fn source_ruler_font_scales_with_level_root_not_screen_field_root() {
    let ctx = egui::Context::default();
    ctx.set_pixels_per_point(2.);
    let _ = ctx.run(egui::RawInput::default(), |_| {});
    assert_eq!(ruler_scale(&ctx, 1., 816.), 2.);
    assert_eq!(ruler_scale(&ctx, 0.5, 100.), 0.5);
}

#[test]
fn source_ruler_hides_only_the_bottom_label_for_a_displayed_beneath_field() {
    let mut project = Project::new();
    let key = project.level_keys()[0];
    let uid = project
        .add_field_definition(None, "Caption", "String", false)
        .unwrap();
    project
        .update_field_definition(
            uid,
            &serde_json::json!({
                "editorDisplayMode":"ValueOnly",
                "editorDisplayPos":"Beneath"
            }),
        )
        .unwrap();
    let view = Viewport {
        center: [128.; 2],
        zoom: 1.,
    };
    let hidden = HashSet::new();
    let opts = options(&hidden, key);
    let ctx = egui::Context::default();
    let mut assets = Assets::default();
    let bottom_label = |out: egui::FullOutput| {
        out.shapes.into_iter().any(|shape| {
            matches!(shape.shape, egui::Shape::Mesh(mesh)
                if mesh.texture_id != egui::TextureId::default() && mesh.calc_bounds().top() > 485.)
        })
    };
    assert!(bottom_label(
        frame(&ctx, &project, &view, &opts, &mut assets).1
    ));
    project
        .set_field_value(key, None, uid, serde_json::json!("Caption"))
        .unwrap();
    assert!(!bottom_label(
        frame(&ctx, &project, &view, &opts, &mut assets).1
    ));
    project
        .update_field_definition(uid, &serde_json::json!({"editorDisplayPos":"Above"}))
        .unwrap();
    assert!(bottom_label(
        frame(&ctx, &project, &view, &opts, &mut assets).1
    ));
}

#[test]
#[ignore = "manual entity field rendering benchmark"]
fn benchmark_entity_field_frame() {
    use serde_json::json;
    let mut project = Project::new();
    let key = project.level_keys()[0];
    project.add_layer("Actors", "Entities", 16).unwrap();
    let uid = project.add_entity_def("Beacon", 16, 16).unwrap();
    project.add_entity(key, 0, uid, 16, 16).unwrap();
    let ctx = egui::Context::default();
    theme::configure(&ctx);
    let hidden = HashSet::new();
    let opts = options(&hidden, key);
    let view = Viewport {
        center: [128., 128.],
        zoom: 1.,
    };
    let mut assets = Assets::default();
    let mut template = project.layer(key, 0).unwrap()["entityInstances"][0].clone();
    for count in [1, 12, 48] {
        project.json["defs"]["entities"][0]["fieldDefs"] = (0..count)
            .map(|n| {
                json!({
                    "uid":n, "__type":"Int", "editorAlwaysShow":true,
                    "editorDisplayMode":match n % 4 {0=>"RadiusPx",1=>"ValueOnly",_=>"Hidden"},
                    "editorDisplayPos":(["Above","Center","Beneath"][n%3])
                })
            })
            .collect();
        template["fieldInstances"] = (0..count)
            .rev()
            .map(|n| json!({"defUid":n,"__value":n+1}))
            .collect();
        project.layer_mut(key, 0).unwrap()["entityInstances"] = (0..96)
            .map(|i| {
                let mut entity = template.clone();
                entity["iid"] = json!(format!("beacon-{i}"));
                entity["px"] = json!([16 * (i % 12), 16 * (i / 12)]);
                entity
            })
            .collect();
        let (_, warm) = frame(&ctx, &project, &view, &opts, &mut assets);
        let mut times = [Duration::ZERO; 5];
        for sample in &mut times {
            let start = Instant::now();
            let (_, output) = frame(&ctx, &project, &view, &opts, &mut assets);
            *sample = start.elapsed();
            assert_eq!(output.shapes.len(), warm.shapes.len());
        }
        times.sort_unstable();
        eprintln!(
            "{count} fields, {} shapes: median {:?}",
            warm.shapes.len(),
            times[2]
        );
    }
}

#[test]
fn canvas_displays_chinese_world_level_field_and_enum_labels() {
    let mut p = Project::new();
    p.enable_multiworlds().unwrap();
    let key = p.level_keys()[0];
    p.add_enum_definition("Weather", &["RAIN"]).unwrap();
    let uid = p
        .add_field_definition(None, "Climate", "LocalEnum.Weather", false)
        .unwrap();
    p.update_field_definition(
        uid,
        &serde_json::json!({"editorDisplayMode":"NameAndValue","editorShowInWorld":true}),
    )
    .unwrap();
    p.set_field_value(key, None, uid, serde_json::json!("RAIN"))
        .unwrap();
    p.json["worlds"][0]["levelEditor"]["displayName"] = "大世界".into();
    p.level_mut(key).unwrap()["levelEditor"]["displayName"] = "山谷".into();
    p.json["defs"]["levelFields"][0]["levelEditor"]["displayName"] = "气候".into();
    p.json["defs"]["enums"][0]["values"][0]["levelEditor"]["displayName"] = "下雨".into();
    let ctx = egui::Context::default();
    theme::configure(&ctx);
    let hidden = HashSet::new();
    let mut opts = options(&hidden, key);
    opts.world = true;
    opts.fields_table = true;
    let mut assets = Assets::default();
    let view = Viewport {
        center: [128., 50.],
        zoom: 1.,
    };
    let (_, output) = frame(&ctx, &p, &view, &opts, &mut assets);
    let labels: Vec<_> = output
        .shapes
        .iter()
        .filter_map(|s| match &s.shape {
            egui::Shape::Text(t) => Some(t.galley.text()),
            _ => None,
        })
        .collect();
    for expected in ["大世界", "山谷", "气候", "下雨"] {
        assert!(
            labels.iter().any(|v| v.contains(expected)),
            "{expected} missing in {labels:?}"
        );
    }
    assert!(
        !labels
            .iter()
            .any(|v| v.contains("RAIN") || v.contains("Climate"))
    );
}

#[test]
fn region_caption_uses_the_ui_icon_once_on_the_name_or_upper_value() {
    use serde_json::json;

    let mut project = Project::new();
    project.add_layer("Areas", "Entities", 16).unwrap();
    let uid = project.add_entity_def("Area", 96, 48).unwrap();
    let key = project.level_keys()[0];
    project.add_entity(key, 0, uid, 96, 96).unwrap();
    project.json["defs"]["tilesets"] =
        json!([{"uid":100,"embedAtlas":"LdtkIcons","tileGridSize":16}]);
    let def = &mut project.json["defs"]["entities"][0];
    def["levelEditor"]["displayName"] = json!("提示区域");
    def["uiTileRect"] = json!({"tilesetUid":100,"x":32,"y":16,"w":16,"h":16});
    def["fieldDefs"] = json!([
        {"uid":101,"__type":"Int","identifier":"Count","editorAlwaysShow":true,
         "editorDisplayMode":"ValueOnly","editorDisplayPos":"Above"},
        {"uid":102,"__type":"Int","identifier":"Index","editorAlwaysShow":true,
         "editorDisplayMode":"ValueOnly","editorDisplayPos":"Beneath"}
    ]);
    project.layer_mut(key, 0).unwrap()["entityInstances"][0]["fieldInstances"] =
        json!([{"defUid":101,"__value":12},{"defUid":102,"__value":34}]);
    let ctx = egui::Context::default();
    theme::configure(&ctx);
    let mut assets = Assets::default();
    let atlas = assets.embedded(&ctx).unwrap();
    let hidden = HashSet::new();
    let mut opts = options(&hidden, key);
    let view = Viewport {
        center: [128., 128.],
        zoom: 1.,
    };
    let icons = |out: &egui::FullOutput| {
        out.shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Mesh(m) if m.texture_id == atlas.id() => Some(m.calc_bounds()),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let check_icon = |out: &egui::FullOutput, scale: f32| {
        let icons = icons(out);
        assert_eq!(icons.len(), 1);
        let icon = icons[0];
        assert_eq!(icon.size(), egui::Vec2::splat(16. * scale));
        out.shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Rect(r)
                    if (r.rect.left() - icon.right() - 4. * scale).abs() <= 0.51
                        && (r.rect.center().y - icon.center().y).abs() <= 0.51 =>
                {
                    Some(r.rect)
                }
                _ => None,
            })
            .expect("area icon should sit outside the left edge of the title backing")
    };
    for (show, title) in [(true, "提示区域"), (false, "12")] {
        project.json["defs"]["entities"][0]["showName"] = json!(show);
        for scale in [1., 1.5] {
            opts.ui_scale = scale;
            let (_, out) = frame(&ctx, &project, &view, &opts, &mut assets);
            let text = out
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.text() == title => {
                        Some(Rect::from_min_size(t.pos, t.galley.size()))
                    }
                    _ => None,
                })
                .unwrap();
            let backing = check_icon(&out, scale);
            assert!(backing.contains_rect(text));
            assert!(backing.center().distance(text.center()) < 0.01);
        }
    }
    opts.fields_table = true;
    let (_, out) = frame(&ctx, &project, &view, &opts, &mut assets);
    check_icon(&out, opts.ui_scale);
    opts.fields_table = false;
    for patch in [
        json!({"renderMode":"Tile","tileRenderMode":"FitInside"}),
        json!({"renderMode":"Rectangle","uiTileRect":{"tilesetUid":100,"x":511,"y":0,"w":16,"h":16}}),
        json!({"uiTileRect":null}),
    ] {
        for (key, value) in patch.as_object().unwrap() {
            project.json["defs"]["entities"][0][key] = value.clone();
        }
        let (_, out) = frame(&ctx, &project, &view, &opts, &mut assets);
        assert!(icons(&out).is_empty());
        assert!(
            out.shapes
                .iter()
                .any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text()=="12"))
        );
    }
}

#[test]
fn overlapping_area_titles_share_a_row_without_covering_icons_or_other_titles() {
    use serde_json::json;
    let mut p = Project::new();
    p.add_layer("Areas", "Entities", 16).unwrap();
    let key = p.level_keys()[0];
    p.json["defs"]["tilesets"] = json!([{"uid":100,"embedAtlas":"LdtkIcons","tileGridSize":16}]);
    for (i, name) in ["Light", "Dust", "Water"].into_iter().enumerate() {
        let uid = p.add_entity_def(name, 32, 32).unwrap();
        p.add_entity(key, 0, uid, if i == 2 { 128 } else { 96 }, 96)
            .unwrap();
        let def = &mut p.json["defs"]["entities"][i];
        def["uiTileRect"] = json!({"tilesetUid":100,"x":32,"y":16,"w":16,"h":16});
        def["showName"] = json!(i != 1);
        if i == 1 {
            def["fieldDefs"] = json!([{"uid":101,"__type":"Int","identifier":"Count",
                "editorAlwaysShow":true,"editorDisplayMode":"ValueOnly","editorDisplayPos":"Above",
                "defaultOverride":{"params":[12]}}]);
        }
    }
    let ctx = egui::Context::default();
    theme::configure(&ctx);
    let mut assets = Assets::default();
    let atlas = assets.embedded(&ctx).unwrap();
    let hidden = HashSet::new();
    let mut opts = options(&hidden, key);
    let view = Viewport {
        center: [128., 128.],
        zoom: 1.,
    };
    for table in [false, true] {
        opts.fields_table = table;
        for scale in [1., 1.5] {
            opts.ui_scale = scale;
            let (_, out) = frame(&ctx, &p, &view, &opts, &mut assets);
            let mut titles: Vec<_> = out
                .shapes
                .iter()
                .filter_map(|s| {
                    let egui::Shape::Mesh(icon) = &s.shape else {
                        return None;
                    };
                    if icon.texture_id != atlas.id() {
                        return None;
                    }
                    let icon = icon.calc_bounds();
                    let label = out
                        .shapes
                        .iter()
                        .find_map(|s| match &s.shape {
                            egui::Shape::Rect(r)
                                if (r.rect.left() - icon.right() - 4. * scale).abs() <= 0.51
                                    && (r.rect.center().y - icon.center().y).abs() <= 0.51 =>
                            {
                                Some(r.rect)
                            }
                            _ => None,
                        })
                        .expect("title stays next to its icon");
                    Some(icon.union(label))
                })
                .collect();
            titles.sort_by(|a, b| a.left().total_cmp(&b.left()));
            assert_eq!(titles.len(), 3);
            for pair in titles.windows(2) {
                assert!(pair[0].right() < pair[1].left(), "{titles:?}");
                assert!(pair[0].y_range().intersects(pair[1].y_range()));
            }
        }
    }
}

#[test]
fn zoomed_out_area_titles_respect_other_layers_visibility() {
    use serde_json::json;
    let mut p = Project::new();
    let key = p.level_keys()[0];
    p.json["defs"]["tilesets"] = json!([{"uid":100,"embedAtlas":"LdtkIcons","tileGridSize":16}]);
    for (i, name) in ["Upper", "Lower"].into_iter().enumerate() {
        p.add_layer(&format!("Layer{i}"), "Entities", 16).unwrap();
        let uid = p.add_entity_def(name, 32, 32).unwrap();
        p.add_entity(key, 0, uid, 96, 96 + 32 * i as i32).unwrap();
        let def = &mut p.json["defs"]["entities"][i];
        def["showName"] = json!(true);
        def["uiTileRect"] = json!({"tilesetUid":100,"x":32,"y":16,"w":16,"h":16});
    }
    let ctx = egui::Context::default();
    theme::configure(&ctx);
    let mut assets = Assets::default();
    let hidden = HashSet::new();
    let opts = options(&hidden, key);
    let mut render = |p: &Project, zoom| {
        let view = Viewport {
            center: [128., 128.],
            zoom,
        };
        let (_, out) = frame(&ctx, p, &view, &opts, &mut assets);
        out.shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Text(t)
                    if t.galley.text() == "Lower" || t.galley.text() == "Upper" =>
                {
                    Some((
                        t.galley.text().to_owned(),
                        Rect::from_min_size(t.pos, t.galley.size()),
                    ))
                }
                _ => None,
            })
            .collect::<std::collections::HashMap<_, _>>()
    };
    let apart = render(&p, 2.);
    assert!((apart["Upper"].center().x - apart["Lower"].center().x).abs() < 1.);
    let near = render(&p, 0.5);
    assert!(!near["Upper"].intersects(near["Lower"]));
    p.json["defs"]["layers"][1]["inactiveOpacity"] = json!(0.);
    let transparent = render(&p, 0.5);
    assert!(!transparent.contains_key("Upper"));
    p.layer_mut(key, 1).unwrap()["visible"] = json!(false);
    assert_eq!(transparent["Lower"], render(&p, 0.5)["Lower"]);
    assert_ne!(transparent["Lower"].left(), near["Lower"].left());
}

#[test]
fn canvas_caption_keeps_its_size_and_backing_at_screen_edges() {
    let clip = Rect::from_min_size(Pos2::ZERO, egui::vec2(300., 200.));
    for dpi in [1., 2.] {
        let ctx = egui::Context::default();
        ctx.set_pixels_per_point(dpi);
        let color = Color32::from_rgb(12, 40, 70);
        let output = ctx.run(
            egui::RawInput {
                screen_rect: Some(clip),
                ..Default::default()
            },
            |ctx| {
                let painter = ctx.layer_painter(egui::LayerId::background());
                hover_label(&painter, clip.min, "Ground · #1", color, 1.);
            },
        );
        let label = output
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == "Ground · #1" => {
                    Some(Rect::from_min_size(t.pos, t.galley.size()))
                }
                _ => None,
            })
            .expect("hover text");
        assert!(label.height() >= 16.);
        assert!(output.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Rect(r)
            if r.fill == label_backing(color) && r.rect.contains_rect(label) && clip.contains_rect(r.rect))));
    }
}

#[test]
fn source_level_annotation_position_uses_the_world_origin_at_fractional_zoom() {
    let mut project = Project::new();
    let key = project.level_keys()[0];
    project.resize_level(key, 159, 127, 0, 0).unwrap();
    let level = project.level_mut(key).unwrap();
    level["worldX"] = 160.into();
    level["worldY"] = (-48).into();
    let uid = project
        .add_field_definition(None, "Caption", "String", false)
        .unwrap();
    project
        .update_field_definition(uid, &serde_json::json!({"editorDisplayMode":"ValueOnly"}))
        .unwrap();
    project
        .set_field_value(key, None, uid, serde_json::json!("A caption below"))
        .unwrap();
    let view = Viewport {
        center: [79.5, 63.5],
        zoom: 900. / 207.,
    };
    let hidden = HashSet::new();
    let mut opts = options(&hidden, key);
    opts.grid = false;
    let ctx = egui::Context::default();
    let mut assets = Assets::default();
    let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(1140., 900.));
    let out = ctx.run(
        egui::RawInput {
            screen_rect: Some(rect),
            ..Default::default()
        },
        |ctx| {
            draw(
                &ctx.layer_painter(egui::LayerId::background()),
                rect,
                &project,
                &view,
                &opts,
                None,
                &mut assets,
            );
        },
    );
    let title = out
        .shapes
        .iter()
        .find_map(|s| match &s.shape {
            egui::Shape::Text(text)
                if text.galley.text()
                    == project.level(key).unwrap()["identifier"].as_str().unwrap() =>
            {
                Some(text)
            }
            _ => None,
        })
        .expect("level title");
    let bounds = Rect::from_min_size(title.pos, title.galley.size());
    assert!(bounds.height() >= 16. && (bounds.center().x - rect.center().x).abs() < view.zoom);
    // The label is still anchored 12 world pixels above the level. Its
    // expanded height pushes the field up without moving the Level itself.
    let edge = rect.center().y - (63.5 + 12.) * view.zoom;
    assert!((bounds.bottom() + 2. - edge).abs() < view.zoom);
    assert!(
        out.shapes
            .iter()
            .any(|s| matches!(&s.shape, egui::Shape::Mesh(mesh)
        if mesh.texture_id != egui::TextureId::default()
        && (mesh.calc_bounds().center().x - rect.center().x).abs() < 10.
        && (8. ..11.).contains(&(bounds.top() - mesh.calc_bounds().bottom()))))
    );
}

#[test]
fn source_world_fields_use_truncated_world_positions_in_each_layout() {
    let mut project = Project::new();
    let key = project.level_keys()[0];
    project.resize_level(key, 159, 127, 0, 0).unwrap();
    let uid = project
        .add_field_definition(None, "Caption", "String", false)
        .unwrap();
    project
        .update_field_definition(uid, &serde_json::json!({"editorDisplayMode":"ValueOnly"}))
        .unwrap();
    project
        .set_field_value(key, None, uid, serde_json::json!("A caption below"))
        .unwrap();
    let level = project.level_mut(key).unwrap();
    level["worldX"] = 160.into();
    level["worldY"] = (-48).into();
    let hidden = HashSet::new();
    let mut opts = options(&hidden, key);
    opts.world = true;
    opts.grid = false;
    let ctx = egui::Context::default();
    let mut assets = Assets::default();
    let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(1140., 900.));
    // Original WorldRender's visible field container positions at these camera poses.
    for (layout, center, zoom, scale, field_origin) in [
        ("Free", [239.5, 15.5], 0.95, 1., egui::pos2(522.5, 496.75)),
        (
            "LinearHorizontal",
            [80.301_76, 63.5],
            1.247_264_7,
            1.,
            egui::pos2(522.385_1, 569.315_1),
        ),
        (
            "LinearHorizontal",
            [80.301_76, 63.5],
            1.247_264_7,
            0.5,
            egui::pos2(546.083_1, 569.315_1),
        ),
        (
            "LinearVertical",
            [80.052_08, 63.5],
            1.811_320_8,
            1.,
            egui::pos2(770.962_3, 443.679_3),
        ),
    ] {
        project.json["worldLayout"] = layout.into();
        project
            .update_field_definition(uid, &serde_json::json!({"editorDisplayScale":scale}))
            .unwrap();
        let view = Viewport { center, zoom };
        let out = ctx.run(
            egui::RawInput {
                screen_rect: Some(rect),
                ..Default::default()
            },
            |ctx| {
                draw(
                    &ctx.layer_painter(egui::LayerId::background()),
                    rect,
                    &project,
                    &view,
                    &opts,
                    None,
                    &mut assets,
                );
            },
        );
        let (field_index, glyph) = out
            .shapes
            .iter()
            .enumerate()
            .find_map(|(index, shape)| {
                let egui::Shape::Mesh(mesh) = &shape.shape else {
                    return None;
                };
                let glyph_vertices = 15 * 4; // Visible glyphs, including quotes.
                (mesh.texture_id != egui::TextureId::default()
                    && matches!(mesh.vertices.len(), 60 | 540)
                    && mesh.calc_bounds().min.distance(field_origin) < 10.)
                    .then(|| {
                        (
                            index,
                            mesh.vertices[mesh.vertices.len() - glyph_vertices].pos,
                        )
                    })
            })
            .expect(layout);
        assert!(
            glyph.distance(field_origin + egui::vec2(0., 2. * scale)) < 0.01,
            "{layout} at {scale}×: {glyph:?}"
        );
        let highlight = out.shapes.iter().position(|shape| {
            matches!(&shape.shape, egui::Shape::Rect(rect) if rect.stroke.color == theme::ACCENT)
        }).unwrap();
        assert!(
            highlight > field_index,
            "{layout}: selected outline must cover the fields"
        );
    }
}

#[test]
fn preview_154_guide_grid_uses_custom_color_and_opacity_only_when_color_is_set() {
    assert_eq!(
        guide_grid_color(&serde_json::json!({"guideOpacity":0.8}), Color32::WHITE),
        Color32::WHITE.gamma_multiply(0.33)
    );
    assert_eq!(
        guide_grid_color(&serde_json::json!({}), Color32::BLACK),
        Color32::BLACK.gamma_multiply(0.33)
    );
    assert_eq!(
        guide_grid_color(
            &serde_json::json!({"guideColor":"#FF0000","guideOpacity":0.5}),
            Color32::BLACK
        ),
        Color32::from_rgb(255, 0, 0).gamma_multiply(0.5)
    );
    assert_eq!(
        guide_grid_color(&serde_json::json!({"guideColor":"#FF0000"}), Color32::WHITE),
        Color32::from_rgb(255, 0, 0).gamma_multiply(0.33)
    );
}

#[test]
fn preview_154_custom_guide_color_reaches_actual_canvas_shapes() {
    let mut project = Project::new();
    let layer = project.add_layer("Grid", "IntGrid", 16).unwrap();
    project.update_layer_properties(layer, &serde_json::json!({"guideGridWid":32,"guideGridHei":32,"guideColor":"#FF0000","guideOpacity":0.5})).unwrap();
    let key = project.level_keys()[0];
    let hidden = HashSet::new();
    let options = options(&hidden, key);
    let ctx = egui::Context::default();
    let mut view = Viewport::default();
    view.fit(bounds(&project, key, false), [1000., 700.], 1.0);
    let (_, out) = frame(&ctx, &project, &view, &options, &mut Assets::default());
    let expected = Color32::from_rgb(255, 0, 0).gamma_multiply(0.5);
    assert!(out.shapes.iter().any(|shape| matches!(&shape.shape, egui::Shape::LineSegment { stroke, .. } if stroke.color == expected)), "custom guide grid lines must reach the canvas output");
}

#[test]
fn preview_154_filepath_field_renders_external_image_as_entity_tile() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("decal.png");
    image::save_buffer(&path, &[255; 8 * 4 * 4], 8, 4, image::ColorType::Rgba8).unwrap();
    let mut project = Project::new();
    project.path = Some(temp.path().join("fixture.ldtk"));
    project.add_layer("Actors", "Entities", 16).unwrap();
    let def = project.add_entity_def("Actor", 16, 16).unwrap();
    project
        .update_entity_definition(def, &serde_json::json!({"color": "#DF6247"}))
        .unwrap();
    let field = project
        .add_field_definition(Some(def), "Image", "FilePath", false)
        .unwrap();
    project
        .update_field_definition(
            field,
            &serde_json::json!({"editorDisplayMode":"EntityTile"}),
        )
        .unwrap();
    let key = project.level_keys()[0];
    project.add_entity(key, 0, def, 32, 32).unwrap();
    let iid = project.layer(key, 0).unwrap()["entityInstances"][0]["iid"]
        .as_str()
        .unwrap()
        .to_owned();
    project
        .set_field_editor_value(key, Some(&iid), field, serde_json::json!("decal.png"))
        .unwrap();
    let ctx = egui::Context::default();
    let mut assets = Assets::default();
    let hidden = HashSet::new();
    let opts = options(&hidden, key);
    let view = Viewport {
        center: [32., 32.],
        zoom: 4.,
    };
    let started = Instant::now();
    loop {
        let (_, out) = frame(&ctx, &project, &view, &opts, &mut assets);
        if let Some(texture) = assets.texture(&ctx, &path) {
            let decal = out
                .shapes
                .iter()
                .position(|shape| {
                    matches!(&shape.shape, egui::Shape::Mesh(mesh)
                        if mesh.texture_id == texture.id() && !mesh.vertices.is_empty())
                })
                .expect("FilePath image has a decal mesh");
            let pivot_rect = Rect::from_min_size(Pos2::new(500., 350.), egui::Vec2::splat(4.));
            let pivot = out
                .shapes
                .iter()
                .position(|shape| {
                    matches!(&shape.shape, egui::Shape::Rect(rect)
                        if rect.rect == pivot_rect && rect.fill == theme::color("#DF6247"))
                })
                .expect("entity has a one-pixel pivot marker");
            assert!(
                pivot < decal,
                "opaque decal pixels must cover the pivot marker"
            );
            break;
        }
        assert!(
            started.elapsed() < Duration::from_secs(3),
            "{:?}",
            assets.errors
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn preview_154_world_multiselection_hides_current_level_highlight() {
    let project = Project::new();
    let key = project.level_keys()[0];
    let ctx = egui::Context::default();
    let mut assets = Assets::default();
    let hidden = HashSet::new();
    let mut opts = options(&hidden, key);
    opts.world = true;
    opts.details = false;
    let view = Viewport {
        center: [128., 128.],
        zoom: 1.,
    };
    let has_highlight = |output: &egui::FullOutput| {
        output.shapes.iter().any(|shape| matches!(&shape.shape, egui::Shape::Rect(rect) if rect.stroke.color == theme::ACCENT))
    };
    let (_, single) = frame(&ctx, &project, &view, &opts, &mut assets);
    assert!(has_highlight(&single));
    opts.world_multi_selection = true;
    let (_, multiple) = frame(&ctx, &project, &view, &opts, &mut assets);
    assert!(!has_highlight(&multiple));
}

#[test]
fn animated_layer_draw_uses_visible_anchors_override_atlas_and_preserves_flips() {
    use serde_json::json;
    let mut project = Project::new();
    let key = project.level_keys()[0];
    project.add_layer("Water", "Tiles", 16).unwrap();
    let uid = project
        .add_tileset(std::path::Path::new("water.png"), 16, 64, 16)
        .unwrap();
    project.json["levelEditor"] = json!({"version":1,"tileAnimations":[
        {"tilesetUid":uid,"baseTileId":0,"startMode":"Directional","direction":"Down","cellsPerCycle":4,
         "frames":[{"tileId":1,"durationMs":100},{"tileId":2,"durationMs":100},{"tileId":3,"durationMs":600}]},
        {"tilesetUid":uid,"baseTileId":1,"startMode":"Sync","frames":[{"tileId":3,"durationMs":10}]}]});
    let layer = project.layer_mut(key, 0).unwrap();
    layer["overrideTilesetUid"] = json!(uid);
    layer["gridTiles"] = json!([{"px":[0,0],"src":[0,0],"f":1,"t":0,"a":0.5}]);
    layer["autoLayerTiles"] = json!([{"px":[16,17],"src":[0,0],"f":0,"t":0}]);
    let hidden = HashSet::new();
    let mut options = options(&hidden, key);
    options.details = false;
    let ctx = egui::Context::default();
    let mut assets = Assets::default();
    let path = asset_path(&project, "water.png");
    assets
        .store_file_image(&ctx, &path, image::RgbaImage::new(64, 16))
        .unwrap();
    let texture = assets.texture(&ctx, &path).unwrap().id();
    let tile_quads = |output: egui::FullOutput| -> Vec<_> {
        output
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Mesh(mesh) if mesh.texture_id == texture => {
                    Some(mesh.vertices.as_chunks::<4>().0)
                }
                _ => None,
            })
            .flatten()
            .copied()
            .collect()
    };
    let view = Viewport {
        center: [32., 32.],
        zoom: 2.,
    };
    let (_, still) = frame(&ctx, &project, &view, &options, &mut assets);
    let still = tile_quads(still);
    assert_eq!(still.len(), 2);
    assert_eq!((still[0][0].uv.x, still[1][0].uv.x), (0., 0.25));
    let cache = animation::AnimationCache::new(&project);
    options.tile_animation = Some((&cache, 200.));
    // Play at 200ms: auto tile in row 1 starts frame 1, manual tile in row 0 starts frame 3.
    let (_, playing) = frame(&ctx, &project, &view, &options, &mut assets);
    let playing = tile_quads(playing);
    assert_eq!((playing[0][0].uv.x, playing[1][0].uv.x), (0.25, 1.));
    for (a, b) in still.iter().flatten().zip(playing.iter().flatten()) {
        assert_eq!((a.pos, a.color), (b.pos, b.color));
    }
    let delay =
        |output: &egui::FullOutput| output.viewport_output[&egui::ViewportId::ROOT].repaint_delay;
    let (_, visible) = frame(&ctx, &project, &view, &options, &mut assets);
    assert_eq!(delay(&visible), Duration::from_millis(100));

    // Manually painted tile is now transparent. A culled auto tile, or a disabled auto
    // layer, must not keep the canvas repainting. World mode uses static thumbnails.
    project.layer_mut(key, 0).unwrap()["gridTiles"][0]["a"] = json!(0);
    options.render_auto = false;
    let (_, no_auto) = frame(&ctx, &project, &view, &options, &mut assets);
    assert_eq!(delay(&no_auto), Duration::MAX);
    options.render_auto = true;
    let (_, offscreen) = frame(
        &ctx,
        &project,
        &Viewport {
            center: [9000., 32.],
            zoom: 2.,
        },
        &options,
        &mut assets,
    );
    assert_eq!(delay(&offscreen), Duration::MAX);
    options.world = true;
    let (_, world) = frame(&ctx, &project, &view, &options, &mut assets);
    assert_eq!(delay(&world), Duration::MAX);
    options.world = false;
    project.layer_mut(key, 0).unwrap()["visible"] = json!(false);
    let (_, hidden) = frame(&ctx, &project, &view, &options, &mut assets);
    assert_eq!(delay(&hidden), Duration::MAX);
}
