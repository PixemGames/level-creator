use super::{ExternalLevels, Project};
use serde_json::Value;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct LevelKey {
    pub world: Option<usize>,
    pub level: usize,
}

/// A borrowed entity and its position in the project document.
pub struct EntityMatch<'a> {
    pub level: LevelKey,
    pub layer_index: usize,
    pub entity_index: usize,
    pub entity: &'a Value,
}

/// Metadata passes can borrow definitions while updating root, world and
/// external levels. No definition is removed from the ordered JSON object.
pub(crate) struct LevelSummariesMut<'a> {
    root: Option<&'a mut Value>,
    worlds: Option<&'a mut Value>,
    root_layout: Option<&'a str>,
    external: &'a mut ExternalLevels,
}

impl LevelSummariesMut<'_> {
    pub(crate) fn layout(&self, world: Option<usize>) -> Option<&str> {
        match world {
            Some(i) => self.worlds.as_deref()?.get(i)?["worldLayout"].as_str(),
            None => self.root_layout,
        }
    }

    pub(crate) fn get_mut(&mut self, key: LevelKey) -> Option<&mut Value> {
        let levels = match key.world {
            Some(i) => self.worlds.as_deref_mut()?.get_mut(i)?.get_mut("levels")?,
            None => self.root.as_deref_mut()?,
        };
        resolve_summary_mut(levels.get_mut(key.level)?, self.external)
    }
}

fn resolve_summary_mut<'a>(
    stub: &'a mut Value,
    external: &'a mut ExternalLevels,
) -> Option<&'a mut Value> {
    if let Some(rel) = stub["externalRelPath"].as_str() {
        return Some(external.0.get_mut(rel)?.summary_mut());
    }
    Some(stub)
}

impl Project {
    pub(crate) fn definitions_and_summaries_mut(&mut self) -> (&Value, LevelSummariesMut<'_>) {
        let mut defs = &Value::Null;
        let mut summaries = LevelSummariesMut {
            root: None,
            worlds: None,
            root_layout: None,
            external: &mut self.external_levels,
        };
        // Iteration yields disjoint borrows even with serde_json's ordered map.
        for (key, value) in self.json.as_object_mut().into_iter().flatten() {
            match key.as_str() {
                "defs" => defs = value,
                "levels" => summaries.root = Some(value),
                "worlds" => summaries.worlds = Some(value),
                "worldLayout" => summaries.root_layout = value.as_str(),
                _ => {}
            }
        }
        (defs, summaries)
    }

    /// Snapshot the keys when an operation needs to mutate the project during traversal.
    pub fn level_keys(&self) -> Vec<LevelKey> {
        self.iter_level_keys().collect()
    }

    /// Visit root levels first, then each world's levels in document order.
    pub fn iter_level_keys(&self) -> impl Iterator<Item = LevelKey> + '_ {
        self.world_indices()
            .flat_map(|world| self.level_keys_in_world(world))
    }

    pub(crate) fn world_indices(&self) -> impl Iterator<Item = Option<usize>> + use<> {
        let count = self.json["worlds"].as_array().map_or(0, Vec::len);
        std::iter::once(None).chain((0..count).map(Some))
    }

    /// Only the length is captured, so callers can edit levels while walking this world.
    pub fn level_keys_in_world(
        &self,
        world: Option<usize>,
    ) -> impl ExactSizeIterator<Item = LevelKey> + DoubleEndedIterator + use<> {
        let count = self.level_stubs_in_world(world).len();
        (0..count).map(move |level| LevelKey { world, level })
    }

    fn level_stubs_in_world(&self, world: Option<usize>) -> &[Value] {
        let container = match world {
            Some(index) => self.json["worlds"].get(index),
            None => Some(&self.json),
        };
        container
            .and_then(|c| c["levels"].as_array())
            .map_or(&[], Vec::as_slice)
    }

    /// Visit available levels in document order, retaining the keys of external levels.
    pub fn levels_in_world(
        &self,
        world: Option<usize>,
    ) -> impl DoubleEndedIterator<Item = (LevelKey, &Value)> {
        self.levels_in_world_from(world, 0, Self::resolve_level_stub)
    }

    /// World layout and entity queries do not require the tile buffers.
    pub fn level_summaries_in_world(
        &self,
        world: Option<usize>,
    ) -> impl DoubleEndedIterator<Item = (LevelKey, &Value)> {
        self.levels_in_world_from(world, 0, Self::resolve_summary_stub)
    }

    /// Visit available level documents starting at this slot, then continue into later worlds.
    pub fn iter_levels_from(&self, start: LevelKey) -> impl Iterator<Item = (LevelKey, &Value)> {
        self.resolve_levels_from(start, Self::resolve_level_stub)
    }

    /// Document order, including root levels, without decoding tile buffers.
    pub fn iter_level_summaries(&self) -> impl Iterator<Item = (LevelKey, &Value)> {
        self.iter_level_summaries_from(LevelKey::default())
    }

    /// Resume a metadata scan without decoding the tile buffers of skipped levels.
    pub fn iter_level_summaries_from(
        &self,
        start: LevelKey,
    ) -> impl Iterator<Item = (LevelKey, &Value)> {
        self.resolve_levels_from(start, Self::resolve_summary_stub)
    }

    fn resolve_levels_from<'a>(
        &'a self,
        start: LevelKey,
        resolve: impl Fn(&'a Self, &'a Value) -> Option<&'a Value> + Copy + 'a,
    ) -> impl Iterator<Item = (LevelKey, &'a Value)> {
        self.world_indices()
            .skip(start.world.map_or(0, |i| i.saturating_add(1)))
            .flat_map(move |world| {
                let offset = if world == start.world { start.level } else { 0 };
                self.levels_in_world_from(world, offset, resolve)
            })
    }

    fn levels_in_world_from<'a>(
        &'a self,
        world: Option<usize>,
        start: usize,
        resolve: impl Fn(&'a Self, &'a Value) -> Option<&'a Value> + 'a,
    ) -> impl DoubleEndedIterator<Item = (LevelKey, &'a Value)> {
        self.level_stubs_in_world(world)
            .iter()
            .enumerate()
            .skip(start)
            .filter_map(move |(level, stub)| {
                resolve(self, stub).map(|data| (LevelKey { world, level }, data))
            })
    }

    /// Missing external documents retain their slot so each caller can report the load error.
    pub(crate) fn positioned_levels(
        &self,
        world: Option<usize>,
    ) -> impl ExactSizeIterator<Item = Option<(&Value, [i64; 2])>> {
        let container = match world {
            Some(index) => &self.json["worlds"][index],
            None => &self.json,
        };
        let layout = container["worldLayout"].as_str().unwrap_or("Free");
        let mut cursor = 0_i64;
        self.level_stubs_in_world(world).iter().map(move |stub| {
            let level = self.resolve_summary_stub(stub)?;
            let position = if layout.starts_with("Linear") {
                let horizontal = layout == "LinearHorizontal";
                let origin = cursor;
                let extent = level[if horizontal { "pxWid" } else { "pxHei" }]
                    .as_i64()
                    .unwrap_or(0);
                cursor = cursor.saturating_add(extent).saturating_add(48);
                if horizontal { [origin, 0] } else { [0, origin] }
            } else {
                [
                    level["worldX"].as_i64().unwrap_or(0),
                    level["worldY"].as_i64().unwrap_or(0),
                ]
            };
            Some((level, position))
        })
    }

    pub fn level_key_by_iid(&self, iid: &str) -> Option<LevelKey> {
        self.iter_level_summaries()
            .find_map(|(key, level)| (level["iid"] == iid).then_some(key))
    }

    pub fn level_by_iid(&self, iid: &str) -> Option<(LevelKey, &Value)> {
        let key = self.level_key_by_iid(iid)?;
        Some((key, self.level(key)?))
    }

    pub fn entity_by_iid(&self, iid: &str) -> Option<EntityMatch<'_>> {
        self.iter_entities()
            .find(|found| found.entity["iid"] == iid)
    }

    /// Visit entities in level, layer and instance order, resolving external levels.
    pub fn iter_entities(&self) -> impl Iterator<Item = EntityMatch<'_>> {
        self.iter_entities_after(None)
    }

    /// Resume after a previously visited (level, layer index, entity index).
    /// Positions are valid until levels, layers or entities are reordered, inserted or removed.
    pub fn iter_entities_after(
        &self,
        previous: Option<(LevelKey, usize, usize)>,
    ) -> impl Iterator<Item = EntityMatch<'_>> {
        let (start, start_layer, start_entity) = previous
            .map(|(key, layer, entity)| (key, layer, entity.saturating_add(1)))
            .unwrap_or_default();
        self.iter_level_summaries_from(start)
            .flat_map(move |(level, document)| {
                document["layerInstances"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .enumerate()
                    .skip(if level == start { start_layer } else { 0 })
                    .flat_map(move |(layer_index, layer)| {
                        let skip = if level == start && layer_index == start_layer {
                            start_entity
                        } else {
                            0
                        };
                        layer["entityInstances"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .enumerate()
                            .skip(skip)
                            .map(move |(entity_index, entity)| EntityMatch {
                                level,
                                layer_index,
                                entity_index,
                                entity,
                            })
                    })
            })
    }

    pub(super) fn level_stub(&self, key: LevelKey) -> Option<&Value> {
        let container = match key.world {
            Some(world) => self.json.get("worlds")?.get(world)?,
            None => &self.json,
        };
        container.get("levels")?.get(key.level)
    }

    pub(super) fn level_stub_mut(&mut self, key: LevelKey) -> Option<&mut Value> {
        Self::stub_mut(&mut self.json, key)
    }

    fn stub_mut(json: &mut Value, key: LevelKey) -> Option<&mut Value> {
        let container = match key.world {
            Some(world) => json.get_mut("worlds")?.get_mut(world)?,
            None => json,
        };
        container.get_mut("levels")?.get_mut(key.level)
    }

    /// Placement and entity metadata. Tile buffers may be absent on a cold Level.
    pub fn level_summary(&self, key: LevelKey) -> Option<&Value> {
        self.resolve_summary_stub(self.level_stub(key)?)
    }

    fn resolve_summary_stub<'a>(&'a self, stub: &'a Value) -> Option<&'a Value> {
        match stub["externalRelPath"].as_str() {
            Some(rel) => self.external_levels.summary(rel),
            None => Some(stub),
        }
    }

    // Metadata-only passes must preserve layer order, tile buffers and rule inputs.
    pub(crate) fn level_summary_mut(&mut self, key: LevelKey) -> Option<&mut Value> {
        resolve_summary_mut(
            Self::stub_mut(&mut self.json, key)?,
            &mut self.external_levels,
        )
    }

    pub fn level(&self, key: LevelKey) -> Option<&Value> {
        self.resolve_level_stub(self.level_stub(key)?)
    }

    fn resolve_level_stub<'a>(&'a self, stub: &'a Value) -> Option<&'a Value> {
        match stub.get("externalRelPath").and_then(Value::as_str) {
            Some(rel) => self.external_levels.get(rel),
            None => Some(stub),
        }
    }

    pub fn level_mut(&mut self, key: LevelKey) -> Option<&mut Value> {
        let rel = self
            .level_stub(key)?
            .get("externalRelPath")
            .and_then(Value::as_str)
            .map(str::to_owned);
        if let Some(rel) = rel {
            return self.external_levels.get_mut(&rel);
        }
        self.level_stub_mut(key)
    }

    pub(crate) fn set_level_name(&mut self, key: LevelKey, name: String) {
        if self.level_summary(key).expect("validated level")["identifier"] != name {
            self.level_summary_mut(key).expect("validated level")["identifier"] =
                Value::String(name.clone());
        }
        let stub = self.level_stub_mut(key).expect("validated level");
        if stub["identifier"] != name {
            stub["identifier"] = Value::String(name);
        }
    }

    pub fn layer(&self, key: LevelKey, layer: usize) -> Option<&Value> {
        self.level(key)?.get("layerInstances")?.get(layer)
    }
    pub fn layer_mut(&mut self, key: LevelKey, layer: usize) -> Option<&mut Value> {
        self.level_mut(key)?
            .get_mut("layerInstances")?
            .get_mut(layer)
    }
    // Entity-only edits must not decode or replace the layer's tile buffers.
    /// Layer metadata and entities. Use `layer` when reading tile buffers.
    pub fn layer_summary(&self, key: LevelKey, layer: usize) -> Option<&Value> {
        self.level_summary(key)?.get("layerInstances")?.get(layer)
    }

    /// Read IntGrid cells in row order without decoding a packed level.
    /// Invalid JSON values retain their position as None, even in partial reads.
    pub fn int_grid_values(
        &self,
        key: LevelKey,
        layer: usize,
    ) -> Option<impl ExactSizeIterator<Item = Option<i64>> + Clone> {
        let csv = self.layer_summary(key, layer)?["intGridCsv"].as_array()?;
        let packed = self.world_layers(key).and_then(|layers| layers.get(layer));
        let count = packed.map_or(csv.len(), |data| data.cells.len());
        Some((0..count).map(move |index| match packed {
            Some(data) => Some(i64::from(data.cells[index])),
            None => csv[index].as_i64(),
        }))
    }

    pub(crate) fn layer_summary_mut(&mut self, key: LevelKey, layer: usize) -> Option<&mut Value> {
        self.level_summary_mut(key)?
            .get_mut("layerInstances")?
            .get_mut(layer)
    }
    pub fn layer_def(&self, uid: i64) -> Option<&Value> {
        self.definition("layers", uid)
    }
    pub fn tileset(&self, uid: i64) -> Option<&Value> {
        self.definition("tilesets", uid)
    }
    pub(crate) fn definition(&self, kind: &str, uid: i64) -> Option<&Value> {
        self.json
            .get("defs")?
            .get(kind)?
            .as_array()?
            .iter()
            .find(|value| value.get("uid").and_then(Value::as_i64) == Some(uid))
    }
}
