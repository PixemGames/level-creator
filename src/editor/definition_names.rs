//! Instance notes override definition captions only in the editor. References keep their original IDs.
use super::{chrome, panels::source_controls, theme};
use chrome::ActionTooltip as _;
use eframe::egui::{self, Align2, Color32, FontId, Rect};
use ldtk_core::{Error, Project, Result};
use serde_json::Value;
use std::collections::HashMap;

pub(crate) use ldtk_core::display_name;

pub(crate) fn value_label<'a>(value: &'a Value, fallback: &'a str) -> &'a str {
    display_name(value)
        .or_else(|| value["id"].as_str())
        .unwrap_or(fallback)
}

pub(crate) fn label<'a>(def: &'a Value, fallback: &'a str) -> &'a str {
    display_name(def)
        .or_else(|| def["identifier"].as_str())
        .unwrap_or(fallback)
}

// Keep destinations unambiguous even when two definitions have the same display name.
pub(super) fn choice<'a>(def: &'a Value, fallback: &'a str) -> std::borrow::Cow<'a, str> {
    let id = def["identifier"]
        .as_str()
        .or_else(|| def["id"].as_str())
        .unwrap_or(fallback);
    match display_name(def) {
        Some(name) if name != id => format!("{name} ({id})").into(),
        _ => id.into(),
    }
}

pub(super) fn layer<'a>(project: &'a Project, layer: &'a Value) -> &'a str {
    let identifier = layer["__identifier"].as_str().unwrap_or_default();
    layer["layerDefUid"]
        .as_i64()
        .and_then(|uid| project.layer_def(uid))
        .map_or(identifier, |def| label(def, identifier))
}

pub(super) fn entity_def<'a>(project: &'a Project, entity: &Value) -> Option<&'a Value> {
    entity_by_uid(project, entity["defUid"].as_i64()?)
}

pub(super) fn entity_by_uid(project: &Project, uid: i64) -> Option<&Value> {
    project.json["defs"]["entities"]
        .as_array()?
        .iter()
        .find(|def| def["uid"] == uid)
}

pub(crate) fn entity<'a>(project: &'a Project, instance: &'a Value) -> &'a str {
    entity_label(instance, || entity_def(project, instance))
}

fn entity_label<'a>(
    instance: &'a Value,
    definition: impl FnOnce() -> Option<&'a Value>,
) -> &'a str {
    display_name(instance).unwrap_or_else(|| {
        let fallback = instance["__identifier"].as_str().unwrap_or("Entity");
        definition().map_or(fallback, |def| label(def, fallback))
    })
}

/// One borrowed lookup per scene or search pass. Match the first definition,
/// including when inspecting a project that still needs duplicate UID repair.
pub(crate) struct EntityDefinitions<'a> {
    by_uid: HashMap<&'a Value, &'a Value>,
}

impl<'a> EntityDefinitions<'a> {
    pub(crate) fn new(project: &'a Project) -> Self {
        let defs = project.json["defs"]["entities"].as_array();
        let mut by_uid = HashMap::with_capacity(defs.map_or(0, Vec::len));
        for def in defs.into_iter().flatten() {
            by_uid.entry(&def["uid"]).or_insert(def);
        }
        Self { by_uid }
    }

    pub(crate) fn get(&self, instance: &Value) -> Option<&'a Value> {
        self.by_uid.get(&instance["defUid"]).copied()
    }

    pub(crate) fn label(&self, instance: &'a Value) -> &'a str {
        entity_label(instance, || {
            instance["defUid"].as_i64()?;
            self.get(instance)
        })
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = &'a Value> + '_ {
        self.by_uid.values().copied()
    }
}

pub(super) fn matches(def: &Value, query: &str) -> bool {
    def["identifier"]
        .as_str()
        .or_else(|| def["id"].as_str())
        .is_some_and(|name| name.to_lowercase().contains(query))
        || display_name(def).is_some_and(|name| name.to_lowercase().contains(query))
}

/// Keep the two names separate so the identifier never crowds out the primary label.
pub(super) struct Caption {
    pub name: String,
    pub identifier: Option<String>,
    doc: String,
}

impl Caption {
    pub fn new(id: &str, display: Option<&str>, doc: &str) -> Self {
        let name = display.unwrap_or(id);
        Self {
            name: name.to_owned(),
            identifier: (name != id && !id.is_empty()).then(|| id.to_owned()),
            doc: doc.to_owned(),
        }
    }

    pub fn entity(def: &Value, fallback: &str) -> Self {
        let doc = ldtk_core::ldtk_string::unescape(def["doc"].as_str().unwrap_or_default());
        Self::new(
            def["identifier"].as_str().unwrap_or(fallback),
            display_name(def),
            &doc,
        )
    }

    pub fn paint(
        &self,
        ui: &egui::Ui,
        rect: Rect,
        font: FontId,
        ink: Color32,
        fill: Color32,
    ) -> bool {
        let name = source_controls::single_line_galley(ui, rect.width(), &self.name, font, ink);
        let bounds = Align2::LEFT_CENTER.align_size_within_rect(name.size(), rect);
        let elided = name.elided;
        ui.painter_at(rect).galley(bounds.min, name, ink);
        let remaining = rect.with_min_x(bounds.right() + 8.);
        if let Some(id) = &self.identifier
            && !elided
            && remaining.width() >= 24.
        {
            let gray = if fill.intensity() >= 0.5 { 52 } else { 195 };
            source_controls::single_line_text(
                ui,
                remaining,
                Align2::LEFT_CENTER,
                id,
                egui::TextStyle::Small.resolve(ui.style()),
                Color32::from_gray(gray),
            );
        }
        elided
    }

    pub fn tooltip(&self, response: &egui::Response, elided: bool) {
        let Some(id) = &self.identifier else {
            if !elided {
                response.clone().detail_tooltip(&self.doc);
            } else if self.doc.is_empty() || self.doc == self.name {
                response.clone().detail_tooltip(&self.name);
            } else {
                response
                    .clone()
                    .detail_tooltip(format!("{}\n{}", self.name, self.doc));
            }
            return;
        };
        if !response.enabled() || !egui::Tooltip::should_show_tooltip(response, false) {
            return;
        }
        chrome::source_tooltip_popup(response, None).show(|ui| {
            let available = ui.ctx().content_rect().width() - theme::TOOLTIP_PADDING.sum().x;
            ui.set_max_width(available.clamp(1., chrome::SIDEBAR_WIDTH));
            let mut job = egui::text::LayoutJob::default();
            job.append(
                &self.name,
                0.,
                egui::TextFormat::simple(theme::TextRole::TooltipHeading.font(), Color32::WHITE),
            );
            job.append(
                &format!("  {id}"),
                0.,
                egui::TextFormat::simple(theme::TextRole::TooltipBody.font(), theme::ACCENT),
            );
            if !self.doc.is_empty() && self.doc != self.name && &self.doc != id {
                job.append(
                    &format!("\n{}", self.doc),
                    0.,
                    egui::TextFormat::simple(theme::TextRole::TooltipBody.font(), theme::HELP_TEXT),
                );
            }
            ui.add(egui::Label::new(job).wrap());
        });
    }
}

// A caption edit must not run the layer conversion or auto-tiling paths.
pub(super) fn set_display_name(
    project: &mut Project,
    kind: &str,
    uid: i64,
    name: &str,
) -> Result<()> {
    let def = project.json["defs"][kind]
        .as_array_mut()
        .and_then(|defs| defs.iter_mut().find(|def| def["uid"] == uid))
        .ok_or_else(|| Error::Invalid(format!("Missing definition {kind}/{uid}")))?;
    set_name(def, name)
}

pub(super) use ldtk_core::set_display_name as set_name;

// Keep drafts distinct from identifier fields, including repeated palette rows.
pub(super) fn input(
    ui: &mut egui::Ui,
    key: impl std::hash::Hash,
    def: &Value,
    width: f32,
) -> Option<String> {
    name_input(
        ui,
        key,
        display_name(def).unwrap_or_default(),
        "Display name",
        width,
    )
}
pub(super) fn name_input(
    ui: &mut egui::Ui,
    key: impl std::hash::Hash,
    current: &str,
    hint: &str,
    width: f32,
) -> Option<String> {
    let hint = super::locale::tr(ui, hint);
    source_controls::edit_text(ui, ("display-name", key), current, |ui, draft, id| {
        ui.add_sized(
            [width.max(20.), 32.],
            source_controls::form_text_box(draft).id(id).hint_text(hint),
        )
    })
}

pub(super) fn inline_input(ui: &mut egui::Ui, def: &mut Value, width: f32) -> bool {
    if def.get("levelEditor").is_some_and(|meta| !meta.is_object()) {
        return false;
    }
    if let Some(name) = input(ui, "inline", def, width) {
        return set_name(def, &name).is_ok();
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn captions_survive_external_level_round_trip_without_changing_field_values() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Example.ldtk");
        let mut p = Project::new();
        p.enable_multiworlds().unwrap();
        let key = p.level_keys()[0];
        p.add_enum_definition("Weather", &["RAIN", "SNOW"]).unwrap();
        let field = p
            .add_field_definition(None, "Climate", "LocalEnum.Weather", false)
            .unwrap();
        p.set_field_value(key, None, field, json!("RAIN")).unwrap();
        p.set_external_levels(true).unwrap();
        p.set_playtest_position(key, Some([12, 20])).unwrap();
        let level = p.level_mut(key).unwrap();
        let original = level["fieldInstances"].clone();
        let id = level["identifier"].clone();
        set_name(level, "  山谷 ").unwrap();
        set_name(&mut p.json["worlds"][0], "北境").unwrap();
        let defs = &mut p.json["defs"];
        set_name(&mut defs["levelFields"][0], "气候").unwrap();
        set_name(&mut defs["enums"][0], "天气").unwrap();
        set_name(&mut defs["enums"][0]["values"][0], "雨").unwrap();
        p.save(&path).unwrap();
        let mut loaded = Project::load(&path).unwrap();
        let level = loaded.level_summary(key).unwrap();
        assert_eq!(label(level, ""), "山谷");
        assert_eq!(level["fieldInstances"], original);
        assert_eq!(level["identifier"], id);
        assert_eq!(Project::playtest_position(level), Some([12, 20]));
        assert_eq!(label(&loaded.json["worlds"][0], ""), "北境");
        let def = &loaded.json["defs"]["levelFields"][0];
        assert_eq!(label(def, ""), "气候");
        let (en, v) = loaded.resolve_field_enum(def, &json!("RAIN")).unwrap();
        assert_eq!(choice(en, ""), "天气 (Weather)");
        assert_eq!(choice(v, ""), "雨 (RAIN)");
        assert!(matches(v, "rain") && matches(v, "雨"));
        assert_eq!(value_label(&en["values"][1], ""), "SNOW");
        set_name(loaded.level_mut(key).unwrap(), "  ").unwrap();
        loaded.save(&path).unwrap();
        let p = Project::load(&path).unwrap();
        let level = p.level_summary(key).unwrap();
        assert_eq!(label(level, ""), id.as_str().unwrap());
        assert_eq!(level["levelEditor"], json!({"playtestPosition":[12,20]}));
    }

    #[test]
    fn single_world_keeps_its_caption_across_layout_changes() {
        let mut p = Project::new();
        p.json["levelEditor"] = json!({"version":1,"extra":42});
        set_name(&mut p.json, "草原").unwrap();
        p.enable_multiworlds().unwrap();
        assert_eq!(p.json["levelEditor"], json!({"version":1,"extra":42}));
        assert_eq!(label(&p.json["worlds"][0], ""), "草原");
        p.disable_multiworlds().unwrap();
        assert_eq!(display_name(&p.json), Some("草原"));
        assert_eq!(p.json["levelEditor"]["extra"], 42);
    }

    #[test]
    fn indexed_entity_names_match_single_lookups_and_keep_first_definition() {
        let mut project = Project::new();
        project.json["defs"]["entities"] = json!([
            {"uid":1,"identifier":"Chest","levelEditor":{"displayName":" 宝箱 "}},
            {"uid":1,"identifier":"Duplicate"},
            {"uid":2,"identifier":"Lantern"},
            {"uid":3},
            {"identifier":"MissingUid"}
        ]);
        let defs = EntityDefinitions::new(&project);
        for (entity, expected) in [
            (json!({"defUid":1}), "宝箱"),
            (
                json!({"defUid":1,"levelEditor":{"displayName":"入口"}}),
                "入口",
            ),
            (json!({"defUid":2,"__identifier":"OldName"}), "Lantern"),
            (json!({"defUid":3,"__identifier":"Actor"}), "Actor"),
            (json!({"defUid":4,"__identifier":"Deleted"}), "Deleted"),
            (json!({"__identifier":"Unknown"}), "Unknown"),
            (json!({}), "Entity"),
        ] {
            assert_eq!(defs.label(&entity), expected);
            assert_eq!(defs.label(&entity), super::entity(&project, &entity));
        }
    }

    #[test]
    fn identifier_is_only_appended_to_a_distinct_display_name() {
        for display in [None, Some("Ground")] {
            let caption = Caption::new("Ground", display, "Solid tiles");
            assert_eq!(caption.name, "Ground");
            assert!(caption.identifier.is_none());
        }
    }

    #[test]
    fn captions_round_trip_without_touching_external_levels_or_other_metadata() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Map.ldtk");
        let mut project = Project::new();
        let uid = project.add_layer("Details", "Tiles", 16).unwrap();
        project
            .update_layer_properties(uid, &json!({"levelEditor":{"extra":true}}))
            .unwrap();
        project.add_layer("Actors", "Entities", 16).unwrap();
        let actor = project.add_entity_def("Beacon", 16, 16).unwrap();
        project
            .update_entity_definition(actor, &json!({"tags":["案内_01"]}))
            .unwrap();
        let key = project.level_keys()[0];
        let index = project.level(key).unwrap()["layerInstances"]
            .as_array()
            .unwrap()
            .iter()
            .position(|layer| layer["__type"] == "Entities")
            .unwrap();
        project.add_entity(key, index, actor, 16, 16).unwrap();
        project.set_external_levels(true).unwrap();
        project.save(&path).unwrap();
        let level = dir.path().join(
            project.json["levels"][0]["externalRelPath"]
                .as_str()
                .unwrap(),
        );
        let original = std::fs::read(&level).unwrap();
        set_display_name(&mut project, "layers", uid, "装饰 · Grass").unwrap();
        set_display_name(&mut project, "entities", actor, "  信标  ").unwrap();
        project.save(&path).unwrap();
        let mut loaded = Project::load(&path).unwrap();
        let def = loaded.layer_def(uid).unwrap();
        assert_eq!(label(def, ""), "装饰 · Grass");
        assert_eq!(choice(def, ""), "装饰 · Grass (Details)");
        assert_eq!(def["identifier"], "Details");
        let instance = loaded.iter_entities().next().unwrap().entity;
        assert_eq!(entity(&loaded, instance), "信标");
        assert_eq!(instance["__identifier"], "Beacon");
        assert_eq!(instance["__tags"], json!(["案内_01"]));
        assert_eq!(std::fs::read(&level).unwrap(), original);
        set_display_name(&mut loaded, "entities", actor, " ").unwrap();
        let instance = loaded.iter_entities().next().unwrap().entity;
        assert_eq!(entity(&loaded, instance), "Beacon");
        assert!(
            entity_def(&loaded, instance)
                .unwrap()
                .get("levelEditor")
                .is_none()
        );
        set_display_name(&mut loaded, "layers", uid, "").unwrap();
        let def = loaded.layer_def(uid).unwrap();
        assert_eq!(label(def, ""), "Details");
        assert_eq!(def["levelEditor"], json!({"extra":true}));
    }
}
