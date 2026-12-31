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
