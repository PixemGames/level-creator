//! Layer and entity captions belong to the definition. Instances and exports keep their identifiers.
use super::{chrome, panels::source_controls, theme};
use chrome::ActionTooltip as _;
use eframe::egui::{self, Align2, Color32, FontId, Rect};
use ldtk_core::{Error, Project, Result};
use serde_json::Value;

pub(super) fn display_name(def: &Value) -> Option<&str> {
    def["levelEditor"]["displayName"]
        .as_str()
        .map(str::trim)
        .filter(|name| !name.is_empty())
}

pub(crate) fn label<'a>(def: &'a Value, fallback: &'a str) -> &'a str {
    display_name(def)
        .or_else(|| def["identifier"].as_str())
        .unwrap_or(fallback)
}

// Keep destinations unambiguous even when two definitions have the same display name.
pub(super) fn choice<'a>(def: &'a Value, fallback: &'a str) -> std::borrow::Cow<'a, str> {
    let id = def["identifier"].as_str().unwrap_or(fallback);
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
    entity_def(project, instance)
        .and_then(display_name)
        .or_else(|| instance["__identifier"].as_str())
        .unwrap_or("Entity")
}

pub(super) fn matches(def: &Value, query: &str) -> bool {
    def["identifier"]
        .as_str()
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
    if def.get("levelEditor").is_some_and(|meta| !meta.is_object()) {
        return Err(Error::Invalid("Invalid level editor metadata".into()));
    }
    let name = name.trim();
    if !name.is_empty() {
        def["levelEditor"]["displayName"] = name.into();
    } else if let Some(meta) = def.get_mut("levelEditor").and_then(Value::as_object_mut)
        && meta.remove("displayName").is_some()
        && meta.is_empty()
    {
        def.as_object_mut().unwrap().remove("levelEditor");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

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
