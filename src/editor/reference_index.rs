//! Keep only entity positions and reverse edges, never the decoded map or its tile buffers.
use super::{canvas, entity_inspector::entity_links, *};
use ldtk_core::{EntityMatch, LevelRevision};
use std::collections::HashMap;

#[derive(Default)]
pub(super) struct ReferenceIndex {
    levels: Vec<LevelLinks>,
}

type Position = (usize, usize);

struct LevelLinks {
    key: LevelKey,
    revision: Option<LevelRevision>,
    targets: HashMap<String, Position>,
    incoming: HashMap<String, Vec<Position>>,
}

impl LevelLinks {
    fn build(key: LevelKey, level: &Value, revision: Option<LevelRevision>) -> Self {
        let mut targets = HashMap::new();
        let mut incoming = HashMap::<String, Vec<Position>>::new();
        for (layer_index, layer) in canvas::values(&level["layerInstances"]).iter().enumerate() {
            for (entity_index, entity) in
                canvas::values(&layer["entityInstances"]).iter().enumerate()
            {
                let position = (layer_index, entity_index);
                if let Some(iid) = entity["iid"].as_str() {
                    targets.insert(iid.into(), position);
                }
                for link in entity_links(entity) {
                    let sources = incoming.entry(link.iid.into()).or_default();
                    // An array may mention the same destination more than once.
                    // The menu expands individual slots after finding the owner.
                    if sources.last() != Some(&position) {
                        sources.push(position);
                    }
                }
            }
        }
        Self {
            key,
            revision,
            targets,
            incoming,
        }
    }

    fn resolve<'a>(
        &self,
        project: &'a Project,
        (layer_index, entity_index): Position,
    ) -> Option<EntityMatch<'a>> {
        let level = project.level_summary(self.key)?;
        let entity =
            level["layerInstances"].get(layer_index)?["entityInstances"].get(entity_index)?;
        Some(EntityMatch {
            level: self.key,
            layer_index,
            entity_index,
            entity,
        })
    }
}

impl ReferenceIndex {
    // Weak revision identities change on edit, undo and reload. Inline levels
    // have no revision token and must be read again to avoid stale positions.
    pub fn refresh(&mut self, project: &Project) {
        let mut slot = 0;
        for key in project.iter_level_keys() {
            let revision = project.level_revision(key);
            if revision.is_some()
                && self
                    .levels
                    .get(slot)
                    .is_some_and(|l| l.key == key && l.revision == revision)
            {
                slot += 1;
                continue;
            }
            let Some(level) = project.level_summary(key) else {
                continue;
            };
            let links = LevelLinks::build(key, level, revision);
            if let Some(existing) = self.levels.get_mut(slot) {
                *existing = links;
            } else {
                self.levels.push(links);
            }
            slot += 1;
        }
        self.levels.truncate(slot);
    }

    pub fn find<'p>(&self, project: &'p Project, iid: &str) -> Option<EntityMatch<'p>> {
        self.levels
            .iter()
            .find_map(|l| l.resolve(project, *l.targets.get(iid)?))
    }

    pub fn sources<'a, 'p: 'a>(
        &'a self,
        project: &'p Project,
        iid: &'a str,
    ) -> impl Iterator<Item = EntityMatch<'p>> + 'a {
        self.levels.iter().flat_map(move |l| {
            l.incoming
                .get(iid)
                .into_iter()
                .flatten()
                .filter_map(move |&pos| l.resolve(project, pos))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn external_links_refresh_after_edit_undo_reload_and_removal() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("world.ldtk");
        let mut p = Project::new();
        let source = p.level_keys()[0];
        p.add_layer("Actors", "Entities", 16).unwrap();
        let door = p.add_entity_def("Door", 16, 16).unwrap();
        let field = p
            .add_field_definition(Some(door), "target", "EntityRef", false)
            .unwrap();
        let other = p.add_level(None, "Cave", 256, 256).unwrap();
        p.add_entity(source, 0, door, 32, 32).unwrap();
        p.add_entity(other, 0, door, 64, 64).unwrap();
        let id = |key| text(&p.layer(key, 0).unwrap()["entityInstances"][0], "iid", "").to_owned();
        let (from, to) = (id(source), id(other));
        p.set_field_value(source, Some(&from), field, json!({"entityIid":to}))
            .unwrap();
        p.set_external_levels(true).unwrap();
        p.save(&path).unwrap();
        let mut p = Project::load(&path).unwrap();
        let mut index = ReferenceIndex::default();
        index.refresh(&p);
        assert_eq!(index.find(&p, &to).unwrap().level, other);
        let original = index.levels[1]
            .targets
            .get_key_value(&to)
            .unwrap()
            .0
            .as_ptr();
        let unchanged = p.level_revision(other);
        assert!(unchanged.is_some());
        assert_eq!(index.sources(&p, &to).count(), 1);
        let mut history = History::default();
        history.begin(&p, source);
        p.layer_mut(source, 0).unwrap()["entityInstances"][0]["fieldInstances"][0]["__value"] =
            Value::Null;
        history.commit(&p);
        index.refresh(&p);
        assert!(index.levels[1].revision == unchanged);
        assert_eq!(
            index.levels[1]
                .targets
                .get_key_value(&to)
                .unwrap()
                .0
                .as_ptr(),
            original,
            "an untouched external level must reuse its existing index"
        );
        assert_eq!(index.sources(&p, &to).count(), 0);
        assert!(history.undo(&mut p));
        index.refresh(&p);
        assert_eq!(index.sources(&p, &to).count(), 1);
        p.remove_level(other).unwrap();
        index.refresh(&p);
        assert!(index.find(&p, &to).is_none());
        let p = Project::load(&path).unwrap();
        index.refresh(&p);
        assert_eq!(index.find(&p, &to).unwrap().level, other);
    }
}
