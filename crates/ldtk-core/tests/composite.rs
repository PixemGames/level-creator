use image::{Rgba, RgbaImage};
use ldtk_core::{
    Project,
    exports::{PngExportMode, PngExportOptions, image_source_exists, load_image_rgba},
};
use serde_json::{Value, json};
use std::{fs, path::Path};

fn manifest(dir: &Path, recipe: &Value) {
    fs::write(dir.join("atlas.json"), recipe.to_string()).unwrap();
}

fn fixture(dir: &Path) -> Value {
    RgbaImage::from_fn(6, 4, |x, y| Rgba([x as u8, y as u8, 77, 150]))
        .save(dir.join("shared.png"))
        .unwrap();
    RgbaImage::from_pixel(2, 2, Rgba([255, 19, 2, 0]))
        .save(dir.join("part.png"))
        .unwrap();
    let recipe = json!({
        "version":1,"tileSize":2,"columns":4,"rows":2,
        "sources":{
            "shared.png":{"columns":3,"rows":2,"runs":[[1,2,5]]},
            "part.png":{"columns":1,"rows":1,"runs":[[0,0,1]]}
        },
        "atlases":{"Sheet.png":["shared.png","part.png"],"Other.png":["shared.png"]}
    });
    manifest(dir, &recipe);
    recipe
}

#[test]
fn independent_row_wrap_and_tiled_export_preserve_every_channel() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fixture(root);
    let path = root.join("Sheet.png");
    assert!(image_source_exists(&path));
    assert!(!image_source_exists(&root.join("unknown.png")));
    let pixels = load_image_rgba(&path).unwrap();
    assert_eq!(pixels.dimensions(), (8, 4));
    for (x, y, pixel) in pixels.enumerate_pixels() {
        let expected = match x / 2 + (y / 2) * 4 {
            0 => [255, 19, 2, 0],
            1 | 7 => [0; 4],
            i => [
                (((i - 1) % 3) * 2 + x % 2) as u8,
                (((i - 1) / 3) * 2 + y % 2) as u8,
                77,
                150,
            ],
        };
        assert_eq!(pixel.0, expected, "{x},{y}");
    }
    let mut p = Project::new();
    p.path = Some(root.join("map.ldtk"));
    p.add_tileset(&path, 2, 8, 4).unwrap();
    let target = root.join("export");
    p.export_tiled(&target).unwrap();
    assert_eq!(
        load_image_rgba(&target.join("Sheet.atlas.png")).unwrap(),
        pixels
    );
    assert!(!path.exists());
    // An ordinary file always takes precedence, even next to an invalid recipe.
    manifest(root, &json!({}));
    RgbaImage::new(1, 1).save(&path).unwrap();
    assert_eq!(load_image_rgba(&path).unwrap().dimensions(), (1, 1));
}

#[test]
fn png_export_cannot_overwrite_a_source_or_shadow_the_logical_tileset() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fixture(root);
    let mut p = Project::new();
    p.path = Some(root.join("map.ldtk"));
    let sheet = root.join("Sheet.png");
    p.add_tileset(&sheet, 2, 8, 4).unwrap();
    let pixels = load_image_rgba(&sheet).unwrap();
    for name in ["shared", "part", "Sheet"] {
        let options = PngExportOptions {
            mode: PngExportMode::OneImagePerLevel,
            include_background: false,
            file_pattern: Some(name.into()),
        };
        let error = p.export_png_with_options(root, &options).unwrap_err();
        assert!(
            error.to_string().contains("export would overwrite"),
            "{error}"
        );
    }
    assert!(!sheet.exists());
    assert_eq!(load_image_rgba(&sheet).unwrap(), pixels);
}

#[test]
fn invalid_manifest_cannot_expose_sources_to_export_cleanup() {
    let dir = tempfile::tempdir().unwrap();
    let map = dir.path().join("map.ldtk");
    let images = dir.path().join("map/png");
    fs::create_dir_all(&images).unwrap();
    let mut recipe = fixture(&images);
    let mut p = Project::new();
    p.path = Some(map.clone());
    p.add_tileset(&images.join("Sheet.png"), 2, 8, 4).unwrap();
    p.json["imageExportMode"] = json!("OneImagePerLevel");
    let before = fs::read(images.join("shared.png")).unwrap();
    assert!(p.save_with_exports(&map).unwrap().export_errors.is_empty());
    assert_eq!(fs::read(images.join("shared.png")).unwrap(), before);

    // Tiled must report invalid dimensions, while cleanup only needs the file declarations.
    p.json["exportTiled"] = json!(true);
    recipe["sources"]["part.png"]["rows"] = json!(0);
    manifest(&images, &recipe);
    let report = p.save_with_exports(&map).unwrap();
    assert!(fs::read(images.join("shared.png")).is_ok_and(|bytes| bytes == before));
    assert!(images.join("part.png").exists());
    assert!(!report.export_errors.is_empty());

    // An export at the missing logical path would hide the recipe after it is fixed.
    p.json["pngFilePattern"] = json!("Sheet");
    assert!(p.export_png(&images).is_err());
    assert!(!images.join("Sheet.png").exists());

    // A truncated manifest no longer provides even the file names.
    fs::write(images.join("atlas.json"), b"{").unwrap();
    let report = p.save_with_exports(&map).unwrap();
    assert!(!report.export_errors.is_empty());
    assert!(!images.join("Sheet.png").exists());
    assert!(images.join("shared.png").exists() && images.join("part.png").exists());
    p.json["pngFilePattern"] = json!("shared");
    assert!(p.export_png(&images).is_err());
    assert_eq!(fs::read(images.join("shared.png")).unwrap(), before);
}

#[test]
fn cleanup_protects_the_whole_recipe_even_when_a_flattened_png_is_active() {
    let dir = tempfile::tempdir().unwrap();
    let map = dir.path().join("map.ldtk");
    let images = dir.path().join("map/png");
    fs::create_dir_all(&images).unwrap();
    fixture(&images);
    let sheet = images.join("Other.png");
    RgbaImage::new(8, 4).save(&sheet).unwrap();
    fs::write(images.join("stale.png"), b"old").unwrap();
    let mut p = Project::new();
    p.path = Some(map.clone());
    p.add_tileset(&sheet, 2, 8, 4).unwrap();
    assert!(p.save_with_exports(&map).unwrap().export_errors.is_empty());
    assert!(images.join("shared.png").exists());
    assert!(images.join("part.png").exists()); // Used only by the other logical image.
    assert!(!images.join("stale.png").exists());

    fs::remove_file(images.join("part.png")).unwrap();
    p.json["imageExportMode"] = json!("OneImagePerLevel");
    for name in ["part", "Sheet"] {
        p.json["pngFilePattern"] = json!(name);
        assert!(p.export_png(&images).is_err());
        assert!(!images.join(format!("{name}.png")).exists());
    }
}

#[test]
fn missing_manifest_defers_only_sibling_png_cleanup_until_it_returns() {
    let dir = tempfile::tempdir().unwrap();
    let map = dir.path().join("map.ldtk");
    let output = dir.path().join("map/png");
    let images = output.join("art");
    fs::create_dir_all(&images).unwrap();
    let recipe = fixture(&images);
    let mut p = Project::new();
    p.path = Some(map.clone());
    p.add_tileset(&images.join("Sheet.png"), 2, 8, 4).unwrap();
    fs::rename(images.join("atlas.json"), images.join("atlas.tmp")).unwrap();
    fs::write(images.join("sibling.png"), b"old").unwrap();
    fs::write(output.join("stale.png"), b"old").unwrap();
    assert!(p.save_with_exports(&map).unwrap().export_errors.is_empty());
    assert!(images.join("shared.png").exists() && images.join("sibling.png").exists());
    assert!(!output.join("stale.png").exists());

    let before = fs::read(images.join("shared.png")).unwrap();
    p.json["imageExportMode"] = json!("OneImagePerLevel");
    p.json["pngFilePattern"] = json!("shared");
    assert!(p.export_png(&images).is_err());
    assert_eq!(fs::read(images.join("shared.png")).unwrap(), before);

    manifest(&images, &recipe);
    assert!(p.save_with_exports(&map).unwrap().export_errors.is_empty());
    assert!(images.join("shared.png").exists() && !images.join("sibling.png").exists());
}

#[test]
fn unrelated_json_next_to_a_missing_png_does_not_block_other_exports() {
    let dir = tempfile::tempdir().unwrap();
    let map = dir.path().join("map.ldtk");
    let art = dir.path().join("art");
    fs::create_dir_all(&art).unwrap();
    manifest(&art, &json!({"frames":{}}));
    let mut p = Project::new();
    p.path = Some(map.clone());
    p.add_tileset(&art.join("Missing.png"), 2, 8, 4).unwrap();
    p.json["imageExportMode"] = json!("OneImagePerLevel");
    assert!(p.save_with_exports(&map).unwrap().export_errors.is_empty());
    let png = dir.path().join("map/png/Level_0.png");
    let before = fs::read(&png).unwrap();
    p.json["defaultLevelBgColor"] = json!("#224466");
    assert!(p.save_with_exports(&map).unwrap().export_errors.is_empty());
    assert_ne!(before, fs::read(&png).unwrap());
    p.export_tiled(dir.path().join("tiled")).unwrap();
}

#[test]
fn staged_save_rechecks_the_selected_logical_sheet_before_publishing() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fixture(root);
    let path = root.join("map.ldtk");
    let sheet = root.join("Sheet.png");
    let mut p = Project::new();
    p.path = Some(path.clone());
    p.add_tileset(&sheet, 2, 8, 4).unwrap();
    p.save(&path).unwrap();
    let original = fs::read(&path).unwrap();
    let mut destination = ldtk_core::FilesystemSnapshot::for_save_destination(&path).unwrap();
    destination.guard_save_inputs(&p.filesystem_snapshot().unwrap(), [sheet.clone()]);
    p.json["defaultLevelBgColor"] = json!("#123456");
    let mut replaced = false;
    let result =
        p.save_with_snapshot_and_progress(&path, Some(&destination), |stage, done, _, _| {
            if stage == ldtk_core::SaveStage::WriteProject && done == 0 {
                RgbaImage::from_pixel(2, 2, Rgba([1, 2, 3, 255]))
                    .save(root.join("part.png"))
                    .unwrap();
                replaced = true;
            }
        });
    assert!(replaced);
    assert!(result.unwrap_err().to_string().contains("Sheet.png"));
    assert_eq!(fs::read(&path).unwrap(), original);
    destination.guard_save_inputs(&p.filesystem_snapshot().unwrap(), [sheet]);
    p.save_with_snapshot_and_progress(&path, Some(&destination), |_, _, _, _| {})
        .unwrap();
    assert_eq!(
        Project::load(&path).unwrap().json["defaultLevelBgColor"],
        "#123456"
    );
}

#[test]
fn snapshot_only_invalidates_the_logical_images_using_a_changed_source() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let mut recipe = fixture(root);
    let mut p = Project::new();
    p.path = Some(root.join("map.ldtk"));
    let sheet = root.join("Sheet.png");
    let other = root.join("Other.png");
    for file in [&sheet, &other] {
        p.add_tileset(file, 2, 8, 4).unwrap();
    }
    let mut snapshot = p.filesystem_snapshot().unwrap();
    assert!(snapshot.changed_files().unwrap().is_empty());
    fs::remove_file(root.join("part.png")).unwrap();
    assert_eq!(
        snapshot.changed_resource_files(),
        std::slice::from_ref(&sheet)
    );
    assert!(load_image_rgba(&sheet).is_err());
    snapshot.refresh_resource_file(&sheet).unwrap();
    fixture(root);
    assert_eq!(
        snapshot.changed_resource_files(),
        std::slice::from_ref(&sheet)
    );
    snapshot.refresh_resource_file(&sheet).unwrap();
    recipe["atlases"]["Sheet.png"] = json!(["shared.png"]);
    manifest(root, &recipe);
    assert_eq!(
        snapshot.changed_resource_files(),
        std::slice::from_ref(&sheet)
    );
    snapshot.refresh_resource_file(&sheet).unwrap();
    RgbaImage::new(6, 4).save(root.join("shared.png")).unwrap();
    assert_eq!(snapshot.changed_resource_files(), [other, sheet]);
}

#[test]
fn shared_source_watches_are_scoped_to_each_path_and_scan() {
    let dir = tempfile::tempdir().unwrap();
    let mut p = Project::new();
    p.path = Some(dir.path().join("map.ldtk"));
    for name in ["a", "b"] {
        let folder = dir.path().join(name);
        fs::create_dir(&folder).unwrap();
        fixture(&folder);
        for file in ["Other.png", "Sheet.png"] {
            p.add_tileset(&folder.join(file), 2, 8, 4).unwrap();
        }
    }
    let mut snapshot = p.filesystem_snapshot().unwrap();
    let folder = dir.path().join("b");
    let source = folder.join("shared.png");
    let bytes = fs::read(&source).unwrap();
    let expected = [folder.join("Other.png"), folder.join("Sheet.png")];
    for missing in [true, false] {
        if missing {
            fs::remove_file(&source).unwrap();
        } else {
            fs::write(&source, &bytes).unwrap();
        }
        assert_eq!(snapshot.changed_resource_files(), expected);
        assert_eq!(snapshot.changed_files().unwrap(), expected);
        p.refresh_resource_watches(&mut snapshot, &expected.iter().cloned().collect());
        assert!(snapshot.changed_resource_files().is_empty());
    }
}

#[test]
fn invalid_sources_and_runs_cannot_produce_partial_images() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let recipe = fixture(root);
    let sheet = root.join("Sheet.png");
    for (pointer, invalid) in [
        ("/version", json!(2)),
        ("/tileSize", json!(0)),
        ("/columns", json!(u32::MAX)),
        ("/sources/shared.png/rows", json!(3)),
        ("/sources/shared.png/runs", json!([])),
        ("/sources/shared.png/runs", json!([[0, 0, 1]])),
        ("/sources/shared.png/runs", json!([[0, 7, 2]])),
        ("/sources/shared.png/runs", json!([[0, 2, 0]])),
        ("/sources/shared.png/runs", json!([[u32::MAX, 0, 1]])),
        ("/atlases/Sheet.png", json!(["shared.png", "shared.png"])),
    ] {
        let mut broken = recipe.clone();
        *broken.pointer_mut(pointer).unwrap() = invalid;
        manifest(root, &broken);
        assert!(load_image_rgba(&sheet).is_err(), "{broken}");
    }
    for name in ["../other.png", r"..\other.png", "/other.png", "other.jpg"] {
        let mut broken = recipe.clone();
        broken["sources"][name] = recipe["sources"]["part.png"].clone();
        broken["atlases"]["Sheet.png"] = json!([name]);
        manifest(root, &broken);
        assert!(!image_source_exists(&sheet), "{name}");
    }
    #[cfg(unix)]
    {
        manifest(root, &recipe);
        let file = root.join("part.png");
        let other = root.join("other.png");
        fs::rename(&file, &other).unwrap();
        std::os::unix::fs::symlink(other, file).unwrap();
        assert!(load_image_rgba(&sheet).is_err());
    }
}
