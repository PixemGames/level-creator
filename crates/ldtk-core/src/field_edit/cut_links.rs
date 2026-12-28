//! Local, in-memory links into a cut. Never read these from clipboard JSON.
use super::{field_definitions, tidy_symmetric_refs, validate_refs_with};
use crate::workflow::{field_targets, invalid, reference_fields};
use crate::{LevelKey, Project, Result};
use serde_json::Value;
use std::collections::{BTreeSet, HashMap};

struct Link {
    before: Value,
    cleared: Value,
}

type OwnerLinks = HashMap<String, HashMap<i64, Link>>;

/// The level, owner and field identities survive index changes and undo/redo.
#[derive(Default)]
pub struct CutLinks {
    levels: HashMap<String, OwnerLinks>,
}

impl CutLinks {
    pub(crate) fn capture(project: &Project, targets: &BTreeSet<String>) -> Result<Self> {
        let mut saved = Self::default();
        if targets.is_empty() {
            return Ok(saved);
        }
        for key in project.iter_level_keys() {
            let Some(level) = project.level_referencing(key, targets)? else {
                continue;
            };
            let Some(level_id) = level["iid"].as_str() else {
                continue;
            };
            for (owner, field) in reference_fields(level) {
                let (Some(id), Some(uid)) = (owner["iid"].as_str(), field["defUid"].as_i64())
                else {
                    continue;
                };
                if targets.contains(id) || !field_targets(field).any(|t| targets.contains(t)) {
                    continue;
                }
                saved
                    .levels
                    .entry(level_id.to_owned())
                    .or_default()
                    .entry(id.to_owned())
                    .or_default()
                    .insert(
                        uid,
                        Link {
                            before: field.clone(),
                            cleared: Value::Null,
                        },
                    );
            }
        }
        Ok(saved)
    }

    // Capture the actual result of reference cleanup, including array compaction.
    pub(crate) fn record_deletion(&mut self, project: &Project) {
        for (id, owners) in &mut self.levels {
            let Some(level) = project
                .level_key_by_iid(id)
                .and_then(|k| project.level_summary(k))
            else {
                continue;
            };
            for (owner, field) in reference_fields(level) {
                if let Some(link) = owner["iid"]
                    .as_str()
                    .and_then(|id| owners.get_mut(id))
                    .and_then(|fields| fields.get_mut(&field["defUid"].as_i64()?))
                {
                    link.cleared = field.clone();
                }
            }
        }
    }

    pub(crate) fn restore(
        &self,
        project: &mut Project,
        destination: LevelKey,
        moved: &BTreeSet<String>,
    ) -> Result<bool> {
        if moved.is_empty() {
            return Ok(false);
        }
        let mut edited = Vec::new();
        let mut checks = Vec::new();
        for (level_id, owners) in &self.levels {
            let Some(key) = project.level_key_by_iid(level_id) else {
                continue;
            };
            let level = project.level_summary_mut(key).expect("enumerated level");
            let before = checks.len();
            let mut restore = |owner: &mut Value| {
                let Some((id, links)) = owner["iid"].as_str().and_then(|i| owners.get_key_value(i))
                else {
                    return;
                };
                for field in owner["fieldInstances"].as_array_mut().into_iter().flatten() {
                    let Some(link) = field["defUid"].as_i64().and_then(|uid| links.get(&uid))
                    else {
                        continue;
                    };
                    // Later edits, even to another slot of the same array, take precedence.
                    if *field == link.cleared && *field != link.before {
                        field.clone_from(&link.before);
                        checks.push((key, (id != level_id).then_some(id.as_str()), &link.before));
                    }
                }
            };
            restore(level);
            for layer in level["layerInstances"].as_array_mut().into_iter().flatten() {
                for entity in layer["entityInstances"]
                    .as_array_mut()
                    .into_iter()
                    .flatten()
                {
                    restore(entity);
                }
            }
            if checks.len() != before {
                edited.push(key);
            }
        }

        let paired = validate_move(project, destination, moved, checks)?;
        for (uid, owners) in paired {
            tidy_symmetric_refs(project, uid, &owners, &mut edited)?;
        }
        let refresh_selection = edited.contains(&destination);
        if !edited.is_empty() {
            project.refresh_entity_edits(edited, BTreeSet::new())?;
        }
        Ok(refresh_selection)
    }
}

// Validate incoming and outgoing links against the same post-paste snapshot.
// Any disallowed cross-level link rejects the entire paste, including restored fields.
fn validate_move<'a>(
    project: &'a Project,
    destination: LevelKey,
    moved: &BTreeSet<String>,
    incoming: Vec<(LevelKey, Option<&'a str>, &'a Value)>,
) -> Result<HashMap<i64, BTreeSet<String>>> {
    let level = project.level_summary(destination).expect("pasted level");
    let outgoing = reference_fields(level).filter_map(|(owner, field)| {
        let source = owner["iid"].as_str()?;
        moved
            .contains(source)
            .then_some((destination, Some(source), field))
    });
    let definitions = std::cell::LazyCell::new(|| {
        field_definitions(project)
            .filter_map(|d| Some((d["uid"].as_i64()?, d)))
            .collect::<HashMap<_, _>>()
    });
    let mut lookup = project.entity_location_lookup();
    let mut paired = HashMap::<i64, BTreeSet<String>>::new();
    for (key, source, field) in incoming.into_iter().chain(outgoing) {
        let value = &field["__value"];
        let values = value
            .as_array()
            .map_or(std::slice::from_ref(value), Vec::as_slice);
        if values.iter().all(Value::is_null) {
            continue;
        }
        let uid = field["defUid"].as_i64().unwrap_or(-1);
        let def = definitions
            .get(&uid)
            .ok_or_else(|| invalid("field definition not found"))?;
        validate_refs_with(project, key, source, def, values, &mut lookup)?;
        if def["symmetricalRef"] == true
            && let Some(source) = source
        {
            paired.entry(uid).or_default().insert(source.to_owned());
        }
    }
    Ok(paired)
}
