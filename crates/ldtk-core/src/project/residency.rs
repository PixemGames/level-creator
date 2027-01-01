//! Defer the large, regular tile buffers of modern external levels. Keep the
//! original bytes in memory so a subsequent disk edit cannot leak into an open
//! project. The index contains all fields, entities and layer metadata.
use super::{LevelKey, OutputCompatibility, Project};
use crate::autotile::RuleOrder;
use crate::history::buffers::{FIELDS as BUFFERS, Journal};
use serde::Deserialize;
use serde_json::{Value, value::RawValue};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{
    Arc, OnceLock,
    atomic::{AtomicBool, Ordering},
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct External<'a> {
    #[serde(borrow)]
    layer_instances: Vec<Layer<'a>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Layer<'a> {
    #[serde(borrow)]
    int_grid_csv: &'a RawValue,
    #[serde(borrow)]
    grid_tiles: &'a RawValue,
    #[serde(borrow)]
    auto_layer_tiles: &'a RawValue,
}

// A non-standard tile must go through the regular JSON loader and migration.
// Checking numeric fields here also covers the editor's broken-cache repair.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Tile<D> {
    d: D,
    a: f64,
    px: [i32; 2],
    src: [i32; 2],
    t: i32,
    #[serde(rename = "f")]
    _f: i64,
}

/// Data used by the LDtk world renderer. The editable tile JSON stays packed.
#[derive(Debug)]
pub struct WorldLayer {
    pub cells: Vec<i32>,
    pub manual: Vec<WorldTile>,
    pub generated: Vec<WorldTile>,
    // Only unordered caches depend on the grid where disjointness was checked.
    pub(crate) disjoint_grid: Option<i64>,
    raw: [Arc<RawValue>; 3],
}

impl WorldLayer {
    /// Authored tiles retain flip and opacity, which the overview omits.
    /// Decode only this layer, leaving the cell grid and auto tiles packed.
    pub fn authored_tiles(&self) -> Value {
        serde_json::from_str(self.raw[1].get()).expect("validated gridTiles")
    }

    /// Rule order needs the rule and cell IDs omitted from the world overview.
    pub(crate) fn generated_tiles(&self) -> Vec<Value> {
        if self.generated.is_empty() {
            return Vec::new();
        }
        serde_json::from_str(self.raw[2].get()).expect("validated autoLayerTiles")
    }
}

#[derive(Debug)]
pub struct WorldTile {
    pub px: [i32; 2],
    pub src: [i32; 2],
    pub id: i32,
}

impl<D> From<Tile<D>> for WorldTile {
    fn from(tile: Tile<D>) -> Self {
        Self {
            px: tile.px,
            src: tile.src,
            id: tile.t,
        }
    }
}

#[derive(Clone, Debug)]
pub(super) struct Revision {
    pub summary: Value,
    source: Option<Arc<Vec<WorldLayer>>>,
    // Shared with undo and background save snapshots until the metadata changes.
    targets: OnceLock<Arc<BTreeSet<String>>>,
    pub(super) resource_paths: OnceLock<Arc<[String]>>,
}

impl Revision {
    pub fn plain(summary: Value) -> Arc<Self> {
        Arc::new(Self {
            summary,
            source: None,
            targets: OnceLock::new(),
            resource_paths: OnceLock::new(),
        })
    }

    pub fn read(
        project: &Project,
        bytes: &[u8],
        compatibility: Option<&OutputCompatibility>,
    ) -> serde_json::Result<Arc<Self>> {
        if let Some(output) = compatibility
            && let Some(revision) = index(project, bytes, output)
        {
            return Ok(revision);
        }
        serde_json::from_slice(bytes).map(Self::plain)
    }

    pub fn deferred(&self) -> bool {
        self.source.is_some()
    }

    fn expand(&self, include_auto: bool) -> Value {
        let source = self.source.as_ref().expect("deferred level");
        let mut result = self.summary.clone();
        for (layer, original) in result["layerInstances"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .zip(source.iter())
        {
            for (field, data) in BUFFERS.into_iter().zip(&original.raw) {
                if include_auto || field != "autoLayerTiles" {
                    layer[field] = serde_json::from_str(data.get()).expect("validated tile array");
                }
            }
        }
        result
    }
}

impl Project {
    pub(crate) fn reference_targets(&self, key: LevelKey) -> Cow<'_, BTreeSet<String>> {
        let stub = self.level_stub(key).expect("enumerated level");
        if let Some(rel) = stub["externalRelPath"].as_str() {
            let revision = &self.external_levels.0[rel].revision;
            Cow::Borrowed(
                revision.targets.get_or_init(|| {
                    Arc::new(crate::workflow::reference_targets(&revision.summary))
                }),
            )
        } else {
            Cow::Owned(crate::workflow::reference_targets(stub))
        }
    }

    pub(crate) fn auto_order(&self, key: LevelKey, index: usize) -> Option<&RuleOrder> {
        let rel = self.level_stub(key)?["externalRelPath"].as_str()?;
        self.external_levels
            .0
            .get(rel)?
            .auto_orders
            .iter()
            .find(|(i, _)| *i == index)
            .map(|(_, order)| order)
    }

    pub(crate) fn set_auto_orders(&mut self, key: LevelKey, orders: Vec<(usize, RuleOrder)>) {
        if let Some(rel) = self
            .level_stub(key)
            .and_then(|l| l["externalRelPath"].as_str())
            .map(str::to_owned)
            && let Some(doc) = self.external_levels.0.get_mut(&rel)
        {
            doc.auto_orders = orders;
        }
    }

    pub(crate) fn paint_journal(&self, key: LevelKey, uids: &BTreeSet<i64>) -> Option<Journal> {
        let rel = self.level_stub(key)?["externalRelPath"].as_str()?;
        let doc = self.external_levels.0.get(rel)?;
        if let Some(journal) = doc.journal.get() {
            return journal.covers(uids).then(|| journal.clone());
        }
        let layers = doc.value()["layerInstances"].as_array()?;
        let selected = layers.iter().enumerate().filter(|(_, layer)| {
            layer["layerDefUid"]
                .as_i64()
                .is_some_and(|uid| uids.contains(&uid))
        });
        if !selected.clone().any(|(_, layer)| {
            layer["intGridCsv"]
                .as_array()
                .is_some_and(|cells| cells.len() >= 1024)
        }) {
            return None;
        }
        let mut base = BTreeMap::new();
        for (index, layer) in selected {
            let uid = layer["layerDefUid"].as_i64()?;
            for (field_index, field) in BUFFERS.into_iter().enumerate() {
                layer[field].as_array()?;
                let raw = if let Some(source) = &doc.revision.source {
                    source.get(index)?.raw[field_index].clone()
                } else {
                    serde_json::value::to_raw_value(&layer[field]).ok()?.into()
                };
                if base.insert((uid, field), raw).is_some() {
                    return None;
                }
            }
        }
        let journal = Journal::new(base);
        let journal = doc.journal.get_or_init(|| journal);
        journal.covers(uids).then(|| journal.clone())
    }

    // Only source writes and evaluated auto-layer splices may use this path.
    // All other mutable accesses discard the cached version before editing.
    pub(crate) fn paint_buffers_mut(
        &mut self,
        key: LevelKey,
    ) -> Option<(&mut Value, Option<&mut Journal>)> {
        if let Some(rel) = self.level_stub(key)?["externalRelPath"]
            .as_str()
            .map(str::to_owned)
        {
            let doc = self.external_levels.0.get_mut(&rel)?;
            if doc.journal.get().is_some_and(Journal::full) {
                doc.journal.take();
            }
            doc.expand_for_edit();
            Some((
                &mut Arc::make_mut(&mut doc.revision).summary,
                doc.journal.get_mut(),
            ))
        } else {
            Some((self.level_stub_mut(key)?, None))
        }
    }

    /// In the same order as level_summary's layers. Inline and changed buffers
    /// are already editable and should be rendered from their normal JSON.
    pub fn world_layers(&self, key: LevelKey) -> Option<&[WorldLayer]> {
        let rel = self.level_stub(key)?["externalRelPath"].as_str()?;
        self.external_levels
            .0
            .get(rel)?
            .revision
            .source
            .as_ref()
            .map(|layers| layers.as_slice())
    }

    /// Duplicate all layer data without installing another copy in the source view cache.
    pub(crate) fn clone_level_data(&self, key: LevelKey) -> Option<Value> {
        let stub = self.level_stub(key)?;
        if let Some(rel) = stub["externalRelPath"].as_str() {
            return Some(self.external_levels.0.get(rel)?.for_output().into_owned());
        }
        Some(stub.clone())
    }

    /// A transient read of authored data for change reports. Generated auto
    /// tiles may be omitted. Scanning the world does not populate the view cache.
    pub fn authored_level(&self, key: LevelKey) -> Option<Cow<'_, Value>> {
        let stub = self.level_stub(key)?;
        if let Some(rel) = stub["externalRelPath"].as_str() {
            let doc = self.external_levels.0.get(rel)?;
            if doc.revision.deferred() {
                return Some(Cow::Owned(doc.revision.expand(false)));
            }
            return Some(Cow::Borrowed(doc.summary()));
        }
        Some(Cow::Borrowed(stub))
    }
}

pub(super) fn index(
    project: &Project,
    bytes: &[u8],
    output: &OutputCompatibility,
) -> Option<Arc<Revision>> {
    if output.legacy_int_grid {
        return None;
    }
    let raw: External = serde_json::from_slice(bytes).ok()?;
    let mut metadata = Vec::new();
    let mut cursor = 0;
    for layer in &raw.layer_instances {
        // RawValue borrows exact slices from the input. Keep all other bytes
        // verbatim, including unknown fields and their JSON key order.
        let mut arrays = [layer.int_grid_csv, layer.grid_tiles, layer.auto_layer_tiles];
        arrays.sort_by_key(|value| value.get().as_ptr());
        for field in arrays {
            let start = field.get().as_ptr().addr() - bytes.as_ptr().addr();
            metadata.extend_from_slice(&bytes[cursor..start]);
            metadata.extend_from_slice(b"[]");
            cursor = start + field.get().len();
        }
    }
    metadata.extend_from_slice(&bytes[cursor..]);
    let summary: Value = serde_json::from_slice(&metadata).ok()?;
    let mut buffers = Vec::with_capacity(raw.layer_instances.len());
    for (layer, data) in summary["layerInstances"]
        .as_array()?
        .iter()
        .zip(raw.layer_instances)
    {
        if layer.get("intGrid").is_some()
            || ["pxOffsetX", "pxOffsetY"]
                .iter()
                .any(|k| layer[*k].as_i64().unwrap_or(0) != 0)
        {
            return None;
        }
        let cells = serde_json::from_str(data.int_grid_csv.get()).ok()?;
        // Manual tiles use [cell] or the older [cell, tile]. Only generated
        // tiles use [rule, cell] and require cache ordering checks.
        let manual: Vec<Tile<Vec<i64>>> = serde_json::from_str(data.grid_tiles.get()).ok()?;
        if manual.iter().any(|tile| !matches!(tile.d.len(), 1 | 2)) {
            return None;
        }
        let tiles: Vec<Tile<[i64; 2]>> = serde_json::from_str(data.auto_layer_tiles.get()).ok()?;
        let mut disjoint_grid = None;
        if !tiles.is_empty() {
            let uid = layer["layerDefUid"].as_i64()?;
            let definition = project.layer_def(uid)?;
            // A biome field can change during field migration, changing rule order.
            if !definition["biomeFieldUid"].is_null() {
                return None;
            }
            let order = project.cached_rule_order(&summary, layer, definition)?;
            let mut previous = (0, i64::MIN);
            let mut ordered = true;
            for tile in &tiles {
                let [rule, cell] = tile.d;
                let key = (*order.get(&rule)?, cell);
                ordered &= key >= previous;
                if output
                    .auto_rule_alpha
                    .get(&(uid, rule))
                    .is_some_and(|a| a.as_f64() != Some(tile.a))
                {
                    return None;
                }
                previous = key;
            }
            if !ordered {
                let positions = tiles.iter().map(|tile| Some(tile.px.map(i64::from)));
                disjoint_grid = Some(project.disjoint_tile_grid(layer, positions)?);
            }
        }
        buffers.push(WorldLayer {
            cells,
            manual: manual.into_iter().map(WorldTile::from).collect(),
            generated: tiles.into_iter().map(WorldTile::from).collect(),
            disjoint_grid,
            raw: [
                data.int_grid_csv.to_owned().into(),
                data.grid_tiles.to_owned().into(),
                data.auto_layer_tiles.to_owned().into(),
            ],
        });
    }
    Some(Arc::new(Revision {
        summary,
        source: Some(Arc::new(buffers)),
        targets: OnceLock::new(),
        resource_paths: OnceLock::new(),
    }))
}

// The cache belongs to a view, not a revision. Eviction never invalidates
// save fingerprints, undo snapshots or a concurrent background save.
#[derive(Debug)]
pub(super) struct Document {
    pub revision: Arc<Revision>,
    decoded: OnceLock<Arc<Value>>,
    accessed: AtomicBool,
    idle: bool,
    auto_orders: Vec<(usize, RuleOrder)>,
    journal: OnceLock<Journal>,
}

impl From<Arc<Revision>> for Document {
    fn from(revision: Arc<Revision>) -> Self {
        Self {
            revision,
            decoded: OnceLock::new(),
            accessed: AtomicBool::new(false),
            idle: false,
            auto_orders: Vec::new(),
            journal: OnceLock::new(),
        }
    }
}

impl Clone for Document {
    fn clone(&self) -> Self {
        Self {
            revision: self.revision.clone(),
            decoded: self.decoded.clone(),
            accessed: AtomicBool::new(false),
            idle: false,
            auto_orders: Vec::new(),
            journal: OnceLock::new(),
        }
    }
}

impl PartialEq for Document {
    fn eq(&self, other: &Self) -> bool {
        if Arc::ptr_eq(&self.revision, &other.revision) {
            return true;
        }
        match (&self.revision.source, &other.revision.source) {
            (Some(a), Some(b)) => {
                if self.summary() != other.summary() {
                    return false;
                }
                // Independent loads often have byte-identical buffers. Different
                // whitespace still requires a semantic comparison below.
                if Arc::ptr_eq(a, b)
                    || (a.len() == b.len()
                        && a.iter().zip(b.iter()).all(|(left, right)| {
                            left.raw
                                .iter()
                                .zip(&right.raw)
                                .all(|(x, y)| x.get() == y.get())
                        }))
                {
                    return true;
                }
            }
            (None, None) => return self.summary() == other.summary(),
            _ => {}
        }
        // Comparing snapshots must not pin every level in either open project.
        self.for_output() == other.for_output()
    }
}
impl Eq for Document {}

impl Document {
    pub fn shares_buffers(&self, other: &Self) -> bool {
        matches!((&self.revision.source, &other.revision.source),
            (Some(a), Some(b)) if Arc::ptr_eq(a,b))
    }

    pub fn summary(&self) -> &Value {
        &self.revision.summary
    }

    pub fn value(&self) -> &Value {
        if self.revision.deferred() {
            self.accessed.store(true, Ordering::Relaxed);
            self.decoded
                .get_or_init(|| Arc::new(self.revision.expand(true)))
        } else {
            self.summary()
        }
    }

    // Restricted to passes which preserve layer order and all three buffers.
    pub fn summary_mut(&mut self) -> &mut Value {
        self.decoded.take();
        let revision = Arc::make_mut(&mut self.revision);
        revision.targets.take();
        revision.resource_paths.take();
        &mut revision.summary
    }

    // Serialization should not populate the UI cache when a migration or
    // Save As needs to rewrite many offscreen levels at once.
    pub fn for_output(&self) -> Cow<'_, Value> {
        if self.revision.deferred() && self.decoded.get().is_none() {
            Cow::Owned(self.revision.expand(true))
        } else {
            Cow::Borrowed(self.value())
        }
    }

    pub fn edit(&mut self) -> &mut Value {
        self.journal.take();
        self.auto_orders.clear();
        self.expand_for_edit();
        self.summary_mut()
    }

    fn expand_for_edit(&mut self) {
        if self.revision.deferred() {
            let full = self
                .decoded
                .take()
                .map(Arc::unwrap_or_clone)
                .unwrap_or_else(|| self.revision.expand(true));
            self.revision = Revision::plain(full);
        }
    }

    pub fn into_value(mut self) -> Value {
        self.edit();
        Arc::unwrap_or_clone(self.revision).summary
    }

    pub fn mark_idle(&mut self) {
        self.idle = self.decoded.get().is_some() && !self.accessed.swap(false, Ordering::Relaxed);
    }

    pub fn release_unused(&mut self) -> bool {
        self.idle && !self.accessed.load(Ordering::Relaxed) && self.decoded.take().is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::Document;
    use crate::{Error, History, LevelKey, Project};
    use serde_json::json;
    use std::{
        fs,
        path::{Path, PathBuf},
    };

    const FIRST: LevelKey = LevelKey {
        world: None,
        level: 0,
    };
    const LAST: LevelKey = LevelKey {
        world: None,
        level: 2,
    };

    fn fixture(dir: &Path) -> PathBuf {
        let path = dir.join("world.ldtk");
        let mut p = Project::new();
        p.add_layer("Solid", "IntGrid", 16).unwrap();
        p.add_layer("Actors", "Entities", 16).unwrap();
        let actor = p.add_entity_def("Miner", 16, 16).unwrap();
        p.add_level(None, "Middle", 256, 256).unwrap();
        p.add_level(None, "Last", 256, 256).unwrap();
        for key in p.level_keys() {
            p.add_entity(key, 0, actor, 16, 16).unwrap();
            p.paint_int_grid(key, 1, 1, 0, 1).unwrap();
        }
        p.set_external_levels(true).unwrap();
        p.save(&path).unwrap();
        path
    }

    fn rel(p: &Project, key: LevelKey) -> &str {
        p.level_stub(key).unwrap()["externalRelPath"]
            .as_str()
            .unwrap()
    }
    fn document(p: &Project, key: LevelKey) -> &Document {
        &p.external_levels.0[rel(p, key)]
    }

    fn assert_cold(p: &Project) {
        for key in p.level_keys() {
            let doc = document(p, key);
            assert!(doc.revision.deferred(), "unpacked {key:?}");
            assert!(doc.decoded.get().is_none(), "cached {key:?}");
        }
    }

    #[test]
    fn duplicate_external_level_keeps_the_source_packed() {
        let dir = tempfile::tempdir().unwrap();
        let path = fixture(dir.path());
        let mut p = Project::load(&path).unwrap();
        // Linear layouts do not replace the source's neighbours after insertion.
        p.json["worldLayout"] = json!("LinearHorizontal");
        p.refresh_derived_data().unwrap();
        assert_cold(&p);
        let copy = p.duplicate_level(LAST, "NewRoom").unwrap();
        assert!(document(&p, LAST).decoded.get().is_none());
        assert_eq!(p.layer(copy, 1).unwrap()["intGridCsv"][1], 1);
        p.paint_int_grid(copy, 1, 1, 0, 0).unwrap();
        p.save(&path).unwrap();
        let disk = Project::load(&path).unwrap();
        assert_eq!(disk.layer(LAST, 1).unwrap()["intGridCsv"][1], 1);
        assert_eq!(disk.layer(copy, 1).unwrap()["intGridCsv"][1], 0);
    }

    #[test]
    fn duplicate_external_world_retargets_links_and_preserves_source_levels() {
        let dir = tempfile::tempdir().unwrap();
        let path = fixture(dir.path());
        let mut p = Project::load(&path).unwrap();
        let field = p
            .add_field_definition(None, "Next", "EntityRef", false)
            .unwrap();
        let target = p.layer_summary(LAST, 0).unwrap()["entityInstances"][0]["iid"].clone();
        p.set_field_value(FIRST, None, field, target.clone())
            .unwrap();
        let existing = p.add_world("Another").unwrap();
        p.add_level(Some(existing), "Last_copy", 64, 64).unwrap();
        p.save(&path).unwrap();
        let mut p = Project::load(&path).unwrap();
        let copy = p.duplicate_world(0, "Duplicate").unwrap();
        let owner = LevelKey {
            world: Some(copy),
            ..FIRST
        };
        let dest = LevelKey {
            world: Some(copy),
            ..LAST
        };
        let original = LevelKey {
            world: Some(0),
            ..FIRST
        };
        assert_eq!(p.level_summary(dest).unwrap()["identifier"], "Last_copy2");
        assert!(document(&p, original).decoded.get().is_none());
        p.save(&path).unwrap();
        let disk = Project::load(&path).unwrap();
        let copied_target = &disk.layer(dest, 0).unwrap()["entityInstances"][0]["iid"];
        assert_ne!(*copied_target, target);
        let link = &disk.level(owner).unwrap()["fieldInstances"][0]["__value"];
        assert_eq!(link["entityIid"], *copied_target);
        assert_eq!(link["worldIid"], disk.json["worlds"][copy]["iid"]);
        assert_eq!(link["levelIid"], disk.level(dest).unwrap()["iid"]);
        assert_eq!(
            disk.level(original).unwrap()["fieldInstances"][0]["__value"]["entityIid"],
            target
        );
        assert_eq!(disk.layer(dest, 1).unwrap()["intGridCsv"][1], 1);
    }

    #[test]
    fn comparing_independent_documents_does_not_fill_view_caches() {
        let dir = tempfile::tempdir().unwrap();
        let path = fixture(dir.path());
        let p = Project::load(&path).unwrap();
        let other = Project::load(&path).unwrap();
        assert_eq!(p.external_levels, other.external_levels);
        assert_cold(&p);
        assert_cold(&other);
        let last = dir.path().join(rel(&p, LAST));
        let compact: serde_json::Value = serde_json::from_slice(&fs::read(&last).unwrap()).unwrap();
        fs::write(last, compact.to_string()).unwrap();
        let mut other = Project::load(&path).unwrap();
        assert_eq!(p.external_levels, other.external_levels);
        assert_cold(&p);
        assert_cold(&other);
        other.paint_int_grid(LAST, 1, 1, 0, 0).unwrap();
        assert_ne!(p.external_levels, other.external_levels);
        assert_cold(&p);
    }

    #[test]
    fn playtest_history_leaves_external_tiles_packed() {
        let dir = tempfile::tempdir().unwrap();
        let path = fixture(dir.path());
        let mut p = Project::load(&path).unwrap();
        let mut history = History::default();
        let point = Some([32, 64]);
        history.begin(&p, LAST);
        p.set_playtest_position(LAST, point).unwrap();
        assert!(history.commit(&p));
        assert!(history.can_undo_level(&p, LAST));
        assert!(!history.can_undo_level(&p, FIRST));
        assert_eq!(history.level_change_bounds(&p, LAST, false), None);
        assert_cold(&p);
        assert!(history.undo_level(&mut p, LAST));
        assert!(history.can_redo_level(&p, LAST));
        assert_eq!(
            Project::playtest_position(p.level_summary(LAST).unwrap()),
            None
        );
        assert_cold(&p);
        assert!(history.redo_level(&mut p, LAST));
        assert_eq!(
            Project::playtest_position(p.level_summary(LAST).unwrap()),
            point
        );
        assert_cold(&p);
    }

    #[test]
    fn palette_change_expands_only_levels_that_need_repainting() {
        let dir = tempfile::tempdir().unwrap();
        let path = fixture(dir.path());
        let mut p = Project::load(&path).unwrap();
        let layer = &mut p.json["defs"]["layers"][1];
        let uid = layer["uid"].as_i64().unwrap();
        let mut first = layer["intGridValues"][0].clone();
        layer["intGridValues"]
            .as_array_mut()
            .unwrap()
            .push(json!({"value":2,"color":"#FF0000","groupUid":0}));
        p.paint_int_grid(LAST, 1, 2, 0, 2).unwrap();
        p.save(&path).unwrap();
        let mut p = Project::load(&path).unwrap();
        first["color"] = json!("#123456");
        p.update_layer_properties(uid, &json!({"intGridValues":[first]}))
            .unwrap();
        for key in p.level_keys().into_iter().filter(|key| *key != LAST) {
            assert!(document(&p, key).revision.deferred());
            assert!(document(&p, key).decoded.get().is_none());
        }
        p.save(&path).unwrap();
        let reopened = Project::load(&path).unwrap();
        assert_eq!(
            reopened.json["defs"]["layers"][1]["intGridValues"][0],
            first
        );
        for key in reopened.level_keys() {
            let cells = &reopened.layer(key, 1).unwrap()["intGridCsv"];
            assert_eq!(cells[1], 1);
            assert_eq!(cells[2], 0);
        }
    }

    #[test]
    fn external_enum_sync_changes_fields_without_unpacking_terrain() {
        let dir = tempfile::tempdir().unwrap();
        let path = fixture(dir.path());
        let source = dir.path().join("mood.json");
        fs::write(&source, r#"{"Mood":["Calm","Happy"]}"#).unwrap();
        let mut p = Project::load(&path).unwrap();
        p.sync_external_enums(&source).unwrap();
        let field = p
            .add_field_definition(None, "States", "ExternEnum.Mood", true)
            .unwrap();
        p.set_field_value(LAST, None, field, json!(["Happy", "Calm"]))
            .unwrap();
        p.save(&path).unwrap();
        let mut p = Project::load(&path).unwrap();
        let before = p.clone();
        fs::write(&source, r#"{"State":["Calm","Joyful"]}"#).unwrap();
        let renames = std::collections::BTreeMap::from([
            ("Mood".into(), "State".into()),
            ("Mood.Happy".into(), "Joyful".into()),
        ]);
        assert!(
            p.apply_external_enum_sync(&source, &renames, false)
                .unwrap()
                .applied
        );
        assert_cold(&p);
        for key in p.level_keys() {
            assert!(document(&p, key).shares_buffers(document(&before, key)));
        }
        p.save(&path).unwrap();
        let reopened = Project::load(&path).unwrap();
        let level = reopened.level(LAST).unwrap();
        let states = &level["fieldInstances"][0];
        assert_eq!(states["__type"], "Array<ExternEnum.State>");
        assert_eq!(states["__value"], json!(["Joyful", "Calm"]));
        assert_eq!(states["realEditorValues"][0]["params"][0], "Joyful");
        assert_eq!(level["layerInstances"][1]["intGridCsv"][1], 1);
    }

    #[test]
    fn changing_identifier_style_keeps_external_tile_buffers_cold() {
        let dir = tempfile::tempdir().unwrap();
        let path = fixture(dir.path());
        let mut p = Project::load(&path).unwrap();
        p.add_enum_definition("Mood", &["Happy"]).unwrap();
        let field = p
            .add_field_definition(None, "Mood", "LocalEnum.Mood", false)
            .unwrap();
        p.set_field_value(LAST, None, field, json!("Happy"))
            .unwrap();
        p.save(&path).unwrap();
        let mut p = Project::load(&path).unwrap();
        let before = p.clone();
        assert_cold(&p);
        p.apply_identifier_style("Lowercase").unwrap();
        assert_cold(&p);
        p.save(&path).unwrap();
        assert_cold(&p);
        let reopened = Project::load(&path).unwrap();
        for key in p.level_keys() {
            assert!(document(&p, key).shares_buffers(document(&before, key)));
            let layers = &reopened.level(key).unwrap()["layerInstances"];
            assert_eq!(layers[0]["entityInstances"][0]["__identifier"], "miner");
            assert_eq!(layers[1]["__identifier"], "solid");
            assert_eq!(layers[1]["intGridCsv"][1], 1);
        }
        let last = reopened.level(LAST).unwrap();
        assert_eq!(last["identifier"], "last");
        assert_eq!(last["fieldInstances"][0]["__value"], "happy");
    }

    #[test]
    fn save_as_rebases_paths_without_unpacking_external_levels() {
        let dir = tempfile::tempdir().unwrap();
        let path = fixture(dir.path());
        let mut p = Project::load(&path).unwrap();
        p.level_summary_mut(LAST).unwrap()["bgRelPath"] = json!("art/cave.png");
        p.save(&path).unwrap();
        let mut p = Project::load(&path).unwrap();
        let before = p.clone();
        let original = dir.path().join(rel(&p, LAST));
        let bytes = fs::read(&original).unwrap();
        let target = dir.path().join("copy");
        fs::create_dir(&target).unwrap();
        let copy = target.join("new.ldtk");
        p.save(&copy).unwrap();
        assert_cold(&p);
        assert!(p.level_revision(FIRST) == before.level_revision(FIRST));
        assert!(document(&p, LAST).shares_buffers(document(&before, LAST)));
        assert_eq!(fs::read(original).unwrap(), bytes);
        assert_eq!(
            fs::read(target.join(rel(&p, FIRST))).unwrap(),
            fs::read(dir.path().join(rel(&before, FIRST))).unwrap()
        );
        let reopened = Project::load(&copy).unwrap();
        assert_eq!(
            reopened.level_summary(LAST).unwrap()["bgRelPath"],
            "../art/cave.png"
        );
        assert_eq!(reopened.layer(LAST, 1).unwrap()["intGridCsv"][1], 1);
        assert_eq!(reopened.iter_entities().count(), 3);
    }

    #[test]
    fn rename_and_recovery_keep_untouched_tile_buffers_cold() {
        let dir = tempfile::tempdir().unwrap();
        let path = fixture(dir.path());
        let mut p = Project::load(&path).unwrap();
        p.level_summary_mut(LAST).unwrap()["bgRelPath"] = json!("world/art.png");
        p.rename_project("renamed").unwrap();
        assert_cold(&p);
        assert_eq!(
            p.level_summary(LAST).unwrap()["bgRelPath"],
            "renamed/art.png"
        );
        let recovery = p.write_crash_recovery(dir.path()).unwrap();
        let backup = Project::load_backup(&recovery, p.path.as_ref().unwrap()).unwrap();
        assert_cold(&backup);
        let bg = backup.level_summary(LAST).unwrap()["bgRelPath"]
            .as_str()
            .unwrap();
        assert_eq!(
            backup.make_absolute_file_path(bg).unwrap(),
            dir.path().join("renamed/art.png")
        );
        assert_eq!(backup.layer(LAST, 1).unwrap()["intGridCsv"][1], 1);
        assert_eq!(backup.iter_entities().count(), 3);
    }

    #[test]
    fn failed_crash_recovery_discards_staged_levels_and_keeps_the_previous_backup() {
        let dir = tempfile::tempdir().unwrap();
        let path = fixture(dir.path());
        let mut p = Project::load(&path).unwrap();
        let recovery = p.write_crash_recovery(dir.path()).unwrap();
        let backups = recovery.parent().unwrap().parent().unwrap();
        let entries = || fs::read_dir(backups).unwrap().count();
        let count = entries();
        let missing = rel(&p, LAST).to_owned();
        p.external_levels.remove(&missing);
        assert!(p.write_crash_recovery(dir.path()).is_err());
        assert_eq!(entries(), count);
        let backup = Project::load_backup(&recovery, &path).unwrap();
        assert_eq!(backup.iter_entities().count(), 3);
    }

    #[test]
    fn unordered_buffers_still_validate_all_tiles_and_rule_metadata() {
        let mut p = Project::new();
        p.add_layer("Walls", "IntGrid", 16).unwrap();
        let atlas = p.add_tileset(Path::new("tiles.png"), 16, 64, 64).unwrap();
        let def = &mut p.json["defs"]["layers"][0];
        def["tilesetDefUid"] = json!(atlas);
        def["autoRuleGroups"] = json!([{"uid":10,"active":true,"rules":[{"uid":11,"alpha":1}]}]);
        let mut level = p.level(FIRST).unwrap().clone();
        level["layerInstances"][0]["__tilesetDefUid"] = json!(atlas);
        level["layerInstances"][0]["autoLayerTiles"] = json!([
            {"d":[11,2],"px":[32,0],"src":[0,0],"t":0,"f":0,"a":1},
            {"d":[11,1],"px":[16,0],"src":[0,0],"t":0,"f":0,"a":1},
            {"d":[11,0],"px":[0,0],"src":[0,0],"t":0,"f":0,"a":1}
        ]);
        let output = super::OutputCompatibility::new(&p.json);
        let accepted = |data: &serde_json::Value| {
            super::index(&p, &serde_json::to_vec(data).unwrap(), &output).is_some()
        };
        assert!(accepted(&level));
        // The first two tiles already break rule order. A later bad tile must
        // still take the ordinary repair path.
        for (field, value) in [
            ("px", json!([16, 0])),
            ("px", json!([1, 0])),
            ("d", json!([99, 0])),
            ("d", json!([11])),
            ("a", json!(0.25)),
        ] {
            let mut invalid = level.clone();
            invalid["layerInstances"][0]["autoLayerTiles"][2][field] = value;
            assert!(!accepted(&invalid), "{field}");
        }
    }

    #[test]
    fn save_as_projects_changed_rule_alpha_on_deferred_tiles() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("world.ldtk");
        let mut p = Project::new();
        p.add_layer("Solid", "IntGrid", 16).unwrap();
        let atlas = p.add_tileset(Path::new("tiles.png"), 16, 64, 64).unwrap();
        let rule = atlas + 2;
        let def = &mut p.json["defs"]["layers"][0];
        def["tilesetDefUid"] = json!(atlas);
        def["autoRuleGroups"] =
            json!([{"uid":atlas+1,"active":true,"rules":[{"uid":rule,"alpha":1}]}]);
        p.layer_mut(FIRST, 0).unwrap()["autoLayerTiles"] =
            json!([{"px":[0,0],"src":[0,16],"t":4,"f":0,"d":[rule,0],"a":1}]);
        p.set_external_levels(true).unwrap();
        p.save(&path).unwrap();
        let mut p = Project::load(&path).unwrap();
        assert_cold(&p);
        p.json["defs"]["layers"][0]["autoRuleGroups"][0]["rules"][0]["alpha"] = json!(0.5);
        let target = dir.path().join("copy");
        fs::create_dir(&target).unwrap();
        let copy = target.join("new.ldtk");
        p.save(&copy).unwrap();
        assert_cold(&p);
        let alpha = |path: &Path| {
            Project::load(path).unwrap().layer(FIRST, 0).unwrap()["autoLayerTiles"][0]["a"].clone()
        };
        assert_eq!(alpha(&path), 1);
        assert_eq!(alpha(&copy), 0.5);

        // The previous save projected 0.5 without changing the packed input.
        // Reverting the rule must discard that output even with the same revision.
        p.json["defs"]["layers"][0]["autoRuleGroups"][0]["rules"][0]["alpha"] = json!(1);
        p.save(&copy).unwrap();
        assert_eq!(alpha(&copy), 1);

        // A real rule change must still remove stale tiles from a packed level.
        p.json["defs"]["layers"][0]["autoRuleGroups"] = json!([]);
        p.reconcile_cached_auto_tiles();
        assert_eq!(p.layer(FIRST, 0).unwrap()["autoLayerTiles"], json!([]));
    }

    #[test]
    fn copying_definitions_preserves_packed_tiles_and_existing_variants() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("world.ldtk");
        let mut p = Project::new();
        let ground = p.add_layer("Ground", "IntGrid", 16).unwrap();
        let atlas = p.add_tileset(Path::new("tiles.png"), 16, 64, 64).unwrap();
        let actor = p.add_entity_def("Actor", 16, 16).unwrap();
        let kind = p.add_enum_definition("Mood", &["Happy"]).unwrap();
        p.update_entity_definition(actor, &json!({"exportToToc":true}))
            .unwrap();
        p.layer_mut(FIRST, 0).unwrap()["seed"] = json!(701);
        p.update_layer_properties(ground, &json!({
            "tilesetDefUid":atlas,
            "autoRuleGroups":[{"uid":100,"active":true,"rules":[{
                "uid":101,"active":true,"size":1,"pattern":[1],"tileRectsIds":[[2],[3]],"chance":1
            }]}]
        })).unwrap();
        p.paint_int_grid(FIRST, 0, 0, 0, 1).unwrap();
        // An imported project can contain a different valid variant of the rule.
        let tile = &mut p.layer_mut(FIRST, 0).unwrap()["autoLayerTiles"][0];
        let variant = if tile["t"] == 2 { 3 } else { 2 };
        tile["t"] = json!(variant);
        tile["src"] = json!([variant * 16, 0]);
        p.set_external_levels(true).unwrap();
        p.save(&path).unwrap();
        let mut p = Project::load(&path).unwrap();
        assert_cold(&p);
        let before = p.clone();
        let level_path = dir.path().join(rel(&p, FIRST));
        let original = fs::read(&level_path).unwrap();
        for (list, uid, name) in [
            ("entities", actor, "ActorCopy"),
            ("enums", kind, "MoodCopy"),
            ("tilesets", atlas, "AtlasCopy"),
        ] {
            p.duplicate_definition(list, uid, name).unwrap();
            assert_cold(&p);
            let clip = p.copy_definition(list, uid).unwrap();
            p.paste_definition(&clip, Some(uid)).unwrap();
            assert_cold(&p);
        }
        assert_eq!(p.json["toc"].as_array().unwrap().len(), 3);
        assert!(document(&p, FIRST).shares_buffers(document(&before, FIRST)));
        p.save(&path).unwrap();
        assert_eq!(fs::read(level_path).unwrap(), original);
        let saved = Project::load(&path).unwrap();
        assert_eq!(
            saved.layer(FIRST, 0).unwrap()["autoLayerTiles"][0]["t"],
            variant
        );
    }

    #[test]
    fn entity_schema_edits_keep_external_tile_buffers_shared() {
        let dir = tempfile::tempdir().unwrap();
        let path = fixture(dir.path());
        let mut p = Project::load(&path).unwrap();
        let before = p.clone();
        let uid = p.json["defs"]["entities"][0]["uid"].as_i64().unwrap();
        p.update_entity_definition(uid, &json!({"width":32,"tags":["角色"]}))
            .unwrap();
        assert_cold(&p);
        let field = p
            .add_field_definition(Some(uid), "Speed", "Int", false)
            .unwrap();
        assert_cold(&p);
        p.convert_field_type(field, "Float", false, false).unwrap();
        assert_cold(&p);
        p.remove_field_definition(field).unwrap();
        assert_cold(&p);
        for key in p.level_keys() {
            assert!(document(&p, key).shares_buffers(document(&before, key)));
            let e = &p.level_summary(key).unwrap()["layerInstances"][0]["entityInstances"][0];
            assert_eq!(e["width"], 32);
            assert_eq!(e["__tags"], json!(["角色"]));
            assert_eq!(e["fieldInstances"], json!([]));
        }
        p.save(&path).unwrap();
        let mut reopened = Project::load(&path).unwrap();
        assert_eq!(reopened.iter_entities().count(), 3);
        reopened.remove_definition("entities", uid).unwrap();
        assert_cold(&reopened);
        assert_eq!(reopened.iter_entities().count(), 0);
        assert_eq!(reopened.layer(LAST, 1).unwrap()["intGridCsv"][1], 1);
    }

    #[test]
    fn opening_and_querying_entities_leave_tile_buffers_cold() {
        let dir = tempfile::tempdir().unwrap();
        let path = fixture(dir.path());
        let (mut p, mut snapshot) =
            Project::load_with_document_snapshot_progress(&path, |_, _| {}).unwrap();
        p.migrate_to_current().unwrap();
        p.reconcile_cached_auto_tiles();
        p.watch_available_resources(&mut snapshot);
        assert_eq!(p.iter_entities().count(), 3);
        assert_eq!(
            p.authored_level(LAST).unwrap()["layerInstances"][1]["intGridCsv"][1],
            1
        );
        assert_eq!(p.level_summaries_in_world(None).count(), 3);
        assert!(
            p.external_levels
                .0
                .values()
                .all(|doc| doc.revision.deferred() && doc.decoded.get().is_none())
        );
        assert_eq!(p.layer(LAST, 1).unwrap()["intGridCsv"][1], 1);
        assert_eq!(p.external_levels.release_unused(), 0);
        assert_eq!(p.external_levels.release_unused(), 1);
        assert!(document(&p, LAST).decoded.get().is_none());
        assert_eq!(p.layer(LAST, 1).unwrap()["intGridCsv"][1], 1);
        let original = p.clone();
        p.layer_mut(LAST, 1).unwrap()["intGridCsv"][1] = json!(9);
        p.external_levels.release_unused();
        p.external_levels.release_unused();
        assert_eq!(p.layer(LAST, 1).unwrap()["intGridCsv"][1], 9);
        assert_eq!(original.layer(LAST, 1).unwrap()["intGridCsv"][1], 1);
    }

    #[test]
    fn deleting_an_external_level_preserves_its_stub_and_packed_buffers() {
        let dir = tempfile::tempdir().unwrap();
        let path = fixture(dir.path());
        let mut p = Project::load(&path).unwrap();
        p.level_stub_mut(FIRST).unwrap()["futureExtension"] = json!({"keep":true});
        let mut history = History::default();
        let before = p.clone();
        history.begin_project(&p);
        p.remove_level(FIRST).unwrap();
        assert!(history.commit(&p));
        let after = p.clone();
        for (undo, expected) in [(true, &before), (false, &after), (true, &before)] {
            assert!(if undo {
                history.undo(&mut p)
            } else {
                history.redo(&mut p)
            });
            for key in p.level_keys() {
                assert!(p.world_layers(key).is_some());
                assert!(document(&p, key).decoded.get().is_none());
            }
            assert_eq!(p.json, expected.json);
            assert_eq!(p.external_levels, expected.external_levels);
        }
    }

    #[test]
    fn transfer_and_delete_refresh_only_edited_levels_and_incoming_links() {
        let dir = tempfile::tempdir().unwrap();
        let path = fixture(dir.path());
        let mut p = Project::load(&path).unwrap();
        let idle = p.add_level(None, "Idle", 256, 256).unwrap();
        let middle = LevelKey { level: 1, ..FIRST };
        let uid = p
            .add_field_definition(None, "Link", "EntityRef", false)
            .unwrap();
        p.update_field_definition(uid, &json!({"canBeNull": true, "allowedRefs": "Any"}))
            .unwrap();
        let target = p.layer_summary(LAST, 0).unwrap()["entityInstances"][0]["iid"].clone();
        p.save(&path).unwrap();
        let mut p = Project::load(&path).unwrap();
        assert!(p.reference_targets(FIRST).is_empty());
        // An unrelated derived value should not be normalized on a local edit.
        p.level_summary_mut(idle).unwrap()["__bgColor"] = json!("#ABCDEF");
        let revision = p.level_revision(idle);
        p.set_field_editor_value(FIRST, None, uid, target.clone())
            .unwrap();
        assert!(
            p.reference_targets(FIRST)
                .contains(target.as_str().unwrap())
        );
        assert!(p.level_revision(idle) == revision);
        p.transfer_entity(LAST, 0, 0, middle, 0, 48, 32).unwrap();
        let link = &p.level_summary(FIRST).unwrap()["fieldInstances"][0]["__value"];
        assert_eq!(link["entityIid"], target);
        assert_eq!(link["levelIid"], p.level_summary(middle).unwrap()["iid"]);
        assert_eq!(link["layerIid"], p.layer_summary(middle, 0).unwrap()["iid"]);
        let mut clipped = p.clone();
        let group = clipped
            .copy_selection_group(middle, &[0], [48, 32, 16, 16])
            .unwrap();
        clipped
            .move_selection_group(middle, &group, [512, 0], false, false)
            .unwrap();
        assert!(clipped.level_summary(FIRST).unwrap()["fieldInstances"][0]["__value"].is_null());
        assert!(clipped.level_revision(idle) == revision);
        assert!(p.remove_entity(middle, 0, 1).unwrap());
        assert!(p.level_summary(FIRST).unwrap()["fieldInstances"][0]["__value"].is_null());
        assert!(p.reference_targets(FIRST).is_empty());
        assert!(p.level_revision(idle) == revision);
        for key in [FIRST, idle, middle, LAST] {
            assert!(document(&p, key).revision.deferred());
            assert!(document(&p, key).decoded.get().is_none());
        }
    }

    #[test]
    fn removing_targets_by_deletion_or_cropping_restores_external_references() {
        let dir = tempfile::tempdir().unwrap();
        let path = fixture(dir.path());
        let mut p = Project::load(&path).unwrap();
        let actor = p.json["defs"]["entities"][0]["uid"].as_i64().unwrap();
        let id = |p: &Project, k| {
            p.layer(k, 0).unwrap()["entityInstances"][0]["iid"]
                .as_str()
                .unwrap()
                .to_owned()
        };
        let owner = id(&p, FIRST);
        let target = id(&p, LAST);
        let array = p
            .add_field_definition(Some(actor), "Targets", "EntityRef", true)
            .unwrap();
        let single = p
            .add_field_definition(None, "Link", "EntityRef", false)
            .unwrap();
        for uid in [array, single] {
            p.update_field_definition(uid, &json!({"canBeNull":true,"allowedRefs":"Any"}))
                .unwrap();
        }
        p.set_field_editor_value(FIRST, Some(&owner), array, json!([owner, target]))
            .unwrap();
        p.set_field_editor_value(FIRST, None, single, json!(target))
            .unwrap();
        p.save(&path).unwrap();

        for crop in [false, true] {
            let mut p = Project::load(&path).unwrap();
            let mut history = History::default();
            let before = p.clone();
            if crop {
                history.begin(&p, LAST);
                assert_eq!(
                    p.resize_level_counting_removed_entities(LAST, 64, 256, -128, 0)
                        .unwrap(),
                    1
                );
            } else {
                history.begin_project(&p);
                p.remove_level(LAST).unwrap();
            }
            assert!(history.commit(&p));
            let after = p.clone();
            let first = p.level_summary(FIRST).unwrap();
            assert_eq!(first["fieldInstances"][0]["__value"], json!(null));
            let field = &first["layerInstances"][0]["entityInstances"][0]["fieldInstances"][0];
            assert_eq!(field["__value"].as_array().unwrap().len(), 1);
            assert_eq!(field["__value"][0]["entityIid"], owner);
            assert_eq!(field["realEditorValues"].as_array().unwrap().len(), 1);
            let middle = LevelKey {
                world: None,
                level: 1,
            };
            assert!(document(&p, middle).decoded.get().is_none());
            assert!(if crop {
                history.undo_level(&mut p, LAST)
            } else {
                history.undo(&mut p)
            });
            assert!(p.world_layers(FIRST).is_some());
            assert_eq!(p.json, before.json);
            assert_eq!(p.external_levels, before.external_levels);
            p.level_mut(middle).unwrap()["extra"] = json!(42);
            assert!(if crop {
                history.redo_level(&mut p, LAST)
            } else {
                history.redo(&mut p)
            });
            assert!(p.world_layers(FIRST).is_some());
            assert_eq!(p.level(middle).unwrap()["extra"], 42);
            assert_eq!(p.level(FIRST), after.level(FIRST));
            assert_eq!(p.level(LAST), after.level(LAST));
        }
    }

    #[test]
    fn resizing_only_decodes_the_changed_level_through_undo_and_redo() {
        let dir = tempfile::tempdir().unwrap();
        let path = fixture(dir.path());
        let mut p = Project::load(&path).unwrap();
        let mut history = History::default();
        let before = p.level(FIRST).unwrap().clone();
        let width = before["pxWid"].as_i64().unwrap() as i32;
        history.begin(&p, FIRST);
        p.resize_level(FIRST, width + 16, 256, 0, 0).unwrap();
        assert!(history.commit(&p));
        let after = p.level(FIRST).unwrap().clone();
        assert!(history.undo_level(&mut p, FIRST));
        assert_eq!(p.level(FIRST), Some(&before));
        assert!(history.redo_level(&mut p, FIRST));
        assert_eq!(p.level(FIRST), Some(&after));
        assert!(p.world_layers(LAST).is_some());
        assert!(document(&p, LAST).decoded.get().is_none());
    }

    #[test]
    fn grid_history_handles_retracing_cancel_and_exhausting_the_journal() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("brush.ldtk");
        let mut p = Project::new();
        p.add_layer("Solid", "IntGrid", 16).unwrap();
        p.json["defs"]["layers"][0]["intGridValues"]
            .as_array_mut()
            .unwrap()
            .push(json!({"value":2,"color":"#FF0000","groupUid":0}));
        p.resize_level(FIRST, 65 * 16, 65 * 16, 0, 0).unwrap();
        p.set_external_levels(true).unwrap();
        p.save(&path).unwrap();
        let mut p = Project::load(&path).unwrap();
        let mut h = History::default();
        h.begin_layer(&p, FIRST, 0);
        assert!(document(&p, FIRST).journal.get().is_some());
        p.paint_int_grid(FIRST, 0, 0, 0, 1).unwrap();
        assert!(h.commit(&p));
        let first = p.level(FIRST).unwrap().clone();
        h.begin_layer(&p, FIRST, 0);
        p.paint_int_grid(FIRST, 0, 0, 0, 2).unwrap();
        p.paint_int_grid(FIRST, 0, 0, 0, 1).unwrap();
        assert!(!h.commit(&p));
        // Erasing changes the presence of a zero cell even after repainting.
        h.begin_layer(&p, FIRST, 0);
        let presence = p.grid_presence.clone();
        p.paint_int_grid(FIRST, 0, 0, 0, 0).unwrap();
        p.paint_int_grid(FIRST, 0, 0, 0, 1).unwrap();
        assert!(h.commit(&p));
        assert_ne!(p.grid_presence, presence);
        assert!(h.undo(&mut p));
        assert_eq!(p.grid_presence, presence);
        h.begin_layer(&p, FIRST, 0);
        p.paint_int_grid(FIRST, 0, 1, 0, 1).unwrap();
        p.layer_mut(FIRST, 0).unwrap()["intGridCsv"][2] = json!(1);
        assert!(h.cancel(&mut p));
        assert_eq!(p.level(FIRST), Some(&first));
        // A large fill can exceed the per-document log in a single gesture.
        let cells = (0..65 * 65)
            .map(|i| ([i % 65, i / 65], 1))
            .collect::<Vec<_>>();
        h.begin_layer(&p, FIRST, 0);
        p.paint_int_grid_cells(FIRST, 0, &cells).unwrap();
        assert!(h.commit(&p));
        let filled = p.level(FIRST).unwrap().clone();
        assert!(h.undo_level(&mut p, FIRST));
        assert_eq!(p.level(FIRST), Some(&first));
        assert!(h.redo_level(&mut p, FIRST));
        assert_eq!(p.level(FIRST), Some(&filled));
    }

    #[test]
    fn inserting_levels_keeps_unrelated_buffers_packed_through_undo_and_redo() {
        for duplicate in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let path = fixture(dir.path());
            let mut p = Project::load(&path).unwrap();
            let mut history = History::default();
            let before = p.clone();
            let last = rel(&p, LAST).to_owned();
            history.begin_project(&p);
            let inserted = if duplicate {
                p.duplicate_level(FIRST, "Inserted").unwrap()
            } else {
                p.add_level(None, "Inserted", 256, 256).unwrap()
            };
            p.move_level(inserted, 1024, 128, 0).unwrap();
            assert!(history.commit(&p));
            let after = p.clone();
            assert!(p.external_levels.0[&last].decoded.get().is_none());
            assert!(history.undo(&mut p));
            assert_eq!(p.json, before.json);
            assert_eq!(p.external_levels, before.external_levels);
            assert!(history.redo(&mut p));
            assert_eq!(p.json, after.json);
            assert_eq!(p.external_levels, after.external_levels);
            assert!(p.external_levels.0[&last].decoded.get().is_none());

            // Saving moves the new inline level into its own file.
            p.save(&path).unwrap();
            let saved = Project::load(&path).unwrap();
            assert_eq!(saved.level_keys().len(), 4);
            assert!(history.undo(&mut p));
            assert_eq!(p.level_keys().len(), 3);
            assert!(history.redo(&mut p));
            let copy = dir.path().join("copy.ldtk");
            p.save(&copy).unwrap();
            let reopened = Project::load(&copy).unwrap();
            for key in saved.level_keys() {
                assert_eq!(reopened.level(key), saved.level(key));
            }
        }
    }

    #[test]
    fn moving_an_external_level_matches_rebuild_without_decoding_its_tiles() {
        let dir = tempfile::tempdir().unwrap();
        let path = fixture(dir.path());
        let mut p = Project::load(&path).unwrap();
        p.json["worldLayout"] = json!("Free");
        let mut history = History::default();
        let initial = p.clone();
        let mut expected = p.clone();
        let target = [
            initial.level_summary(FIRST).unwrap()["pxWid"]
                .as_i64()
                .unwrap() as i32,
            0,
        ];
        let level = expected.level_mut(LAST).unwrap();
        level["worldX"] = json!(target[0]);
        level["worldY"] = json!(target[1]);
        expected.refresh_derived_data().unwrap();
        let check = |actual: &Project, reference: &Project| {
            assert_eq!(actual.json, reference.json);
            let copy = actual.clone();
            for key in actual.level_keys() {
                assert!(document(actual, key).decoded.get().is_none());
                assert!(document(actual, key).revision.deferred());
                assert_eq!(copy.level(key), reference.level(key));
            }
        };
        history.begin_project(&p);
        p.preview_level_position(LAST, [12, 34], Some(2)).unwrap();
        assert!(history.cancel(&mut p));
        check(&p, &initial);
        history.begin_project(&p);
        p.preview_level_position(LAST, target, None).unwrap();
        p.finish_level_placement(&[LAST]).unwrap();
        assert!(history.commit(&p));
        check(&p, &expected);
        assert!(history.undo(&mut p));
        check(&p, &initial);
        assert!(history.redo(&mut p));
        check(&p, &expected);
        p.save(&path).unwrap();
        let reopened = Project::load(&path).unwrap();
        assert_eq!(reopened.level(LAST), expected.level(LAST));
    }

    #[test]
    fn manual_tile_cell_index_survives_reclaim_and_save_but_is_not_a_rule_pair() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("manual.ldtk");
        let mut p = Project::new();
        p.add_layer("Tiles", "Tiles", 16).unwrap();
        let tile = json!({"px":[16,0],"src":[32,0],"t":2,"f":0,"d":[1],"a":1});
        p.layer_mut(FIRST, 0).unwrap()["gridTiles"] = json!([tile]);
        p.set_external_levels(true).unwrap();
        p.save(&path).unwrap();
        for _ in 0..2 {
            let mut loaded = Project::load(&path).unwrap();
            let world = &loaded.world_layers(FIRST).unwrap()[0];
            assert_eq!(world.manual[0].id, 2);
            assert_eq!(world.manual[0].px, [16, 0]);
            assert_eq!(loaded.layer(FIRST, 0).unwrap()["gridTiles"][0], tile);
            assert_eq!(loaded.external_levels.release_unused(), 0);
            assert_eq!(loaded.external_levels.release_unused(), 1);
            assert_eq!(loaded.layer(FIRST, 0).unwrap()["gridTiles"][0], tile);
            loaded.save(&path).unwrap();
        }
        let external = dir.path().join(rel(&p, FIRST));
        let mut invalid = p.level(FIRST).unwrap().clone();
        invalid["layerInstances"][0]["autoLayerTiles"] = json!([tile]);
        fs::write(external, serde_json::to_vec(&invalid).unwrap()).unwrap();
        let fallback = Project::load(&path).unwrap();
        assert!(fallback.world_layers(FIRST).is_none());
        assert_eq!(fallback.layer(FIRST, 0).unwrap()["autoLayerTiles"][0], tile);
    }

    #[test]
    fn reclaim_batches_are_bounded_and_skip_revisited_levels() {
        let dir = tempfile::tempdir().unwrap();
        let mut p = Project::load(fixture(dir.path())).unwrap();
        for key in p.level_keys() {
            p.level(key).unwrap();
        }
        assert_eq!(p.external_levels.release_unused_batch(true, 1), 0);
        assert_eq!(p.external_levels.release_unused_batch(true, 1), 1);
        let active = p
            .level_keys()
            .into_iter()
            .find(|&key| document(&p, key).decoded.get().is_some())
            .unwrap();
        p.level(active).unwrap();
        assert_eq!(p.external_levels.release_unused_batch(false, 1), 1);
        assert_eq!(p.external_levels.release_unused_batch(false, 1), 0);
        assert!(document(&p, active).decoded.get().is_some());
    }

    #[test]
    fn local_history_and_incremental_save_preserve_untouched_external_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = fixture(dir.path());
        let (mut p, snapshot) = Project::load_with_snapshot(&path).unwrap();
        let untouched = dir.path().join(rel(&p, LAST));
        let previous = fs::read(&untouched).unwrap();
        let modified = fs::metadata(&untouched).unwrap().modified().unwrap();
        let mut history = History::default();
        let before = p.layer(FIRST, 0).unwrap()["entityInstances"][0]["px"].clone();
        history.begin(&p, FIRST);
        p.move_entity(FIRST, 0, 0, 48, 32).unwrap();
        assert!(history.commit(&p));
        assert!(history.undo_level(&mut p, FIRST));
        assert_eq!(
            p.layer(FIRST, 0).unwrap()["entityInstances"][0]["px"],
            before
        );
        assert!(history.redo_level(&mut p, FIRST));
        assert!(document(&p, LAST).decoded.get().is_none());
        p.save_with_snapshot_and_progress(&path, Some(&snapshot), |_, _, _, _| {})
            .unwrap();
        assert!(document(&p, LAST).decoded.get().is_none());
        assert!(document(&p, FIRST).revision.deferred());
        assert_eq!(fs::read(&untouched).unwrap(), previous);
        assert_eq!(
            fs::metadata(&untouched).unwrap().modified().unwrap(),
            modified
        );
        let reopened = Project::load(&path).unwrap();
        let entity = &reopened.layer(FIRST, 0).unwrap()["entityInstances"][0];
        assert_eq!(entity["px"], json!([48, 32]));
        assert_eq!(entity["__grid"], json!([3, 2]));
        assert_eq!(reopened.layer(LAST, 1).unwrap()["intGridCsv"][1], 1);
    }

    #[test]
    fn guarded_backup_reports_all_conflicts_before_writing_or_rotating() {
        let dir = tempfile::tempdir().unwrap();
        let path = fixture(dir.path());
        let (mut p, snapshot) = Project::load_with_snapshot(&path).unwrap();
        p.json["backupOnSave"] = json!(true);
        let original = fs::read(&path).unwrap();
        let mut changed = [FIRST, LAST].map(|key| dir.path().join(rel(&p, key)));
        changed.sort();
        for file in &changed {
            let mut bytes = fs::read(file).unwrap();
            bytes[0] ^= 1;
            fs::write(file, bytes).unwrap();
        }
        let backups = p.list_backups().unwrap().len();
        assert!(matches!(
            p.save_with_snapshot_and_progress(&path, Some(&snapshot), |_, _, _, _| {}),
            Err(Error::FilesChanged(files)) if files == changed
        ));
        assert_eq!(fs::read(&path).unwrap(), original);
        assert_eq!(p.list_backups().unwrap().len(), backups);
    }

    #[test]
    fn guarded_save_rechecks_untouched_files_after_backup() {
        let dir = tempfile::tempdir().unwrap();
        let path = fixture(dir.path());
        let (mut p, snapshot) = Project::load_with_snapshot(&path).unwrap();
        p.json["backupOnSave"] = json!(true);
        p.set_playtest_position(FIRST, Some([24, 24])).unwrap();
        let first = dir.path().join(rel(&p, FIRST));
        let original = fs::read(&first).unwrap();
        let target = dir.path().join(rel(&p, LAST));
        let changed = fs::read_to_string(&target).unwrap().replace("Last", "Lost");
        let result = p.save_with_snapshot_and_progress(&path, Some(&snapshot), |stage, _, _, _| {
            if matches!(stage, crate::SaveStage::WriteProject) {
                fs::write(&target, &changed).unwrap();
            }
        });
        assert!(matches!(result, Err(Error::FilesChanged(files)) if files == [target.clone()]));
        assert_eq!(fs::read_to_string(target).unwrap(), changed);
        assert_eq!(fs::read(first).unwrap(), original);
    }

    #[test]
    fn deferred_level_uses_open_bytes_and_reports_same_size_disk_conflict() {
        let dir = tempfile::tempdir().unwrap();
        let path = fixture(dir.path());
        let (mut p, snapshot) = Project::load_with_snapshot(&path).unwrap();
        let target = dir.path().join(rel(&p, LAST));
        let text = fs::read_to_string(&target).unwrap();
        let changed = text.replace("Last", "Lost");
        assert_ne!(changed, text);
        fs::write(&target, &changed).unwrap();
        assert_eq!(p.level(LAST).unwrap()["identifier"], "Last");
        p.external_levels.release_unused();
        p.external_levels.release_unused();
        assert!(matches!(
            p.save_with_snapshot_and_progress(&path, Some(&snapshot), |_, _, _, _| {}),
            Err(Error::FilesChanged(_))
        ));
        assert_eq!(fs::read_to_string(&target).unwrap(), changed);
        let copy = dir.path().join("copy.ldtk");
        p.save(&copy).unwrap();
        let copy = Project::load(&copy).unwrap();
        assert_eq!(copy.level(LAST).unwrap()["identifier"], "Last");
        assert_eq!(copy.layer(LAST, 1).unwrap()["intGridCsv"][1], 1);
    }
}
