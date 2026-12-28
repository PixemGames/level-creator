//! Dense, arbitrary edits use packed arrays. Indexed external IntGrid
//! strokes share a baseline and record just the cell and auto tile splices.
use crate::{LevelKey, Project};
use serde_json::{Map, Value, value::RawValue};
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
    sync::Arc,
};

type Key = (i64, &'static str);
pub(crate) const FIELDS: [&str; 3] = ["intGridCsv", "gridTiles", "autoLayerTiles"];

#[derive(Default)]
pub(super) struct Buffers {
    packed: BTreeMap<Key, Packed>,
    journal: Option<Journal>,
}

// An immutable baseline also makes a pending stroke safe across a clone,
// arbitrary layer_mut writes, a failed operation, or a document replacement.
// Only the current external view retains this bounded cache between strokes.
#[derive(Clone, Debug, Default)]
pub(crate) struct Journal {
    base: Arc<BTreeMap<Key, Arc<RawValue>>>,
    edits: Vec<Arc<Edit>>,
    bytes: usize,
}

const MAX_EDITS: usize = 4096;
const MAX_JOURNAL_BYTES: usize = 1024 * 1024;

impl Journal {
    pub(crate) fn new(base: BTreeMap<Key, Arc<RawValue>>) -> Self {
        Self {
            base: Arc::new(base),
            ..Default::default()
        }
    }

    pub(crate) fn covers(&self, uids: &BTreeSet<i64>) -> bool {
        !self.full()
            && self.base.len() == uids.len() * FIELDS.len()
            && self.base.keys().all(|(uid, _)| uids.contains(uid))
    }

    pub(crate) fn record(
        &mut self,
        uid: i64,
        field: &'static str,
        start: usize,
        old: &[Value],
        new: &[Value],
    ) {
        if self.full() {
            return;
        }
        if !self.base.contains_key(&(uid, field)) {
            if field == "intGridCsv" {
                // A different source layer becomes eligible on the next stroke.
                self.invalidate();
            }
            return;
        }
        if old.len() + new.len() > MAX_EDITS {
            self.invalidate();
            return;
        }
        let run = |items: &[Value]| Run {
            start,
            len: items.len(),
            bytes: serde_json::to_vec(items).expect("layer data"),
        };
        let before = run(old);
        let after = run(new);
        self.bytes += before.bytes.len() + after.bytes.len();
        if self.full() {
            return;
        }
        self.edits.push(Arc::new(Edit {
            key: (uid, field),
            before,
            after,
        }));
    }

    pub(crate) fn invalidate(&mut self) {
        self.bytes = MAX_JOURNAL_BYTES;
    }

    pub(crate) fn full(&self) -> bool {
        self.edits.len() >= MAX_EDITS || self.bytes >= MAX_JOURNAL_BYTES
    }

    fn changes(&self, next: &Self) -> Option<Vec<Edit>> {
        if !Arc::ptr_eq(&self.base, &next.base)
            || self.edits.len() > next.edits.len()
            || !self
                .edits
                .iter()
                .zip(&next.edits)
                .all(|(a, b)| Arc::ptr_eq(a, b))
        {
            return None;
        }
        let delta = &next.edits[self.edits.len()..];
        // A stroke that retraced every cell can be a no-op. Let the normal
        // comparison check generated tiles and grid presence in that case.
        if !delta.is_empty() {
            let mut cells = BTreeMap::new();
            for e in delta.iter().filter(|e| e.key.1 == "intGridCsv") {
                let v = cells
                    .entry((e.key.0, e.before.start))
                    .or_insert((&e.before.bytes, &e.before.bytes));
                v.1 = &e.after.bytes;
            }
            if cells.values().all(|(a, b)| a == b) {
                return None;
            }
        }
        Some(delta.iter().map(|e| (**e).clone()).collect())
    }

    fn unpack(&self, json: &mut Value) {
        for layer in json["layerInstances"].as_array_mut().into_iter().flatten() {
            let Some(uid) = layer["layerDefUid"].as_i64() else {
                continue;
            };
            for field in FIELDS {
                if let Some(raw) = self.base.get(&(uid, field)) {
                    layer[field] = serde_json::from_str(raw.get()).expect("validated layer buffer");
                }
            }
        }
        for edit in &self.edits {
            apply(json, std::slice::from_ref(edit), false);
        }
    }
}

struct Packed {
    bytes: Vec<u8>,
    offsets: Vec<usize>,
}

impl Packed {
    fn new(values: &[Value]) -> Self {
        let mut bytes = Vec::with_capacity(values.len() * 4);
        let mut offsets = Vec::with_capacity(values.len() + 1);
        for value in values {
            offsets.push(bytes.len());
            serde_json::to_writer(&mut bytes, value).expect("serialize layer value");
            bytes.push(b',');
        }
        offsets.push(bytes.len());
        Self { bytes, offsets }
    }

    fn len(&self) -> usize {
        self.offsets.len() - 1
    }

    fn item(&self, i: usize) -> &[u8] {
        &self.bytes[self.offsets[i]..self.offsets[i + 1]]
    }

    fn run(&self, range: Range<usize>) -> Run {
        let mut bytes = vec![b'['];
        if !range.is_empty() {
            bytes.extend_from_slice(
                &self.bytes[self.offsets[range.start]..self.offsets[range.end] - 1],
            );
        }
        bytes.push(b']');
        Run {
            start: range.start,
            len: range.len(),
            bytes,
        }
    }

    fn changes(&self, next: &Self, key: Key, edits: &mut Vec<Edit>) {
        if self.bytes == next.bytes {
            return;
        }
        let (mut end, mut next_end) = (self.len(), next.len());
        while end > 0 && next_end > 0 && self.item(end - 1) == next.item(next_end - 1) {
            end -= 1;
            next_end -= 1;
        }
        let (mut i, mut j) = (0, 0);
        while i < end || j < next_end {
            if i < end && j < next_end && self.item(i) == next.item(j) {
                i += 1;
                j += 1;
                continue;
            }
            let (left, right) = (i, j);
            // Short strokes often insert or remove a few tiles in multiple
            // rules. Look ahead a bounded distance to keep the runs separate.
            while i < end && j < next_end && self.item(i) != next.item(j) {
                if key.1 != "intGridCsv" {
                    let shift = (1..=8).find_map(|step| {
                        if i + step < end && self.item(i + step) == next.item(j) {
                            Some((step, 0))
                        } else if j + step < next_end && self.item(i) == next.item(j + step) {
                            Some((0, step))
                        } else {
                            None
                        }
                    });
                    if let Some((di, dj)) = shift {
                        i += di;
                        j += dj;
                        break;
                    }
                }
                i += 1;
                j += 1;
            }
            if i == end || j == next_end {
                i = end;
                j = next_end;
            }
            edits.push(Edit {
                key,
                before: self.run(left..i),
                after: next.run(right..j),
            });
        }
    }
}

impl Buffers {
    pub fn track(&mut self, p: &Project, key: LevelKey, uids: &BTreeSet<i64>) {
        self.journal = p.paint_journal(key, uids);
    }

    pub fn capture(&mut self, layer: &Value) -> Value {
        let (Some(uid), Some(fields)) = (layer["layerDefUid"].as_i64(), layer.as_object()) else {
            return layer.clone();
        };
        let mut result = Map::with_capacity(fields.len());
        for (name, value) in fields {
            let data = if let Some(field) = FIELDS.into_iter().find(|f| *f == name)
                && let Some(items) = value.as_array()
            {
                if self.journal.is_none() {
                    self.packed.insert((uid, field), Packed::new(items));
                }
                Value::Array(Vec::new())
            } else {
                value.clone()
            };
            result.insert(name.clone(), data);
        }
        Value::Object(result)
    }

    // A large fill, an unindexed rebuild or an arbitrary write can interrupt
    // the journal. Keep dense edits packed even in this case.
    fn repack(&mut self, json: &mut Value) {
        if let Some(journal) = self.journal.take() {
            journal.unpack(json);
            for layer in json["layerInstances"].as_array_mut().into_iter().flatten() {
                *layer = self.capture(layer);
            }
        }
    }

    pub fn changes(
        &mut self,
        next: &mut Self,
        before: &mut Value,
        after: &mut Value,
    ) -> Option<Vec<Edit>> {
        if let (Some(a), Some(b)) = (&self.journal, &next.journal)
            && let Some(edits) = a.changes(b)
        {
            return Some(edits);
        }
        self.repack(before);
        next.repack(after);
        if !self.packed.keys().eq(next.packed.keys()) {
            return None;
        }
        let mut edits = vec![];
        for (&key, packed) in &self.packed {
            packed.changes(&next.packed[&key], key, &mut edits);
        }
        // Convert the disjoint ranges to a sequence of splice operations
        // against the original offsets, starting at the rightmost change.
        edits.reverse();
        for e in &mut edits {
            e.after.start = e.before.start;
        }
        Some(edits)
    }

    // When an edit changed the layer structure or a resource was rebased,
    // hand the complete snapshot to the general history implementation.
    pub fn unpack(&self, json: &mut Value) {
        if let Some(journal) = &self.journal {
            return journal.unpack(json);
        }
        for layer in json["layerInstances"].as_array_mut().into_iter().flatten() {
            let Some(uid) = layer["layerDefUid"].as_i64() else {
                continue;
            };
            for field in FIELDS {
                if let Some(packed) = self.packed.get(&(uid, field)) {
                    layer[field] = Value::Array(packed.run(0..packed.len()).values());
                }
            }
        }
    }
}

#[derive(Debug, Clone)]
struct Run {
    start: usize,
    len: usize,
    bytes: Vec<u8>,
}
impl Run {
    fn values(&self) -> Vec<Value> {
        serde_json::from_slice(&self.bytes).expect("serialized layer values")
    }
}
#[derive(Debug, Clone)]
pub(super) struct Edit {
    key: Key,
    before: Run,
    after: Run,
}

impl Edit {
    fn runs(&self, undo: bool) -> (&Run, &Run) {
        if undo {
            (&self.after, &self.before)
        } else {
            (&self.before, &self.after)
        }
    }
}

pub(super) fn restore(level: &mut Value, edits: &[Edit], undo: bool) {
    let groups = edits.chunk_by(|a, b| a.key == b.key);
    if undo {
        groups.rev().for_each(|group| apply(level, group, true));
    } else {
        groups.for_each(|group| apply(level, group, false));
    }
}

fn apply(level: &mut Value, edits: &[Edit], undo: bool) {
    let (uid, field) = edits[0].key;
    let Some(items) = level["layerInstances"]
        .as_array_mut()
        .and_then(|layers| layers.iter_mut().find(|l| l["layerDefUid"] == uid))
        .and_then(|layer| layer.get_mut(field))
        .and_then(Value::as_array_mut)
    else {
        return;
    };
    // As in TileUpdate, only batch when many splices would shift the tail.
    if edits
        .iter()
        .filter(|e| e.before.len != e.after.len)
        .nth(16)
        .is_some()
        && merge_splices(items, edits, undo)
    {
        return;
    }
    let splice = |edit: &Edit| {
        let (from, to) = edit.runs(undo);
        if from.start + from.len <= items.len() {
            items.splice(from.start..from.start + from.len, to.values());
        }
    };
    if undo {
        edits.iter().rev().for_each(splice);
    } else {
        edits.iter().for_each(splice);
    }
}

fn merge_splices(items: &mut Vec<Value>, edits: &[Edit], undo: bool) -> bool {
    // Packed edits are right-to-left in the original array. A journal can
    // revisit a cell or use newer offsets, so check the whole run first.
    let start = edits.last().unwrap().before.start;
    let (mut before, mut after) = (start, start);
    for edit in edits.iter().rev() {
        if edit.before.start != edit.after.start || edit.before.start < before {
            return false;
        }
        after += edit.before.start - before + edit.after.len;
        before = edit.before.start + edit.before.len;
    }
    let (end, target_end) = if undo {
        (after, before)
    } else {
        (before, after)
    };
    if end > items.len() {
        return false;
    }

    // Untouched gaps have the same length in both directions. Move their
    // current values, retaining stack order and edits outside this stroke.
    let mut merged = Vec::with_capacity(target_end - start);
    let (mut cursor, mut read) = (start, start);
    for edit in edits.iter().rev() {
        let gap = edit.before.start - cursor;
        merged.extend(items[read..read + gap].iter_mut().map(std::mem::take));
        let (from, to) = edit.runs(undo);
        if to.len != 0 {
            merged.extend(to.values());
        }
        read += gap + from.len;
        cursor = edit.before.start + edit.before.len;
    }
    items.splice(start..end, merged);
    true
}

#[cfg(test)]
mod tests {
    use super::{Edit, Run, restore};
    use crate::{History, LevelKey, Project};
    use serde_json::{Value, json};

    #[test]
    fn fragmented_tile_erase_restores_stacks_and_keeps_unrelated_changes() {
        let mut p = Project::new();
        let key = p.level_keys()[0];
        p.add_layer("Tiles", "Tiles", 16).unwrap();
        p.resize_level(key, 256, 256, 0, 0).unwrap();
        let mut tiles = Vec::new();
        let mut cells = Vec::new();
        for y in 0..16 {
            for x in 0..16 {
                let px = [x * 16, y * 16];
                tiles.push(json!({"px":px, "t":0}));
                if x % 4 == 1 || y == 14 {
                    tiles.push(json!({"px":px, "t":1}));
                    cells.push([x, y]);
                }
            }
        }
        p.layer_mut(key, 0).unwrap()["gridTiles"] = Value::Array(tiles);
        let mut original = p.layer(key, 0).unwrap().clone();
        let mut history = History::default();
        history.begin_layer(&p, key, 0);
        p.erase_tile_cells_with_deferred(key, 0, &cells, None)
            .unwrap();
        assert!(history.commit(&p));
        // The third cell lies between two removed stacks.
        p.layer_mut(key, 0).unwrap()["gridTiles"][1]["t"] = json!(9);
        original["gridTiles"][3]["t"] = json!(9);
        let edited = p.layer(key, 0).unwrap().clone();
        assert!(history.undo_level(&mut p, key));
        assert_eq!(p.layer(key, 0).unwrap(), &original);
        assert!(history.redo_level(&mut p, key));
        assert_eq!(p.layer(key, 0).unwrap(), &edited);
    }

    #[test]
    fn mixed_tile_splices_follow_original_offsets_or_journal_order() {
        for ordered in [true, false] {
            let values = (0..128).map(Value::from).collect::<Vec<_>>();
            let original = json!({"layerInstances":[{"layerDefUid":1,"autoLayerTiles":values}]});
            let mut expected = values;
            let mut edits = Vec::new();
            for i in (0..32).rev() {
                let start = if ordered { i * 4 } else { i % 3 };
                let end = start + i % 3;
                let run = |values: &[Value]| Run {
                    start,
                    len: values.len(),
                    bytes: serde_json::to_vec(values).unwrap(),
                };
                let added = vec![json!(-1); (i + 1) % 3];
                edits.push(Edit {
                    key: (1, "autoLayerTiles"),
                    before: run(&expected[start..end]),
                    after: run(&added),
                });
                expected.splice(start..end, added);
            }
            let mut actual = original.clone();
            restore(&mut actual, &edits, false);
            assert_eq!(
                actual["layerInstances"][0]["autoLayerTiles"],
                Value::Array(expected)
            );
            restore(&mut actual, &edits, true);
            assert_eq!(actual, original);
        }
    }

    #[test]
    fn sparse_stroke_replays_cell_changes_and_ordered_stack_splices() {
        let mut p = Project::new();
        let key = LevelKey {
            world: None,
            level: 0,
        };
        p.add_layer("Ground", "IntGrid", 16).unwrap();
        let layer = p.layer_mut(key, 0).unwrap();
        layer["intGridCsv"] = json!(vec![0; 30000]);
        layer["autoLayerTiles"] = json!(
            (0..100)
                .map(|cell| json!({"d":[1,cell],"t":cell}))
                .collect::<Vec<_>>()
        );
        layer["gridTiles"] = json!([{"d":[1],"t":0},{"d":[1],"t":5}]);
        let before = layer.clone();
        let mut history = History::default();
        history.begin_layer(&p, key, 0);
        assert!(!history.commit(&p));
        history.begin_layer(&p, key, 0);
        let layer = p.layer_mut(key, 0).unwrap();
        layer["intGridCsv"][2] = json!(1);
        layer["intGridCsv"][28999] = json!(2);
        let generated = layer["autoLayerTiles"].as_array_mut().unwrap();
        generated.remove(4);
        generated.insert(90, json!({"d":[1,90],"t":105}));
        generated.push(json!({"d":[2,0],"t":0}));
        layer["gridTiles"].as_array_mut().unwrap().reverse();
        let after = layer.clone();
        assert!(history.commit(&p));
        let action = history.undo.last().unwrap();
        assert!(action.changes.is_empty());
        let size: usize = action
            .buffer_edits
            .iter()
            .map(|e| e.before.len + e.after.len)
            .sum();
        assert!(size <= 12, "unexpectedly kept {size} values");
        assert!(history.undo_level(&mut p, key));
        assert_eq!(p.layer(key, 0).unwrap(), &before);
        assert!(history.redo_level(&mut p, key));
        assert_eq!(p.layer(key, 0).unwrap(), &after);
        history.begin_layer(&p, key, 0);
        let layer = p.layer_mut(key, 0).unwrap();
        layer["visible"] = json!(false);
        layer["gridTiles"] = json!([]);
        layer["intGridCsv"][2] = json!(0);
        assert!(history.cancel(&mut p));
        assert_eq!(p.layer(key, 0).unwrap(), &after);
    }
}
