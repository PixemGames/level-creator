//! Editing points does not change the order of their owning entities.
//! Borrow only the selected owners, after all entity moves and removals.
use super::{Transfer, n, transform};
use crate::{Result, workflow::invalid};
use indexmap::IndexMap;
use serde_json::{Value, json};
use std::collections::{BTreeSet, HashMap};

struct PointOwners<'s, 'l> {
    entities: HashMap<&'s str, Option<&'l mut Value>>,
}

impl<'s, 'l> PointOwners<'s, 'l> {
    fn new(points: &'s [Value], layer: &'l mut Value) -> Self {
        let mut entities = HashMap::new();
        for point in points {
            if let Some(id) = point["entityIid"].as_str() {
                entities.insert(id, None);
            }
        }
        let mut remaining = entities.len();
        for entity in layer
            .get_mut("entityInstances")
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
        {
            if remaining == 0 {
                break;
            }
            if let Some(slot) = entity["iid"].as_str().and_then(|id| entities.get_mut(id))
                && slot.is_none()
            {
                *slot = Some(entity);
                remaining -= 1;
            }
        }
        Self { entities }
    }

    fn field(
        &mut self,
        owner: &str,
        uid: &Value,
        skip_missing_owner: bool,
    ) -> Result<Option<&mut Value>> {
        let Some(fields) = self
            .entities
            .get_mut(owner)
            .and_then(Option::as_deref_mut)
            .and_then(|entity| entity.get_mut("fieldInstances"))
            .and_then(Value::as_array_mut)
        else {
            return if skip_missing_owner {
                Ok(None)
            } else {
                Err(invalid("selected point owner no longer exists"))
            };
        };
        fields
            .iter_mut()
            .find(|field| field["defUid"] == *uid)
            .map(Some)
            .ok_or_else(|| invalid("selected point field missing"))
    }
}

fn point_edits(points: &[Value]) -> Vec<(usize, &Value)> {
    let mut edits: Vec<_> = points
        .iter()
        .map(|point| (point["arrayIndex"].as_u64().unwrap_or(0) as usize, point))
        .collect();
    edits.sort_by_key(|(index, _)| std::cmp::Reverse(*index));
    edits
}

fn remove_slots(values: &mut Vec<Value>, removed: &[usize]) {
    let mut indices = removed.iter().copied().peekable();
    let mut index = 0;
    values.retain(|_| {
        let keep = indices.next_if_eq(&index).is_none();
        index += 1;
        keep
    });
}

pub(super) fn delete_points(
    entry: &Value,
    layer: &mut Value,
    deleted: &BTreeSet<String>,
) -> Result<usize> {
    let Some(points) = entry["points"].as_array().filter(|p| !p.is_empty()) else {
        return Ok(0);
    };
    let mut owners = PointOwners::new(points, layer);
    let mut count = 0;
    // A few edits per entity are cheaper to apply directly than to group.
    let compact = points.len() > owners.entities.len().saturating_mul(4);
    let mut removals = IndexMap::<_, Vec<usize>>::new();
    for (index, point) in point_edits(points) {
        let key = (&point["entityIid"], &point["fieldDefUid"]);
        if compact {
            removals.entry(key).or_default().push(index);
        } else {
            count += owners.delete_slots(key, &mut [index], deleted)?;
        }
    }
    // Keep validation order even when different owners' points are interleaved.
    for (key, mut slots) in removals {
        count += owners.delete_slots(key, &mut slots, deleted)?;
    }
    Ok(count)
}

impl PointOwners<'_, '_> {
    fn delete_slots(
        &mut self,
        (owner, uid): (&Value, &Value),
        slots: &mut [usize],
        deleted: &BTreeSet<String>,
    ) -> Result<usize> {
        let owner = owner
            .as_str()
            .ok_or_else(|| invalid("point owner missing"))?;
        if deleted.contains(owner) {
            return Ok(0);
        }
        let Some(field) = self.field(owner, uid, false)? else {
            return Ok(0);
        };
        // Repeated slots remove sequentially, including any shifted successors.
        if slots.len() == 1 || slots.windows(2).any(|w| w[0] == w[1]) {
            for &slot in slots.iter() {
                put_point(field, slot, None, false)?;
            }
        } else if let Some(values) = field["realEditorValues"].as_array_mut() {
            slots.reverse();
            remove_slots(values, slots);
        } else {
            field["realEditorValues"] = json!([]);
        }
        Ok(slots.len())
    }
}

/// Work with the private selection copy, keeping unknown per-point attributes.
pub(super) fn take_points(entry: &mut Value) -> Vec<Value> {
    match entry.get_mut("points").map(std::mem::take) {
        Some(Value::Array(points)) => points,
        _ => Vec::new(),
    }
}

pub(super) fn refresh_point(point: &mut Value, owner: &Value) -> bool {
    let Some(field) = owner["fieldInstances"]
        .as_array()
        .and_then(|fields| fields.iter().find(|f| f["defUid"] == point["fieldDefUid"]))
    else {
        return false;
    };
    let value = if field["__type"] == "Array<Point>" {
        &field["__value"][point["arrayIndex"].as_u64().unwrap_or(0) as usize]
    } else {
        &field["__value"]
    };
    if value.is_null() {
        return false;
    }
    point["value"] = value.clone();
    true
}

fn put_point(field: &mut Value, index: usize, point: Option<[i64; 2]>, insert: bool) -> Result<()> {
    let array = field["__type"] == "Array<Point>";
    if insert && point.is_none() {
        return Ok(());
    }
    if !field["realEditorValues"].is_array() {
        field["realEditorValues"] = json!([]);
    }
    let values = field["realEditorValues"]
        .as_array_mut()
        .expect("created editor values");
    if let Some([x, y]) = point {
        let wrapper = json!({"id":"V_String","params":[format!("{x},{y}")]});
        if array && insert {
            if index > values.len() {
                return Err(invalid("selected point index changed"));
            }
            values.insert(index, wrapper);
        } else {
            if index >= values.len() {
                if array {
                    return Err(invalid("selected point index changed"));
                }
                values.resize(index + 1, Value::Null);
            }
            values[index] = wrapper;
        }
    } else if index < values.len() {
        values.remove(index);
    }
    Ok(())
}
pub(super) fn points_in(layer: &Value, rect: [i64; 4], all: bool) -> Vec<Value> {
    let mut out = vec![];
    for entity in layer["entityInstances"].as_array().into_iter().flatten() {
        for field in entity["fieldInstances"].as_array().into_iter().flatten() {
            let kind = field["__type"].as_str().unwrap_or("");
            if kind != "Point" && kind != "Array<Point>" {
                continue;
            }
            let value = &field["__value"];
            let values = if kind == "Array<Point>" {
                value.as_array().map(Vec::as_slice).unwrap_or_default()
            } else {
                std::slice::from_ref(value)
            };
            for (index, value) in values.iter().enumerate() {
                let (Some(x), Some(y)) = (value["cx"].as_i64(), value["cy"].as_i64()) else {
                    continue;
                };
                if all
                    || (x >= rect[0]
                        && y >= rect[1]
                        && x < rect[0] + rect[2]
                        && y < rect[1] + rect[3])
                {
                    out.push(json!({"entityIid":entity["iid"],"fieldDefUid":field["defUid"],"arrayIndex":index,"isArray":kind=="Array<Point>","value":value}));
                }
            }
        }
    }
    out
}
// Only clipped array slots change the indices of later points. Keys use
// destination IIDs, including originals retained by copy limits.
pub(super) type ClippedPoints = HashMap<String, HashMap<i64, Vec<usize>>>;

/// Coordinates shared by the actual edit and the selection returned to the editor.
#[derive(Clone, Copy)]
pub(super) struct PointTransform {
    pub source_offset: [i64; 2],
    pub offset: [i64; 2],
    pub grid: i64,
    pub origin: [i64; 2],
    pub size: [i64; 2],
    pub target: [i64; 2],
    pub flips: [bool; 2],
    pub bounds: [i64; 2],
}

impl PointTransform {
    /// The owner can move by pixels while its path moves by whole grid cells.
    pub(super) fn translated(mut self, entry: &Value) -> Self {
        if entry["pointTranslation"].is_array() {
            self.target = std::array::from_fn(|axis| {
                self.origin[axis] + entry["pointTranslation"][axis].as_i64().unwrap_or(0)
            });
        }
        self
    }

    pub(super) fn map(&self, point: [i64; 2]) -> [i64; 2] {
        let px = transform(
            std::array::from_fn(|axis| self.source_offset[axis] + point[axis] * self.grid),
            self.origin,
            self.size,
            self.target,
            [self.grid; 2],
            self.flips,
        );
        std::array::from_fn(|axis| (px[axis] - self.offset[axis]) / self.grid)
    }

    pub(super) fn contains(&self, [x, y]: [i64; 2]) -> bool {
        x >= 0 && y >= 0 && x < self.bounds[0] && y < self.bounds[1]
    }

    fn check_destination(&self, point: [i64; 2], transfer: Transfer) -> Result<bool> {
        // Reject a partial cut so the entire selection can be retried.
        let inside = self.contains(point);
        if !inside && transfer == Transfer::Cut {
            return Err(invalid("cut points do not fit at this position"));
        }
        Ok(inside)
    }

    pub(super) fn edit_selected<'a>(
        &self,
        selected: &'a [Value],
        layer: &mut Value,
        transfer: Transfer,
        old_ids: &BTreeSet<String>,
        clipped_fields: &mut Vec<(&'a Value, Option<String>)>,
    ) -> Result<usize> {
        let mut owners = PointOwners::new(selected, layer);
        let duplicate = transfer != Transfer::Move;
        let mut count = 0;
        let mut points = point_edits(selected);

        // A cut already removed its slots. Restore low indices first so each
        // subsequent insertion lands at its original position in the path.
        if transfer == Transfer::Cut {
            points.reverse();
        }
        for (idx, point) in points {
            let owner = point["entityIid"]
                .as_str()
                .ok_or_else(|| invalid("point owner missing"))?;
            if duplicate && old_ids.contains(owner) {
                continue;
            }
            let value = &point["value"];
            let pt = self.map([n(value, "cx"), n(value, "cy")]);
            let uid = &point["fieldDefUid"];
            let Some(field) = owners.field(owner, uid, old_ids.contains(owner))? else {
                continue;
            };
            let insert = duplicate && field["__type"] == "Array<Point>";
            let in_bounds = self.check_destination(pt, transfer)?;
            put_point(field, idx, in_bounds.then_some(pt), insert)?;
            if !in_bounds {
                clipped_fields.push((uid, field["__identifier"].as_str().map(str::to_owned)));
            }
            count += 1;
        }
        Ok(count)
    }

    pub(super) fn move_entity_points(
        &self,
        entity: &mut Value,
        owner: &str,
        transfer: Transfer,
        clipped: &mut ClippedPoints,
    ) -> Result<()> {
        for field in entity["fieldInstances"]
            .as_array_mut()
            .into_iter()
            .flatten()
        {
            let kind = field["__type"].as_str().unwrap_or("");
            if kind != "Point" && kind != "Array<Point>" {
                continue;
            }
            let array = kind == "Array<Point>";
            let len = if array {
                field["__value"].as_array().map_or(0, Vec::len)
            } else {
                1
            };
            let mut removed = Vec::new();
            for index in 0..len {
                let value = if array {
                    &field["__value"][index]
                } else {
                    &field["__value"]
                };
                let (Some(x), Some(y)) = (value["cx"].as_i64(), value["cy"].as_i64()) else {
                    continue;
                };
                let p = self.map([x, y]);
                let inside = self.check_destination(p, transfer)?;
                if array && !inside {
                    removed.push(index);
                } else {
                    put_point(field, index, inside.then_some(p), false)?;
                }
            }
            if !removed.is_empty() {
                // Geometry-aware paste resolves selection slots before the deferred
                // field refresh. Keep the two arrays aligned, including null slots.
                for name in ["realEditorValues", "__value"] {
                    if let Some(values) = field[name].as_array_mut() {
                        remove_slots(values, &removed);
                    }
                }
                if let Some(uid) = field["defUid"].as_i64() {
                    clipped
                        .entry(owner.to_owned())
                        .or_default()
                        .insert(uid, removed);
                }
            }
        }
        Ok(())
    }
}
