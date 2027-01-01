//! LDtk's deterministic auto-layer evaluator. Rule order is evaluation order;
//! serialized tiles use its reverse (painter's order), then ascending cell IDs.
use crate::{Error, LevelKey, Project, Result};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
#[path = "autotile_edit.rs"]
mod editing;
pub(crate) use editing::clipboard_rule;
#[path = "autotile_noise.rs"]
mod noise;

const MAX_PATTERN_SIZE: i32 = 9;
const MAX_PERLIN_OCTAVES: i64 = 32;

fn rule_pattern(rule: &Value) -> Option<(usize, &[Value])> {
    let size = usize::try_from(rule["size"].as_u64()?).ok()?;
    let pattern = rule["pattern"].as_array()?;
    (size <= MAX_PATTERN_SIZE as usize
        && size % 2 == 1
        && pattern.len() == size * size
        && pattern.iter().all(Value::is_i64))
    .then_some((size, pattern))
}

/// Whether mirroring the pattern on one axis leaves every condition unchanged.
pub fn auto_rule_pattern_is_symmetric(rule: &Value, horizontal: bool) -> bool {
    let Some((size, pattern)) = rule_pattern(rule) else {
        return false;
    };
    (0..size).all(|y| {
        (0..size).all(|x| {
            let mirrored = if horizontal {
                y * size + (size - 1 - x)
            } else {
                (size - 1 - y) * size + x
            };
            pattern[y * size + x] == pattern[mirrored]
        })
    })
}

/// Remove matching empty borders from a rule while keeping its center fixed.
pub fn trim_auto_rule_pattern(rule: &mut Value) {
    let Some((old_size, pattern)) = rule_pattern(rule) else {
        return;
    };
    let center = old_size / 2;
    let radius = pattern
        .iter()
        .enumerate()
        .filter(|(_, value)| **value != 0)
        .map(|(index, _)| {
            (index % old_size)
                .abs_diff(center)
                .max((index / old_size).abs_diff(center))
        })
        .max()
        .unwrap_or(0);
    let size = 2 * radius + 1;
    if size < old_size {
        let inset = center - radius;
        let trimmed = pattern
            .chunks_exact(old_size)
            .skip(inset)
            .take(size)
            .flat_map(|row| row[inset..inset + size].iter().cloned())
            .collect();
        rule["size"] = json!(size);
        rule["pattern"] = Value::Array(trimmed);
    }
}

impl Project {
    pub(crate) fn auto_rule_source_values(&self, layer: &Value) -> BTreeSet<i64> {
        let source = linked_rule_source_uid(layer)
            .and_then(|uid| self.layer_def(uid))
            .unwrap_or(layer);
        int_grid_value_ids(source)
    }

    pub(crate) fn tidy_auto_rules_for_save(&mut self) {
        let Some(layers) = self
            .json
            .pointer_mut("/defs/layers")
            .and_then(Value::as_array_mut)
        else {
            return;
        };
        let grid_values: BTreeMap<_, BTreeSet<_>> = layers
            .iter()
            .filter_map(|layer| {
                let uid = layer["uid"].as_i64()?;
                Some((uid, int_grid_value_ids(layer)))
            })
            .collect();
        for layer in layers {
            let source = linked_rule_source_uid(layer)
                .and_then(|uid| grid_values.get(&uid))
                .or_else(|| layer["uid"].as_i64().and_then(|uid| grid_values.get(&uid)));
            tidy_layer_auto_rules(layer, source);
        }
    }
}

fn linked_rule_source_uid(layer: &Value) -> Option<i64> {
    (layer["type"] == "AutoLayer")
        .then(|| layer["autoSourceLayerDefUid"].as_i64())
        .flatten()
}

fn int_grid_value_ids(layer: &Value) -> BTreeSet<i64> {
    arr(&layer["intGridValues"])
        .iter()
        .filter_map(|value| value["value"].as_i64())
        .collect()
}

pub(crate) fn tidy_layer_auto_rules(layer: &mut Value, source: Option<&BTreeSet<i64>>) {
    for group in layer
        .get_mut("autoRuleGroups")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
    {
        tidy_auto_rule_group(group, source);
    }
}

pub(crate) fn tidy_auto_rule_group(group: &mut Value, source: Option<&BTreeSet<i64>>) {
    for rule in group
        .get_mut("rules")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
    {
        tidy_rule(rule, source);
    }
}

pub(crate) fn tidy_rule(rule: &mut Value, source: Option<&BTreeSet<i64>>) {
    trim_auto_rule_pattern(rule);
    for (key, horizontal) in [("flipX", true), ("flipY", false)] {
        if rule[key] == true && auto_rule_pattern_is_symmetric(rule, horizontal) {
            rule[key] = Value::Bool(false);
        }
    }
    let x_modulo = rule["xModulo"].as_i64().unwrap_or(1);
    let y_modulo = rule["yModulo"].as_i64().unwrap_or(1);
    let checker = match (rule["checker"].as_str(), x_modulo, y_modulo) {
        (Some("Horizontal"), 1, y) => Some(if y > 1 { "Vertical" } else { "None" }),
        (Some("Vertical"), x, 1) => Some(if x > 1 { "Horizontal" } else { "None" }),
        _ => None,
    };
    if let Some(checker) = checker {
        rule["checker"] = json!(checker);
    }
    if let Some(value) = rule["outOfBoundsValue"].as_i64()
        && value != 0
        && source.is_none_or(|values| !values.contains(&value))
    {
        rule["outOfBoundsValue"] = Value::Null;
    }
}

fn int(v: &Value, k: &str, default: i32) -> i32 {
    v[k].as_i64().map_or(default, |n| n as i32)
}
fn float(v: &Value, k: &str, default: f64) -> f64 {
    v[k].as_f64().unwrap_or(default)
}
fn flag(v: &Value, k: &str, default: bool) -> bool {
    v[k].as_bool().unwrap_or(default)
}

/// Per-cell Perlin value shared by auto-layer evaluation and the editor preview.
pub fn auto_rule_perlin_value(layer_seed: i32, cell: [i32; 2], rule: &Value) -> f64 {
    let scale = float(rule, "perlinScale", 0.2);
    // Stored rules can bypass the settings editor's range checks.
    let octaves = rule["perlinOctaves"]
        .as_i64()
        .unwrap_or(2)
        .clamp(1, MAX_PERLIN_OCTAVES);
    noise::perlin(
        f64::from(layer_seed) + f64::from(int(rule, "perlinSeed", 0)),
        f64::from(cell[0]) * scale,
        f64::from(cell[1]) * scale,
        octaves as i32,
    )
}
fn arr(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}
fn number(n: f64) -> Value {
    if n.fract() == 0. && n.abs() < i64::MAX as f64 {
        json!(n as i64)
    } else {
        json!(n)
    }
}
pub(crate) fn blocks_auto_layer(def: &Value, uid: i64) -> bool {
    match def
        .get("layerUidsPreventingAutoTilingHere")
        .and_then(Value::as_array)
    {
        Some(uids) => uids.iter().any(|v| v.as_i64() == Some(uid)),
        None => def["autoTilesKilledByOtherLayerUid"].as_i64() == Some(uid),
    }
}
fn find_uid(values: &Value, uid: i64) -> Option<&Value> {
    arr(values).iter().find(|v| v["uid"].as_i64() == Some(uid))
}

/// Collects generated updates for one level while a brush or its cooldown is active.
#[derive(Default)]
pub struct DeferredAutoLayers {
    targets: BTreeMap<i64, Option<Vec<[i32; 4]>>>,
}

impl DeferredAutoLayers {
    pub fn is_empty(&self) -> bool {
        self.targets.is_empty()
    }
}

fn auto_render_is_deferred(project: &Project, def: &Value, source: Option<i64>) -> bool {
    def["useAsyncRender"] == true
        || source
            .and_then(|uid| project.layer_def(uid))
            .is_some_and(|ld| ld["useAsyncRender"] == true)
}

impl Project {
    /// Update immediate targets and queue only the opted-in generated targets.
    pub(crate) fn update_auto_layers_after_paint(
        &mut self,
        key: LevelKey,
        painted_uid: i64,
        rects: &[[i32; 4]],
        pending: Option<&mut DeferredAutoLayers>,
    ) -> Result<()> {
        let Some(pending) = pending else {
            return self.rebuild_auto_filtered(key, Some((painted_uid, rects)), None);
        };
        let mut delayed = Vec::new();
        self.rebuild_auto_selected(key, |project, uid, def, source| {
            if source != Some(painted_uid) && !blocks_auto_layer(def, painted_uid) {
                return None;
            }
            if auto_render_is_deferred(project, def, source) {
                delayed.push(uid);
                None
            } else {
                Some(Some(rects))
            }
        })?;
        for uid in delayed {
            if let Some(queued) = pending
                .targets
                .entry(uid)
                .or_insert_with(|| Some(Vec::new()))
            {
                queued.extend_from_slice(rects);
            }
        }
        Ok(())
    }

    pub(crate) fn update_auto_layers_after_selection(
        &mut self,
        key: LevelKey,
        changed: &BTreeSet<i64>,
        pending: Option<&mut DeferredAutoLayers>,
    ) -> Result<()> {
        if changed.is_empty() {
            return Ok(());
        }
        let mut delayed = Vec::new();
        self.rebuild_auto_selected(key, |project, uid, def, source| {
            if !source.is_some_and(|uid| changed.contains(&uid))
                && !changed.iter().any(|&uid| blocks_auto_layer(def, uid))
            {
                return None;
            }
            if pending.is_some() && auto_render_is_deferred(project, def, source) {
                delayed.push(uid);
                None
            } else {
                Some(None)
            }
        })?;
        if let Some(pending) = pending {
            pending
                .targets
                .extend(delayed.into_iter().map(|uid| (uid, None)));
        }
        Ok(())
    }

    /// Settle queued targets atomically before publishing a stroke or document snapshot.
    pub fn settle_auto_layers(
        &mut self,
        key: LevelKey,
        pending: &mut DeferredAutoLayers,
    ) -> Result<()> {
        self.rebuild_auto_selected(key, |_, uid, _, _| {
            pending.targets.get(&uid).map(Option::as_deref)
        })?;
        pending.targets.clear();
        Ok(())
    }

    /// Regenerate every auto layer in a level, committing only after all layers succeed.
    pub fn rebuild_auto_layers(&mut self, key: LevelKey) -> Result<()> {
        self.rebuild_auto_filtered(key, None, None)
    }
    pub fn rebuild_auto_layer(&mut self, key: LevelKey, uid: i64) -> Result<()> {
        self.rebuild_auto_filtered(key, None, Some(uid))
    }
    pub fn randomize_auto_layer(&mut self, key: LevelKey, index: usize) -> Result<()> {
        self.edit_document(|p| {
            let layer = p
                .layer_mut(key, index)
                .ok_or_else(|| Error::Invalid("Layer instance not found".into()))?;
            let uid = layer["layerDefUid"]
                .as_i64()
                .ok_or_else(|| Error::Invalid("Layer definition not found".into()))?;
            layer["seed"] = json!((uuid::Uuid::new_v4().as_u128() % 9_999_999) as u32);
            p.rebuild_auto_layer(key, uid)
        })
    }
    /// Re-evaluate cells affected by a source IntGrid rectangle [x,y,width,height].
    /// Existing cache entries outside the expanded rule footprint are preserved.
    pub fn rebuild_auto_layers_area(
        &mut self,
        key: LevelKey,
        source_uid: i64,
        rect: [i32; 4],
    ) -> Result<()> {
        if rect[2] < 0 || rect[3] < 0 {
            return Err(Error::Invalid(
                "negative auto-layer update rectangle".into(),
            ));
        }
        if rect[2] == 0 || rect[3] == 0 {
            return Ok(());
        }
        self.rebuild_auto_filtered(key, Some((source_uid, std::slice::from_ref(&rect))), None)
    }
    fn rebuild_auto_filtered(
        &mut self,
        key: LevelKey,
        area: Option<(i64, &[[i32; 4]])>,
        only_uid: Option<i64>,
    ) -> Result<()> {
        self.rebuild_auto_selected(key, |_, uid, def, source| {
            if only_uid.is_some_and(|only| uid != only)
                || area.is_some_and(|(painted, _)| {
                    source != Some(painted) && !blocks_auto_layer(def, painted)
                })
            {
                return None;
            }
            Some(area.map(|(_, rect)| rect))
        })
    }

    fn rebuild_auto_selected<'a>(
        &mut self,
        key: LevelKey,
        mut select: impl FnMut(&Project, i64, &Value, Option<i64>) -> Option<Option<&'a [[i32; 4]]>>,
    ) -> Result<()> {
        let level = self
            .level(key)
            .ok_or_else(|| Error::Invalid("missing level".into()))?;
        let layers = level["layerInstances"]
            .as_array()
            .ok_or_else(|| Error::Invalid("missing layer instances".into()))?;
        let mut updates = Vec::new();
        for (index, li) in layers.iter().enumerate() {
            let Some(uid) = li["layerDefUid"].as_i64() else {
                continue;
            };
            let Some(ld) = find_uid(&self.json["defs"]["layers"], uid) else {
                continue;
            };
            let kind = ld["type"].as_str().unwrap_or("");
            let tileset_uid = ld["tilesetDefUid"]
                .as_i64()
                .or_else(|| ld["autoTilesetDefUid"].as_i64());
            if kind != "AutoLayer" && !(kind == "IntGrid" && tileset_uid.is_some()) {
                continue;
            }
            let source_uid = if kind == "IntGrid" {
                ld["uid"].as_i64()
            } else {
                ld["autoSourceLayerDefUid"].as_i64()
            };
            let Some(rect) = select(self, uid, ld, source_uid) else {
                continue;
            };
            let source = layers
                .iter()
                .find(|l| l["layerDefUid"].as_i64() == source_uid);
            let Some(source) = source.filter(|_| tileset_uid.is_some()) else {
                updates.push((index, TileUpdate::Replace(Vec::new())));
                continue;
            };
            let source_def = find_uid(&self.json["defs"]["layers"], source_uid.unwrap())
                .ok_or_else(|| Error::Invalid("missing auto-layer source definition".into()))?;
            let atlas_uid = li["overrideTilesetUid"].as_i64().or(tileset_uid).unwrap();
            let atlas = find_uid(&self.json["defs"]["tilesets"], atlas_uid)
                .ok_or_else(|| Error::Invalid(format!("missing auto-layer tileset {atlas_uid}")))?;
            if atlas["relPath"].is_null()
                && atlas["embedAtlas"].is_null()
                && atlas["pxWid"] == 0
                && atlas["pxHei"] == 0
            {
                updates.push((index, TileUpdate::Replace(Vec::new())));
                continue;
            }
            let engine = Engine::new(level, layers, li, ld, source, source_def, atlas)?;
            updates.push((index, engine.render(rect, self.auto_order(key, index))?));
        }
        if updates.is_empty() {
            return Ok(());
        }
        let mut orders = Vec::new();
        let (level, mut journal) = self.paint_buffers_mut(key).expect("validated level");
        // All evaluations succeeded. Move existing tiles only at commit time.
        for (index, update) in updates {
            let layer = &mut level["layerInstances"][index];
            let uid = layer["layerDefUid"].as_i64().expect("validated uid");
            let cache = &mut layer["autoLayerTiles"];
            if let Some(log) = journal.as_deref_mut() {
                if let TileUpdate::Patch(changes, _) = &update {
                    for (range, values) in changes.iter().rev() {
                        log.record(
                            uid,
                            "autoLayerTiles",
                            range.start,
                            &arr(cache)[range.clone()],
                            values,
                        );
                    }
                } else {
                    // An unindexed rebuild can replace the entire array.
                    // Let history compare dense buffers without cloning tiles.
                    log.invalidate();
                }
            }
            if let Some(order) = update.apply(cache) {
                orders.push((index, order));
            }
        }
        self.set_auto_orders(key, orders);
        Ok(())
    }
}

#[derive(Debug)]
pub(crate) struct RuleOrder {
    ids: Vec<i32>,
    ranges: Vec<Range<usize>>,
}

enum TileUpdate {
    Replace(Vec<AutoTilesByCell>),
    Patch(Vec<(Range<usize>, Vec<Value>)>, RuleOrder),
}

impl TileUpdate {
    fn apply(self, cache: &mut Value) -> Option<RuleOrder> {
        match self {
            Self::Patch(changes, order) => {
                let tiles = cache.as_array_mut().expect("validated auto layer");
                // A large fill can shift the same tail once per row. Merge
                // in one pass when many spans change the length of the array.
                if changes
                    .iter()
                    .filter(|(r, v)| r.len() != v.len())
                    .nth(16)
                    .is_some()
                {
                    let capacity = order.ranges.last().map_or(0, |r| r.end);
                    let mut old = std::mem::take(tiles).into_iter();
                    tiles.reserve(capacity);
                    let mut cursor = 0;
                    for (range, values) in changes {
                        tiles.extend(old.by_ref().take(range.start - cursor));
                        old.by_ref().take(range.len()).for_each(drop);
                        tiles.extend(values);
                        cursor = range.end;
                    }
                    tiles.extend(old);
                } else {
                    // Original offsets stay valid in reverse order, even
                    // for adjacent insertions at the same offset.
                    for (range, values) in changes.into_iter().rev() {
                        tiles.splice(range, values);
                    }
                }
                Some(order)
            }
            Self::Replace(rules) => {
                let previous = cache
                    .as_array_mut()
                    .map(Vec::as_mut_slice)
                    .unwrap_or_default();
                *cache = Value::Array(
                    rules
                        .into_iter()
                        .rev()
                        .flat_map(|cells| cells.into_values().flatten())
                        .map(|tile| match tile {
                            AutoTile::Retained(index) => std::mem::take(&mut previous[index]),
                            AutoTile::Generated(tile) => tile,
                        })
                        .collect(),
                );
                None
            }
        }
    }
}

enum AutoTile {
    Retained(usize),
    Generated(Value),
}

type AutoTilesByCell = BTreeMap<i32, Vec<AutoTile>>;

type Bucket = [i32; 2]; // [row, column], sorted in source scan order.
type SourceAreas = BTreeMap<i32, Vec<Bucket>>;

/// Mixed documents may contain a stale legacy field. Use it only when the
/// current list is absent or empty. A stamp groups all its cells, including holes.
fn legacy_tile_rects(rule: &Value) -> Option<std::slice::Chunks<'_, Value>> {
    let ids = rule.get("tileIds")?.as_array()?;
    if !arr(&rule["tileRectsIds"]).is_empty() {
        return None;
    }
    let width = if rule["tileMode"] == "Stamp" {
        ids.len().max(1)
    } else {
        1
    };
    Some(ids.chunks(width))
}

pub(crate) fn normalize_rule_tiles(rule: &mut Value) {
    if let Some(rects) = legacy_tile_rects(rule) {
        rule["tileRectsIds"] =
            Value::Array(rects.map(|rect| Value::Array(rect.to_vec())).collect());
    }
    if let Some(fields) = rule.as_object_mut() {
        fields.remove("tileIds");
    }
}

struct Rule<'a> {
    json: &'a Value,
    // Non-wildcard conditions in source order, relative to the rule center.
    pattern: Vec<[i32; 3]>,
    center: i32,
    required: Vec<i32>,
    outside: Option<i32>,
    rects: Vec<Vec<Option<i32>>>,
    random_span: [i32; 2],
    tile_offset: [i64; 2],
    alpha: f64,
    stamp: bool,
    size: i32,
    uid: i32,
    flip_x: bool,
    flip_y: bool,
}
impl<'a> Rule<'a> {
    fn new(v: &'a Value) -> Result<Self> {
        for key in [
            "size",
            "uid",
            "xModulo",
            "yModulo",
            "xOffset",
            "yOffset",
            "tileXOffset",
            "tileYOffset",
            "tileRandomXMin",
            "tileRandomXMax",
            "tileRandomYMin",
            "tileRandomYMax",
            "perlinSeed",
        ] {
            if let Some(value) = v.get(key)
                && value.as_i64().and_then(|n| i32::try_from(n).ok()).is_none()
            {
                return Err(Error::Invalid(format!(
                    "invalid auto-layer rule integer {key}"
                )));
            }
        }
        let size = int(v, "size", 3);
        let pattern = arr(&v["pattern"])
            .iter()
            .map(|value| {
                value
                    .as_i64()
                    .and_then(|n| i32::try_from(n).ok())
                    .filter(|&n| n != i32::MIN)
                    .ok_or_else(|| Error::Invalid("invalid auto-layer pattern value".into()))
            })
            .collect::<Result<Vec<_>>>()?;
        if !(1..=MAX_PATTERN_SIZE).contains(&size)
            || size % 2 == 0
            || pattern.len() != (size * size) as usize
        {
            return Err(Error::Invalid("invalid auto-layer rule pattern".into()));
        }
        if int(v, "xModulo", 1) <= 0 || int(v, "yModulo", 1) <= 0 {
            return Err(Error::Invalid("auto-layer modulo must be positive".into()));
        }
        let random_span = |min, max| {
            let span = i64::from(int(v, max, 0)) - i64::from(int(v, min, 0)) + 1;
            if span <= 0 {
                return Err(Error::Invalid(
                    "reversed auto-layer random offset range".into(),
                ));
            }
            i32::try_from(span)
                .map_err(|_| Error::Invalid("auto-layer random offset range is too wide".into()))
        };
        let random_span = [
            random_span("tileRandomXMin", "tileRandomXMax")?,
            random_span("tileRandomYMin", "tileRandomYMax")?,
        ];
        let tile_id = |value: &Value| {
            // Keep the empty slots created by atlas remapping when selecting a variant.
            if value.is_null() {
                return Ok(None);
            }
            value
                .as_i64()
                .and_then(|id| i32::try_from(id).ok())
                .filter(|&id| id >= 0)
                .map(Some)
                .ok_or_else(|| Error::Invalid("invalid auto-layer tile ID".into()))
        };
        let parse_rect = |rect: &[Value]| rect.iter().map(tile_id).collect::<Result<Vec<_>>>();
        let rects = if let Some(legacy) = legacy_tile_rects(v) {
            legacy.map(parse_rect).collect::<Result<Vec<_>>>()?
        } else {
            arr(&v["tileRectsIds"])
                .iter()
                .map(|r| parse_rect(arr(r)))
                .collect::<Result<Vec<_>>>()?
        };
        // Wildcards and negative conditions do not require a source bucket.
        let mut required: Vec<_> = pattern
            .iter()
            .copied()
            .filter(|&value| value > 0 && value != 1000001)
            .collect();
        required.sort_unstable();
        required.dedup();
        let sym_x = (0..size).all(|y| {
            (0..size).all(|x| {
                pattern[(x + y * size) as usize] == pattern[(size - 1 - x + y * size) as usize]
            })
        });
        let sym_y = (0..size).all(|y| {
            (0..size).all(|x| {
                pattern[(x + y * size) as usize] == pattern[(x + (size - 1 - y) * size) as usize]
            })
        });
        Ok(Self {
            json: v,
            center: pattern[pattern.len() / 2],
            required,
            pattern: pattern
                .into_iter()
                .enumerate()
                .filter(|(i, p)| *p != 0 && *i != (size * size / 2) as usize)
                .map(|(i, p)| [i as i32 % size - size / 2, i as i32 / size - size / 2, p])
                .collect(),
            outside: v["outOfBoundsValue"].as_i64().map(|v| v as i32),
            rects,
            random_span,
            tile_offset: [
                i64::from(int(v, "tileXOffset", 0)) + i64::from(int(v, "tileRandomXMin", 0)),
                i64::from(int(v, "tileYOffset", 0)) + i64::from(int(v, "tileRandomYMin", 0)),
            ],
            alpha: float(v, "alpha", 1.),
            stamp: v["tileMode"] == "Stamp",
            size,
            uid: int(v, "uid", 0),
            flip_x: flag(v, "flipX", false) && !sym_x,
            flip_y: flag(v, "flipY", false) && !sym_y,
        })
    }

    fn required_areas<'b>(&self, areas: &'b SourceAreas) -> Option<Vec<&'b [Bucket]>> {
        self.required
            .iter()
            .map(|value| {
                areas
                    .get(value)
                    .filter(|list| !list.is_empty())
                    .map(Vec::as_slice)
            })
            .collect()
    }
}
enum Grid<'a> {
    Csv(&'a [Value]),
    Legacy(BTreeMap<i32, i32>),
}
impl Grid<'_> {
    fn get(&self, id: i32) -> i32 {
        match self {
            Self::Csv(v) => v[id as usize].as_i64().unwrap_or(0) as i32,
            Self::Legacy(v) => *v.get(&id).unwrap_or(&0),
        }
    }
}
struct Engine<'a> {
    layers: &'a [Value],
    li: &'a Value,
    ld: &'a Value,
    atlas: &'a Value,
    rules: Vec<Rule<'a>>,
    grid: Grid<'a>,
    groups: BTreeMap<i32, i32>,
    width: i32,
    height: i32,
    sw: i32,
    sh: i32,
    grid_size: i32,
    atlas_width: i32,
    atlas_padding: i64,
    atlas_stride: i64,
    seed: i32,
}

// A bit per cell avoids a tree lookup per candidate on full rebuilds.
// Partial strokes and unusually large layers only allocate for actual locks.
enum CellLocks {
    Dense(Vec<u64>),
    Sparse(BTreeSet<i32>),
}
impl CellLocks {
    fn new(full: bool, count: usize) -> Self {
        if full && count <= 8 * 1024 * 1024 {
            Self::Dense(vec![0; count.div_ceil(64)])
        } else {
            Self::Sparse(BTreeSet::new())
        }
    }
    fn contains(&self, id: i32) -> bool {
        match self {
            Self::Dense(bits) => bits[id as usize / 64] & (1 << (id % 64)) != 0,
            Self::Sparse(ids) => ids.contains(&id),
        }
    }
    fn insert(&mut self, id: i32) -> bool {
        match self {
            Self::Dense(bits) => {
                let word = &mut bits[id as usize / 64];
                let previous = *word;
                *word |= 1 << (id % 64);
                previous != *word
            }
            Self::Sparse(ids) => ids.insert(id),
        }
    }
}

/// Union of clipped, half-open cell rectangles.
enum CellRegion {
    Rectangle([i32; 4]),
    Rows(BTreeMap<i32, Vec<[i32; 2]>>),
}

impl CellRegion {
    fn new(bounds: impl Iterator<Item = [i32; 4]>) -> Self {
        let mut bounds = bounds.filter(|&[left, top, right, bottom]| left < right && top < bottom);
        let Some(first) = bounds.next() else {
            return Self::Rectangle([0; 4]);
        };
        let Some(second) = bounds.next() else {
            return Self::Rectangle(first);
        };
        let mut rows = BTreeMap::<i32, Vec<[i32; 2]>>::new();
        for [left, top, right, bottom] in [first, second].into_iter().chain(bounds) {
            for y in top..bottom {
                rows.entry(y).or_default().push([left, right]);
            }
        }
        for spans in rows.values_mut() {
            spans.sort_unstable();
            let mut merged = 0;
            for index in 0..spans.len() {
                let [left, right] = spans[index];
                if merged > 0 && left <= spans[merged - 1][1] {
                    spans[merged - 1][1] = spans[merged - 1][1].max(right);
                } else {
                    spans[merged] = [left, right];
                    merged += 1;
                }
            }
            spans.truncate(merged);
        }
        Self::Rows(rows)
    }

    fn contains(&self, x: i32, y: i32) -> bool {
        match self {
            Self::Rectangle([left, top, right, bottom]) => {
                (*left..*right).contains(&x) && (*top..*bottom).contains(&y)
            }
            Self::Rows(rows) => rows.get(&y).is_some_and(|spans| {
                let index = spans.partition_point(|span| span[1] <= x);
                spans.get(index).is_some_and(|span| span[0] <= x)
            }),
        }
    }

    fn cell_count(&self) -> usize {
        match self {
            Self::Rectangle([left, top, right, bottom]) => {
                (right - left) as usize * (bottom - top) as usize
            }
            Self::Rows(rows) => rows
                .values()
                .flatten()
                .map(|[left, right]| (right - left) as usize)
                .sum(),
        }
    }

    fn spans(&self) -> impl Iterator<Item = (i32, Range<i32>)> + '_ {
        let (rectangle, rows) = match self {
            Self::Rectangle(bounds) => (*bounds, None),
            Self::Rows(rows) => ([0; 4], Some(rows)),
        };
        let [left, top, right, bottom] = rectangle;
        (top..bottom).map(move |y| (y, left..right)).chain(
            rows.into_iter()
                .flatten()
                .flat_map(|(&y, spans)| spans.iter().map(move |&[a, b]| (y, a..b))),
        )
    }
}

pub(crate) fn group_applied(group: &Value, level: &Value, li: &Value, ld: &Value) -> bool {
    let active = flag(group, "active", true);
    let required = arr(&group["requiredBiomeValues"]);
    if active
        && !required.is_empty()
        && let Some(field) = arr(&level["fieldInstances"])
            .iter()
            .find(|f| !ld["biomeFieldUid"].is_null() && f["defUid"] == ld["biomeFieldUid"])
    {
        let values = if field["__value"].is_array() {
            arr(&field["__value"]).to_vec()
        } else {
            vec![field["__value"].clone()]
        };
        return match int(group, "biomeRequirementMode", 0) {
            0 => required.iter().any(|v| values.contains(v)),
            1 => required.iter().all(|v| values.contains(v)),
            _ => false,
        };
    }
    (active && !flag(group, "isOptional", false))
        || arr(&li["optionalRules"]).contains(&group["uid"])
}

fn active_rules<'a>(
    level: &'a Value,
    layer: &'a Value,
    definition: &'a Value,
) -> impl DoubleEndedIterator<Item = &'a Value> {
    arr(&definition["autoRuleGroups"])
        .iter()
        .filter(move |group| group_applied(group, level, layer, definition))
        .flat_map(|group| arr(&group["rules"]))
        .filter(|rule| flag(rule, "active", true))
}

impl Project {
    /// Order the loaded cache as LDtk draws it, keeping the tile's cached opacity.
    pub fn reconcile_cached_auto_tiles(&mut self) {
        self.order_cached_tiles();
    }

    fn single_cell_grid(&self, layer: &Value) -> Option<i64> {
        let grid = layer["__gridSize"].as_i64()?;
        let atlas = self.definition("tilesets", layer["__tilesetDefUid"].as_i64()?)?;
        (1..=grid)
            .contains(&atlas["tileGridSize"].as_i64()?)
            .then_some(grid)
    }

    // A rule-major sort of a valid, cell-major cache can rewrite every level
    // after a single field edit. Keep it when no two sprites can overlap.
    pub(crate) fn disjoint_tile_grid(
        &self,
        layer: &Value,
        positions: impl ExactSizeIterator<Item = Option<[i64; 2]>>,
    ) -> Option<i64> {
        let grid = self.single_cell_grid(layer)?;
        let mut occupied = std::collections::HashSet::with_capacity(positions.len());
        for position in positions {
            let [x, y] = position?;
            if x % grid != 0 || y % grid != 0 || !occupied.insert((x, y)) {
                return None;
            }
        }
        Some(grid)
    }

    pub(crate) fn cached_rule_order(
        &self,
        level: &Value,
        layer: &Value,
        definition: &Value,
    ) -> Option<BTreeMap<i64, usize>> {
        if definition["type"] == "AutoLayer"
            && linked_rule_source_uid(definition)
                .and_then(|uid| self.layer_def(uid))
                .is_none()
        {
            return None;
        }
        Some(
            active_rules(level, layer, definition)
                .rev()
                .enumerate()
                .filter_map(|(rank, rule)| Some((rule["uid"].as_i64()?, rank)))
                .collect(),
        )
    }

    fn order_cached_tiles(&mut self) {
        let validated = self.buffer_definitions_unchanged();
        for key in self.level_keys() {
            let Some(level) = self.level_summary(key) else {
                continue;
            };
            let packed = self.world_layers(key);
            let updates = arr(&level["layerInstances"])
                .iter()
                .enumerate()
                .filter_map(|(index, layer)| {
                    // Layer definitions alone cannot certify disjointness:
                    // migration or a tileset edit may have changed the geometry.
                    if validated
                        && let Some(buffers) = packed
                        && buffers[index]
                            .disjoint_grid
                            .is_none_or(|grid| self.single_cell_grid(layer) == Some(grid))
                    {
                        return None;
                    }
                    let generated = packed.map(|layers| layers[index].generated_tiles());
                    let tiles = generated
                        .as_deref()
                        .unwrap_or_else(|| arr(&layer["autoLayerTiles"]));
                    if tiles.is_empty() {
                        return None;
                    }
                    let definition = self.layer_def(layer["layerDefUid"].as_i64()?)?;
                    let Some(order) = self.cached_rule_order(level, layer, definition) else {
                        return Some((index, Vec::new()));
                    };
                    let pair = |v: &Value| Some([v[0].as_i64()?, v[1].as_i64()?]);
                    let sort_key = |tile: &Value| {
                        let [rule, cell] = pair(&tile["d"])?;
                        Some((*order.get(&rule)?, cell))
                    };
                    let already_ordered = tiles
                        .iter()
                        .try_fold((0, i64::MIN), |previous, tile| {
                            sort_key(tile).filter(|key| *key >= previous)
                        })
                        .is_some();
                    if already_ordered {
                        return None;
                    }
                    // Check rule membership and geometry together before
                    // allocating a full sort buffer for the layer.
                    let positions = tiles.iter().map(|tile| {
                        sort_key(tile)?;
                        pair(&tile["px"])
                    });
                    if self.disjoint_tile_grid(layer, positions).is_some() {
                        return None;
                    }
                    // Leave malformed data intact. Filter missing or inactive
                    // rules and keep the original index as the tie breaker.
                    let mut sorted = Vec::with_capacity(tiles.len());
                    for (index, tile) in tiles.iter().enumerate() {
                        let [rule, cell] = pair(&tile["d"])?;
                        if let Some(&rank) = order.get(&rule) {
                            sorted.push(((rank, cell), index));
                        }
                    }
                    sorted.sort_unstable();
                    Some((index, sorted))
                })
                .collect::<Vec<_>>();
            for (index, sorted) in updates {
                let cache =
                    &mut self.layer_mut(key, index).expect("enumerated layer")["autoLayerTiles"];
                let tiles = cache.as_array_mut().expect("enumerated tile cache");
                *cache = Value::Array(
                    sorted
                        .into_iter()
                        .map(|(_, index)| std::mem::take(&mut tiles[index]))
                        .collect(),
                );
            }
        }
    }
}

impl<'a> Engine<'a> {
    fn new(
        level: &'a Value,
        layers: &'a [Value],
        li: &'a Value,
        ld: &'a Value,
        source: &'a Value,
        source_def: &Value,
        atlas: &'a Value,
    ) -> Result<Self> {
        let width = int(li, "__cWid", 0);
        let height = int(li, "__cHei", 0);
        let sw = int(source, "__cWid", 0);
        let sh = int(source, "__cHei", 0);
        let grid_size = int(ld, "gridSize", int(li, "__gridSize", 16));
        let atlas_size = int(atlas, "tileGridSize", 0);
        let spacing = int(atlas, "spacing", 0);
        let padding = int(atlas, "padding", 0);
        if width < 0
            || height < 0
            || width.checked_mul(height).is_none()
            || sw < 0
            || sh < 0
            || grid_size <= 0
            || atlas_size <= 0
            || spacing < 0
        {
            return Err(Error::Invalid("invalid auto-layer dimensions".into()));
        }
        let atlas_width = ((i64::from(int(atlas, "pxWid", 0)) - 2 * i64::from(padding)) as f64
            / (i64::from(atlas_size) + i64::from(spacing)) as f64)
            .ceil() as i32;
        if atlas_width <= 0 {
            return Err(Error::Invalid("empty auto-layer tileset".into()));
        }
        let cell_count = (sw as usize)
            .checked_mul(sh as usize)
            .filter(|n| *n <= 100_000_000)
            .ok_or_else(|| Error::Invalid("auto-layer dimensions overflow".into()))?;
        let grid = if let Some(csv) = source["intGridCsv"].as_array() {
            if csv.len() != cell_count {
                return Err(Error::Invalid(
                    "IntGrid CSV length differs from layer dimensions".into(),
                ));
            }
            Grid::Csv(csv)
        } else {
            Grid::Legacy(
                arr(&source["intGrid"])
                    .iter()
                    .map(|c| (int(c, "coordId", -1), int(c, "v", 0) + 1))
                    .collect(),
            )
        };
        let groups = arr(&source_def["intGridValues"])
            .iter()
            .enumerate()
            .map(|(index, v)| (int(v, "value", index as i32 + 1), int(v, "groupUid", 0)))
            .collect::<BTreeMap<_, _>>();
        let rules = active_rules(level, li, ld)
            .map(Rule::new)
            .collect::<Result<Vec<_>>>()?;
        Ok(Self {
            layers,
            li,
            ld,
            atlas,
            rules,
            grid,
            groups,
            width,
            height,
            sw,
            sh,
            grid_size,
            atlas_width,
            atlas_padding: i64::from(padding),
            atlas_stride: i64::from(atlas_size) + i64::from(spacing),
            seed: int(li, "seed", 0),
        })
    }

    // Blockers and earlier rules both exclude a cell for this render. Use the
    // target layer's stride even when a blocker has different dimensions.
    fn lock_blockers(&self, region: &CellRegion, locked: &mut CellLocks) {
        let cell_count = std::cell::LazyCell::new(|| region.cell_count());
        let mut covered = 0;
        let mut block = |x, y| {
            covered += usize::from(locked.insert(y * self.width + x));
            covered == *cell_count
        };
        for blocker in self.layers.iter().filter(|l| {
            l["layerDefUid"]
                .as_i64()
                .is_some_and(|uid| blocks_auto_layer(self.ld, uid))
        }) {
            if *cell_count == 0 {
                return;
            }
            if blocker["__type"] == "IntGrid" {
                let width = int(blocker, "__cWid", 0).max(0) as usize;
                if width == 0 {
                    continue;
                }
                let cells = arr(&blocker["intGridCsv"]);
                for (y, span) in region.spans() {
                    let Some(row) = (y as usize)
                        .checked_mul(width)
                        .and_then(|start| cells.get(start..))
                    else {
                        break;
                    };
                    let left = span.start as usize;
                    let right = (span.end as usize).min(width).min(row.len());
                    for (index, value) in
                        row.get(left..right).unwrap_or_default().iter().enumerate()
                    {
                        if value.as_i64().unwrap_or(0) != 0 && block((left + index) as i32, y) {
                            return;
                        }
                    }
                }
            } else if blocker["__type"] == "Tiles" || blocker["__type"].is_null() {
                let blocker_grid = int(blocker, "__gridSize", self.grid_size).max(1);
                // The brush appends new tiles, including tiles in the region being rebuilt.
                for tile in arr(&blocker["gridTiles"]).iter().rev() {
                    let px = arr(&tile["px"]);
                    if let [x, y] = px {
                        let x = x.as_i64().unwrap_or(0) as i32 / blocker_grid;
                        let y = y.as_i64().unwrap_or(0) as i32 / blocker_grid;
                        if region.contains(x, y) && block(x, y) {
                            return;
                        }
                    }
                }
            }
        }
    }
    fn source_areas(&self, bounds: impl Iterator<Item = [i32; 4]>) -> SourceAreas {
        let mut areas = SourceAreas::new();
        for &value in self.rules.iter().flat_map(|rule| &rule.required) {
            areas.entry(value).or_default();
        }
        if areas.is_empty() {
            return areas;
        }
        let needs_groups = areas.keys().any(|&value| value > 999);
        let mut record = |value, bucket| {
            if let Some(list) = areas.get_mut(&value)
                && list.last() != Some(&bucket)
            {
                list.push(bucket);
            }
        };
        // Relevance counts need only the 10-cell source buckets touched by rule
        // footprints. A brush update does not scan or copy the whole IntGrid.
        let radius = self.rules.iter().map(|r| r.size / 2).max().unwrap_or(0);
        let bucket_end = |position: i32, extent: i32| {
            let limit = extent / 10 + i32::from(extent % 10 != 0);
            (position.saturating_add(radius) / 10 + 1).min(limit)
        };
        let source_buckets = CellRegion::new(bounds.map(|[left, top, right, bottom]| {
            [
                left.saturating_sub(radius).max(0) / 10,
                top.saturating_sub(radius).max(0) / 10,
                bucket_end(right, self.sw),
                bucket_end(bottom, self.sh),
            ]
        }));
        // Visit each bucket once, so duplicates are adjacent in each value's list.
        for (row, columns) in source_buckets.spans() {
            let bottom = (row + 1).saturating_mul(10).min(self.sh);
            for column in columns {
                let right = (column + 1).saturating_mul(10).min(self.sw);
                let bucket = [row, column];
                let mut previous = 0;
                for y in row * 10..bottom {
                    for x in column * 10..right {
                        let value = self.grid.get(x + y * self.sw);
                        if value == 0 || value == previous {
                            continue;
                        }
                        previous = value;
                        record(value, bucket);
                        if needs_groups
                            && let Some(&group) = self.groups.get(&value)
                            && let Ok(id) = i32::try_from((i64::from(group) + 1) * 1000)
                        {
                            record(id, bucket);
                        }
                    }
                }
            }
        }
        areas
    }
    fn relevant(required: &[&[Bucket]], rad: i32, x: i32, y: i32) -> bool {
        if required.is_empty() {
            return true;
        }
        let left = (x - rad) / 10;
        let right = (x + rad) / 10;
        let top = (y - rad) / 10;
        let bottom = (y + rad) / 10;
        required.iter().all(|areas| {
            let contains = |row, column| areas.binary_search(&[row, column]).is_ok();
            contains(top, left)
                || (left != right && contains(top, right))
                || (top != bottom
                    && (contains(bottom, left) || (left != right && contains(bottom, right))))
        })
    }
    fn matches_value(&self, r: &Rule, sx: i32, sy: i32, p: i32) -> bool {
        let v = if sx >= 0 && sy >= 0 && sx < self.sw && sy < self.sh {
            self.grid.get(sx + sy * self.sw)
        } else {
            match r.outside {
                Some(v) => v,
                None => return false,
            }
        };
        let equal = if p.abs() == 1000001 {
            v != 0
        } else if p.abs() > 999 {
            self.groups
                .get(&v)
                .is_some_and(|g| *g == p.abs() / 1000 - 1)
        } else {
            v == p.abs()
        };
        (p > 0) == equal
    }
    fn matches(&self, r: &Rule, x: i32, y: i32, flips: i32) -> bool {
        let dx = if flips & 1 == 0 { 1 } else { -1 };
        let dy = if flips & 2 == 0 { 1 } else { -1 };
        for &[px, py, p] in &r.pattern {
            let sx = x + px * dx;
            let sy = y + py * dy;
            if !self.matches_value(r, sx, sy, p) {
                return false;
            }
        }
        true
    }
    // A small stroke affects a few row spans per rule. Validate the cache
    // before using binary searches: imported layers may contain stale rules
    // or unsorted stacks and must still go through the general reconstruction.
    fn ordered_ranges(
        &self,
        region: &CellRegion,
        previous: Option<&RuleOrder>,
    ) -> Option<Vec<Range<usize>>> {
        let tiles = self.li["autoLayerTiles"].as_array()?;
        if tiles.len() < 128 || region.spans().count().saturating_mul(self.rules.len()) > 4096 {
            return None;
        }
        if let Some(order) = previous
            && self
                .rules
                .iter()
                .rev()
                .map(|r| r.uid)
                .eq(order.ids.iter().copied())
        {
            return Some(order.ranges.clone());
        }
        let mut ranges = Vec::with_capacity(self.rules.len());
        let mut cursor = 0;
        let mut seen = BTreeSet::new();
        for rule in self.rules.iter().rev() {
            if !seen.insert(rule.uid) {
                return None;
            }
            let start = cursor;
            let mut last = -1;
            while let Some(tile) = tiles.get(cursor) {
                let data = &tile["d"];
                if data[0].as_i64()? != i64::from(rule.uid) {
                    break;
                }
                let cell = i32::try_from(data[1].as_i64()?).ok()?;
                if cell < 0 || cell < last {
                    return None;
                }
                last = cell;
                cursor += 1;
            }
            ranges.push(start..cursor);
        }
        (cursor == tiles.len()).then_some(ranges)
    }

    fn patch_rows(
        &self,
        region: &CellRegion,
        ranges: Vec<Range<usize>>,
        rules: Vec<AutoTilesByCell>,
    ) -> TileUpdate {
        let tiles = arr(&self.li["autoLayerTiles"]);
        let mut changes = Vec::new();
        let mut next = Vec::with_capacity(ranges.len());
        let mut cursor = 0;
        for (range, cells) in ranges.into_iter().zip(rules.into_iter().rev()) {
            if range.is_empty() && cells.is_empty() {
                next.push(cursor..cursor);
                continue;
            }
            let mut len = range.len();
            let old = &tiles[range.clone()];
            let boundary = |id: i32| {
                range.start + old.partition_point(|t| t["d"][1].as_i64().unwrap() < i64::from(id))
            };
            let mut generated = cells.into_iter().peekable();
            for (y, span) in region.spans() {
                let row = y * self.width;
                let end = row + span.end;
                let affected = boundary(row + span.start)..boundary(end);
                let mut values = Vec::new();
                while let Some((_, stack)) = generated.next_if(|(id, _)| *id < end) {
                    for tile in stack {
                        let AutoTile::Generated(value) = tile else {
                            unreachable!("patch contains only new tiles")
                        };
                        values.push(value);
                    }
                }
                if tiles[affected.clone()] != values {
                    len = len - affected.len() + values.len();
                    changes.push((affected, values));
                }
            }
            debug_assert!(generated.next().is_none());
            next.push(cursor..cursor + len);
            cursor += len;
        }
        TileUpdate::Patch(
            changes,
            RuleOrder {
                ids: self.rules.iter().rev().map(|r| r.uid).collect(),
                ranges: next,
            },
        )
    }

    fn render(
        &self,
        area: Option<&[[i32; 4]]>,
        previous: Option<&RuleOrder>,
    ) -> Result<TileUpdate> {
        let area = area.filter(|_| self.li["autoLayerTiles"].is_array());
        // LDtk expands incremental updates by its maximum supported pattern radius.
        let padding = if area.is_some() {
            MAX_PATTERN_SIZE / 2
        } else {
            0
        };
        let full_layer = [[0, 0, self.width, self.height]];
        let bounds = area.unwrap_or(&full_layer).iter().map(|&[x, y, w, h]| {
            [
                x.saturating_sub(padding).max(0),
                y.saturating_sub(padding).max(0),
                x.saturating_add(w).saturating_add(padding).min(self.width),
                y.saturating_add(h).saturating_add(padding).min(self.height),
            ]
        });
        let region = CellRegion::new(bounds.clone());
        let mut locked = CellLocks::new(area.is_none(), (self.width * self.height) as usize);
        self.lock_blockers(&region, &mut locked);
        let areas = self.source_areas(bounds);
        let ordered = area.and_then(|_| self.ordered_ranges(&region, previous));
        let mut preserved: BTreeMap<i32, AutoTilesByCell> = BTreeMap::new();
        if area.is_some() && ordered.is_none() {
            let width = self.width.max(1);
            for (index, tile) in arr(&self.li["autoLayerTiles"]).iter().enumerate() {
                let data = &tile["d"];
                let uid = data[0].as_i64().unwrap_or(-1) as i32;
                let id = data[1].as_i64().unwrap_or(-1) as i32;
                let x = id % width;
                let y = id / width;
                if !region.contains(x, y) {
                    preserved
                        .entry(uid)
                        .or_default()
                        .entry(id)
                        .or_default()
                        .push(AutoTile::Retained(index));
                }
            }
        }
        let mut output = Vec::with_capacity(self.rules.len());
        let opaque = self.atlas["cachedPixelData"]["opaqueTiles"]
            .as_str()
            .unwrap_or("")
            .as_bytes();
        for r in &self.rules {
            let mut cells = preserved.remove(&r.uid).unwrap_or_default();
            let j = r.json;
            let chance = float(j, "chance", 1.);
            let Some(required) = r
                .required_areas(&areas)
                .filter(|_| !r.rects.is_empty() && chance > 0.)
            else {
                output.push(cells);
                continue;
            };
            let xm = int(j, "xModulo", 1);
            let ym = int(j, "yModulo", 1);
            let x_offset = int(j, "xOffset", 0).rem_euclid(xm);
            let y_offset = int(j, "yOffset", 0).rem_euclid(ym);
            let checker = match j["checker"].as_str().unwrap_or("None") {
                _ if xm == 1 && ym == 1 => "None",
                "Horizontal" if xm == 1 => "Vertical",
                "Vertical" if ym == 1 => "Horizontal",
                mode => mode,
            };
            let perlin_active = flag(j, "perlinActive", false);
            let break_on_match = flag(j, "breakOnMatch", false);
            let lock_on_opaque = r.alpha >= 1.
                && [
                    "tileXOffset",
                    "tileYOffset",
                    "tileRandomXMin",
                    "tileRandomXMax",
                    "tileRandomYMin",
                    "tileRandomYMax",
                ]
                .iter()
                .all(|k| int(j, k, 0) == 0);
            for (y, span) in region.spans() {
                if checker != "Vertical" && (y - y_offset) % ym != 0 {
                    continue;
                }
                for x in span {
                    let id = x + y * self.width;
                    if locked.contains(id)
                        // The center is invariant under all four flips.
                        || (r.center != 0 && !self.matches_value(r,x,y,r.center))
                        || !Self::relevant(&required, r.size / 2, x, y)
                    {
                        continue;
                    }
                    if (checker == "Vertical" && (y + (x / xm) % 2) % ym != 0)
                        || (checker != "Horizontal" && (x - x_offset) % xm != 0)
                        || (checker == "Horizontal" && (x + (y / ym) % 2) % xm != 0)
                    {
                        continue;
                    }
                    if chance < 1.
                        && noise::random(self.seed as f64 + r.uid as f64, x, y, 100) as f64
                            >= chance * 100.
                    {
                        continue;
                    }
                    if perlin_active && auto_rule_perlin_value(self.seed, [x, y], j) < 0. {
                        continue;
                    }
                    let mut tiles = Vec::new();
                    for flips in 0..4 {
                        if (flips & 1 != 0 && !r.flip_x)
                            || (flips & 2 != 0 && !r.flip_y)
                            || !self.matches(r, x, y, flips)
                        {
                            continue;
                        }
                        self.add_tiles(r, x, y, flips, &mut tiles)?;
                        if break_on_match {
                            break;
                        }
                    }
                    if !tiles.is_empty() {
                        if break_on_match
                            || (lock_on_opaque
                                && tiles.iter().any(|tile| {
                                    opaque.get(tile["t"].as_u64().unwrap_or(u64::MAX) as usize)
                                        == Some(&b'1')
                                }))
                        {
                            locked.insert(id);
                        }
                        cells.insert(id, tiles.into_iter().map(AutoTile::Generated).collect());
                    }
                }
            }
            output.push(cells);
        }
        Ok(match ordered {
            Some(ranges) => self.patch_rows(&region, ranges, output),
            None => TileUpdate::Replace(output),
        })
    }
    fn add_tiles(&self, r: &Rule, x: i32, y: i32, flips: i32, out: &mut Vec<Value>) -> Result<()> {
        let j = r.json;
        let seed = self.seed as f64 + r.uid as f64;
        let rect =
            &r.rects[noise::random(seed + flips as f64, x, y, r.rects.len() as i32) as usize];
        let ids = rect.iter().flatten().copied();
        // Single-tile rules have no stamp bounds or pivot to compute.
        let (left, right, top, bottom) = if r.stamp {
            ids.clone()
                .fold((i32::MAX, 0, i32::MAX, 0), |(l, r, t, b), tid| {
                    let tx = tid % self.atlas_width;
                    let ty = tid / self.atlas_width;
                    (l.min(tx), r.max(tx), t.min(ty), b.max(ty))
                })
        } else {
            (0, 0, 0, 0)
        };
        let dx = if flips & 1 == 0 { 1_i64 } else { -1_i64 };
        let dy = if flips & 2 == 0 { 1_i64 } else { -1_i64 };
        let [random_x, random_y] = r.random_span;
        let ox = (r.tile_offset[0]
            + i64::from(noise::random(seed + f64::from(flips), x, y, random_x)))
            * dx;
        let oy = (r.tile_offset[1] + i64::from(noise::random(seed + 1., x, y, random_y))) * dy;
        let padding = self.atlas_padding;
        let stride = self.atlas_stride;
        let grid = i64::from(self.grid_size);
        let coordinate = |value| {
            i32::try_from(value)
                .map_err(|_| Error::Invalid("auto-layer tile coordinate exceeds i32 range".into()))
        };
        for tid in ids {
            let tx = tid % self.atlas_width;
            let ty = tid / self.atlas_width;
            let sx = if r.stamp {
                ((tx - left) as f64 - float(j, "pivotX", 0.) * (right - left) as f64
                    + float(self.ld, "tilePivotX", 0.))
                    * self.grid_size as f64
            } else {
                0.
            };
            let sy = if r.stamp {
                ((ty - top) as f64 - float(j, "pivotY", 0.) * (bottom - top) as f64
                    + float(self.ld, "tilePivotY", 0.))
                    * self.grid_size as f64
            } else {
                0.
            };
            let px = [
                coordinate(i64::from(x) * grid + i64::from(sx as i32) * dx + ox)?,
                coordinate(i64::from(y) * grid + i64::from(sy as i32) * dy + oy)?,
            ];
            let src = [
                coordinate(padding + i64::from(tx) * stride)?,
                coordinate(padding + i64::from(ty) * stride)?,
            ];
            out.push(json!({
                "px":px,"src":src,"f":flips,"t":tid,"d":[r.uid,x+y*self.width],
                "a":number(r.alpha)
            }));
        }
        Ok(())
    }
}
