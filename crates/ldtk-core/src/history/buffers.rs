//! Layer history keeps dense buffers out of the recursive JSON diff. An
//! in-progress stroke owns two flat vectors per buffer. Only the changed
//! runs survive commit, including insertion/deletion in a tile stack.
use serde_json::{Map, Value};
use std::{collections::BTreeMap, ops::Range};

type Key = (i64, &'static str);
const FIELDS: [&str; 3] = ["intGridCsv", "gridTiles", "autoLayerTiles"];

#[derive(Default)]
pub(super) struct Buffers(BTreeMap<Key, Packed>);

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
    pub fn capture(&mut self, layer: &Value) -> Value {
        let (Some(uid), Some(fields)) = (layer["layerDefUid"].as_i64(), layer.as_object()) else {
            return layer.clone();
        };
        let mut result = Map::with_capacity(fields.len());
        for (name, value) in fields {
            let data = if let Some(field) = FIELDS.into_iter().find(|f| *f == name)
                && let Some(items) = value.as_array()
            {
                self.0.insert((uid, field), Packed::new(items));
                Value::Array(Vec::new())
            } else {
                value.clone()
            };
            result.insert(name.clone(), data);
        }
        Value::Object(result)
    }

    pub fn changes(&self, next: &Self) -> Option<Vec<Edit>> {
        if !self.0.keys().eq(next.0.keys()) {
            return None;
        }
        let mut edits = vec![];
        for (&key, packed) in &self.0 {
            packed.changes(&next.0[&key], key, &mut edits);
        }
        Some(edits)
    }

    // When an edit changed the layer structure or a resource was rebased,
    // hand the complete snapshot to the general history implementation.
    pub fn unpack(&self, json: &mut Value) {
        for layer in json["layerInstances"].as_array_mut().into_iter().flatten() {
            let Some(uid) = layer["layerDefUid"].as_i64() else {
                continue;
            };
            for field in FIELDS {
                if let Some(packed) = self.0.get(&(uid, field)) {
                    layer[field] = Value::Array(packed.run(0..packed.len()).values());
                }
            }
        }
    }
}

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
pub(super) struct Edit {
    key: Key,
    before: Run,
    after: Run,
}

pub(super) fn restore(level: &mut Value, edits: &[Edit], undo: bool) {
    let Some(layers) = level["layerInstances"].as_array_mut() else {
        return;
    };
    // Later runs use the original indices until the earlier ones are spliced.
    for edit in edits.iter().rev() {
        let (uid, field) = edit.key;
        let (from, to) = if undo {
            (&edit.after, &edit.before)
        } else {
            (&edit.before, &edit.after)
        };
        if let Some(layer) = layers.iter_mut().find(|l| l["layerDefUid"] == uid)
            && let Some(items) = layer.get_mut(field).and_then(Value::as_array_mut)
            && from.start + from.len <= items.len()
        {
            items.splice(from.start..from.start + from.len, to.values());
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::{History, LevelKey, Project};
    use serde_json::json;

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
