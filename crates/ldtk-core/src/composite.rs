//! A missing PNG may be a virtual tileset declared in its directory's atlas.json.
//! Resolve and decode only the sources of the requested image. Never recurse into a recipe.
use crate::{Error, Result};
use image::{
    DynamicImage, GenericImage, GenericImageView, ImageDecoder, Limits, RgbaImage,
    codecs::png::PngDecoder,
};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    io::{self, Cursor, Read},
    path::{Path, PathBuf},
};

const MAX_MANIFEST: u64 = 1 << 20;
const MAX_PNG: u64 = 8 << 20;
const MAX_SIDE: u32 = 4096;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Manifest {
    version: u32,
    tile_size: u32,
    columns: u32,
    rows: u32,
    sources: BTreeMap<String, Source>,
    atlases: BTreeMap<String, Vec<String>>,
}

#[derive(Deserialize, Hash)]
struct Source {
    columns: u32,
    rows: u32,
    // Row-major tile indexes in two independent grids: source, destination, length.
    runs: Vec<[u32; 3]>,
}

#[derive(Hash)]
pub(crate) struct Composite {
    tile: u32,
    columns: u32,
    rows: u32,
    layers: Vec<(PathBuf, Source)>,
}

// One watch scan only. Missing or unreadable inputs are retried on the next scan.
pub(crate) type SourceFingerprints = BTreeMap<PathBuf, Option<u64>>;

fn regular_bytes(path: &Path, limit: u64) -> Result<Vec<u8>> {
    let io_error = |source| Error::Io {
        path: path.to_path_buf(),
        source,
    };
    let metadata = path.symlink_metadata().map_err(io_error)?;
    if !metadata.is_file() || metadata.len() > limit {
        return Err(Error::Invalid(format!(
            "{}: expected a regular file of at most {limit} bytes",
            path.display()
        )));
    }
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    fs::File::open(path)
        .map_err(io_error)?
        .take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(io_error)?;
    if bytes.len() as u64 != metadata.len() {
        return Err(Error::Invalid(format!(
            "{}: changed while reading",
            path.display()
        )));
    }
    Ok(bytes)
}

fn dimensions(tile: u32, cols: u32, rows: u32, path: &Path) -> Result<()> {
    if tile == 0 || cols == 0 || rows == 0 || cols.max(rows) > MAX_SIDE / tile {
        return Err(Error::Invalid(format!(
            "{}: invalid atlas dimensions",
            path.display()
        )));
    }
    Ok(())
}

fn local_png(name: &str) -> bool {
    !name.contains(['/', '\\', ':', '\0']) && name.ends_with(".png")
}

fn read_manifest(path: &Path) -> Result<Option<Manifest>> {
    let bytes = match regular_bytes(path, MAX_MANIFEST) {
        Err(Error::Io { source, .. }) if source.kind() == io::ErrorKind::NotFound => {
            return Ok(None);
        }
        result => result?,
    };
    match serde_json::from_slice(&bytes) {
        Ok(manifest) => Ok(Some(manifest)),
        // Other applications also use atlas.json. An unrelated JSON document
        // must not turn a missing ordinary PNG into an invalid composite.
        Err(_)
            if serde_json::from_slice::<serde_json::Value>(&bytes)
                .is_ok_and(|v| v.get("sources").is_none() && v.get("atlases").is_none()) =>
        {
            Ok(None)
        }
        Err(source) => Err(Error::Json {
            path: path.into(),
            source,
        }),
    }
}

// Export cleanup must retain all inputs, even when a flattened PNG takes precedence
// during decoding or the current project uses just one of several declared outputs.
pub(crate) fn declared_files(dir: &Path) -> Result<Option<BTreeSet<PathBuf>>> {
    let path = dir.join("atlas.json");
    let Some(manifest) = read_manifest(&path)? else {
        return Ok(None);
    };
    let names = manifest
        .sources
        .keys()
        .chain(manifest.atlases.keys())
        .chain(manifest.atlases.values().flatten());
    let mut files = BTreeSet::new();
    for name in names {
        if !local_png(name) {
            return Err(Error::Invalid(format!(
                "{}: expected a sibling PNG filename",
                path.display()
            )));
        }
        files.insert(dir.join(name));
    }
    files.insert(path);
    Ok(Some(files))
}

pub(crate) fn resolve(path: &Path) -> Result<Option<Composite>> {
    if !path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("png"))
        || !path
            .symlink_metadata()
            .is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
    {
        return Ok(None);
    }
    let manifest = path.with_file_name("atlas.json");
    let Some(Manifest {
        version,
        tile_size: tile,
        columns,
        rows,
        mut sources,
        atlases,
    }) = read_manifest(&manifest)?
    else {
        return Ok(None);
    };
    let Some(keys) = path
        .file_name()
        .and_then(|n| n.to_str())
        .and_then(|n| atlases.get(n))
    else {
        return Ok(None);
    };
    if version != 1 || keys.is_empty() || keys.len() > 256 {
        return Err(Error::Invalid(format!(
            "{}: unsupported atlas version or source count",
            manifest.display()
        )));
    }
    dimensions(tile, columns, rows, path)?;
    let mut layers = Vec::with_capacity(keys.len());
    let mut pixels = 0u64;
    for name in keys {
        if !local_png(name) {
            return Err(Error::Invalid(format!(
                "{}: expected a sibling PNG filename",
                manifest.display()
            )));
        }
        let Some(source) = sources.remove(name) else {
            return Err(Error::Invalid(format!(
                "{}: unknown or duplicate source {name}",
                manifest.display()
            )));
        };
        let file = path.with_file_name(name);
        dimensions(tile, source.columns, source.rows, &file)?;
        pixels += u64::from(source.columns * source.rows * tile * tile);
        if pixels > 32 * 1024 * 1024 || source.runs.is_empty() {
            return Err(Error::Invalid(format!(
                "{}: excessive source pixels or empty tile runs",
                path.display()
            )));
        }
        layers.push((file, source));
    }
    Ok(Some(Composite {
        tile,
        columns,
        rows,
        layers,
    }))
}

impl Composite {
    // The editor watches the logical path. A shared source change invalidates all its users.
    pub(crate) fn fingerprint(self, sources: &mut SourceFingerprints) -> u64 {
        let mut hash = DefaultHasher::new();
        self.hash(&mut hash);
        for (path, _) in self.layers {
            let fingerprint = sources.entry(path).or_insert_with_key(|path| {
                let bytes = regular_bytes(path, MAX_PNG).ok()?;
                let mut source = DefaultHasher::new();
                source.write(&bytes);
                Some(source.finish())
            });
            fingerprint.hash(&mut hash);
        }
        hash.finish()
    }

    pub(crate) fn render(&self) -> Result<RgbaImage> {
        let tile = self.tile;
        let mut out = RgbaImage::new(self.columns * tile, self.rows * tile);
        let mut used = vec![false; (self.columns * self.rows) as usize];
        for (file, source) in &self.layers {
            let fail = |message: &str| Error::Invalid(format!("{}: {message}", file.display()));
            let mut limits = Limits::default();
            limits.max_image_width = Some(source.columns * tile);
            limits.max_image_height = Some(source.rows * tile);
            limits.max_alloc = Some(128 << 20);
            let decoder =
                PngDecoder::with_limits(Cursor::new(regular_bytes(file, MAX_PNG)?), limits)
                    .map_err(|e| fail(&e.to_string()))?;
            if decoder.dimensions() != (source.columns * tile, source.rows * tile)
                || decoder.is_apng().map_err(|e| fail(&e.to_string()))?
            {
                return Err(fail(
                    "expected a static PNG matching the declared dimensions",
                ));
            }
            let input = DynamicImage::from_decoder(decoder)
                .map_err(|e| fail(&e.to_string()))?
                .into_rgba8();
            for &[mut src, mut dst, mut count] in &source.runs {
                if count == 0
                    || count > (source.columns * source.rows).saturating_sub(src)
                    || count > (self.columns * self.rows).saturating_sub(dst)
                {
                    return Err(fail("tile run outside atlas bounds"));
                }
                // Copy complete horizontal strips, stopping at either grid's next row.
                while count > 0 {
                    let n = count
                        .min(source.columns - src % source.columns)
                        .min(self.columns - dst % self.columns);
                    let slots = &mut used[dst as usize..(dst + n) as usize];
                    if slots.contains(&true) {
                        return Err(fail("overlapping atlas destinations"));
                    }
                    slots.fill(true);
                    let strip = input.view(
                        src % source.columns * tile,
                        src / source.columns * tile,
                        n * tile,
                        tile,
                    );
                    out.copy_from(
                        &*strip,
                        dst % self.columns * tile,
                        dst / self.columns * tile,
                    )
                    .map_err(|e| fail(&e.to_string()))?;
                    src += n;
                    dst += n;
                    count -= n;
                }
            }
        }
        Ok(out)
    }
}
