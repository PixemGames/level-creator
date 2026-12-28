use crate::grid_presence::{GridPresence, GridPresences};
use crate::{LevelKey, Project};
use serde_json::{Value, json};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
pub(crate) mod buffers;
const MAX_ACTIONS: usize = 30;
const LEVEL_STATES: usize = 40;
const LEVEL_TRIM: usize = 11;
const MAX_BYTES: usize = 64 * 1024 * 1024;
fn stub(p: &Project, key: LevelKey) -> &Value {
    match key.world {
        Some(world) => &p.json["worlds"][world]["levels"][key.level],
        None => &p.json["levels"][key.level],
    }
}
fn stub_mut(json: &mut Value, key: LevelKey) -> &mut Value {
    match key.world {
        Some(world) => &mut json["worlds"][world]["levels"][key.level],
        None => &mut json["levels"][key.level],
    }
}
struct Snapshot {
    buffers: buffers::Buffers,
    pending: Option<Box<Project>>,
    json: Value,
    grid_presence: GridPresences,
    storage: BTreeMap<String, String>,
    base: Option<PathBuf>,
    level_iid: Option<String>,
    layer_uids: Option<BTreeSet<i64>>,
    bounds: Option<[f32; 4]>,
}
impl Snapshot {
    // Keep shared external revisions until commit. Entity edits can touch
    // references in other Levels, so compare actual revisions, not just focus.
    fn begin_document(p: &Project, iid: Option<&str>) -> Self {
        if p.external_levels.is_empty() {
            let mut full = Self::capture(p);
            full.level_iid = iid.map(str::to_owned);
            return full;
        }
        Self {
            buffers: Default::default(),
            pending: Some(Box::new(p.clone())),
            json: Value::Null,
            grid_presence: Default::default(),
            storage: Default::default(),
            base: None,
            level_iid: iid.map(str::to_owned),
            layer_uids: None,
            bounds: None,
        }
    }

    fn capture(p: &Project) -> Self {
        Self::capture_changes(p, None)
    }

    // New levels start inline. Insertion shifts indices while leaving
    // external documents in their own world, keyed by IID and path.
    fn shared_layout(a: &Project, b: &Project) -> bool {
        fn external_ids(p: &Project, world: Option<usize>) -> Option<Vec<(&str, &str)>> {
            let mut seen = HashSet::new();
            let mut external = vec![];
            for key in p.level_keys_in_world(world) {
                let level = stub(p, key);
                let id = level["iid"].as_str()?;
                if !seen.insert(id) {
                    return None;
                }
                if let Some(path) = level["externalRelPath"].as_str() {
                    if p.level_summary(key)?["iid"] != id {
                        return None;
                    }
                    external.push((id, path));
                }
            }
            Some(external)
        }
        a.path == b.path
            && a.json["externalLevels"] == b.json["externalLevels"]
            && a.world_indices().eq(b.world_indices())
            && a.world_indices().all(|world| {
                if let Some(index) = world
                    && a.json["worlds"][index]["iid"] != b.json["worlds"][index]["iid"]
                {
                    return false;
                }
                // A deleted document is absent on the right. It contributes
                // its full value to the diff; surviving documents still match.
                let (Some(old), Some(new)) = (external_ids(a, world), external_ids(b, world))
                else {
                    return false;
                };
                old.into_iter()
                    .filter(|(_, path)| b.external_levels.summary(path).is_some())
                    .eq(new)
            })
    }

    fn capture_changes(p: &Project, other: Option<&Project>) -> Self {
        // Storage paths are publication details, not level identities. Diff the same
        // logical document whether a level is inline or has its own file.
        let mut logical = p.json.clone();
        let mut storage = BTreeMap::new();
        for key in p.level_keys() {
            if let Some(rel) = stub(p, key)["externalRelPath"].as_str() {
                let shared_buffers = other.is_some_and(|other| {
                    p.external_levels
                        .shares_buffers(&other.external_levels, rel)
                });
                let summary = p.level_summary(key);
                if other.is_some_and(|other| {
                    p.external_levels.same_revision(&other.external_levels, rel)
                        || (shared_buffers && summary == other.external_levels.summary(rel))
                }) && summary.is_some_and(|level| level["iid"] == stub(p, key)["iid"])
                {
                    // Identical external documents cannot contribute to the diff.
                    // Retain the IID for keyed list matching and selective undo.
                    *stub_mut(&mut logical, key) = json!({"iid":stub(p,key)["iid"]});
                    continue;
                }
                // Moving a level changes coordinates, labels and neighbours,
                // while the tile buffers still refer to the same revision.
                let Some(level) = (if shared_buffers {
                    summary
                } else {
                    p.level(key)
                }) else {
                    continue;
                };
                if let Some(id) = level["iid"].as_str() {
                    storage.insert(id.into(), rel.into());
                }
                *stub_mut(&mut logical, key) = level.clone();
            }
            stub_mut(&mut logical, key)["externalRelPath"] = Value::Null;
        }
        Self {
            buffers: Default::default(),
            pending: None,
            json: logical,
            grid_presence: p.grid_presence.clone(),
            storage,
            level_iid: None,
            layer_uids: None,
            bounds: None,
            base: p
                .path
                .as_ref()
                .and_then(|path| path.parent())
                .map(PathBuf::from),
        }
    }
    fn capture_layers(
        p: &Project,
        level_iid: &str,
        layer_uids: &BTreeSet<i64>,
        pack: bool,
    ) -> Self {
        let found = p.level_by_iid(level_iid);
        let mut buffers = buffers::Buffers::default();
        if pack && let Some((key, _)) = found {
            buffers.track(p, key, layer_uids);
        }
        let layers = found
            .and_then(|(_, level)| level["layerInstances"].as_array())
            .into_iter()
            .flatten()
            .filter(|layer| {
                layer["layerDefUid"]
                    .as_i64()
                    .is_some_and(|uid| layer_uids.contains(&uid))
            })
            .map(|layer| {
                if pack {
                    buffers.capture(layer)
                } else {
                    layer.clone()
                }
            })
            .collect::<Vec<_>>();
        let grid_presence = layers
            .iter()
            .filter_map(|layer| {
                let iid = layer["iid"].as_str()?;
                Some((iid.to_owned(), p.grid_presence.get(iid)?.clone()))
            })
            .collect();
        Self {
            buffers,
            pending: None,
            json: Value::Object(serde_json::Map::from_iter([(
                "layerInstances".into(),
                Value::Array(layers),
            )])),
            grid_presence,
            storage: BTreeMap::new(),
            base: p
                .path
                .as_ref()
                .and_then(|path| path.parent())
                .map(PathBuf::from),
            level_iid: Some(level_iid.into()),
            layer_uids: Some(layer_uids.clone()),
            bounds: None,
        }
    }
}
#[derive(Clone, PartialEq)]
enum Segment {
    Key(String),
    Index(usize),
    Item(&'static str, Value, usize),
    Order(String),
}
struct Change {
    path: Vec<Segment>,
    before: Option<Value>,
    after: Option<Value>,
}
struct GridPresenceChange {
    iid: String,
    before: Option<GridPresence>,
    after: Option<GridPresence>,
}
struct Action {
    id: u64,
    partition: Option<String>,
    removed: BTreeMap<String, crate::project::RemovedLevel>,
    buffer_edits: Vec<buffers::Edit>,
    changes: Vec<Change>,
    grid_presence: Vec<GridPresenceChange>,
    bytes: usize,
    storage: BTreeMap<String, String>,
    base: Option<PathBuf>,
    level_iid: Option<String>,
    layer_uids: Option<BTreeSet<i64>>,
    bounds: Option<[f32; 4]>,
}
fn index_items<'a>(items: &'a [Value], key: &str) -> Option<HashMap<&'a Value, usize>> {
    let mut index = HashMap::new();
    for (position, item) in items.iter().enumerate() {
        let id = item.get(key)?;
        if id.is_null() || index.insert(id, position).is_some() {
            return None;
        }
    }
    Some(index)
}

fn diff(
    before: Option<&Value>,
    after: Option<&Value>,
    path: &mut Vec<Segment>,
    out: &mut Vec<Change>,
) {
    if before == after {
        return;
    }
    match (before, after) {
        (Some(Value::Object(a)), Some(Value::Object(b))) => {
            for key in a.keys().chain(b.keys()).collect::<BTreeSet<_>>() {
                path.push(Segment::Key(key.clone()));
                diff(a.get(key), b.get(key), path, out);
                path.pop();
            }
        }
        (Some(Value::Array(a)), Some(Value::Array(b))) => {
            let keyed = ["iid", "uid", "defUid"]
                .into_iter()
                .find_map(|key| Some((key, index_items(a, key)?, index_items(b, key)?)));
            if let Some((key, mut before, after)) = keyed {
                // Keep the edit order deterministic, sorting only items that actually changed.
                let mut edits = BTreeMap::new();
                for (id, position) in after {
                    let old = before.remove(id).map(|i| &a[i]);
                    let new = &b[position];
                    if old != Some(new) {
                        edits.insert(id.to_string(), (id, position, old, Some(new)));
                    }
                }
                for (id, position) in before {
                    edits.insert(id.to_string(), (id, position, Some(&a[position]), None));
                }
                for (id, position, old, new) in edits.into_values() {
                    path.push(Segment::Item(key, id.clone(), position));
                    diff(old, new, path, out);
                    path.pop();
                }
                if !a.iter().map(|v| &v[key]).eq(b.iter().map(|v| &v[key])) {
                    path.push(Segment::Order(key.into()));
                    out.push(Change {
                        path: path.clone(),
                        before: Some(Value::Array(a.iter().map(|v| v[key].clone()).collect())),
                        after: Some(Value::Array(b.iter().map(|v| v[key].clone()).collect())),
                    });
                    path.pop();
                }
            } else if a.len() == b.len() {
                for (i, (a, b)) in a.iter().zip(b).enumerate() {
                    path.push(Segment::Index(i));
                    diff(Some(a), Some(b), path, out);
                    path.pop();
                }
            } else {
                out.push(Change {
                    path: path.clone(),
                    before: before.cloned(),
                    after: after.cloned(),
                });
            }
        }
        _ => out.push(Change {
            path: path.clone(),
            before: before.cloned(),
            after: after.cloned(),
        }),
    }
}
// A bulk edit usually leaves items in place. Other actions may move them, so
// only use the recorded position if the stable ID still matches.
fn item_index(items: &[Value], key: &str, id: &Value, position: usize) -> Option<usize> {
    if items.get(position).is_some_and(|item| item[key] == *id) {
        Some(position)
    } else {
        items.iter().position(|item| item[key] == *id)
    }
}

fn matches_at(root: Option<&Value>, path: &[Segment], expected: &Option<Value>) -> bool {
    let Some((segment, rest)) = path.split_first() else {
        return root == expected.as_ref();
    };
    let child = match segment {
        Segment::Key(key) => root.and_then(|v| v.get(key)),
        Segment::Index(index) => root.and_then(|v| v.get(*index)),
        Segment::Item(key, id, position) => root
            .and_then(Value::as_array)
            .and_then(|a| item_index(a, key, id, *position).map(|i| &a[i])),
        Segment::Order(key) => {
            return root.and_then(Value::as_array).is_some_and(|a| {
                expected
                    .as_ref()
                    .and_then(Value::as_array)
                    .is_some_and(|order| a.iter().map(|v| &v[key]).eq(order.iter()))
            });
        }
    };
    matches_at(child, rest, expected)
}
fn other_level(path: &[Segment], iid: &str) -> bool {
    path.windows(2).any(|pair| {
        matches!(pair,
        [Segment::Key(key), Segment::Item("iid", id, _)] if key == "levels" && id != iid)
    })
}
fn current_level_path<'a>(
    path: &'a [Segment],
    world_iid: &str,
    nested: bool,
) -> Cow<'a, [Segment]> {
    match path {
        [
            Segment::Key(worlds),
            Segment::Item("iid", iid, _),
            Segment::Key(levels),
            ..,
        ] if !nested && worlds == "worlds" && iid == world_iid && levels == "levels" => {
            Cow::Borrowed(&path[2..])
        }
        [Segment::Key(levels), ..] if nested && levels == "levels" => {
            let mut nested_path = vec![
                Segment::Key("worlds".into()),
                Segment::Item("iid", json!(world_iid), 0),
            ];
            nested_path.extend_from_slice(path);
            Cow::Owned(nested_path)
        }
        _ => Cow::Borrowed(path),
    }
}
// A keyed diff ends with an Order change. For whole entity insertions or
// removals, avoid searching and shifting the array once per changed IID.
fn put_entity_batch<'a>(
    mut root: &mut Value,
    mut changes: impl DoubleEndedIterator<Item = (&'a [Segment], &'a Change)>,
    undo: bool,
) -> Option<()> {
    let (path, order) = changes.next_back()?;
    let (Segment::Order(key), parent) = path.split_last()? else {
        return None;
    };
    if key != "iid" || !matches!(parent.last(), Some(Segment::Key(k)) if k == "entityInstances") {
        return None;
    }
    let (source, target) = if undo {
        (&order.after, &order.before)
    } else {
        (&order.before, &order.after)
    };
    let source = source.as_ref()?.as_array()?;
    let target_len = target.as_ref()?.as_array()?.len();
    if source.len().abs_diff(target_len) < 2 {
        return None;
    }
    let mut additions = Vec::new();
    let mut removals = HashSet::new();
    for (path, change) in changes {
        let (Segment::Item("iid", id, _), owner) = path.split_last()? else {
            return None;
        };
        if owner != parent || change.before.is_some() == change.after.is_some() {
            return None;
        }
        if let Some(entity) = if undo { &change.before } else { &change.after } {
            additions.push(entity);
        } else {
            removals.insert(id);
        }
    }
    if additions.len() != target_len.saturating_sub(source.len())
        || removals.len() != source.len().saturating_sub(target_len)
    {
        return None;
    }
    for segment in parent {
        root = match segment {
            Segment::Key(key) => root.get_mut(key)?,
            Segment::Item(key, id, position) => {
                let index = item_index(root.as_array()?, key, id, *position)?;
                root.get_mut(index)?
            }
            _ => return None,
        };
    }
    let entities = root.as_array_mut()?;
    // A different timeline may have changed this array. Check the entire
    // source order before mutating anything, then fall back on any mismatch.
    if !entities.iter().map(|e| &e["iid"]).eq(source) {
        return None;
    }
    if !removals.is_empty() {
        entities.retain(|e| !removals.contains(&e["iid"]));
    }
    entities.extend(additions.into_iter().cloned());
    put(root, &path[parent.len()..], target);
    Some(())
}

fn put_changes<'a>(
    root: &mut Value,
    changes: impl DoubleEndedIterator<Item = (&'a [Segment], &'a Change)> + Clone,
    undo: bool,
) {
    if put_entity_batch(root, changes.clone(), undo).is_none() {
        for (path, change) in changes {
            put(
                root,
                path,
                if undo { &change.before } else { &change.after },
            );
        }
    }
}

fn put(root: &mut Value, path: &[Segment], value: &Option<Value>) {
    if path.is_empty() {
        *root = value.clone().unwrap_or(Value::Null);
        return;
    }
    let (segment, rest) = path.split_first().expect("nonempty path");
    match segment {
        Segment::Key(key) => {
            if let Some(map) = root.as_object_mut() {
                if rest.is_empty() {
                    if let Some(v) = value {
                        map.insert(key.clone(), v.clone());
                    } else {
                        map.remove(key);
                    }
                } else if let Some(child) = map.get_mut(key) {
                    put(child, rest, value);
                }
            }
        }
        Segment::Index(i) => {
            if let Some(child) = root.as_array_mut().and_then(|a| a.get_mut(*i)) {
                put(child, rest, value);
            }
        }
        Segment::Item(key, id, position) => {
            if let Some(a) = root.as_array_mut() {
                let index = item_index(a, key, id, *position);
                if rest.is_empty() {
                    match (index, value) {
                        (Some(i), Some(v)) => a[i] = v.clone(),
                        (Some(i), None) => {
                            a.remove(i);
                        }
                        (None, Some(v)) => a.push(v.clone()),
                        _ => {}
                    }
                } else if let Some(i) = index {
                    put(&mut a[i], rest, value);
                }
            }
        }
        Segment::Order(key) => {
            if let (Some(a), Some(order)) = (
                root.as_array_mut(),
                value.as_ref().and_then(Value::as_array),
            ) {
                let mut positions = HashMap::with_capacity(order.len());
                for (index, id) in order.iter().enumerate() {
                    positions.entry(id).or_insert(index);
                }
                a.sort_by_cached_key(|v| {
                    positions
                        .get(&v[key.as_str()])
                        .copied()
                        .unwrap_or(usize::MAX)
                });
            }
        }
    }
}
impl Action {
    fn is_empty(&self) -> bool {
        self.changes.is_empty() && self.buffer_edits.is_empty() && self.grid_presence.is_empty()
    }

    fn between(mut snapshot: Snapshot, p: &Project) -> Self {
        let mut removed = BTreeMap::new();
        let mut current = if let Some(before) = snapshot.pending.take() {
            let shared = Snapshot::shared_layout(&before, p);
            if shared && before.external_levels.len() > p.external_levels.len() {
                for key in before.iter_level_keys() {
                    let old = stub(&before, key);
                    if let Some(path) = old["externalRelPath"].as_str()
                        && p.external_levels.summary(path).is_none()
                        && let Some(doc) = before.external_levels.removed_level(old)
                    {
                        removed.insert(old["iid"].as_str().unwrap().to_owned(), doc);
                    }
                }
            }
            let mut previous = Snapshot::capture_changes(&before, shared.then_some(p));
            previous.level_iid = snapshot.level_iid;
            previous.bounds = snapshot.bounds;
            snapshot = previous;
            Snapshot::capture_changes(p, shared.then_some(&before))
        } else {
            match (&snapshot.level_iid, &snapshot.layer_uids) {
                (Some(iid), Some(uids)) => Snapshot::capture_layers(p, iid, uids, true),
                _ => Snapshot::capture(p),
            }
        };
        let buffer_edits = if snapshot.layer_uids.is_none() {
            Vec::new()
        } else if snapshot.base == current.base
            && let Some(edits) = snapshot.buffers.changes(
                &mut current.buffers,
                &mut snapshot.json,
                &mut current.json,
            )
        {
            edits
        } else {
            snapshot.buffers.unpack(&mut snapshot.json);
            current.buffers.unpack(&mut current.json);
            Vec::new()
        };
        if let (Some(old), Some(new)) = (&current.base, &snapshot.base)
            && old != new
        {
            crate::project::rebase_paths(&mut current.json, old, new)
                .expect("saved project directories are absolute");
        }
        let mut changes = vec![];
        diff(
            Some(&snapshot.json),
            Some(&current.json),
            &mut vec![],
            &mut changes,
        );
        let grid_presence = snapshot
            .grid_presence
            .keys()
            .chain(current.grid_presence.keys())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .filter_map(|iid| {
                let before = snapshot.grid_presence.get(iid);
                let after = current.grid_presence.get(iid);
                (before != after).then(|| GridPresenceChange {
                    iid: iid.clone(),
                    before: before.cloned(),
                    after: after.cloned(),
                })
            })
            .collect::<Vec<_>>();
        let mut storage = snapshot.storage;
        storage.extend(current.storage);
        Self {
            id: 0,
            partition: None,
            removed,
            buffer_edits,
            changes,
            grid_presence,
            bytes: 0,
            storage,
            base: snapshot.base,
            level_iid: snapshot.level_iid,
            layer_uids: snapshot.layer_uids,
            bounds: snapshot.bounds,
        }
    }
    fn estimated_bytes(&self) -> usize {
        self.changes
            .iter()
            .map(|c| {
                c.before.as_ref().map_or(0, |v| v.to_string().len())
                    + c.after.as_ref().map_or(0, |v| v.to_string().len())
            })
            .sum::<usize>()
            + self
                .grid_presence
                .iter()
                .map(|change| {
                    change.iid.len()
                        + change.before.as_ref().map_or(0, GridPresence::bytes)
                        + change.after.as_ref().map_or(0, GridPresence::bytes)
                })
                .sum::<usize>()
            + self
                .storage
                .iter()
                .map(|(id, path)| id.len() + path.len())
                .sum::<usize>()
    }
    fn restore_grid_presence(&self, p: &mut Project, undo: bool, selective: bool) {
        for change in &self.grid_presence {
            let (previous, next) = if undo {
                (&change.after, &change.before)
            } else {
                (&change.before, &change.after)
            };
            if selective && p.grid_presence.get(&change.iid) != previous.as_ref() {
                continue;
            }
            if let Some(state) = next {
                p.grid_presence.insert(change.iid.clone(), state.clone());
            } else {
                p.grid_presence.remove(&change.iid);
            }
        }
    }
    fn reload_level_grid_presence(&self, p: &mut Project) {
        let Some(level) = self
            .level_iid
            .as_deref()
            .and_then(|iid| p.level_key_by_iid(iid))
        else {
            return;
        };
        // LDtk's level timeline reconstructs every layer from its saved CSV.
        let mut presence = std::mem::take(&mut p.grid_presence);
        if let Some(layers) = p
            .level_summary(level)
            .and_then(|level| level["layerInstances"].as_array())
        {
            for iid in layers.iter().filter_map(|layer| layer["iid"].as_str()) {
                presence.remove(iid);
            }
        }
        p.grid_presence = presence;
    }
    fn resizes_level(&self) -> bool {
        let Some(iid) = self.level_iid.as_deref() else {
            return false;
        };
        self.changes.iter().any(|c| {
            let path = match c.path.as_slice() {
                [Segment::Key(worlds), Segment::Item(..), rest @ ..] if worlds == "worlds" => rest,
                path => path,
            };
            matches!(path, [Segment::Key(levels), Segment::Item("iid", level, _), Segment::Key(field)]
                if levels == "levels" && level == iid && matches!(field.as_str(), "pxWid" | "pxHei"))
        })
    }

    // Validate the complete keyed operation first. Apply level fields
    // before changing the array order, leaving unrelated buffers packed.
    fn restore_documents(&self, p: &mut Project, undo: bool, selective: bool) -> bool {
        let resize = self.resizes_level();
        if (self.level_iid.is_some() && !resize)
            || (p.external_levels.is_empty() && self.removed.is_empty())
            || self.base.as_deref() != p.path.as_deref().and_then(|path| path.parent())
        {
            return false;
        }
        let by_iid: HashMap<_, _> = p
            .iter_level_keys()
            .filter_map(|key| Some((p.level_summary(key)?["iid"].as_str()?, key)))
            .collect();
        if by_iid.len() != p.iter_level_keys().count() {
            return false;
        }
        let mut edits = vec![];
        let mut root_edits = vec![];
        let mut deleted = vec![];
        for change in &self.changes {
            let path = match change.path.as_slice() {
                [Segment::Key(field), ..] if field == "toc" || field == "nextUid" => {
                    root_edits.push(change);
                    continue;
                }
                [Segment::Key(worlds), Segment::Item(..), rest @ ..] if worlds == "worlds" => rest,
                path => path,
            };
            // Insert and reorder after updating metadata by the old keys.
            // Once saved externally the new level needs the storage-aware path.
            match path {
                [Segment::Key(levels), Segment::Order(id)] if levels == "levels" && id == "iid" => {
                    root_edits.push(change);
                    continue;
                }
                [Segment::Key(levels), Segment::Item("iid", id, _)]
                    if levels == "levels" && change.after.is_none() =>
                {
                    let Some(iid) = id.as_str() else {
                        return false;
                    };
                    let Some(removed) = self.removed.get(iid) else {
                        return false;
                    };
                    if undo {
                        if by_iid.contains_key(iid)
                            || p.external_levels.summary(removed.path()).is_some()
                        {
                            return false;
                        }
                    } else if !by_iid
                        .get(iid)
                        .is_some_and(|key| stub(p, *key)["externalRelPath"] == removed.path())
                    {
                        return false;
                    }
                    deleted.push((change, removed));
                    continue;
                }
                [Segment::Key(levels), Segment::Item("iid", id, _)]
                    if levels == "levels"
                        && change.before.is_none()
                        && change
                            .after
                            .as_ref()
                            .is_some_and(|l| l["externalRelPath"].is_null()) =>
                {
                    if let Some(key) = id.as_str().and_then(|id| by_iid.get(id))
                        && stub(p, *key)["externalRelPath"].is_string()
                    {
                        return false;
                    }
                    root_edits.push(change);
                    continue;
                }
                _ => {}
            }
            let [
                Segment::Key(levels),
                Segment::Item("iid", id, _),
                Segment::Key(field),
                rest @ ..,
            ] = path
            else {
                return false;
            };
            if levels != "levels" {
                return false;
            }
            let Some(key) = id.as_str().and_then(|id| by_iid.get(id)).copied() else {
                return false;
            };
            // References live in the summary even when the owning level's
            // tile arrays are still packed.
            let metadata = match field.as_str() {
                "worldX" | "worldY" | "worldDepth" | "__neighbours" | "__bgColor"
                | "identifier" | "fieldInstances" | "levelEditor" => true,
                "layerInstances" => matches!(
                    rest,
                    [Segment::Item(..), Segment::Key(entities), Segment::Item(..), Segment::Key(name), ..]
                        if entities == "entityInstances"
                            && matches!(name.as_str(), "__worldX" | "__worldY" | "fieldInstances")
                ),
                _ => false,
            };
            if !metadata && !resize && self.removed.is_empty() {
                return false;
            }
            // As in the full restore, do not overwrite a later edit in
            // another level while stepping through a level-local timeline.
            let local = &path[2..];
            if selective
                && self.level_iid.as_deref() != id.as_str()
                && !matches_at(
                    p.level_summary(key),
                    local,
                    if undo { &change.after } else { &change.before },
                )
            {
                continue;
            }
            edits.push((key, local, change, metadata));
        }
        if edits.is_empty() && root_edits.is_empty() && deleted.is_empty() {
            return false;
        }
        let mut affected = HashSet::new();
        for (key, path, c, metadata) in edits {
            let level = if metadata {
                p.level_summary_mut(key)
            } else {
                p.level_mut(key)
            }
            .expect("resolved level");
            put(level, path, if undo { &c.before } else { &c.after });
            affected.insert(key);
        }
        for key in affected {
            p.refresh_external_summary(key);
        }
        for (change, doc) in deleted {
            if undo {
                doc.restore(p);
                put(&mut p.json, &change.path, &Some(doc.stub.clone()));
            } else {
                p.external_levels.discard(doc.path());
                put(&mut p.json, &change.path, &None);
            }
        }
        for c in root_edits {
            put(
                &mut p.json,
                &c.path,
                if undo { &c.before } else { &c.after },
            );
        }
        true
    }

    // Undoing an insertion or removal can also change references in other
    // levels. Only refresh those levels, preserving unrelated broken links.
    fn entity_membership_changes(
        &self,
        p: &Project,
    ) -> Option<(HashSet<LevelKey>, BTreeSet<String>)> {
        use Segment::{Item, Key, Order};

        if !self.grid_presence.is_empty() {
            return None;
        }
        let mut edited = HashSet::new();
        let mut targets = BTreeSet::new();
        for change in &self.changes {
            let path = match change.path.as_slice() {
                [Key(name), ..] if name == "toc" => continue,
                [Key(name), Item("iid", ..), rest @ ..] if name == "worlds" => rest,
                path => path,
            };
            let [Key(levels), Item("iid", id, _), rest @ ..] = path else {
                return None;
            };
            if levels != "levels" {
                return None;
            }
            edited.insert(id.as_str()?);
            // A cut/transfer also reorders entity lists and edits incoming
            // fields on levels or other entities. Anything else may affect layout.
            let fields = match rest {
                [Key(layers), Item("iid", ..), Key(entities), tail @ ..]
                    if layers == "layerInstances" && entities == "entityInstances" =>
                {
                    match tail {
                        [Item("iid", iid, _)]
                            if change.before.is_some() != change.after.is_some() =>
                        {
                            targets.insert(iid.as_str()?.to_owned());
                            continue;
                        }
                        [Order(key)] if key == "iid" => continue,
                        [Item("iid", ..), fields @ ..] => fields,
                        _ => return None,
                    }
                }
                fields => fields,
            };
            if !matches!(fields, [Key(name), Item("defUid", ..), Key(value), ..]
                if name == "fieldInstances" && matches!(value.as_str(), "__value" | "realEditorValues" | "__tile"))
            {
                return None;
            }
        }
        if targets.is_empty() {
            return None;
        }
        let keys: HashSet<_> = p
            .iter_level_keys()
            .filter(|&key| {
                p.level_summary(key)
                    .and_then(|l| l["iid"].as_str())
                    .is_some_and(|id| edited.contains(id))
            })
            .collect();
        (keys.len() == edited.len()).then_some((keys, targets))
    }

    // A translation cannot change incoming references. Recalculate world
    // coordinates in the current layout, even if the level has since moved.
    fn restore_level(
        &self,
        p: &mut Project,
        key: LevelKey,
        undo: bool,
        modified: &mut BTreeSet<String>,
    ) -> crate::Result<()> {
        if self.layer_uids.is_some() {
            self.restore(p, undo, true);
            return Ok(());
        }
        let mut restoring: HashMap<_, usize> = self
            .changes
            .iter()
            .filter_map(|change| {
                let [.., Segment::Key(list), Segment::Item("iid", id, _)] = change.path.as_slice()
                else {
                    return None;
                };
                let removed = if undo { &change.after } else { &change.before };
                if list != "entityInstances" || removed.is_some() {
                    return None;
                }
                Some((id.as_str()?, 0))
            })
            .collect();
        let translation = self.changes.iter().all(|change| {
            let path = match change.path.as_slice() {
                [Segment::Key(worlds), Segment::Item(..), rest @ ..] if worlds == "worlds" => rest,
                path => path,
            };
            let [
                Segment::Key(levels),
                Segment::Item("iid", level, _),
                Segment::Key(layers),
                Segment::Item(..),
                Segment::Key(entities),
                Segment::Item(..),
                Segment::Key(field),
                tail @ ..,
            ] = path
            else {
                return false;
            };
            levels == "levels"
                && level.as_str() == self.level_iid.as_deref()
                && layers == "layerInstances"
                && entities == "entityInstances"
                && match field.as_str() {
                    "px" | "__grid" => matches!(tail, [] | [Segment::Index(0 | 1)]),
                    "__worldX" | "__worldY" => tail.is_empty(),
                    _ => false,
                }
        });
        let membership = if translation {
            None
        } else {
            self.entity_membership_changes(p)
        };
        // Links added after the action are absent from its recorded changes.
        let mut incoming = Vec::new();
        if let Some((edited, targets)) = &membership {
            for key in p.iter_level_keys() {
                if !edited.contains(&key) && p.level_referencing(key, targets)?.is_some() {
                    incoming.push(key);
                }
            }
        }
        let (next, ()) = p.edited_document(|p| {
            self.restore(p, undo, true);
            // A transfer removes and restores the same IID in one action. Check
            // the candidate after selective edits, so a separate paste or a
            // later destination edit still blocks a conflicting restore.
            if !restoring.is_empty() {
                for found in p.iter_entities() {
                    if let Some(id) = found.entity["iid"].as_str()
                        && let Some(count) = restoring.get_mut(id)
                    {
                        *count += 1;
                    }
                }
                if restoring.values().any(|&count| count != 1) {
                    return Err(crate::Error::Invalid(
                        if undo {
                            "Undo the paste in the destination level first."
                        } else {
                            "Redo the cut in the source level first."
                        }
                        .into(),
                    ));
                }
            }
            if translation {
                p.refresh_level_entities(key)
            } else if let Some((edited, targets)) = membership {
                p.refresh_entity_edits(edited, targets)
            } else if self.resizes_level()
                && !self.changes.iter().any(|c| {
                    c.path
                        .iter()
                        .any(|s| matches!(s, Segment::Key(field) if field == "entityInstances"))
                })
            {
                p.refresh_placed_level(key)
            } else {
                p.refresh_derived_data()
            }
        })?;
        // Unchanged external levels reuse their revision. Inline levels have no
        // revision, so compare only the linked fields, without copying them.
        fn links(p: &Project, key: LevelKey) -> impl Iterator<Item = &Value> {
            p.level_summary(key)
                .into_iter()
                .flat_map(crate::workflow::reference_fields)
                .map(|(_, field)| field)
        }
        for key in incoming {
            let changed = match p.level_revision(key) {
                Some(revision) => next.level_revision(key) != Some(revision),
                None => links(p, key).ne(links(&next, key)),
            };
            if changed && let Some(iid) = next.level_summary(key).and_then(|l| l["iid"].as_str()) {
                modified.insert(iid.to_owned());
            }
        }
        *p = next;
        Ok(())
    }

    fn restore(&self, p: &mut Project, undo: bool, selective: bool) {
        if let (Some(iid), Some(uids)) = (&self.level_iid, &self.layer_uids) {
            let Some((key, _)) = p.level_by_iid(iid) else {
                return;
            };
            if self.changes.is_empty() {
                if !self.buffer_edits.is_empty() {
                    buffers::restore(
                        p.level_mut(key).expect("resolved level"),
                        &self.buffer_edits,
                        undo,
                    );
                }
                self.restore_grid_presence(p, undo, selective);
                return;
            }
            let mut current = Snapshot::capture_layers(p, iid, uids, false);
            if let (Some(old), Some(new)) = (&current.base, &self.base)
                && old != new
            {
                crate::project::rebase_paths(&mut current.json, old, new)
                    .expect("saved project directories are absolute");
            }
            let changes = self.changes.iter().map(|c| (c.path.as_slice(), c));
            put_changes(&mut current.json, changes, undo);
            if let (Some(old), Some(new)) = (&self.base, &current.base)
                && old != new
            {
                crate::project::rebase_paths(&mut current.json, old, new)
                    .expect("saved project directories are absolute");
            }
            if let Some(layers) = p
                .level_mut(key)
                .and_then(|level| level["layerInstances"].as_array_mut())
            {
                for restored in current.json["layerInstances"]
                    .as_array_mut()
                    .into_iter()
                    .flatten()
                {
                    if let Some(layer) = layers
                        .iter_mut()
                        .find(|layer| layer["layerDefUid"] == restored["layerDefUid"])
                    {
                        *layer = std::mem::take(restored);
                    }
                }
            }
            if !self.buffer_edits.is_empty() {
                buffers::restore(
                    p.level_mut(key).expect("resolved level"),
                    &self.buffer_edits,
                    undo,
                );
            }
            self.restore_grid_presence(p, undo, selective);
            return;
        }
        // Local layer and playtest edits affect only the focused level.
        // Reuse its live external document; structural edits, cross-Level effects,
        // TOC updates and path rebasing retain the full restore below.
        if let Some(iid) = &self.level_iid
            && !p.external_levels.is_empty()
            && self.base.as_deref() == p.path.as_deref().and_then(|path| path.parent())
            && let Some(key) = p.level_key_by_iid(iid)
            && stub(p, key)["externalRelPath"].is_string()
        {
            let local_path = |change: &Change, field_name: &str| {
                let path = match change.path.as_slice() {
                    [Segment::Key(worlds), Segment::Item(..), tail @ ..] if worlds == "worlds" => {
                        tail
                    }
                    path => path,
                };
                match path {
                    [
                        Segment::Key(levels),
                        Segment::Item("iid", id, _),
                        Segment::Key(layers),
                        ..,
                    ] if levels == "levels" && id == iid && layers == field_name => {
                        Some(change.path.len() - path.len() + 2)
                    }
                    _ => None,
                }
            };
            let editor_only = self
                .changes
                .iter()
                .all(|c| local_path(c, "levelEditor").is_some());
            let field = if editor_only {
                "levelEditor"
            } else {
                "layerInstances"
            };
            if editor_only || self.changes.iter().all(|c| local_path(c, field).is_some()) {
                let level = if editor_only {
                    p.level_summary_mut(key)
                } else {
                    p.level_mut(key)
                }
                .expect("resolved level");
                let changes = self.changes.iter().map(|change| {
                    let path = &change.path[local_path(change, field).unwrap()..];
                    (path, change)
                });
                put_changes(level, changes, undo);
                self.restore_grid_presence(p, undo, selective);
                return;
            }
        }
        if self.restore_documents(p, undo, selective) {
            self.restore_grid_presence(p, undo, selective);
            return;
        }
        let current = Snapshot::capture(p);
        self.restore_grid_presence(p, undo, selective);
        let stubs: BTreeMap<_, _> = p
            .level_keys()
            .into_iter()
            .filter_map(|key| {
                let stub = stub(p, key);
                stub["externalRelPath"].as_str()?;
                Some((stub["iid"].as_str()?.to_owned(), stub.clone()))
            })
            .collect();
        let was_external = p.json["externalLevels"].clone();
        let mut storage = self.storage.clone();
        storage.extend(current.storage.clone());
        p.json = current.json;
        if let (Some(old), Some(new)) = (&current.base, &self.base)
            && old != new
        {
            crate::project::rebase_paths(&mut p.json, old, new)
                .expect("saved project directories are absolute");
        }
        // MultiWorlds stores the dummy world's levels under a different JSON path.
        let dummy_world = p.json["dummyWorldIid"]
            .as_str()
            .filter(|_| self.level_iid.is_some());
        let worlds = p.json["worlds"]
            .as_array()
            .filter(|worlds| !worlds.is_empty());
        let level_location = match (dummy_world, worlds) {
            (Some(iid), None) => Some((iid, false)),
            (Some(iid), Some(worlds))
                if p.json["levels"].as_array().is_none_or(Vec::is_empty)
                    && worlds.iter().any(|world| world["iid"] == iid) =>
            {
                Some((iid, true))
            }
            _ => None,
        };
        // Other levels may have been edited since this level's action. Restore its
        // cross-level side effects only where those values still match that action.
        let restore = self
            .changes
            .iter()
            .map(|c| {
                let path = match level_location {
                    Some((iid, nested)) => current_level_path(&c.path, iid, nested),
                    None => Cow::Borrowed(c.path.as_slice()),
                };
                let restore = !selective
                    || self
                        .level_iid
                        .as_deref()
                        .is_none_or(|iid| !other_level(&path, iid))
                    || matches_at(
                        Some(&p.json),
                        &path,
                        if undo { &c.after } else { &c.before },
                    );
                (path, restore)
            })
            .collect::<Vec<_>>();
        let changes = self
            .changes
            .iter()
            .zip(&restore)
            .filter_map(|(change, (path, restore))| restore.then_some((path.as_ref(), change)));
        put_changes(&mut p.json, changes, undo);
        if let (Some(old), Some(new)) = (&self.base, &current.base)
            && old != new
        {
            crate::project::rebase_paths(&mut p.json, old, new)
                .expect("saved project directories are absolute");
        }
        // A storage toggle may itself be undone. Otherwise retain the layout in
        // use now, including legacy external projects without externalLevels.
        let disabled =
            was_external != p.json["externalLevels"] && p.json["externalLevels"] == false;
        let enabled = p.json["externalLevels"] == true;
        p.external_levels.clear();
        for key in p.level_keys() {
            let level = stub(p, key);
            let Some(id) = level["iid"].as_str() else {
                continue;
            };
            let rel = if disabled {
                None
            } else if enabled || current.storage.contains_key(id) {
                storage.get(id)
            } else {
                None
            };
            if let Some(rel) = rel {
                let mut stub = stubs.get(id).cloned().unwrap_or_else(|| level.clone());
                stub["externalRelPath"] = json!(rel);
                stub["layerInstances"] = Value::Null;
                let level = std::mem::replace(stub_mut(&mut p.json, key), stub);
                crate::project::sync_summary(&mut p.json, key, &level);
                p.external_levels.insert(rel.clone(), level);
            } else if current.storage.contains_key(id)
                && let Some(stub) = stubs.get(id).and_then(Value::as_object)
            {
                // Unknown properties belonging only to an external summary also
                // survive when that level becomes inline.
                let target = stub_mut(&mut p.json, key);
                for (name, value) in stub {
                    if target.get(name).is_none() {
                        target[name] = value.clone();
                    }
                }
            }
        }
    }
}
#[derive(Default)]
pub struct History {
    last_id: u64,
    pending: Option<Snapshot>,
    undo: Vec<Action>,
    redo: Vec<Action>,
    modified_levels: BTreeSet<String>,
}
impl History {
    /// Levels whose serialized content was invalidated since the last save.
    pub fn modified_levels(&self) -> &BTreeSet<String> {
        &self.modified_levels
    }
    pub fn mark_level_modified(&mut self, level: &Value) {
        if let Some(iid) = level["iid"].as_str() {
            self.modified_levels.insert(iid.into());
        }
    }
    pub fn clear_modified_levels(&mut self) {
        self.modified_levels.clear();
    }
    fn mark_action_levels_modified(&mut self, action: &Action) {
        Self::collect_action_levels(action, &mut self.modified_levels);
    }
    fn collect_action_levels(action: &Action, ids: &mut BTreeSet<String>) {
        if let Some(iid) = &action.level_iid {
            ids.insert(iid.clone());
        }
        for change in &action.changes {
            for pair in change.path.windows(2) {
                if let [Segment::Key(array), Segment::Item("iid", id, _)] = pair
                    && array == "levels"
                    && let Some(iid) = id.as_str()
                {
                    ids.insert(iid.into());
                    break;
                }
            }
            if let [Segment::Key(array), Segment::Item(..)] = &change.path[..]
                && array == "worlds"
            {
                for world in change.before.iter().chain(&change.after) {
                    for level in world["levels"].as_array().into_iter().flatten() {
                        if let Some(id) = level["iid"].as_str() {
                            ids.insert(id.into());
                        }
                    }
                }
            }
        }
    }

    /// Source LevelTimeline bounds use raw level pixels, not renderer parallax.
    pub fn mark_rect_change(&mut self, rect: [f32; 4]) {
        let Some(snapshot) = self.pending.as_mut() else {
            return;
        };
        let [x, y, w, h] = rect;
        if let Some(bounds) = &mut snapshot.bounds {
            let right = (bounds[0] + bounds[2]).max(x + w - 1.);
            let bottom = (bounds[1] + bounds[3]).max(y + h - 1.);
            bounds[0] = bounds[0].min(x);
            bounds[1] = bounds[1].min(y);
            bounds[2] = right - bounds[0];
            bounds[3] = bottom - bounds[1];
        } else {
            snapshot.bounds = Some(rect);
        }
    }
    pub fn mark_grid_change(&mut self, p: &Project, key: LevelKey, layer: usize, cx: i32, cy: i32) {
        let Some(li) = p.layer(key, layer) else {
            return;
        };
        let grid = li["__gridSize"].as_f64().unwrap_or(16.) as f32;
        self.mark_rect_change([
            cx as f32 * grid + li["__pxTotalOffsetX"].as_f64().unwrap_or(0.) as f32,
            cy as f32 * grid + li["__pxTotalOffsetY"].as_f64().unwrap_or(0.) as f32,
            grid,
            grid,
        ]);
    }
    pub fn mark_entity_change(&mut self, p: &Project, key: LevelKey, layer: usize, entity: &Value) {
        let Some(li) = p.layer(key, layer) else {
            return;
        };
        let size = [
            entity["width"].as_f64().unwrap_or(16.) as f32,
            entity["height"].as_f64().unwrap_or(16.) as f32,
        ];
        let pos: [f32; 2] = std::array::from_fn(|axis| {
            (entity["px"][axis].as_f64().unwrap_or(0.) as f32
                - size[axis] * entity["__pivot"][axis].as_f64().unwrap_or(0.) as f32
                + 0.5)
                .floor()
                + li[if axis == 0 {
                    "__pxTotalOffsetX"
                } else {
                    "__pxTotalOffsetY"
                }]
                .as_f64()
                .unwrap_or(0.) as f32
        });
        self.mark_rect_change([pos[0], pos[1], size[0], size[1]]);
    }
    pub fn level_change_bounds(&self, p: &Project, key: LevelKey, redo: bool) -> Option<[f32; 4]> {
        let iid = p.level_summary(key)?["iid"].as_str()?;
        (if redo { &self.redo } else { &self.undo })
            .iter()
            .rev()
            .find(|a| a.level_iid.as_deref() == Some(iid))?
            .bounds
    }
    /// A level operation may also affect reference fields, TOC or rule layers in other documents.
    pub fn begin(&mut self, p: &Project, key: LevelKey) {
        if self.pending.is_none()
            && let Some(iid) = p.level_summary(key).and_then(|level| level["iid"].as_str())
        {
            self.pending = Some(Snapshot::begin_document(p, Some(iid)));
        }
    }
    /// Snapshot only manual paint data and the generated layers that painting can change.
    /// Entity editing retains the project fallback for references and TOC outside this level.
    pub fn begin_layer(&mut self, p: &Project, key: LevelKey, index: usize) {
        if self.pending.is_some() {
            return;
        }
        let Some(layer) = p.layer(key, index) else {
            return;
        };
        if !matches!(layer["__type"].as_str(), Some("IntGrid" | "Tiles")) {
            self.begin(p, key);
            return;
        }
        let (Some(uid), Some(iid)) = (
            layer["layerDefUid"].as_i64(),
            p.level(key).and_then(|level| level["iid"].as_str()),
        ) else {
            return;
        };
        let mut uids = BTreeSet::from([uid]);
        for def in p.json["defs"]["layers"].as_array().into_iter().flatten() {
            if (def["autoSourceLayerDefUid"].as_i64() == Some(uid)
                || crate::autotile::blocks_auto_layer(def, uid))
                && let Some(uid) = def["uid"].as_i64()
            {
                uids.insert(uid);
            }
        }
        self.pending = Some(Snapshot::capture_layers(p, iid, &uids, true));
    }
    pub fn begin_layer_visibility(&mut self, p: &Project, key: LevelKey, index: usize) {
        self.begin_layers_visibility(p, key, [index]);
    }

    /// One visibility action may affect several layer instances in the same level.
    pub fn begin_layers_visibility(
        &mut self,
        p: &Project,
        key: LevelKey,
        indices: impl IntoIterator<Item = usize>,
    ) {
        if self.pending.is_some() {
            return;
        }
        let Some(iid) = p.level(key).and_then(|level| level["iid"].as_str()) else {
            return;
        };
        let uids: BTreeSet<_> = indices
            .into_iter()
            .filter_map(|index| p.layer(key, index)?["layerDefUid"].as_i64())
            .collect();
        if !uids.is_empty() {
            self.pending = Some(Snapshot::capture_layers(p, iid, &uids, true));
        }
    }

    pub fn begin_project(&mut self, p: &Project) {
        if self.pending.is_none() {
            self.pending = Some(Snapshot::begin_document(p, None));
        }
    }
    pub fn commit(&mut self, p: &Project) -> bool {
        self.commit_scoped(p, None)
    }

    /// Only split/merge transactions participate in world-view undo. The
    /// retained IID survives both directions, even when level indices change.
    pub fn commit_partition(&mut self, p: &Project, retained: String) -> bool {
        self.commit_scoped(p, Some(retained))
    }

    pub fn next_partition(&self, redo: bool) -> Option<&str> {
        let stack = if redo { &self.redo } else { &self.undo };
        stack.last()?.partition.as_deref()
    }

    /// Identity of the last action pushed onto this stack, local to this
    /// history. It survives undo/redo even when levels are edited out of order.
    pub fn latest_action_id(&self, redo: bool) -> Option<u64> {
        let stack = if redo { &self.redo } else { &self.undo };
        stack.last().map(|action| action.id)
    }

    fn commit_scoped(&mut self, p: &Project, partition: Option<String>) -> bool {
        let Some(snapshot) = self.pending.take() else {
            return false;
        };
        let mut action = Action::between(snapshot, p);
        if action.is_empty() {
            return false;
        }
        if let Some(retained) = partition {
            // Pre-cut layer snapshots no longer refer to the same grid or
            // ownership. Keep unrelated levels' independent timelines.
            let mut affected = BTreeSet::from([retained.clone()]);
            Self::collect_action_levels(&action, &mut affected);
            self.undo
                .retain(|a| a.level_iid.as_ref().is_none_or(|id| !affected.contains(id)));
            self.modified_levels.extend(affected);
            action.partition = Some(retained);
        } else {
            self.mark_action_levels_modified(&action);
        }
        if action.level_iid.is_some() {
            self.redo.retain(|previous| {
                previous.partition.is_none() && previous.level_iid != action.level_iid
            });
        } else {
            self.redo.clear();
        }
        let scope = action.level_iid.clone();
        if scope.is_none() {
            action.bytes = action.estimated_bytes();
            if action.bytes > MAX_BYTES && action.partition.is_none() {
                self.undo.retain(|previous| previous.level_iid.is_some());
                return true;
            }
        }
        self.last_id += 1;
        action.id = self.last_id;
        self.undo.push(action);
        let count = self.undo.iter().filter(|a| a.level_iid == scope).count();
        if scope.is_some() {
            if count >= LEVEL_STATES {
                for _ in 0..LEVEL_TRIM {
                    if let Some(index) = self.undo.iter().position(|a| a.level_iid == scope) {
                        self.undo.remove(index);
                    }
                }
            }
        } else {
            while self.undo.iter().filter(|a| a.level_iid.is_none()).count() > MAX_ACTIONS
                || self
                    .undo
                    .iter()
                    .filter(|a| a.level_iid.is_none())
                    .map(|a| a.bytes)
                    .sum::<usize>()
                    > MAX_BYTES
            {
                let index = self
                    .undo
                    .iter()
                    .position(|a| a.level_iid.is_none())
                    .expect("structural action");
                // A single large partition must still be reversible.
                if index + 1 == self.undo.len() {
                    break;
                }
                self.undo.remove(index);
            }
        }
        true
    }
    pub fn cancel(&mut self, p: &mut Project) -> bool {
        let Some(snapshot) = self.pending.take() else {
            return false;
        };
        let action = Action::between(snapshot, p);
        if !action.is_empty() {
            action.restore(p, true, false);
        }
        true
    }
    pub fn undo(&mut self, p: &mut Project) -> bool {
        self.pending = None;
        let Some(a) = self.undo.pop() else {
            return false;
        };
        a.restore(p, true, false);
        a.reload_level_grid_presence(p);
        self.mark_action_levels_modified(&a);
        self.redo.push(a);
        true
    }
    pub fn redo(&mut self, p: &mut Project) -> bool {
        self.pending = None;
        let Some(a) = self.redo.pop() else {
            return false;
        };
        a.restore(p, false, false);
        a.reload_level_grid_presence(p);
        self.mark_action_levels_modified(&a);
        self.undo.push(a);
        true
    }
    /// Undo the selected level's latest edit even when another level was edited later.
    pub fn undo_level(&mut self, p: &mut Project, key: LevelKey) -> bool {
        self.try_level_change(p, key, false).unwrap_or(false)
    }
    pub fn redo_level(&mut self, p: &mut Project, key: LevelKey) -> bool {
        self.try_level_change(p, key, true).unwrap_or(false)
    }
    /// Return an error for a blocked change, leaving both timelines untouched.
    pub fn try_level_change(
        &mut self,
        p: &mut Project,
        key: LevelKey,
        redo: bool,
    ) -> crate::Result<bool> {
        let iid = p.level_summary(key).and_then(|level| level["iid"].as_str());
        let timeline = if redo { &mut self.redo } else { &mut self.undo };
        let Some(index) = timeline
            .iter()
            .rposition(|a| a.level_iid.as_deref() == iid && iid.is_some())
        else {
            return Ok(false);
        };
        self.pending = None;
        timeline[index].restore_level(p, key, !redo, &mut self.modified_levels)?;
        let action = timeline.remove(index);
        action.reload_level_grid_presence(p);
        self.mark_action_levels_modified(&action);
        if redo {
            self.undo.push(action);
        } else {
            self.redo.push(action);
        }
        Ok(true)
    }
    /// Apply structural-event invalidation after finishing any active gesture.
    /// Current document contents and structural project undo/redo remain intact.
    pub fn clear_level_timelines(&mut self) {
        self.undo.retain(|action| action.level_iid.is_none());
        self.redo.retain(|action| action.level_iid.is_none());
        if self
            .pending
            .as_ref()
            .is_some_and(|snapshot| snapshot.level_iid.is_some())
        {
            self.pending = None;
        }
    }
    pub fn can_undo_level(&self, p: &Project, key: LevelKey) -> bool {
        let iid = p.level_summary(key).and_then(|level| level["iid"].as_str());
        iid.is_some() && self.undo.iter().any(|a| a.level_iid.as_deref() == iid)
    }
    pub fn can_redo_level(&self, p: &Project, key: LevelKey) -> bool {
        let iid = p.level_summary(key).and_then(|level| level["iid"].as_str());
        iid.is_some() && self.redo.iter().any(|a| a.level_iid.as_deref() == iid)
    }
    /// Never let an undo from the playtest controls consume a terrain or entity edit.
    pub fn next_is_playtest_position(&self, level: &Value, redo: bool) -> bool {
        let stack = if redo { &self.redo } else { &self.undo };
        let Some(iid) = level["iid"].as_str() else {
            return false;
        };
        stack
            .iter()
            .rev()
            .find(|a| a.level_iid.as_deref() == Some(iid))
            .is_some_and(|a| {
                !a.changes.is_empty()
                    && a.grid_presence.is_empty()
                    && a.changes.iter().all(|change| {
                        change.path.windows(3).any(|part| {
                            matches!(
                                part,
                                [Segment::Key(levels), Segment::Item("iid", id, _), Segment::Key(field)]
                                if levels == "levels" && id == iid
                                    && field == "levelEditor"
                            )
                        })
                    })
            })
    }
    /// A panel-scoped shortcut may only consume a change to its own project field.
    pub fn next_change_only_touches(&self, field: &str, redo: bool) -> bool {
        let stack = if redo { &self.redo } else { &self.undo };
        stack.last().is_some_and(|action| {
            action.level_iid.is_none()
                && action.grid_presence.is_empty()
                && !action.changes.is_empty()
                && action.changes.iter().all(
                    |change| matches!(change.path.first(), Some(Segment::Key(key)) if key == field),
                )
        })
    }
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
}
