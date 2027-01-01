//! Borrowed lookups shared within one canvas or palette pass. No invalidation
//! is needed when a document is edited, reloaded or replaced.
use super::{text, values};
use crate::app::definition_names::EntityDefinitions;
use ldtk_core::{LevelKey, Project};
use serde_json::Value;
use std::{cell::OnceCell, collections::HashMap};

struct FieldIndex<'a> {
    items: &'a [Value],
    key: &'static str,
    by_uid: HashMap<&'a Value, &'a Value>,
}

impl<'a> FieldIndex<'a> {
    fn new(items: &'a [Value], key: &'static str, lookups: usize) -> Self {
        let mut by_uid = HashMap::new();
        // Keep a linear scan for short lists and single lookups. Imported
        // duplicates must resolve to the first record in either path.
        if lookups > 8 && items.len() > 8 {
            by_uid.reserve(items.len());
            for item in items {
                by_uid.entry(&item[key]).or_insert(item);
            }
        }
        Self { items, key, by_uid }
    }

    fn get(&self, uid: &Value) -> Option<&'a Value> {
        if self.by_uid.is_empty() {
            self.items.iter().find(|item| item[self.key] == *uid)
        } else {
            self.by_uid.get(uid).copied()
        }
    }
}

pub(super) fn instance_lookup<'a>(
    owner: &'a Value,
    lookups: usize,
) -> impl Fn(&Value) -> Option<&'a Value> {
    let fields = FieldIndex::new(values(&owner["fieldInstances"]), "defUid", lookups);
    move |def| fields.get(&def["uid"])
}

type EntityLocation<'a> = (LevelKey, &'a Value, &'a Value);
type ReferenceSource<'a> = (LevelKey, &'a Value, &'a Value, &'a Value);
type LinkDefinitions<'a> = HashMap<&'a Value, Vec<&'a Value>>;
type EntityLayer<'a> = (LevelKey, &'a Value, &'a [Value]);
type Incoming<'a> = HashMap<&'a str, Vec<ReferenceSource<'a>>>;

/// Borrowed once per frame by the canvas, neighbouring levels or a palette.
pub(crate) struct SceneIndex<'a> {
    pub(super) project: &'a Project,
    pub(super) field_enums: ldtk_core::FieldEnumLookup<'a>,
    pub(super) palettes: super::overview::PaletteHashes,
    definitions: OnceCell<EntityDefinitions<'a>>,
    link_definitions: OnceCell<LinkDefinitions<'a>>,
    layers: OnceCell<Vec<EntityLayer<'a>>>,
    targets: OnceCell<HashMap<&'a str, EntityLocation<'a>>>,
    incoming: OnceCell<Incoming<'a>>,
    level_fields: OnceCell<FieldIndex<'a>>,
}
impl<'a> SceneIndex<'a> {
    pub(crate) fn new(project: &'a Project) -> Self {
        Self {
            project,
            field_enums: ldtk_core::FieldEnumLookup::new(project),
            palettes: Default::default(),
            definitions: OnceCell::new(),
            link_definitions: OnceCell::new(),
            layers: OnceCell::new(),
            targets: OnceCell::new(),
            incoming: OnceCell::new(),
            level_fields: OnceCell::new(),
        }
    }

    pub(super) fn level_has_beneath_label(&self, level: &Value) -> bool {
        let fields = values(&level["fieldInstances"]);
        if fields.is_empty() {
            return false;
        }
        let definitions = self.level_fields.get_or_init(|| {
            FieldIndex::new(
                values(&self.project.json["defs"]["levelFields"]),
                "uid",
                fields.len(),
            )
        });
        fields.iter().any(|field| {
            definitions.get(&field["defUid"]).is_some_and(|fd| {
                fd["editorDisplayPos"] == "Beneath"
                    && matches!(
                        fd["editorDisplayMode"].as_str(),
                        Some(
                            "ValueOnly"
                                | "NameAndValue"
                                | "ArrayCountNoLabel"
                                | "ArrayCountWithLabel"
                        )
                    )
                    && (fd["editorAlwaysShow"] == true || !field["realEditorValues"][0].is_null())
            })
        })
    }

    #[cfg(test)]
    pub(super) fn has_records(&self) -> bool {
        self.layers.get().is_some()
    }

    pub(super) fn target(&self, iid: &str) -> Option<EntityLocation<'a>> {
        self.targets
            .get_or_init(|| {
                let layers = self.entity_layers();
                let mut targets = HashMap::with_capacity(
                    layers.iter().map(|(_, _, entities)| entities.len()).sum(),
                );
                for &(key, layer, entities) in layers {
                    for entity in entities {
                        if let Some(iid) = entity["iid"].as_str() {
                            targets.insert(iid, (key, layer, entity));
                        }
                    }
                }
                targets
            })
            .get(iid)
            .copied()
    }

    pub(super) fn incoming(&self, iid: &str) -> Option<&[ReferenceSource<'a>]> {
        if self.link_definitions().is_empty() {
            return None;
        }
        self.incoming
            .get_or_init(|| self.index_incoming())
            .get(iid)
            .map(Vec::as_slice)
    }

    pub(super) fn definitions(&self) -> &EntityDefinitions<'a> {
        self.definitions
            .get_or_init(|| EntityDefinitions::new(self.project))
    }

    pub(super) fn definition(&self, entity: &Value) -> Option<&'a Value> {
        self.definitions().get(entity)
    }

    fn link_definitions(&self) -> &LinkDefinitions<'a> {
        self.link_definitions.get_or_init(|| {
            self.definitions()
                .iter()
                .filter_map(|def| {
                    let fields: Vec<_> = values(&def["fieldDefs"])
                        .iter()
                        .filter(|f| text(f, "editorDisplayMode", "").starts_with("RefLink"))
                        .collect();
                    (!fields.is_empty()).then_some((&def["uid"], fields))
                })
                .collect()
        })
    }

    // A scene can draw incoming links without resolving any targets. Share
    // the layer scan but only build the lookup tables that the scene uses.
    fn entity_layers(&self) -> &[EntityLayer<'a>] {
        self.layers.get_or_init(|| {
            let mut layers = Vec::new();
            for (key, level) in self.project.iter_level_summaries() {
                for layer in values(&level["layerInstances"]) {
                    let entities = values(&layer["entityInstances"]);
                    if !entities.is_empty() {
                        layers.push((key, layer, entities));
                    }
                }
            }
            layers
        })
    }

    fn index_incoming(&self) -> Incoming<'a> {
        let link_definitions = self.link_definitions();
        let mut incoming = Incoming::new();
        for &(key, layer, entities) in self.entity_layers() {
            for entity in entities {
                let Some(fields) = link_definitions.get(&entity["defUid"]) else {
                    continue;
                };
                let instance = instance_lookup(entity, fields.len());
                for &fd in fields {
                    if let Some(field) = instance(fd) {
                        let v = &field["__value"];
                        for value in if fd["isArray"] == true {
                            values(v)
                        } else {
                            std::slice::from_ref(v)
                        } {
                            if let Some(iid) =
                                value["entityIid"].as_str().or_else(|| value.as_str())
                            {
                                incoming
                                    .entry(iid)
                                    .or_default()
                                    .push((key, layer, entity, fd));
                            }
                        }
                    }
                }
            }
        }
        incoming
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn beneath_labels_use_first_definition_and_current_level_values() {
        let mut project = Project::new();
        let mut defs: Vec<_> = (0..16).map(|uid| json!({"uid":uid})).collect();
        let label = json!({"uid":7,"editorDisplayPos":"Beneath","editorDisplayMode":"ValueOnly"});
        defs.push(label.clone());
        project.json["defs"]["levelFields"] = defs.into();
        let instances: Value = (0..16)
            .rev()
            .map(|uid| json!({"defUid":uid,"realEditorValues":[1]}))
            .collect();
        let mut level = json!({"fieldInstances":instances});
        assert!(!SceneIndex::new(&project).level_has_beneath_label(&level));
        project.json["defs"]["levelFields"][7] = label;
        let index = SceneIndex::new(&project);
        assert!(index.level_has_beneath_label(&level));
        level["fieldInstances"][8]["realEditorValues"] = json!([]);
        assert!(!index.level_has_beneath_label(&level));
    }

    #[test]
    #[ignore = "manual canvas reference indexing benchmark"]
    fn benchmark_entity_link_index() {
        let mut project = Project::new();
        let count = 8000;
        let types = 200;
        project.json["defs"]["entities"] = (0..types)
            .map(|uid| {
                json!({"uid":uid, "fieldDefs":[
                    {"uid":uid + types, "editorDisplayMode":"RefLinkBetweenCenters"}
                ]})
            })
            .collect();
        let entities: Value = (0..count)
            .map(|i| json!({
                "iid":i.to_string(), "defUid":i % types,
                "fieldInstances":[{"defUid":i % types + types, "__value":{"entityIid":"target"}}]
            }))
            .collect();
        project.json["levels"][0]["layerInstances"] = json!([{"entityInstances":entities}]);
        let mut times = [std::time::Duration::ZERO; 5];
        for elapsed in &mut times {
            let index = SceneIndex::new(&project);
            let start = std::time::Instant::now();
            let links = index.incoming("target").unwrap();
            *elapsed = start.elapsed();
            assert_eq!(links.len(), count as usize);
            assert_eq!(links.last().unwrap().2["iid"], "7999");
        }
        times.sort_unstable();
        eprintln!(
            "Entity link index: median {:?}, samples {times:?}",
            times[2]
        );
    }

    #[test]
    #[ignore = "manual many-link field indexing benchmark"]
    fn benchmark_dense_entity_links() {
        let mut project = Project::new();
        let defs: Value = (0..48)
            .map(|uid| json!({"uid":uid, "editorDisplayMode":"RefLinkBetweenCenters"}))
            .collect();
        let fields: Value = (0..48)
            .rev()
            .map(|uid| json!({"defUid":uid, "__value":"target"}))
            .collect();
        project.json["defs"]["entities"] = json!([{"uid":1,"fieldDefs":defs}]);
        let entities: Value = (0..512)
            .map(|id| json!({"iid":id.to_string(),"defUid":1,"fieldInstances":fields}))
            .collect();
        project.json["levels"][0]["layerInstances"] = json!([{"entityInstances":entities}]);
        let mut times = [std::time::Duration::ZERO; 5];
        for elapsed in &mut times {
            let index = SceneIndex::new(&project);
            let start = std::time::Instant::now();
            let links = index.incoming("target").unwrap();
            *elapsed = start.elapsed();
            assert_eq!(links.len(), 512 * 48);
            for (i, link) in links.iter().enumerate() {
                assert_eq!(link.3["uid"], i % 48);
            }
        }
        times.sort_unstable();
        eprintln!("Dense link index: median {:?}", times[2]);
    }

    #[test]
    fn entity_index_is_lazy_without_links_and_keeps_cross_level_sources_in_order() {
        let mut project = Project::new();
        project.json["defs"]["entities"] = json!([
            {
                "uid": 3,
                "fieldDefs": [{"uid": 4, "isArray": true, "editorDisplayMode": "Hidden"}]
            },
            {
                "uid": 3,
                "fieldDefs": [
                    {"uid": 4, "isArray": true, "editorDisplayMode": "RefLinkBetweenCenters"}
                ]
            }
        ]);
        project.json["levels"] = json!([
            {"layerInstances": [{"entityInstances": [
                {"iid": "target", "defUid": 5}
            ]}]},
            {"layerInstances": [{"entityInstances": [
                {"iid": "first", "defUid": 3, "fieldInstances": [
                    {"defUid": 4, "__value": [{"entityIid": "target"}, "missing"]}
                ]},
                {"iid": "second", "defUid": 3, "fieldInstances": [
                    {"defUid": 4, "__value": ["target"]}
                ]}
            ]}]}
        ]);
        {
            let index = SceneIndex::new(&project);
            assert!(index.incoming("target").is_none());
            assert!(!index.has_records(), "no entity scan for hidden links");
            assert_eq!(index.target("target").unwrap().0.level, 0);
            assert!(index.target("missing").is_none());
        }
        project.json["defs"]["entities"][0]["fieldDefs"][0]["editorDisplayMode"] =
            json!("RefLinkBetweenCenters");
        let index = SceneIndex::new(&project);
        let links = index.incoming("target").unwrap();
        assert!(
            index.targets.get().is_none(),
            "incoming links do not need all target IDs"
        );
        assert_eq!(links.len(), 2);
        assert_eq!(links[0].0.level, 1);
        assert_eq!(links[0].2["iid"], "first");
        assert_eq!(links[1].2["iid"], "second");
        assert_eq!(index.target("target").unwrap().0.level, 0);

        let target_first = SceneIndex::new(&project);
        assert_eq!(target_first.target("target").unwrap().0.level, 0);
        assert!(target_first.incoming.get().is_none());
        assert!(target_first.link_definitions.get().is_none());
        assert_eq!(target_first.incoming("target").unwrap(), links);
    }
}
