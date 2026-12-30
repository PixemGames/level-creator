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

// The thin space keeps the dot close to the ID and distinguishes it from ordinary " · " in labels.
pub(super) const ID_SEPARATOR: &str = " ·\u{2009}";

fn identifier(def: &Value) -> Option<&str> {
    def["identifier"]
        .as_str()
        .or_else(|| def["id"].as_str())
        .filter(|id| !id.is_empty())
}

fn names<'a>(def: &'a Value, fallback: &'a str) -> (&'a str, Option<&'a str>) {
    let id = identifier(def);
    let name = display_name(def).or(id).unwrap_or(fallback);
    (name, id.filter(|id| *id != name))
}

pub(super) fn choice<'a>(def: &'a Value, fallback: &'a str) -> std::borrow::Cow<'a, str> {
    let (name, id) = names(def, fallback);
    match id {
        Some(id) => format!("{name}{ID_SEPARATOR}{id}").into(),
        None => name.into(),
    }
}

// IntGrid values and rules can have a number and a note but no identifier.
pub(super) fn numbered_choice(def: &Value, number: &str) -> String {
    if identifier(def).is_none()
        && let Some(name) = display_name(def)
        && name != number
    {
        return format!("{name} · #{number}");
    }
    choice(def, number).into_owned()
}

pub(super) fn uppercase_choice(def: &Value, fallback: &str) -> String {
    let (name, id) = names(def, fallback);
    if id.is_none() && identifier(def).is_some() {
        return name.to_owned();
    }
    let mut label = name.to_uppercase();
    if let Some(id) = id {
        label.push_str(ID_SEPARATOR);
        label.push_str(id);
    }
    label
}

pub(super) fn identifier_format(
    ctx: &egui::Context,
    primary: &egui::TextFormat,
    fill: Color32,
) -> egui::TextFormat {
    let mut font = egui::TextStyle::Small.resolve(&ctx.style());
    font.size = font.size.min((primary.font_id.size - 1.).max(10.));
    let gray = match fill.intensity() {
        x if x >= 0.56 => 52,
        x if x >= 0.35 => 222,
        _ => 195,
    };
    let color = Color32::from_gray(gray);
    egui::TextFormat {
        font_id: font,
        color: if primary.color == Color32::PLACEHOLDER {
            color
        } else {
            color.gamma_multiply(f32::from(primary.color.a()) / 255.)
        },
        ..primary.clone()
    }
}

pub(super) fn choice_text(ui: &egui::Ui, label: &str) -> egui::text::LayoutJob {
    choice_job(
        ui,
        label,
        egui::TextStyle::Body.resolve(ui.style()),
        ui.visuals().text_color(),
        theme::MEDIUM,
    )
}

pub(super) fn paint_choice(
    ui: &egui::Ui,
    rect: Rect,
    align: Align2,
    label: &str,
    font: FontId,
    ink: Color32,
    fill: Color32,
) -> bool {
    let job = choice_job(ui, label, font, ink, fill);
    let galley = source_controls::truncated_galley(ui, rect.width(), job);
    source_controls::paint_line(ui, rect, align, galley, ink)
}

pub(super) fn choice_job(
    ui: &egui::Ui,
    label: &str,
    font: FontId,
    ink: Color32,
    fill: Color32,
) -> egui::text::LayoutJob {
    choice_job_ctx(ui.ctx(), label, font, ink, fill)
}

pub(super) fn choice_job_ctx(
    ctx: &egui::Context,
    label: &str,
    font: FontId,
    ink: Color32,
    fill: Color32,
) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    append_choice(&mut job, ctx, label, font, ink, fill);
    job
}

// A translated caption may contain several choices or trailing text such as "(default)".
pub(super) fn append_choice(
    job: &mut egui::text::LayoutJob,
    ctx: &egui::Context,
    label: &str,
    font: FontId,
    ink: Color32,
    fill: Color32,
) {
    let primary = egui::TextFormat::simple(font, ink);
    let mut start = 0;
    // Each joined choice has one identifier, even when its name contains a separator.
    let mut end = 0;
    for part in label.split_inclusive(['+', '\n']) {
        end += part.len();
        let Some(local) = part.rfind(ID_SEPARATOR) else {
            continue;
        };
        let offset = end - part.len() + local;
        let id_start = offset + ID_SEPARATOR.len();
        let id = label[id_start..]
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
            .next()
            .unwrap_or_default();
        if offset == 0 || !ldtk_core::valid_identifier(id) {
            continue;
        }
        if start < offset {
            job.append(&label[start..offset], 0., primary.clone());
        }
        start = id_start + id.len();
        job.append(
            &label[offset..start],
            0.,
            identifier_format(ctx, &primary, fill),
        );
    }
    if start < label.len() || label.is_empty() {
        job.append(&label[start..], 0., primary);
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
    identifier(def).is_some_and(|name| name.to_lowercase().contains(query))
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
        let name =
            source_controls::single_line_galley(ui, rect.width(), &self.name, font.clone(), ink);
        let bounds = Align2::LEFT_CENTER.align_size_within_rect(name.size(), rect);
        let elided = name.elided;
        ui.painter_at(rect).galley(bounds.min, name, ink);
        let remaining = rect.with_min_x(bounds.right() + 2.);
        if let Some(id) = &self.identifier
            && !elided
            && remaining.width() >= 32.
        {
            let style = identifier_format(ui.ctx(), &egui::TextFormat::simple(font, ink), fill);
            source_controls::single_line_text(
                ui,
                remaining,
                Align2::LEFT_CENTER,
                &format!("{ID_SEPARATOR}{id}"),
                style.font_id,
                style.color,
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
            let mut job = choice_job(
                ui,
                &format!("{}{ID_SEPARATOR}{id}", self.name),
                theme::TextRole::TooltipHeading.font(),
                Color32::WHITE,
                theme::DARK,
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
        assert_eq!(choice(en, ""), "天气 ·\u{2009}Weather");
        assert_eq!(choice(v, ""), "雨 ·\u{2009}RAIN");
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
        for display in ["", "  ", "main_world"] {
            let def = json!({"id":"main_world","levelEditor":{"displayName":display}});
            assert_eq!(choice(&def, ""), "main_world");
            assert_eq!(uppercase_choice(&def, ""), "main_world");
        }
        let named = json!({"levelEditor":{"displayName":"泥土"}});
        assert_eq!(choice(&named, "Unnamed"), "泥土");
        assert_eq!(numbered_choice(&named, "7"), "泥土 · #7");
        assert_eq!(numbered_choice(&json!({}), "7"), "7");
    }

    #[test]
    fn ordinary_middle_dots_and_numbered_notes_keep_their_normal_style() {
        let ctx = egui::Context::default();
        for text in ["装饰 · Grass", "矿石 · #7", "名称 |example"] {
            let job = choice_job_ctx(
                &ctx,
                text,
                FontId::proportional(15.),
                Color32::WHITE,
                theme::DARK,
            );
            assert_eq!(job.text, text);
            assert_eq!(job.sections.len(), 1);
            assert_eq!(job.sections[0].format.color, Color32::WHITE);
        }
    }

    #[test]
    fn joined_choices_keep_user_punctuation_and_style_only_the_final_ids() {
        let ctx = egui::Context::default();
        let job = choice_job_ctx(
            &ctx,
            "区域 ·\u{2009}Debug ·\u{2009}main_world  +  体验区（层 4） ·\u{2009}test_rooms (default)",
            FontId::proportional(15.),
            Color32::WHITE,
            theme::DARK,
        );
        let ids: Vec<_> = job
            .sections
            .iter()
            .filter(|section| section.format.font_id.size < 15.)
            .map(|section| &job.text[section.byte_range.clone()])
            .collect();
        assert_eq!(ids, [" ·\u{2009}main_world", " ·\u{2009}test_rooms"]);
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
        assert_eq!(choice(def, ""), "装饰 · Grass ·\u{2009}Details");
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
