use super::*;
use crate::app::chrome::ActionTooltip as _;
use std::{cell::OnceCell, collections::HashMap, ops::Range};

#[derive(Clone)]
pub(super) enum Destination {
    World(Option<usize>),
    Level(LevelKey),
    LevelField(LevelKey),
    Layer(LevelKey, usize),
    Entity(String),
    Definition(Panel, i64),
    Field(Option<i64>, i64),
}

#[derive(Clone, Copy)]
enum Category {
    Definition,
    World,
    Level,
    LevelField,
    Layer,
    Entity(Option<i64>),
    EntityField,
}

impl Category {
    fn keywords(self) -> &'static str {
        match self {
            Self::Definition => "definition",
            Self::World => "world",
            Self::Level => "level",
            Self::LevelField => "level field",
            Self::Layer => "layer",
            Self::Entity(_) => "entity",
            Self::EntityField => "entity field",
        }
    }

    fn appearance(self) -> (&'static str, Color32, egui::ImageSource<'static>) {
        match self {
            Self::Definition => (
                "DEF",
                theme::ACCENT,
                egui::include_image!("../../assets/icons/projectSettings.png"),
            ),
            Self::World => (
                "WORLD",
                Color32::from_rgb(0x94, 0x48, 0x3b),
                egui::include_image!("../../assets/icons/world.svg"),
            ),
            Self::Level => (
                "LEVEL",
                Color32::from_rgb(0x65, 0xd9, 0xff),
                egui::include_image!("../../assets/icons/level.svg"),
            ),
            Self::Layer => (
                "LAYER",
                Color32::from_rgb(0x82, 0x4c, 0xff),
                egui::include_image!("../../assets/icons/layer.png"),
            ),
            Self::Entity(_) => (
                "ENTITY",
                Color32::from_rgb(0xff, 0x95, 0x54),
                egui::include_image!("../../assets/icons/entity.png"),
            ),
            Self::LevelField => (
                "LFIELD",
                Color32::from_rgb(0x36, 0x97, 0xb7),
                egui::include_image!("../../assets/icons/list.svg"),
            ),
            Self::EntityField => (
                "EFIELD",
                Color32::from_rgb(0xff, 0x7d, 0x2d),
                egui::include_image!("../../assets/icons/list.svg"),
            ),
        }
    }
}

#[derive(Clone)]
struct Entry {
    category: Category,
    title: String,
    identifiers: Box<[Range<usize>]>,
    context: String,
    keywords: String,
    destination: Destination,
}

// Results mix generated captions with free-form notes and quoted field values.
// Track the actual identifier spans while joining them, without parsing user text.
#[derive(Default)]
struct SearchTitle {
    text: String,
    identifiers: Vec<Range<usize>>,
}

impl From<&str> for SearchTitle {
    fn from(text: &str) -> Self {
        Self {
            text: text.to_owned(),
            ..Default::default()
        }
    }
}

impl SearchTitle {
    fn choice(def: &Value, fallback: &str) -> Self {
        let text = definition_names::choice(def, fallback).into_owned();
        let mut identifiers = Vec::new();
        if let Some(name) = definition_names::display_name(def)
            && text
                .strip_prefix(name)
                .is_some_and(|tail| tail.starts_with(definition_names::ID_SEPARATOR))
        {
            identifiers.push(name.len()..text.len());
        }
        Self { text, identifiers }
    }

    fn with_fields(name: &str, fields: &[Self]) -> Self {
        let size = fields
            .iter()
            .map(|value| value.text.len() + 1)
            .sum::<usize>();
        let mut text = String::with_capacity(name.len() + size);
        let mut identifiers = Vec::new();
        text.push_str(name);
        for field in fields {
            text.push('.');
            let offset = text.len();
            text.push_str(&field.text);
            identifiers.extend(
                field
                    .identifiers
                    .iter()
                    .map(|id| id.start + offset..id.end + offset),
            );
        }
        Self { text, identifiers }
    }
}

fn push_keywords(result: &mut String, raw: &str) {
    // IDs, paths and categories are typically ASCII. Keep Unicode's
    // context-sensitive lowercase conversion for names and field text.
    if raw.is_ascii() {
        for b in raw.bytes() {
            result.push(if b.is_ascii_alphanumeric() || b == b'_' {
                b.to_ascii_lowercase() as char
            } else {
                ' '
            });
        }
    } else {
        result.extend(raw.to_lowercase().chars().map(|c| {
            if c.is_alphanumeric() || c == '_' {
                c
            } else {
                ' '
            }
        }));
    }
}

fn keywords(raw: &str) -> String {
    let mut result = String::with_capacity(raw.len());
    push_keywords(&mut result, raw);
    result
}

fn matching<'a>(
    entries: &'a [Entry],
    normalized: &str,
    show_empty: bool,
) -> impl Iterator<Item = (usize, &'a Entry)> {
    let words: Vec<_> = normalized.split_whitespace().collect();
    let entries = if !show_empty && normalized.is_empty() {
        &[]
    } else {
        entries
    };
    entries
        .iter()
        .enumerate()
        .filter(move |(_, entry)| words.iter().all(|word| entry.keywords.contains(word)))
}

fn values(value: &Value) -> &[Value] {
    value.as_array().map(Vec::as_slice).unwrap_or_default()
}

type EntityNames<'a> = HashMap<&'a str, (&'a str, &'a str)>;

fn entity_names(project: &Project) -> EntityNames<'_> {
    let mut names = HashMap::new();
    let definitions = definition_names::EntityDefinitions::new(project);
    for (_, level) in project.iter_level_summaries() {
        let level_name = definition_names::label(level, "Level");
        for entity in values(&level["layerInstances"])
            .iter()
            .flat_map(|layer| values(&layer["entityInstances"]))
        {
            if let Some(iid) = entity["iid"].as_str() {
                names
                    .entry(iid)
                    .or_insert_with(|| (definitions.label(entity), level_name));
            }
        }
    }
    names
}

struct SearchValues<'a> {
    project: &'a Project,
    references: OnceCell<EntityNames<'a>>,
    enums: ldtk_core::FieldEnumLookup<'a>,
}

impl<'a> SearchValues<'a> {
    fn new(project: &'a Project) -> Self {
        Self {
            project,
            references: OnceCell::new(),
            enums: ldtk_core::FieldEnumLookup::new(project),
        }
    }
}

fn field_display(lookup: &SearchValues<'_>, kind: &str, value: &Value, def: &Value) -> SearchTitle {
    let text = match kind {
        "String" | "Text" | "Multilines" | "FilePath" => {
            let decoded = ldtk_core::ldtk_string::unescape(value.as_str().unwrap_or(""));
            // The browser collapses whitespace when displaying field values.
            let mut label = String::with_capacity(decoded.len() + 2);
            label.push('"');
            let mut space = false;
            for c in decoded.chars() {
                if !c.is_ascii_whitespace() {
                    label.push(c);
                } else if !space {
                    label.push(' ');
                }
                space = c.is_ascii_whitespace();
            }
            label.push('"');
            label
        }
        "Int" | "Float" => {
            let number = value
                .as_i64()
                .map(|n| n.to_string())
                .or_else(|| value.as_f64().map(|n| n.to_string()))
                .unwrap_or_else(|| value.to_string());
            format!(
                "{}{number}{}",
                text(def, "editorTextPrefix", ""),
                text(def, "editorTextSuffix", "")
            )
        }
        "Point" => format!("{},{}", value["cx"], value["cy"]),
        "Tile" => format!(
            "{},{},{},{}",
            value["x"], value["y"], value["w"], value["h"]
        ),
        "EntityRef" => {
            let found = value["entityIid"]
                .as_str()
                .and_then(|iid| {
                    lookup
                        .references
                        .get_or_init(|| entity_names(lookup.project))
                        .get(iid)
                })
                .map(|(entity, level)| format!("@({entity} in {level})"));
            found.unwrap_or_else(|| "@(Lost reference!)".into())
        }
        _ if kind.starts_with("LocalEnum.") || kind.starts_with("ExternEnum.") => {
            if let Some((_, v)) = lookup.enums.resolve(def, value) {
                return SearchTitle::choice(v, "");
            }
            value.as_str().unwrap_or_default().to_owned()
        }
        _ => value
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| value.to_string()),
    };
    SearchTitle {
        text,
        ..Default::default()
    }
}

fn searchable_fields(definitions: &Value) -> HashMap<i64, &Value> {
    let mut fields = HashMap::new();
    for def in values(definitions) {
        if def["searchable"] == true
            && let Some(uid) = def["uid"].as_i64()
        {
            fields.entry(uid).or_insert(def);
        }
    }
    fields
}

fn searchable_values<'a>(
    lookup: &'a SearchValues<'_>,
    fields: &'a Value,
    definitions: &'a HashMap<i64, &Value>,
) -> impl Iterator<Item = SearchTitle> + 'a {
    let fields = if definitions.is_empty() {
        &[]
    } else {
        values(fields)
    };
    fields
        .iter()
        .filter_map(move |field| {
            let def = definitions.get(&field["defUid"].as_i64()?)?;
            let kind = text(field, "__type", "");
            let kind = kind
                .strip_prefix("Array<")
                .and_then(|s| s.strip_suffix('>'))
                .unwrap_or(kind);
            let value = &field["__value"];
            let items = value
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or_else(|| std::slice::from_ref(value));
            Some(
                items
                    .iter()
                    .filter(|item| !item.is_null())
                    .map(move |item| field_display(lookup, kind, item, def)),
            )
        })
        .flatten()
}

fn search_index(project: &Project) -> Vec<Entry> {
    let mut entries = Vec::new();
    let lookup = SearchValues::new(project);
    let mut add =
        |category: Category, title: SearchTitle, context: &str, terms: &[&str], destination| {
            let kind = category.keywords();
            let bytes = terms.iter().map(|term| term.len() + 1).sum::<usize>();
            let mut keys = String::with_capacity(bytes + kind.len());
            let mut previous = "";
            for &term in terms {
                if !term.is_empty() && term != previous {
                    push_keywords(&mut keys, term);
                    keys.push(' ');
                }
                previous = term;
            }
            keys.push_str(kind);
            entries.push(Entry {
                category,
                title: title.text,
                identifiers: title.identifiers.into_boxed_slice(),
                context: context.into(),
                keywords: keys,
                destination,
            });
        };

    let defs = &project.json["defs"];
    let level_fields = searchable_fields(&defs["levelFields"]);
    let mut entity_fields = HashMap::new();
    for entity in values(&defs["entities"]) {
        if let Some(uid) = entity["uid"].as_i64() {
            entity_fields.entry(uid).or_insert_with(|| {
                (
                    definition_names::display_name(entity),
                    searchable_fields(&entity["fieldDefs"]),
                )
            });
        }
    }
    let mut layer_defs = HashMap::new();
    for (kind, panel) in [
        ("layers", Panel::Layers),
        ("entities", Panel::Entities),
        ("enums", Panel::Enums),
        ("externalEnums", Panel::Enums),
        ("tilesets", Panel::Tilesets),
    ] {
        for def in values(&defs[kind]) {
            if let (Some(name), Some(uid)) = (def["identifier"].as_str(), def["uid"].as_i64()) {
                let display = definition_names::display_name(def);
                if panel == Panel::Layers {
                    layer_defs.entry(uid).or_insert(display.unwrap_or(name));
                }
                add(
                    Category::Definition,
                    display.unwrap_or(name).into(),
                    "",
                    &[name, display.unwrap_or_default()],
                    Destination::Definition(panel, uid),
                );
                for key in ["values", "intGridValues", "intGridValuesGroups"] {
                    for item in values(&def[key]) {
                        let id = text(item, "identifier", text(item, "id", ""));
                        let title = definition_names::display_name(item).unwrap_or(id);
                        if !title.is_empty() {
                            add(
                                Category::Definition,
                                SearchTitle::choice(item, id),
                                display.unwrap_or(name),
                                &[title, id],
                                Destination::Definition(panel, uid),
                            );
                        }
                    }
                }
            }
        }
    }

    for (owner, fields) in std::iter::once((None, &defs["levelFields"])).chain(
        values(&defs["entities"])
            .iter()
            .map(|d| (Some(d), &d["fieldDefs"])),
    ) {
        for field in values(fields) {
            let Some(uid) = field["uid"].as_i64() else {
                continue;
            };
            let id = text(field, "identifier", "");
            let title = definition_names::label(field, id);
            if title.is_empty() {
                continue;
            }
            let context = owner.map_or("", |o| definition_names::label(o, ""));
            add(
                Category::Definition,
                title.into(),
                context,
                &[title, id],
                Destination::Field(owner.and_then(|o| o["uid"].as_i64()), uid),
            );
        }
    }
    let explicit_worlds = values(&project.json["worlds"]);
    let worlds = if explicit_worlds.is_empty() {
        vec![(None, "World", text(&project.json, "dummyWorldIid", ""))]
    } else {
        explicit_worlds
            .iter()
            .enumerate()
            .map(|(index, world)| {
                (
                    Some(index),
                    text(world, "identifier", "World"),
                    text(world, "iid", ""),
                )
            })
            .collect()
    };
    let mut display_values = Vec::new();
    for (world, world_id, world_iid) in worlds {
        let name = world.map_or_else(
            || definition_names::display_name(&project.json).unwrap_or(world_id),
            |i| definition_names::label(&explicit_worlds[i], world_id),
        );
        add(
            Category::World,
            name.into(),
            "",
            &[name, world_id, world_iid],
            Destination::World(world),
        );
        for (key, level) in project.level_summaries_in_world(world) {
            let level_name = definition_names::label(level, "Level");
            add(
                Category::Level,
                level_name.into(),
                name,
                &[
                    level_name,
                    text(level, "identifier", ""),
                    name,
                    world_id,
                    text(level, "iid", ""),
                ],
                Destination::Level(key),
            );
            for display in searchable_values(&lookup, &level["fieldInstances"], &level_fields) {
                add(
                    Category::LevelField,
                    SearchTitle::with_fields(level_name, std::slice::from_ref(&display)),
                    level_name,
                    &[&display.text],
                    Destination::LevelField(key),
                );
            }
            let layers = values(&level["layerInstances"]);
            for (layer_index, layer) in layers.iter().enumerate() {
                let layer_name = layer["layerDefUid"]
                    .as_i64()
                    .and_then(|uid| layer_defs.get(&uid).copied())
                    .unwrap_or_else(|| text(layer, "__identifier", ""));
                add(
                    Category::Layer,
                    layer_name.into(),
                    level_name,
                    &[
                        text(layer, "iid", ""),
                        text(layer, "__identifier", ""),
                        layer_name,
                    ],
                    Destination::Layer(key, layer_index),
                );
            }
            for entity in layers
                .iter()
                .flat_map(|layer| values(&layer["entityInstances"]))
            {
                let Some(iid) = entity["iid"].as_str() else {
                    continue;
                };
                let identifier = text(entity, "__identifier", "Entity");
                let uid = entity["defUid"].as_i64();
                let definition = uid.and_then(|uid| entity_fields.get(&uid));
                let type_name = definition
                    .and_then(|(display, _)| *display)
                    .unwrap_or(identifier);
                let name = definition_names::display_name(entity).unwrap_or(type_name);
                if let Some((_, fields)) = definition {
                    display_values.extend(searchable_values(
                        &lookup,
                        &entity["fieldInstances"],
                        fields,
                    ));
                }
                add(
                    Category::Entity(uid),
                    SearchTitle::with_fields(name, &display_values),
                    level_name,
                    &[name, type_name, identifier, iid],
                    Destination::Entity(iid.into()),
                );
                for display in display_values.drain(..) {
                    add(
                        Category::EntityField,
                        SearchTitle::with_fields(name, std::slice::from_ref(&display)),
                        name,
                        &[&display.text],
                        Destination::Entity(iid.into()),
                    );
                }
            }
        }
    }
    entries
}

const PREVIEW_ROWS: usize = 21;
const ROW_HEIGHT: f32 = 23.333;
const RESULTS_PADDING: f32 = 8.;

struct EntityScope {
    title: String,
    filter: String,
    matches: usize,
}

/// Exact definition and enum identity, independent of full-text indexing flags.
pub(super) fn enum_value(field: &Value) -> Option<&str> {
    let ty = field["__type"].as_str()?;
    if !ty.starts_with("LocalEnum.") && !ty.starts_with("ExternEnum.") {
        return None;
    }
    field["__value"].as_str().filter(|v| !v.is_empty())
}

pub(super) fn entity_field_defs<'a>(project: &'a Project, entity: &Value) -> &'a Value {
    definition_names::entity_def(project, entity).map_or(&Value::Null, |def| &def["fieldDefs"])
}

pub(super) fn enum_caption<'a>(
    project: &'a Project,
    entity: &Value,
    field: &'a Value,
) -> Option<(&'a str, &'a str)> {
    enum_caption_from_defs(
        || entity_field_defs(project, entity),
        field,
        |def, value| project.resolve_field_enum(def, value),
    )
}

fn enum_caption_from_defs<'a>(
    definitions: impl FnOnce() -> &'a Value,
    field: &'a Value,
    resolve: impl FnOnce(&Value, &Value) -> Option<(&'a Value, &'a Value)>,
) -> Option<(&'a str, &'a str)> {
    let value = enum_value(field)?;
    let def = values(definitions())
        .iter()
        .find(|d| d["uid"] == field["defUid"])
        .unwrap_or(&Value::Null);
    let name = definition_names::label(def, text(field, "__identifier", ""));
    let value = resolve(def, &field["__value"])
        .map_or(value, |(_, v)| definition_names::value_label(v, value));
    Some((name, value))
}

pub(super) fn related_entities(
    project: &Project,
    entity: &Value,
    field: Option<&Value>,
) -> SearchIndex {
    let name = definition_names::entity_def(project, entity).map_or_else(
        || definition_names::entity(project, entity),
        |d| definition_names::label(d, "Entity"),
    );
    let mut title = name.to_owned();
    if let Some((name, value)) = field.and_then(|f| enum_caption(project, entity, f)) {
        title.push_str(&format!(" · {name} = {value}"));
    }
    let mut entries = Vec::new();
    let lookup = SearchValues::new(project);
    let field_defs = entity_field_defs(project, entity);
    let definitions = searchable_fields(field_defs);
    // Entity iteration groups instances by level and layer.
    let mut last_layer = None;
    let mut context = String::new();
    let mut layer_terms = String::new();
    for found in project.iter_entities() {
        let e = found.entity;
        if e["defUid"] != entity["defUid"] {
            continue;
        }
        let fields = values(&e["fieldInstances"]);
        if let Some(field) = field
            && !fields.iter().any(|f| {
                f["defUid"] == field["defUid"]
                    && f["__type"] == field["__type"]
                    && f["__value"] == field["__value"]
            })
        {
            continue;
        }
        let Some(iid) = e["iid"].as_str() else {
            continue;
        };
        let key = (found.level, found.layer_index);
        if last_layer != Some(key) {
            let Some(level) = project.level_summary(found.level) else {
                continue;
            };
            let layer = &level["layerInstances"][found.layer_index];
            let level_name = definition_names::label(level, "");
            context = if project.json["worlds"]
                .as_array()
                .is_some_and(|ws| ws.len() > 1)
                && let Some(world) = found.level.world
            {
                format!(
                    "{} / {level_name}",
                    definition_names::label(&project.json["worlds"][world], "")
                )
            } else {
                level_name.to_owned()
            };
            layer_terms = format!(
                "{} {} {}",
                text(level, "identifier", ""),
                text(layer, "__identifier", ""),
                definition_names::layer(project, layer)
            );
            last_layer = Some(key);
        }
        let caption = definition_names::display_name(e).unwrap_or(name);
        let mut label = caption.to_owned();
        for (_, value) in fields.iter().filter_map(|f| {
            enum_caption_from_defs(
                || field_defs,
                f,
                |def, value| lookup.enums.resolve(def, value),
            )
        }) {
            if value == caption {
                continue;
            }
            label.push_str(" · ");
            label.push_str(value);
        }
        label.push_str(&format!("  ({}, {})", e["__grid"][0], e["__grid"][1]));
        let mut terms = format!(
            "{context} {label} {name} {iid} {} {layer_terms}",
            text(e, "__identifier", "")
        );
        for id in fields.iter().filter_map(enum_value) {
            terms.push(' ');
            terms.push_str(id);
        }
        for value in searchable_values(&lookup, &e["fieldInstances"], &definitions) {
            terms.push(' ');
            terms.push_str(&value.text);
        }
        entries.push(Entry {
            category: Category::Entity(e["defUid"].as_i64()),
            keywords: keywords(&terms),
            context: context.clone(),
            title: label,
            identifiers: Box::default(),
            destination: Destination::Entity(iid.into()),
        });
    }
    SearchIndex {
        entries,
        scope: Some(EntityScope {
            title,
            filter: String::new(),
            matches: 0,
        }),
        ..Default::default()
    }
}

#[derive(Default)]
pub(super) struct SearchIndex {
    scope: Option<EntityScope>,
    entries: Vec<Entry>,
    query: String,
    width: f32,
    pixels_per_point: f32,
    language: locale::Language,
    expanded: bool,
    rows: Vec<SearchRow>,
}

struct SearchRow {
    entry: usize,
    top: f32,
    height: f32,
}

impl SearchIndex {
    fn layout(&mut self, ui: &egui::Ui, query: &str, expanded: bool, width: f32) {
        let query = self
            .scope
            .as_ref()
            .map_or(query, |scope| scope.filter.as_str());
        let pixels_per_point = ui.pixels_per_point();
        let language = locale::language(ui.ctx());
        if self.language == language
            && self.query == query
            && self.width == width
            && self.pixels_per_point == pixels_per_point
            && self.expanded == expanded
        {
            return;
        }
        self.language = language;
        self.query.clear();
        self.query.push_str(query);
        self.width = width;
        self.pixels_per_point = pixels_per_point;
        self.expanded = expanded;
        self.rows.clear();
        let limit = if expanded { usize::MAX } else { PREVIEW_ROWS };
        let mut top = 0.;
        let normalized = keywords(query);
        let mut results = matching(&self.entries, &normalized, self.scope.is_some());
        for (entry, result) in results.by_ref().take(limit) {
            let (title, _) = result_labels(ui, result, width, theme::DARK);
            let height = ROW_HEIGHT.max(title.size().y + 6.);
            self.rows.push(SearchRow { entry, top, height });
            top += height;
        }
        if let Some(scope) = &mut self.scope {
            scope.matches = if normalized.is_empty() {
                self.entries.len()
            } else {
                self.rows.len() + results.count()
            };
        }
    }
}

fn result_labels(
    ui: &egui::Ui,
    entry: &Entry,
    width: f32,
    fill: Color32,
) -> (Arc<egui::Galley>, Arc<egui::Galley>) {
    let context = match entry.destination {
        Destination::Definition(..) | Destination::Field(..) if entry.context.is_empty() => {
            locale::tr(ui, "Definition")
        }
        Destination::Level(LevelKey { world: None, .. }) if entry.context == "World" => {
            locale::tr(ui, "World")
        }
        _ => entry.context.as_str(),
    };
    // The icon/category, gap and end padding use 114 points. Keep the main match
    // readable even when a project gives its enclosing level a very long name.
    let labels_width = (width - 114.).max(1.);
    let context = egui::WidgetText::from(RichText::new(context).color(Color32::PLACEHOLDER))
        .into_galley(
            ui,
            Some(egui::TextWrapMode::Truncate),
            labels_width * 0.5,
            egui::TextStyle::Small,
        );
    let title = match entry.destination {
        Destination::World(None) if entry.title == "World" => locale::tr(ui, "World"),
        Destination::Level(_) => &locale::format(ui, "Level {name}", &[("name", &entry.title)]),
        Destination::Layer(..) => &locale::format(ui, "Layer {name}", &[("name", &entry.title)]),
        _ => &entry.title,
    };
    let primary = egui::TextFormat {
        font_id: theme::TextRole::FormValue.font(),
        color: Color32::PLACEHOLDER,
        line_height: Some(15.),
        ..Default::default()
    };
    let mut job = egui::text::LayoutJob::default();
    let mut start = 0;
    for id in &entry.identifiers {
        job.append(&title[start..id.start], 0., primary.clone());
        job.append(
            &title[id.clone()],
            0.,
            definition_names::identifier_format(ui.ctx(), &primary, fill),
        );
        start = id.end;
    }
    if start < title.len() {
        job.append(&title[start..], 0., primary);
    }
    let available_width = (labels_width - context.size().x).max(1.);
    job.wrap.max_width = available_width;
    let mut layout = ui.painter().layout_job(job);
    if layout.rows.len() > 1 && layout.text().contains(' ') {
        // Browser wrapping excludes the space that breaks a line.
        let mut job = (*layout.job).clone();
        let space = ui.fonts_mut(|fonts| fonts.glyph_width(&job.sections[0].format.font_id, ' '));
        job.wrap.max_width += space;
        let candidate = ui.painter().layout_job(job);
        if candidate.rows.iter().all(|row| {
            row.glyphs
                .iter()
                .rfind(|glyph| glyph.chr != ' ')
                .is_none_or(|glyph| row.pos.x + glyph.max_x() <= available_width)
        }) {
            layout = candidate;
        }
    }
    (layout, context)
}

fn definition_hint(project: &Project, entry: &Entry) -> Option<definition_names::Caption> {
    if matches!(entry.destination, Destination::Definition(..)) && !entry.context.is_empty() {
        return None;
    }
    let def = match &entry.destination {
        Destination::World(Some(i)) => project.json["worlds"].get(*i)?,
        Destination::Level(key) => project.level_summary(*key)?,
        Destination::Field(owner, uid) => {
            let fields = match owner {
                Some(id) => &definition_names::entity_by_uid(project, *id)?["fieldDefs"],
                None => &project.json["defs"]["levelFields"],
            };
            values(fields).iter().find(|d| d["uid"] == *uid)?
        }
        Destination::Definition(Panel::Enums, uid) => values(&project.json["defs"]["enums"])
            .iter()
            .chain(values(&project.json["defs"]["externalEnums"]))
            .find(|d| d["uid"] == *uid)?,
        Destination::Definition(Panel::Tilesets, uid) => project.tileset(*uid)?,
        Destination::Definition(Panel::Layers, uid) => project.layer_def(*uid)?,
        Destination::Layer(key, index) => {
            let layer = project
                .level_summary(*key)?
                .get("layerInstances")?
                .get(*index)?;
            project.layer_def(layer["layerDefUid"].as_i64()?)?
        }
        Destination::Definition(Panel::Entities, uid) => {
            definition_names::entity_by_uid(project, *uid)?
        }
        Destination::Entity(_) => {
            let Category::Entity(Some(uid)) = entry.category else {
                return None;
            };
            definition_names::entity_by_uid(project, uid)?
        }
        _ => return None,
    };
    Some(definition_names::Caption::new(
        text(def, "identifier", ""),
        Some(definition_names::display_name(def)?),
        &ldtk_core::ldtk_string::unescape(text(def, "doc", "")),
    ))
}

fn result_row(
    ui: &mut egui::Ui,
    entry: &Entry,
    selected: bool,
    height: f32,
    width: f32,
) -> egui::Response {
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), height), Sense::click());
    if !ui.is_rect_visible(rect) {
        return response;
    }
    let (kind, color, icon) = entry.category.appearance();
    let fill = if selected {
        color
    } else {
        Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 38)
    };
    ui.painter().rect_filled(rect, 0., fill);
    let foreground = if selected { Color32::BLACK } else { color };
    let icon_rect = Rect::from_center_size(
        egui::pos2(rect.left() + 25., rect.center().y),
        Vec2::splat(16.),
    );
    egui::Image::new(icon).paint_at(ui, icon_rect);
    ui.painter().text(
        rect.left_center() + egui::vec2(42., 0.),
        Align2::LEFT_CENTER,
        locale::tr(ui, kind),
        FontId::new(9.333, egui::FontFamily::Name("body-bold".into())),
        Color32::from_white_alpha(204),
    );

    let (title, context) = result_labels(ui, entry, width, fill);
    let right = rect.right() - 16.;
    let context_left = right - context.size().x;
    let response = if context.elided {
        response.detail_tooltip(context.text())
    } else {
        response
    };
    ui.painter().galley(
        egui::pos2(context_left, rect.center().y - context.size().y / 2.),
        context,
        foreground.gamma_multiply(0.5),
    );
    let left = rect.left() + 90.;
    let title_clip = Rect::from_min_max(
        egui::pos2(left, rect.top()),
        egui::pos2((context_left - 8.).max(left), rect.bottom()),
    );
    ui.painter().with_clip_rect(title_clip).galley(
        egui::pos2(left, rect.center().y - title.size().y * 0.5),
        title,
        foreground,
    );
    response
}

impl EditorApp {
    fn focus_search_level(&mut self, key: LevelKey) {
        let Some(project) = &self.project else {
            return;
        };
        let placements = canvas::placements(project, key);
        let origin = |key| {
            placements
                .iter()
                .find(|(placed, _)| *placed == key)
                .map(|(_, bounds)| [bounds[0], bounds[1]])
        };
        let Some(target_origin) = origin(key) else {
            return;
        };
        let world_bounds =
            (self.active_world != key.world).then(|| canvas::bounds(project, key, true));
        let level_bounds = canvas::bounds(project, key, false);
        let current_origin = if self.world {
            [0.0; 2]
        } else {
            self.selected.and_then(origin).unwrap_or([0.0; 2])
        };

        self.navigate_level(key, false);
        self.world = false;
        if let Some(world_bounds) = world_bounds {
            self.notify_world_view();
            self.camera_motion
                .fit_level_from_world(level_bounds, world_bounds, target_origin);
        } else {
            // Preserve the world-space camera position when switching local origins.
            for axis in 0..2 {
                self.viewport.center[axis] += current_origin[axis] - target_origin[axis];
            }
            self.camera_motion.fit(level_bounds, false);
        }
    }

    pub(super) fn select_search_destination(&mut self, destination: Destination) {
        let ctx = self.repaint.clone().unwrap_or_default();
        if self.defer_ui_action(
            &ctx,
            ui_commit::DeferredUiAction::Search(destination.clone()),
        ) {
            return;
        }
        match destination {
            Destination::World(world) => self.switch_world(world, !self.world),
            Destination::Definition(panel, uid) => {
                self.definition_uid = Some(uid);
                self.show_panel(Some(panel));
            }
            Destination::Field(owner, uid) => {
                if let Some(owner) = owner {
                    self.definition_uid = Some(owner);
                    self.show_panel(Some(Panel::Entities));
                } else {
                    self.show_panel(Some(Panel::Fields));
                }
                self.select_field_definition(&ctx, owner, uid);
            }
            Destination::Level(key) => self.focus_search_level(key),
            Destination::LevelField(key) => {
                self.focus_search_level(key);
                self.show_panel(Some(Panel::Level));
            }
            Destination::Layer(key, layer) => {
                self.focus_search_level(key);
                self.switch_layer(layer);
            }
            Destination::Entity(iid) => {
                if let Some(found) = self.project.as_ref().and_then(|p| p.entity_by_iid(&iid)) {
                    let (key, layer, entity) =
                        (found.level, found.layer_index, found.entity.clone());
                    self.focus_search_level(key);
                    self.bleep_entity_effect(key, layer, &entity, None, 0.2, 5);
                }
            }
        }
    }

    #[cfg(test)]
    fn search_results(&self, query: &str) -> Vec<Entry> {
        let index = self
            .project
            .as_deref()
            .map(search_index)
            .unwrap_or_default();
        matching(&index, &keywords(query), false)
            .map(|(_, entry)| entry.clone())
            .collect()
    }

    pub(super) fn palette_dialog(&mut self, ctx: &egui::Context) {
        if !self.command_palette || self.project.is_none() {
            self.command_palette = false;
            self.search_focus = false;
            self.search_entries = None;
            return;
        }
        if self.is_busy() {
            return;
        }
        let related = self
            .search_entries
            .as_ref()
            .is_some_and(|index| index.scope.is_some());
        let opening = self.search_entries.is_none() || (related && !self.search_focus);
        let id = egui::Id::new("command-palette");
        let width = 733.333_f32.min(ctx.content_rect().width() - 16.).max(1.);
        let modal = egui::Modal::new(id)
            .area(egui::Modal::default_area(id).anchor(Align2::CENTER_TOP, egui::vec2(0., 8.)))
            .frame(egui::Frame::NONE)
            .backdrop_color(Color32::from_black_alpha(179))
            .show(ctx, |ui| {
                ui.set_width(width);
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                let (query, hint) = if let Some(index) = self.search_entries.as_mut()
                    && let Some(scope) = &mut index.scope
                {
                    (
                        &mut scope.filter,
                        "Filter by level, layer, enum value or ID",
                    )
                } else {
                    (&mut self.search, "Search for worlds, levels, entities etc.")
                };
                let input = ui.add_sized(
                    [width, 33.],
                    panels::source_controls::form_text_box(query)
                        .hint_text(locale::tr(ui, hint))
                        .font(FontId::proportional(14.667))
                        .background_color(theme::DARK)
                        .text_color(Color32::WHITE),
                );
                if !self.search_focus {
                    input.request_focus();
                    if let Some(mut state) = egui::text_edit::TextEditState::load(ctx, input.id) {
                        state
                            .cursor
                            .set_char_range(Some(egui::text::CCursorRange::two(
                                egui::text::CCursor::new(0),
                                egui::text::CCursor::new(query.chars().count()),
                            )));
                        state.store(ctx, input.id);
                    }
                    self.search_focus = true;
                } else if !input.has_focus() {
                    input.request_focus();
                }
                if input.changed() {
                    self.search_index = 0;
                    self.search_show_all = false;
                }
                if !related && self.search.is_empty() {
                    return None;
                }
                let index = self.search_entries.get_or_insert_with(|| SearchIndex {
                    entries: self
                        .project
                        .as_deref()
                        .map(search_index)
                        .unwrap_or_default(),
                    ..Default::default()
                });
                let layout_width = ui.available_width() - ui.spacing().scroll.allocated_width();
                index.layout(ui, &self.search, self.search_show_all, layout_width);
                let rows = &index.rows;
                if let Some(scope) = &index.scope {
                    let total = index.entries.len();
                    let count = if scope.filter.is_empty() {
                        total.to_string()
                    } else {
                        format!("{} / {total}", scope.matches)
                    };
                    egui::Frame::new()
                        .fill(theme::DARK)
                        .inner_margin(8.)
                        .show(ui, |ui| {
                            ui.set_width((width - 16.).max(1.));
                            ui.label(
                                RichText::new(format!(
                                    "{} · {}  ({count})",
                                    locale::tr(ui, "Find similar"),
                                    scope.title
                                ))
                                .color(theme::ACCENT),
                            );
                            if rows.is_empty() {
                                ui.label(locale::tr(ui, "No matching entities"));
                            }
                        });
                }
                let last = rows.last()?;
                let rows_height = last.top + last.height;

                self.search_index = self.search_index.min(rows.len() - 1);
                let mut navigated = false;
                let mut selected = ctx.input(|input| {
                    for event in &input.events {
                        let egui::Event::Key {
                            key, pressed: true, ..
                        } = event
                        else {
                            continue;
                        };
                        match key {
                            Key::ArrowDown => {
                                self.search_index = (self.search_index + 1).min(rows.len() - 1);
                            }
                            Key::ArrowUp => {
                                self.search_index = self.search_index.saturating_sub(1);
                            }
                            Key::Enter => return Some(self.search_index),
                            _ => continue,
                        }
                        navigated = true;
                    }
                    None
                });
                let more = !self.search_show_all
                    && index
                        .scope
                        .as_ref()
                        .map_or(rows.len() == PREVIEW_ROWS, |scope| {
                            scope.matches > rows.len()
                        });
                let content_height =
                    rows_height + 2. * RESULTS_PADDING + if more { 37. } else { 0. };
                let mut height = content_height.min(ctx.content_rect().height() * 0.85);
                if related {
                    height = height.min(
                        (ctx.content_rect().bottom() - ui.cursor().top() - 16.).max(ROW_HEIGHT),
                    );
                }
                ui.add_space(8.);
                egui::Frame::new()
                    .fill(theme::DARK)
                    .corner_radius(3.)
                    .show(ui, |ui| {
                        ui.set_height(height);
                        let scroll_id = "search-results";
                        if opening || input.changed() {
                            egui::scroll_area::State::default()
                                .store(ctx, ui.make_persistent_id(egui::Id::new(scroll_id)));
                        }
                        let scroll = egui::ScrollArea::vertical()
                            .id_salt(scroll_id)
                            .max_height(height)
                            .auto_shrink([false, false]);
                        scroll.show_viewport(ui, |ui, viewport| {
                            // Keep the entire list scrollable while only building visible rows.
                            ui.set_min_height(content_height);
                            ui.add_space(RESULTS_PADDING);
                            if navigated {
                                let current = &rows[self.search_index];
                                let y = ui.next_widget_position().y + current.top;
                                let row = Rect::from_min_size(
                                    egui::pos2(ui.min_rect().left(), y),
                                    egui::vec2(ui.available_width(), current.height),
                                );
                                ui.scroll_to_rect(row, None);
                            }

                            let first = rows.partition_point(|row| {
                                row.top + row.height <= viewport.min.y - RESULTS_PADDING
                            });
                            let end = rows
                                .partition_point(|row| row.top < viewport.max.y - RESULTS_PADDING)
                                .max(first);
                            let offset = |row: usize| rows.get(row).map_or(rows_height, |r| r.top);
                            let moving = ctx.input(|i| i.pointer.is_moving());
                            ui.add_space(offset(first));
                            ui.skip_ahead_auto_ids(first);
                            for (row, layout) in rows.iter().enumerate().take(end).skip(first) {
                                let response = result_row(
                                    ui,
                                    &index.entries[layout.entry],
                                    row == self.search_index,
                                    layout.height,
                                    layout_width,
                                );
                                if response.clicked() {
                                    selected = Some(row);
                                }
                                if response.hovered() && moving {
                                    self.search_index = row;
                                    ctx.request_repaint();
                                }
                                if response.hovered()
                                    && let Some(project) = &self.project
                                    && let Some(hint) =
                                        definition_hint(project, &index.entries[layout.entry])
                                {
                                    hint.tooltip(&response, false);
                                }
                            }
                            ui.add_space(rows_height - offset(end));
                            if more {
                                ui.add_space(2.);
                                let orange = Color32::from_rgb(227, 77, 0);
                                let button = egui::Button::new(
                                    RichText::new(locale::tr(ui, "SHOW ALL RESULTS"))
                                        .size(10.667)
                                        .color(orange),
                                )
                                .fill(theme::DARK)
                                .stroke(Stroke::new(1_f32, orange))
                                .corner_radius(0.);
                                if ui.add_sized([ui.available_width(), 35.], button).clicked() {
                                    self.search_show_all = true;
                                    self.search_index = 0;
                                    ctx.request_repaint();
                                }
                            }
                            ui.add_space(RESULTS_PADDING);
                        });
                    });
                selected.map(|row| index.entries[rows[row].entry].destination.clone())
            });
        let close = modal.should_close();
        if close || modal.inner.is_some() {
            self.command_palette = false;
            self.search_focus = false;
            self.search_entries = None;
        }
        if !close && let Some(destination) = modal.inner {
            if related && let Destination::Entity(iid) = &destination {
                self.follow_entity(iid);
            } else {
                self.select_search_destination(destination);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixed_query_layout_refreshes_for_language_changes() {
        let ctx = egui::Context::default();
        let mut index = SearchIndex::default();
        for language in [
            locale::Language::English,
            locale::Language::SimplifiedChinese,
        ] {
            locale::configure(&ctx, language);
            let _ = ctx.run(Default::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    index.layout(ui, "Actor", false, 128.);
                    assert_eq!(index.language, language);
                });
            });
        }
    }

    #[test]
    fn compact_search_text_keeps_unicode_and_quoted_spacing() {
        let project = Project::new();
        for input in [
            "ABC_def-42 !",
            "中文 标签 ΣΟΣ 鉄",
            "  one\t two  ",
            "\n\\n X\u{a0}",
        ] {
            let expected: String = input
                .to_lowercase()
                .chars()
                .map(|c| {
                    if c.is_alphanumeric() || c == '_' {
                        c
                    } else {
                        ' '
                    }
                })
                .collect();
            assert_eq!(keywords(input), expected);
            let label = field_display(
                &SearchValues::new(&project),
                "String",
                &json!(input),
                &Value::Null,
            );
            let quoted = format!("\"{}\"", ldtk_core::ldtk_string::unescape(input));
            assert_eq!(
                label.text,
                quoted
                    .split_ascii_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
            );
        }
    }

    #[test]
    fn entity_search_separates_instance_values_and_skips_unidentified_fields() {
        let mut project = Project::new();
        project.json["defs"]["entities"] = json!([{
            "uid":42, "fieldDefs":[{"uid":43,"searchable":true},{"searchable":true}]
        }]);
        project.json["levels"][0]["layerInstances"] = json!([{"entityInstances":[
            {"defUid":42,"iid":"a","__identifier":"One","fieldInstances":[{"defUid":43,"__type":"String","__value":"needle"}]},
            {"defUid":42,"iid":"b","__identifier":"Two"},
            {"defUid":42,"iid":"c","__identifier":"Three","fieldInstances":[{"__type":"String","__value":"notvisible"}]}
        ]}]);
        let results = search_index(&project);
        assert_eq!(matching(&results, "needle", true).count(), 1);
        assert_eq!(matching(&results, "notvisible", true).count(), 0);
        assert!(results.iter().any(|entry| entry.title == "Two"));
    }

    #[test]
    fn layer_details_and_related_results_keep_distant_maps_cold() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("map.ldtk");
        let mut project = Project::new();
        let uid = project.add_layer("Actors", "Entities", 16).unwrap();
        definition_names::set_display_name(&mut project, "layers", uid, "角色").unwrap();
        let def = project.add_entity_def("Actor", 16, 16).unwrap();
        for level in ["First", "Second"] {
            let key = project.add_level(None, level, 256, 256).unwrap();
            for x in [16, 48] {
                project.add_entity(key, 0, def, x, 16).unwrap();
            }
        }
        project.set_external_levels(true).unwrap();
        project.save(&path).unwrap();
        let mut project = Project::load(&path).unwrap();
        let results = search_index(&project);
        let layers = results
            .iter()
            .filter(|e| matches!(e.destination, Destination::Layer(..)))
            .collect::<Vec<_>>();
        assert!(layers.len() >= 2);
        for layer in layers {
            assert!(definition_hint(&project, layer).is_some());
        }
        let found = project.iter_entities().next().unwrap();
        let related = related_entities(&project, found.entity, None);
        for level in ["First", "Second"] {
            assert_eq!(
                related
                    .entries
                    .iter()
                    .filter(|e| e.context == level)
                    .count(),
                2
            );
        }
        assert_eq!(matching(&related.entries, "角色", true).count(), 4);
        // One idle sweep marks recently accessed documents, the next evicts them.
        assert_eq!(
            project.external_levels.release_unused() + project.external_levels.release_unused(),
            0
        );
    }

    #[test]
    #[ignore = "manual search benchmark for enum arrays"]
    fn benchmark_search_enum_arrays() {
        let mut project = Project::new();
        let defs = &mut project.json["defs"];
        defs["entities"] = json!([{"uid":1,"identifier":"Actor","fieldDefs":[{
            "uid":2,"searchable":true, "__type":"Array<LocalEnum.Role>", "type":"F_Enum(100)"
        }]}]);
        defs["enums"] = (3..=100)
            .map(|uid| json!({"uid":uid,"identifier":format!("Group{uid}")}))
            .collect();
        defs["enums"][97]["values"] = (0..256)
            .map(|i| {
                json!({
                    "id":format!("Npc_{i}"), "levelEditor":{"displayName": format!("居民{i}")}
                })
            })
            .collect();
        let count = 2000;
        let entities: Value = (0..count)
            .map(|i| {
                json!({
                    "iid":i.to_string(), "defUid":1, "__identifier":"Actor",
                    "fieldInstances":[{"defUid":2,"__type":"Array<LocalEnum.Role>",
                        "__value":["Npc_255", "Npc_128", "Npc_0", "Missing"]}]
                })
            })
            .collect();
        project.json["levels"][0]["layerInstances"] = json!([{"entityInstances":entities}]);
        let mut times = [std::time::Duration::ZERO; 5];
        for sample in &mut times {
            let start = std::time::Instant::now();
            let results = search_index(&project);
            *sample = start.elapsed();
            assert_eq!(
                results
                    .iter()
                    .filter(|e| e.title
                        == "Actor.居民255 ·\u{2009}Npc_255.居民128 ·\u{2009}Npc_128.居民0 ·\u{2009}Npc_0.Missing")
                    .count(),
                count
            );
        }
        times.sort_unstable();
        eprintln!("Search enum arrays: median {:?}", times[2]);
    }

    #[test]
    #[ignore = "controlled large entity-reference search benchmark"]
    fn benchmark_search_entity_references() {
        let mut project = Project::new();
        let types = 200;
        project.json["defs"]["entities"] = (0..types)
            .map(|uid| {
                json!({
                    "uid":uid, "identifier":format!("Actor{uid}"),
                    "fieldDefs":[{"uid":uid + types,"searchable":true}]
                })
            })
            .collect();
        let count = 8_000;
        let entities: Vec<_> = (0..count)
            .map(|index| {
                json!({
                    "iid": format!("entity-{index}"),
                    "__identifier": format!("Actor{}", index % types),
                    "defUid": index % types,
                    "fieldInstances": [{
                        "defUid": index % types + types,
                        "__type": "EntityRef",
                        "__value": {"entityIid": format!("entity-{}", count - 1 - index)}
                    }]
                })
            })
            .collect();
        project.json["levels"][0]["layerInstances"] = json!([{"entityInstances": entities}]);
        let mut times = [std::time::Duration::ZERO; 5];
        for elapsed in &mut times {
            let start = std::time::Instant::now();
            let results = search_index(&project);
            *elapsed = start.elapsed();
            assert_eq!(results.len(), count * 2 + types + 3);
            assert!(results[types + 3].title.contains("@(Actor199 in Level_0)"));
        }
        times.sort_unstable();
        eprintln!(
            "Search entity references: median {:?}; samples {times:?}",
            times[2]
        );
    }
    use serde_json::json;

    #[test]
    fn palette_waits_for_a_search_term_and_ignores_enter_after_clearing_it() {
        let mut app = EditorApp::empty();
        app.set_project(Project::new());
        app.command_palette = true;
        let ctx = egui::Context::default();
        theme::configure(&ctx);
        let frame = |app: &mut EditorApp, events| {
            let _ = ctx.run(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ctx| app.palette_dialog(ctx),
            );
        };
        frame(&mut app, vec![]);
        assert!(
            app.search_entries.is_none(),
            "empty search indexed the project"
        );
        app.search = "level".into();
        frame(&mut app, vec![]);
        assert!(!app.search_entries.as_ref().unwrap().rows.is_empty());
        app.search.clear();
        frame(
            &mut app,
            vec![egui::Event::Key {
                key: Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        assert!(app.command_palette);
        assert!(app.search_results("").is_empty());
    }

    #[test]
    fn selecting_a_world_result_uses_the_source_view_transition() {
        let mut project = Project::new();
        let world = Some(project.add_world("Away").unwrap());
        let level = project.add_level(world, "Other", 256, 256).unwrap();
        let original = project.json.clone();
        for from_world_view in [false, true] {
            let mut app = EditorApp::empty();
            app.set_project(project.clone());
            if from_world_view {
                app.show_panel(Some(Panel::World));
            }
            let results = app.search_results("away");
            assert!(matches!(results[0].destination, Destination::World(w) if w == world));
            assert!(matches!(results[1].destination, Destination::Level(k) if k == level));
            app.select_search_destination(results[0].destination.clone());
            assert_eq!(app.selected, Some(level));
            assert_eq!(app.world, !from_world_view);
            assert_eq!(app.panel, (!from_world_view).then_some(Panel::World));
            assert_eq!(app.project.as_ref().unwrap().json, original);
        }
    }

    #[test]
    fn reopening_search_resets_scroll_but_repeating_its_shortcut_preserves_it() {
        let mut project = Project::new();
        project.json["defs"]["entities"] = json!(
            (0..25)
                .map(|i| json!({"uid": 100 + i, "identifier": format!("Actor{i}")}))
                .collect::<Vec<_>>()
        );
        let mut app = EditorApp::empty();
        app.set_project(project);
        app.search = "Actor".into();
        let ctx = egui::Context::default();
        theme::configure(&ctx);
        let mut draw = |events| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1000., 600.),
                    )),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    app.shortcuts(ctx);
                    app.palette_dialog(ctx);
                },
            )
        };
        let command = egui::Modifiers {
            command: true,
            ..Default::default()
        };
        let key_events = |key, modifiers| {
            [true, false]
                .into_iter()
                .map(|pressed| egui::Event::Key {
                    key,
                    physical_key: None,
                    pressed,
                    repeat: false,
                    modifiers,
                })
                .collect()
        };
        let first_row_visible = |output: &egui::FullOutput| {
            output.shapes.iter().any(|shape| {
                matches!(&shape.shape, egui::Shape::Text(t)
                    if t.galley.text() == "Actor0" && shape.clip_rect.contains(t.pos))
            })
        };
        draw(key_events(Key::K, command));
        assert!(first_row_visible(&draw(vec![])));
        draw(vec![egui::Event::PointerMoved(egui::pos2(650., 360.))]);
        draw(vec![egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0., -1000.),
            modifiers: egui::Modifiers::NONE,
        }]);
        // Finish processing the wheel event before closing and reopening the palette.
        for _ in 0..30 {
            draw(vec![]);
        }
        assert!(!first_row_visible(&draw(vec![])));
        draw(key_events(Key::P, command));
        assert!(!first_row_visible(&draw(vec![])));

        draw(key_events(Key::Escape, egui::Modifiers::NONE));
        draw(key_events(Key::K, command));
        assert!(first_row_visible(&draw(vec![])));
    }

    #[test]
    fn level_search_animates_from_current_camera_in_linear_world() {
        let mut project = Project::new();
        project.json["worldLayout"] = json!("LinearHorizontal");
        project.json["levels"][0]["pxWid"] = json!(256);
        let key = project.add_level(None, "Target", 256, 256).unwrap();
        for world_view in [false, true] {
            let mut app = EditorApp::empty();
            app.set_project(project.clone());
            app.world = world_view;
            app.viewport.center = [96.0, 105.0];
            app.viewport.zoom = 1.25;
            app.fit = false;

            app.select_search_destination(Destination::Level(key));

            assert_eq!(app.selected, Some(key));
            assert!(!app.world);
            assert!(!app.fit);
            assert_eq!(app.viewport.center, [-208.0, 105.0]);
            assert_eq!(app.viewport.zoom, 1.25);
            assert!(app.camera_motion.tick(
                &mut app.viewport,
                Rect::from_min_max(egui::pos2(300., 0.), egui::pos2(1440., 900.)),
                [0.; 2],
                1.0,
                1,
                1.0 / 60.0,
            ));
            assert!(app.viewport.center[0] > -208.0 && app.viewport.center[0] < 128.0);
            assert!(app.viewport.zoom > 1.25 && app.viewport.zoom < 900.0 / 336.0);
        }
    }

    #[test]
    fn cross_world_level_search_animates_from_destination_world_fit() {
        let mut project = Project::new();
        let world = Some(project.add_world("Destination").unwrap());
        let first = project.add_level(world, "Start", 256, 256).unwrap();
        let key = project.add_level(world, "Target", 256, 256).unwrap();
        project.move_level(first, -256, -200, 0).unwrap();
        project.move_level(key, 320, 50, 0).unwrap();
        let mut app = EditorApp::empty();
        app.set_project(project);
        app.viewport.center = [640.0, -470.0];
        app.viewport.zoom = 5.0;

        app.select_search_destination(Destination::Level(key));

        assert_eq!(app.active_world, world);
        assert!(matches!(&app.quick_notification, Some((name, _, _)) if name == "World view"));
        assert!(!app.fit);
        assert!(app.camera_motion.tick(
            &mut app.viewport,
            Rect::from_min_max(egui::pos2(300., 0.), egui::pos2(1440., 900.)),
            [0.; 2],
            1.0,
            1,
            0.0,
        ));
        assert_eq!(app.viewport.center, [-160.0, 3.0]);
        assert!((app.viewport.zoom - 1140.0 / (832.0 * 1.1 + 300.0)).abs() < 0.001);
    }

    #[test]
    fn searchable_array_items_match_individually_in_source_order() {
        let mut project = Project::new();
        let key = project.level_keys()[0];
        project.add_layer("Actors", "Entities", 16).unwrap();
        let def = project.add_entity_def("Player", 16, 16).unwrap();
        let field = project
            .add_field_definition(Some(def), "Loot", "String", true)
            .unwrap();
        project
            .update_field_definition(field, &json!({"searchable": true}))
            .unwrap();
        project.add_entity(key, 0, def, 16, 16).unwrap();
        let iid = project.layer(key, 0).unwrap()["entityInstances"][0]["iid"]
            .as_str()
            .unwrap()
            .to_owned();
        project
            .set_field_value(
                key,
                Some(&iid),
                field,
                json!(["Gold", "Silver", "Gold bar"]),
            )
            .unwrap();
        let mut app = EditorApp::empty();
        app.set_project(project);

        assert_eq!(
            app.search_results("gold")
                .iter()
                .map(|row| row.title.as_str())
                .collect::<Vec<_>>(),
            ["Player.\"Gold\"", "Player.\"Gold bar\""]
        );
        assert!(app.search_results("gold silver").is_empty());
        assert_eq!(app.search_results("player").len(), 2);
    }

    #[test]
    fn related_filter_respects_searchable_flags_regardless_of_field_name() {
        let mut project = Project::new();
        let key = project.level_keys()[0];
        project.add_layer("Actors", "Entities", 16).unwrap();
        let def = project.add_entity_def("Actor", 16, 16).unwrap();
        let first = project
            .add_field_definition(Some(def), "gid", "String", false)
            .unwrap();
        let second = project
            .add_field_definition(Some(def), "Caption", "String", false)
            .unwrap();
        project.add_entity(key, 0, def, 16, 16).unwrap();
        let iid = project.layer(key, 0).unwrap()["entityInstances"][0]["iid"]
            .as_str()
            .unwrap()
            .to_owned();
        project
            .set_field_editor_value(key, Some(&iid), first, json!("cedar"))
            .unwrap();
        project
            .set_field_editor_value(key, Some(&iid), second, json!("maple"))
            .unwrap();
        for enabled in [false, true] {
            project
                .update_field_definition(first, &json!({"searchable":enabled}))
                .unwrap();
            project
                .update_field_definition(second, &json!({"searchable":!enabled}))
                .unwrap();
            let entity = &project.layer(key, 0).unwrap()["entityInstances"][0];
            let results = related_entities(&project, entity, None);
            let has = |term| matching(&results.entries, term, true).next().is_some();
            assert_eq!(has("cedar"), enabled);
            assert_eq!(has("maple"), !enabled);
        }
    }

    #[test]
    fn nested_names_match_each_spelling_and_keep_their_owner() {
        let mut project = Project::new();
        let uid = project.add_entity_def("Cloud", 16, 16).unwrap();
        let field = project
            .add_field_definition(Some(uid), "Speed", "Float", false)
            .unwrap();
        let en = project.add_enum_definition("Weather", &["RAIN"]).unwrap();
        let layer = project.add_layer("Ground", "IntGrid", 16).unwrap();
        let defs = &mut project.json["defs"];
        definition_names::set_name(&mut defs["entities"][0]["fieldDefs"][0], "速度").unwrap();
        definition_names::set_name(&mut defs["enums"][0]["values"][0], "下雨").unwrap();
        defs["layers"][0]["intGridValuesGroups"] =
            json!([{"uid":1,"identifier":"Liquid","levelEditor":{"displayName":"液体"}}]);
        defs["layers"][0]["intGridValues"][0]["identifier"] = json!("Water");
        definition_names::set_name(&mut defs["layers"][0]["intGridValues"][0], "清水").unwrap();
        let mut app = EditorApp::empty();
        app.set_project(project);
        for term in ["速度", "speed"] {
            assert!(app.search_results(term).iter().any(|item|matches!(item.destination,Destination::Field(Some(owner),id) if owner==uid && id==field)));
        }
        for (term, expected) in [
            ("rain", en),
            ("下雨", en),
            ("液体", layer),
            ("liquid", layer),
            ("water", layer),
            ("清水", layer),
        ] {
            assert!(
                app.search_results(term).iter().any(
                    |item| matches!(item.destination,Destination::Definition(_,id) if id==expected)
                ),
                "{term}"
            );
        }
    }

    #[test]
    fn mixed_result_styles_only_generated_identifiers() {
        let mut project = Project::new();
        project.json["defs"]["enums"] = json!([{
            "uid":1, "identifier":"Weather",
            "values":[{"id":"RAIN", "levelEditor":{"displayName":"下雨"}}]
        }]);
        project.json["defs"]["entities"] = json!([{
            "uid":2, "identifier":"Actor",
            "fieldDefs":[{"uid":3, "searchable":true, "type":"F_Enum(1)", "__type":"LocalEnum.Weather"},
                         {"uid":4, "searchable":true}]
        }]);
        project.json["levels"][0]["layerInstances"] = json!([{"entityInstances":[{
            "defUid":2, "iid":"test", "__identifier":"Actor",
            "fieldInstances":[{"defUid":3,"__type":"LocalEnum.Weather","__value":"RAIN"},
                              {"defUid":4,"__type":"String","__value":"备注 ·\u{2009}TEXT"}]
        }]}]);
        let entries = search_index(&project);
        let result = entries
            .iter()
            .find(|e| matches!(e.category, Category::Entity(_)))
            .unwrap();
        assert_eq!(
            result.title,
            "Actor.下雨 ·\u{2009}RAIN.\"备注 ·\u{2009}TEXT\""
        );
        let ctx = egui::Context::default();
        theme::configure(&ctx);
        let _ = ctx.run(Default::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let (title, _) = result_labels(ui, result, 512., theme::DARK);
                let sections = &title.job.sections;
                assert_eq!(sections.len(), 3);
                assert_eq!(
                    &title.text()[sections[1].byte_range.clone()],
                    " ·\u{2009}RAIN"
                );
                assert_eq!(sections[0].format, sections[2].format);
                assert!(sections[1].format.font_id.size < sections[0].format.font_id.size);
                assert_ne!(sections[1].format.color, sections[0].format.color);
            });
        });
    }

    #[test]
    fn layer_names_match_both_spellings_and_keep_distinct_destinations() {
        let mut project = Project::new();
        let a = project.add_layer("Trees", "Tiles", 16).unwrap();
        let b = project.add_layer("Flowers", "Tiles", 16).unwrap();
        for uid in [a, b] {
            definition_names::set_display_name(&mut project, "layers", uid, "前景").unwrap();
        }
        let mut app = EditorApp::empty();
        app.set_project(project);
        let hits = app.search_results("前景");
        assert_eq!(hits.len(), 4);
        for (uid, id) in [(a, "Trees"), (b, "Flowers")] {
            let rows = app.search_results(&id.to_lowercase());
            assert_eq!(rows.len(), 2);
            assert!(rows.iter().any(
                |e| matches!(e.destination, Destination::Definition(Panel::Layers, u) if u == uid)
            ));
            assert!(
                rows.iter()
                    .any(|e| matches!(e.destination, Destination::Layer(..)))
            );
            for row in rows {
                assert_eq!(row.title, "前景");
                assert_eq!(
                    definition_hint(app.project.as_ref().unwrap(), &row)
                        .unwrap()
                        .identifier
                        .as_deref(),
                    Some(id)
                );
            }
        }
    }

    #[test]
    fn instance_note_keeps_the_type_searchable_and_clears_to_the_definition() {
        let mut project = Project::new();
        let key = project.level_keys()[0];
        project.add_layer("Actors", "Entities", 16).unwrap();
        let uid = project.add_entity_def("Lantern", 16, 16).unwrap();
        definition_names::set_display_name(&mut project, "entities", uid, "灯笼").unwrap();
        project.add_entity(key, 0, uid, 16, 16).unwrap();
        for (note, expected) in [("入口照明", "入口照明"), ("  ", "灯笼")] {
            let instance = &mut project.layer_mut(key, 0).unwrap()["entityInstances"][0];
            ldtk_core::set_display_name(instance, note).unwrap();
            let mut app = EditorApp::empty();
            app.set_project(project.clone());
            for term in ["lantern", "灯笼"] {
                let hits: Vec<_> = app
                    .search_results(term)
                    .into_iter()
                    .filter(|row| matches!(row.destination, Destination::Entity(_)))
                    .collect();
                assert_eq!(hits.len(), 1);
                assert_eq!(hits[0].title, expected);
            }
            assert_eq!(
                app.search_results("入口").len(),
                usize::from(expected == "入口照明")
            );
        }
    }

    #[test]
    fn entity_names_find_definitions_and_instances_without_merging_shared_labels() {
        let mut project = Project::new();
        let key = project.level_keys()[0];
        project.add_layer("Actors", "Entities", 16).unwrap();
        for (x, id) in [(16, "Beacon"), (64, "Lantern")] {
            let uid = project.add_entity_def(id, 16, 16).unwrap();
            project.add_entity(key, 0, uid, x, 16).unwrap();
            definition_names::set_display_name(&mut project, "entities", uid, "灯光").unwrap();
        }
        let mut app = EditorApp::empty();
        app.set_project(project);
        assert_eq!(app.search_results("灯光").len(), 4);
        for id in ["Beacon", "Lantern"] {
            let rows = app.search_results(&id.to_lowercase());
            assert_eq!(rows.len(), 2);
            assert!(
                rows.iter()
                    .any(|e| matches!(e.destination, Destination::Entity(_)))
            );
            assert!(
                rows.iter()
                    .any(|e| matches!(e.destination, Destination::Definition(Panel::Entities, _)))
            );
            for row in rows {
                assert_eq!(row.title, "灯光");
                let hint = definition_hint(app.project.as_ref().unwrap(), &row).unwrap();
                assert_eq!(hint.identifier.as_deref(), Some(id));
            }
        }
    }

    #[test]
    fn search_matches_chinese_project_identifiers_and_searchable_fields() {
        let mut project = Project::new();
        let key = project.level_keys()[0];
        let level = project.level_mut(key).unwrap();
        level["useAutoIdentifier"] = json!(false);
        level["identifier"] = "水晶洞穴".into();
        let field = project
            .add_field_definition(None, "Entrance", "String", false)
            .unwrap();
        project
            .update_field_definition(field, &json!({"searchable": true}))
            .unwrap();
        project
            .set_field_value(key, None, field, "北门、North".into())
            .unwrap();
        let mut app = EditorApp::empty();
        app.set_project(project);

        assert!(matches!(
            app.search_results("水晶").as_slice(),
            [row] if matches!(row.destination, Destination::Level(found) if found == key)
        ));
        assert!(matches!(
            app.search_results("north 北门").as_slice(),
            [row] if matches!(row.destination, Destination::LevelField(found) if found == key)
        ));
        assert!(app.search_results("north 南门").is_empty());
    }

    #[test]
    fn single_world_caption_is_visible_on_world_and_level_results() {
        let mut project = Project::new();
        definition_names::set_name(&mut project.json, "远山").unwrap();
        let entries = search_index(&project);
        let ctx = egui::Context::default();
        theme::configure(&ctx);
        let _ = ctx.run(Default::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let mut count = 0;
                for (_, entry) in matching(&entries, "远山", false) {
                    let (title, context) = result_labels(ui, entry, 512., theme::DARK);
                    match entry.destination {
                        Destination::World(None) => assert_eq!(title.text(), "远山"),
                        Destination::Level(_) => assert_eq!(context.text(), "远山"),
                        _ => continue,
                    }
                    count += 1;
                }
                assert_eq!(count, 2);
            });
        });
    }

    #[test]
    fn long_search_context_leaves_room_for_the_match_in_a_compact_row() {
        let ctx = egui::Context::default();
        theme::configure(&ctx);
        let entry = Entry {
            category: Category::Entity(None),
            title: "Player".into(),
            identifiers: Box::default(),
            context: "VeryLongLevelIdentifier".repeat(10),
            keywords: "player".into(),
            destination: Destination::Entity("instance".into()),
        };
        let _ = ctx.run(Default::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let (title, context) = result_labels(ui, &entry, 300., theme::DARK);
                assert!(context.elided);
                assert!(title.size().x + context.size().x <= 300. - 114.);
                assert_eq!(title.rows.len(), 1);
            });
        });
    }

    #[test]
    fn preview_154_search_decodes_and_wraps_multiline_field_matches() {
        let mut project = Project::new();
        let key = project.level_keys()[0];
        project.json["levels"][0]["identifier"] = "Entrance".into();
        project.json["levels"][0]["useAutoIdentifier"] = false.into();
        let field = project
            .add_field_definition(None, "PortNotes", "Multilines", false)
            .unwrap();
        project
            .update_field_definition(field, &json!({"searchable": true}))
            .unwrap();
        let note = concat!(
            "NorthLift\nHarbormaster keeps the gate open when fog covers the breakwater. ",
            "Follow the warm lanterns along the river and find the little stone bridge. ",
            r"The last waypoint is MeadowVault beyond the orchard. See C:\new\notes."
        );
        project
            .set_field_value(key, None, field, note.into())
            .unwrap();
        let mut app = EditorApp::empty();
        app.set_project(project);
        assert!(app.search_results("nharbormaster").is_empty());
        let matches = app.search_results("Harbormaster MeadowVault");
        assert_eq!(matches.len(), 1);
        assert!(matches[0].title.contains("NorthLift Harbormaster"));
        assert!(matches[0].title.contains(r"C:\new\notes"));

        app.search = "MeadowVault".into();
        app.command_palette = true;
        let ctx = egui::Context::default();
        theme::configure(&ctx);
        let draw = |app: &mut EditorApp, events| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1100., 700.),
                    )),
                    events,
                    ..Default::default()
                },
                |ctx| app.palette_dialog(ctx),
            )
        };
        draw(&mut app, vec![]);
        let output = draw(&mut app, vec![]);
        let title = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text().contains("NorthLift") => Some(text),
                _ => None,
            })
            .unwrap();
        assert_eq!(title.galley.rows.len(), 3);
        let pos = title.pos + egui::vec2(10., title.galley.rect.bottom() - 4.);
        for pressed in [true, false] {
            draw(
                &mut app,
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: Default::default(),
                    },
                ],
            );
        }
        assert!(!app.command_palette);
        assert!(app.panel == Some(Panel::Level));
    }

    #[test]
    fn preview_154_search_finds_level_fields_and_instance_iids() {
        let mut p = Project::new();
        p.add_layer("Actors", "Entities", 16).unwrap();
        let entity = p.add_entity_def("Hero", 16, 16).unwrap();
        let field = p
            .add_field_definition(None, "Region", "String", false)
            .unwrap();
        p.update_field_definition(field, &serde_json::json!({"searchable":true}))
            .unwrap();
        let key = p.level_keys()[0];
        p.set_field_value(key, None, field, "Azure Delta".into())
            .unwrap();
        p.add_entity(key, 0, entity, 16, 16).unwrap();
        let level = p.level(key).unwrap();
        let level_iid = level["iid"].as_str().unwrap().to_owned();
        let layer_iid = level["layerInstances"][0]["iid"]
            .as_str()
            .unwrap()
            .to_owned();
        let entity_iid = level["layerInstances"][0]["entityInstances"][0]["iid"]
            .as_str()
            .unwrap()
            .to_owned();
        let mut app = EditorApp::empty();
        app.set_project(p);
        assert!(
            app.search_results("Azure Delta")
                .iter()
                .any(|row| matches!(&row.destination,Destination::LevelField(k) if *k==key))
        );
        assert!(
            app.search_results(&level_iid)
                .iter()
                .any(|row| matches!(&row.destination,Destination::Level(k) if *k==key))
        );
        assert!(
            app.search_results(&layer_iid)
                .iter()
                .any(|row| matches!(&row.destination,Destination::Layer(k,0) if *k==key))
        );
        assert!(
            app.search_results(&entity_iid)
                .iter()
                .any(|row| matches!(&row.destination,Destination::Entity(i) if *i==entity_iid))
        );
        let destination = app
            .search_results("Azure Delta")
            .into_iter()
            .find_map(|row| {
                matches!(row.destination, Destination::LevelField(_)).then_some(row.destination)
            })
            .unwrap();
        app.select_search_destination(destination);
        assert_eq!(app.selected, Some(key));
        assert!(app.panel == Some(Panel::Level));
        let destination = app
            .search_results(&layer_iid)
            .into_iter()
            .find_map(|row| {
                matches!(row.destination, Destination::Layer(..)).then_some(row.destination)
            })
            .unwrap();
        app.select_search_destination(destination);
        assert_eq!(app.layer, 0);
    }

    #[test]
    fn search_handles_each_navigation_key_before_enter_in_the_same_frame() {
        let mut project = Project::new();
        let levels = ["Marker_A", "Marker_B", "Marker_C"]
            .map(|name| project.add_level(None, name, 256, 256).unwrap());
        let mut app = EditorApp::empty();
        app.set_project(project);
        app.search = "Marker".into();
        let ctx = egui::Context::default();
        theme::configure(&ctx);
        let draw = |app: &mut EditorApp, events| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1000., 700.),
                    )),
                    events,
                    ..Default::default()
                },
                |ctx| app.palette_dialog(ctx),
            )
        };
        for (keys, expected) in [
            ([Key::ArrowDown, Key::ArrowDown, Key::Enter], levels[2]),
            ([Key::Enter, Key::ArrowDown, Key::ArrowDown], levels[0]),
        ] {
            app.command_palette = true;
            app.search_index = 0;
            draw(&mut app, vec![]);
            let events = keys.into_iter().flat_map(|key| {
                [true, false].map(|pressed| egui::Event::Key {
                    key,
                    physical_key: None,
                    pressed,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                })
            });
            draw(&mut app, events.collect());
            assert!(!app.command_palette);
            assert_eq!(app.selected, Some(expected), "{keys:?}");
        }
    }

    #[test]
    fn preview_154_show_all_results_and_preserve_last_query() {
        let mut p = Project::new();
        p.json["defs"]["entities"] = serde_json::json!(
            (0..250)
                .map(|i| serde_json::json!({"uid":100+i,"identifier":format!("Actor{i}")}))
                .collect::<Vec<_>>()
        );
        let mut app = EditorApp::empty();
        app.set_project(p);
        app.search = "Actor".into();
        app.command_palette = true;
        assert_eq!(app.search_results("Actor").len(), 250);
        let ctx = egui::Context::default();
        theme::configure(&ctx);
        ctx.style_mut(|style| style.scroll_animation = egui::style::ScrollAnimation::none());
        let rect = Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000., 800.));
        let frame = |app: &mut EditorApp, events| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(rect),
                    events,
                    ..Default::default()
                },
                |ctx| app.palette_dialog(ctx),
            )
        };
        frame(&mut app, vec![]);
        let out = frame(&mut app, vec![]);
        fn find(shape: &egui::Shape, label: &str) -> Option<Rect> {
            match shape {
                egui::Shape::Text(t) if t.galley.job.text == label => {
                    Some(t.galley.rect.translate(t.pos.to_vec2()))
                }
                egui::Shape::Vec(v) => v.iter().find_map(|shape| find(shape, label)),
                _ => None,
            }
        }
        assert!(
            out.shapes
                .iter()
                .any(|s| find(&s.shape, "Actor20").is_some())
        );
        assert!(
            out.shapes
                .iter()
                .all(|s| find(&s.shape, "Actor21").is_none())
        );
        let pos = out
            .shapes
            .iter()
            .find_map(|s| find(&s.shape, "SHOW ALL RESULTS"))
            .unwrap()
            .center();
        for pressed in [true, false] {
            frame(
                &mut app,
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: Default::default(),
                    },
                ],
            );
        }
        assert!(app.search_show_all);
        let expanded = frame(&mut app, vec![]);
        assert!(
            expanded
                .shapes
                .iter()
                .any(|s| find(&s.shape, "Actor24").is_some())
        );
        app.search_index = 248;
        frame(
            &mut app,
            vec![egui::Event::Key {
                key: Key::ArrowDown,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        assert_eq!(app.search_index, 249);
        frame(&mut app, vec![]);
        let scrolled = frame(&mut app, vec![]);
        let pos = scrolled
            .shapes
            .iter()
            .find_map(|shape| find(&shape.shape, "Actor249"))
            .expect("keyboard navigation scrolls to a match outside the old viewport")
            .center();
        frame(&mut app, vec![egui::Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            frame(
                &mut app,
                vec![egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                }],
            );
        }
        assert!(!app.command_palette);
        assert_eq!(app.definition_uid, Some(349));

        let modifiers = egui::Modifiers::COMMAND;
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(rect),
                modifiers,
                events: vec![egui::Event::Key {
                    key: Key::K,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers,
                }],
                ..Default::default()
            },
            |ctx| app.shortcuts(ctx),
        );
        assert!(app.command_palette);
        assert_eq!(app.search, "Actor");
        assert!(!app.search_show_all);
        frame(&mut app, vec![]);
        frame(&mut app, vec![egui::Event::Text("Z".into())]);
        assert_eq!(app.search, "Z");
    }

    #[test]
    fn source_search_includes_worlds_external_enums_and_token_categories_but_only_searchable_values()
     {
        let mut p = Project::new();
        p.enable_multiworlds().unwrap();
        p.json["worlds"][0]["identifier"] = "MainWorld".into();
        p.add_layer("Actors", "Entities", 16).unwrap();
        let uid = p.add_entity_def("Player", 16, 16).unwrap();
        let field = p
            .add_field_definition(Some(uid), "Label", "String", false)
            .unwrap();
        let key = p.level_keys()[0];
        p.add_entity(key, 0, uid, 16, 16).unwrap();
        let iid = p.layer(key, 0).unwrap()["entityInstances"][0]["iid"]
            .as_str()
            .unwrap()
            .to_owned();
        p.set_field_value(key, Some(&iid), field, "needle".into())
            .unwrap();
        p.json["defs"]["externalEnums"] =
            serde_json::json!([{"identifier":"Extern","uid":9000,"values":[]}]);
        let mut app = EditorApp::empty();
        app.set_project(p);
        assert!(matches!(
            app.search_results("world MainWorld")[0].destination,
            Destination::World(Some(0))
        ));
        assert!(
            app.search_results("definition Extern")
                .iter()
                .any(|row| matches!(
                    &row.destination,
                    Destination::Definition(Panel::Enums, 9000)
                ))
        );
        assert!(
            app.search_results("entity Player")
                .iter()
                .any(|row| matches!(&row.destination, Destination::Entity(_)))
        );
        assert!(app.search_results("needle").is_empty());
        app.project
            .as_mut()
            .unwrap()
            .update_field_definition(field, &serde_json::json!({"searchable":true}))
            .unwrap();
        assert!(
            app.search_results("entity needle")
                .iter()
                .any(|row| matches!(&row.destination, Destination::Entity(_)))
        );
        assert!(
            app.search_results("entity field needle")
                .iter()
                .any(|row| matches!(&row.destination, Destination::Entity(_)))
        );
        assert!(app.search_results("").is_empty());
    }
}
