use super::{
    Scene, Transform, bitmap_font, darken, entities::entity_bounds, number, pair, text, values,
};
use crate::theme;
use eframe::egui::{self, Color32, Painter, Pos2, Rect, Stroke, Vec2, vec2};
use ldtk_core::{LevelKey, Project};
use serde_json::{Value, json};
use std::borrow::Cow;
use std::collections::HashSet;

fn text_width(ctx: &egui::Context, level: bool) -> f32 {
    // Heaps Text.maxWidth is in font pixels; the field root cancels DPI.
    (if level { 800. } else { 250. }) / ctx.pixels_per_point()
}

pub(super) fn field_value<'a>(owner: &'a Value, def: &Value) -> Cow<'a, Value> {
    let field = values(&owner["fieldInstances"])
        .iter()
        .find(|f| f["defUid"] == def["uid"]);
    resolved_value(field, def)
}

fn resolved_value<'a>(field: Option<&'a Value>, def: &Value) -> Cow<'a, Value> {
    if let Some(field) = field {
        return Cow::Borrowed(&field["__value"]);
    }
    if def["isArray"] == true {
        return Cow::Owned(json!([]));
    }
    let value = def["defaultOverride"]["params"][0].clone();
    let kind = text(def, "__type", "");
    if kind == "Color"
        && let Some(n) = value.as_u64()
    {
        return Cow::Owned(json!(format!("#{:06X}", n & 0xffffff)));
    }
    if kind == "Tile"
        && let Some(s) = value.as_str()
    {
        return Cow::Owned(serde_json::from_str(s).unwrap_or(Value::Null));
    }
    if !value.is_null() {
        return Cow::Owned(value);
    }
    Cow::Owned(if def["canBeNull"] == true {
        Value::Null
    } else {
        match kind {
            "Int" | "Float" => json!(number(def, "min", 0.).max(0.)),
            "Bool" => json!(false),
            "String" | "Multilines" | "FilePath" => json!(""),
            "Color" => json!("#000000"),
            _ => Value::Null,
        }
    })
}
// User-defined enum names may contain any of the built-in type names.
pub(super) fn field_kind(fd: &Value) -> &str {
    let ty = text(fd, "__type", "");
    ty.strip_prefix("Array<")
        .and_then(|s| s.strip_suffix('>'))
        .unwrap_or(ty)
}

// A single picker can look up a value directly. Canvas and palette passes
// share their lazy index for every icon and smart color in the same frame.
pub(super) trait EnumAppearance {
    fn resolve_appearance(&self, fd: &Value, value: &Value) -> Option<(&Value, &Value)>;
}

impl EnumAppearance for Project {
    fn resolve_appearance(&self, fd: &Value, value: &Value) -> Option<(&Value, &Value)> {
        self.resolve_field_enum(fd, value)
    }
}

impl EnumAppearance for ldtk_core::FieldEnumLookup<'_> {
    fn resolve_appearance(&self, fd: &Value, value: &Value) -> Option<(&Value, &Value)> {
        self.resolve(fd, value)
    }
}

pub(super) fn enum_value<'a>(
    enums: &'a impl EnumAppearance,
    fd: &Value,
    value: &Value,
) -> Option<&'a Value> {
    enums.resolve_appearance(fd, value).map(|(_, item)| item)
}
pub(super) fn value_icon(enums: &impl EnumAppearance, fd: &Value, value: &Value) -> Option<Value> {
    resolved_icon(value, enums.resolve_appearance(fd, value))
}

fn resolved_icon(value: &Value, resolved: Option<(&Value, &Value)>) -> Option<Value> {
    if value.is_object() && value["tilesetUid"].is_i64() {
        return Some(value.clone());
    }
    let (en, ev) = resolved?;
    let mut tile = ev["tileRect"].clone();
    if !tile.is_object() {
        return None;
    }
    if tile["tilesetUid"].is_null() {
        tile["tilesetUid"] = en["iconTilesetUid"].clone()
    }
    Some(tile)
}
fn displayed(field: Option<&Value>, fd: &Value, world: bool) -> bool {
    if fd["editorDisplayMode"] == "Hidden" || (world && fd["editorShowInWorld"] == false) {
        return false;
    }
    if fd["editorAlwaysShow"] == true {
        return true;
    }
    if fd["isArray"] == true {
        field.is_some_and(|f| !values(&f["__value"]).is_empty())
    } else {
        field.is_some_and(|f| !f["realEditorValues"][0].is_null())
    }
}

fn field_items<'a>(def: &Value, value: &'a Value) -> &'a [Value] {
    if def["isArray"] == true {
        values(value)
    } else {
        std::slice::from_ref(value)
    }
}

struct PreparedField<'a> {
    def: &'a Value,
    value: Cow<'a, Value>,
    position: &'a str,
    displayed: bool,
    error: Option<String>,
}

fn draws_geometry(def: &Value) -> bool {
    let mode = text(def, "editorDisplayMode", "");
    matches!(
        mode,
        "RadiusPx" | "RadiusGrid" | "Points" | "PointStar" | "PointPath" | "PointPathLoop"
    ) || mode.starts_with("RefLinkBetween")
}

#[derive(Clone)]
enum Part {
    Text(String),
    Icon(Value),
    Color(Color32),
}
struct Row {
    identifier: Option<String>,
    has_text: bool,
    label: String,
    parts: Vec<Part>,
    color: Color32,
    scale: f32,
    vertical: bool,
    wrap: bool,
    error: Option<String>,
    label_brighten: f32,
    value_brighten: f32,
}

struct RegionTitle {
    label: Rect,
    bounds: Rect,
    shapes: std::ops::Range<usize>,
    identifier: Option<String>,
    active: bool,
}

impl RegionTitle {
    fn place(&self, painter: &Painter, left: f32) {
        let delta = vec2(left - self.bounds.left(), 0.);
        if self.active || delta.x != 0. {
            painter.ctx().graphics_mut(|g| {
                let list = g.entry(painter.layer_id());
                for i in self.shapes.clone() {
                    let mut raised = None;
                    list.mutate_shape(egui::layers::ShapeIdx(i), |s| {
                        if delta.x != 0. {
                            s.shape.translate(delta);
                        }
                        // Foreground tiles must not cover the layer being edited.
                        if self.active {
                            raised = Some((
                                s.clip_rect,
                                std::mem::replace(&mut s.shape, egui::Shape::Noop),
                            ));
                        }
                    });
                    if let Some((clip, shape)) = raised {
                        list.add(clip, shape);
                    }
                }
            });
        }
        super::identifier_hint(
            painter,
            self.label.translate(delta),
            self.identifier.as_deref(),
        );
    }
}

#[derive(Default)]
pub(super) struct RegionTitles(Vec<RegionTitle>);

impl RegionTitles {
    // Use screen bounds so neighboring rows also separate when zoomed out.
    // A merge can move a group left into its predecessor, so recheck that edge.
    pub(super) fn finish(&mut self, painter: &Painter, scale: f32) {
        self.0
            .sort_by(|a, b| a.bounds.top().total_cmp(&b.bounds.top()));
        let gap = 6. * scale;
        let mut groups: Vec<(usize, f32, f32)> = Vec::new();
        let mut remaining = self.0.as_mut_slice();
        while let Some(first) = remaining.first() {
            let mut bottom = first.bounds.bottom();
            let mut len = 1;
            while len < remaining.len() && remaining[len].bounds.top() < bottom {
                bottom = bottom.max(remaining[len].bounds.bottom());
                len += 1;
            }
            let (row, rest) = remaining.split_at_mut(len);
            remaining = rest;
            row.sort_by(|a, b| a.label.center().x.total_cmp(&b.label.center().x));
            groups.clear();
            for (i, title) in row.iter().enumerate() {
                let mut start = i;
                let mut left = title.bounds.left();
                let mut width = title.bounds.width();
                while let Some(&(prev, x, w)) = groups.last() {
                    if x + w + gap <= left {
                        break;
                    }
                    groups.pop();
                    start = prev;
                    width += w + gap;
                    left = (row[start].label.center().x + title.label.center().x - width) * 0.5;
                }
                groups.push((start, left, width));
            }
            let mut end = row.len();
            for &(start, mut x, _) in groups.iter().rev() {
                for title in &row[start..end] {
                    title.place(painter, x);
                    x += title.bounds.width() + gap;
                }
                end = start;
            }
        }
        self.0.clear();
    }
}

// Text and icons are measured in local font units. Fitting a group to a
// level only changes the scaled, pixel-rounded bounds, not its line breaks.
struct MeasuredRow {
    row: Row,
    label_size: Vec2,
    value_size: Vec2,
    positions: Vec<(Vec2, Vec2)>,
}
struct FieldLayout {
    rows: Vec<MeasuredRow>,
    label_width: f32,
    value_width: f32,
    max_width: f32,
}

fn full_brightness(c: Color32) -> Color32 {
    let m = c.r().max(c.g()).max(c.b()) as f32;
    if m == 0. {
        Color32::WHITE
    } else {
        Color32::from_rgba_unmultiplied(
            (c.r() as f32 * 255. / m).round() as u8,
            (c.g() as f32 * 255. / m).round() as u8,
            (c.b() as f32 * 255. / m).round() as u8,
            c.a(),
        )
    }
}
fn display_value(value: &Value, fd: &Value) -> String {
    if value.is_null() {
        return "null".into();
    }
    let kind = field_kind(fd);
    if kind == "Bool" && fd["editorDisplayMode"] == "ValueOnly" {
        return format!(
            "{}{}",
            if value == true { "+" } else { "-" },
            crate::app::definition_names::label(fd, "")
        );
    }
    let raw = value
        .as_str()
        .map(Cow::Borrowed)
        .unwrap_or_else(|| Cow::Owned(value.to_string()));
    match kind {
        "Int" | "Float" => format!(
            "{}{}{}",
            text(fd, "editorTextPrefix", ""),
            raw,
            text(fd, "editorTextSuffix", "")
        ),
        "String" | "Multilines" | "FilePath" => {
            format!("\"{}\"", ldtk_core::ldtk_string::unescape(&raw))
        }
        "Point" => format!("{},{}", value["cx"], value["cy"]),
        "EntityRef" => format!("@({})", value["entityIid"].as_str().unwrap_or("null")),
        _ => raw.into_owned(),
    }
}
impl Scene<'_, '_> {
    // A single evaluation feeds both the label and geometry passes. Hidden
    // fields still contribute validation errors to their position's color.
    fn prepare_fields<'a>(
        &self,
        owner: &'a Value,
        defs: &'a [Value],
        labels_visible: bool,
    ) -> Vec<PreparedField<'a>> {
        let instance = super::index::instance_lookup(owner, defs.len());
        // Off-screen owners can still have a link or radius crossing the viewport.
        // Only those groups need validation (including any hidden sibling).
        let visible_groups = (!labels_visible).then(|| {
            defs.iter()
                .filter(|fd| draws_geometry(fd) && displayed(instance(fd), fd, self.options.world))
                .map(|fd| text(fd, "editorDisplayPos", "Above"))
                .collect::<HashSet<_>>()
        });
        defs.iter()
            .filter_map(|fd| {
                let position = text(fd, "editorDisplayPos", "Above");
                if visible_groups
                    .as_ref()
                    .is_some_and(|groups| !groups.contains(position))
                {
                    return None;
                }
                let field = instance(fd);
                let value = resolved_value(field, fd);
                Some(PreparedField {
                    def: fd,
                    position,
                    displayed: displayed(field, fd, self.options.world),
                    error: self.field_error(owner, fd, &value),
                    value,
                })
            })
            .collect()
    }

    fn field_error(&self, owner: &Value, fd: &Value, value: &Value) -> Option<String> {
        let array = fd["isArray"] == true;
        let items = field_items(fd, value);
        if array
            && fd["arrayMinLength"]
                .as_u64()
                .is_some_and(|n| items.len() < n as usize)
        {
            return Some("Array too short".into());
        }
        if array
            && fd["arrayMaxLength"]
                .as_u64()
                .is_some_and(|n| items.len() > n as usize)
        {
            return Some("Array too long".into());
        }
        let kind = field_kind(fd);
        for item in items {
            if item.is_null() {
                if fd["canBeNull"] != true
                    && !(matches!(
                        kind,
                        "Int" | "Float" | "String" | "Multilines" | "Bool" | "Color"
                    ))
                {
                    return Some("Value required".into());
                }
                continue;
            }
            if kind == "FilePath"
                && let Some(path) = item.as_str()
            {
                let path = super::asset_path(self.project, path);
                let exists = *self
                    .file_states
                    .borrow_mut()
                    .entry(path.clone())
                    .or_insert_with(|| path.exists());
                if !exists {
                    return Some("File not found".into());
                }
            }
            if kind == "EntityRef" {
                let iid = item["entityIid"]
                    .as_str()
                    .or_else(|| item.as_str())
                    .unwrap_or("");
                let Some((_, _, target)) = self.scene_index.target(iid) else {
                    return Some("Lost reference!".into());
                };
                let wrong = match text(fd, "allowedRefs", "OnlySame") {
                    "OnlySame" => !owner["defUid"].is_null() && owner["defUid"] != target["defUid"],
                    "OnlySpecificEntity" => target["defUid"] != fd["allowedRefsEntityUid"],
                    "OnlyTags" => {
                        let target_def =
                            self.scene_index.definition(target).unwrap_or(&Value::Null);
                        if !values(&target_def["tags"])
                            .iter()
                            .any(|t| values(&fd["allowedRefTags"]).contains(t))
                        {
                            return Some("Invalid ref tags".into());
                        }
                        false
                    }
                    _ => false,
                };
                if wrong {
                    let name = self.scene_index.definitions().label(target);
                    return Some(format!("Invalid ref type {name}"));
                }
            }
        }
        None
    }
    fn row(&self, field: &PreparedField<'_>, base: Color32) -> Option<Row> {
        let fd = field.def;
        if self.options.world && fd["editorShowInWorld"] == false {
            return None;
        }
        let error = &field.error;
        if error.is_none() && !field.displayed {
            return None;
        }
        let mode = text(fd, "editorDisplayMode", "Hidden");
        if error.is_none()
            && !matches!(
                mode,
                "NameAndValue" | "ValueOnly" | "ArrayCountWithLabel" | "ArrayCountNoLabel"
            )
        {
            return None;
        }
        let array = fd["isArray"] == true;
        let items = field_items(fd, &field.value);
        let color = fd["editorDisplayColor"]
            .as_str()
            .map(theme::color)
            .unwrap_or(base);
        let mut label = match mode {
            "NameAndValue" => format!(
                "{}{}",
                crate::app::definition_names::label(fd, ""),
                if self.options.fields_table { "" } else { " =" }
            ),
            "ArrayCountWithLabel" => format!("{}:", crate::app::definition_names::label(fd, "")),
            _ => String::new(),
        };
        if error.is_some() && mode != "NameAndValue" {
            label = format!("{}{}", crate::app::definition_names::label(fd, ""), label);
        }
        let kind = field_kind(fd);
        let field_id = text(fd, "identifier", "");
        let mut identifier = (crate::app::definition_names::label(fd, "") != field_id
            && (!label.is_empty() || kind == "Bool"))
            .then(|| field_id.to_owned());
        let mut parts = Vec::new();
        if mode.starts_with("ArrayCount") {
            parts.push(Part::Text(format!("{} value(s)", items.len())))
        } else if matches!(mode, "NameAndValue" | "ValueOnly") {
            for (index, item) in items.iter().enumerate() {
                if item.is_null() && fd["editorAlwaysShow"] != true {
                    continue;
                }
                let resolved = self.scene_index.field_enums.resolve(fd, item);
                if let Some(icon) = resolved_icon(item, resolved) {
                    parts.push(Part::Icon(icon))
                } else if kind == "Color" {
                    parts.push(Part::Color(theme::color(
                        item.as_str().unwrap_or("#000000"),
                    )))
                } else {
                    let mut value = if kind == "EntityRef" {
                        let iid = item["entityIid"]
                            .as_str()
                            .or_else(|| item.as_str())
                            .unwrap_or("");
                        match self.scene_index.target(iid) {
                            Some((key, _, entity)) => format!(
                                "@({} in {})",
                                self.scene_index.definitions().label(entity),
                                self.project
                                    .level_summary(key)
                                    .map(|l| crate::app::definition_names::label(l, "Level"))
                                    .unwrap_or("Level")
                            ),
                            None => "@(Lost reference!)".into(),
                        }
                    } else if let Some((_, value)) = resolved {
                        let id = item.as_str().unwrap_or_default();
                        let name = crate::app::definition_names::value_label(value, id);
                        if name != id {
                            let hint = identifier.get_or_insert_with(|| field_id.to_owned());
                            hint.push_str(if hint == field_id { " = " } else { ", " });
                            hint.push_str(id);
                        }
                        name.to_owned()
                    } else {
                        display_value(item, fd)
                    };
                    if fd["editorCutLongValues"] == true && !(kind == "Bool" && mode == "ValueOnly")
                    {
                        value = value
                            .chars()
                            .take(70)
                            .collect::<String>()
                            .split('\n')
                            .take(2)
                            .collect::<Vec<_>>()
                            .join("\n");
                    }
                    if array && index + 1 < items.len() {
                        value.push(',')
                    }
                    parts.push(Part::Text(value));
                }
            }
            if array && items.is_empty() && fd["editorAlwaysShow"] == true {
                parts.push(Part::Text("--empty--".into()))
            }
        }
        let vertical = array && matches!(kind, "String" | "Multilines" | "FilePath" | "EntityRef");
        if parts.is_empty() && error.is_none() {
            None
        } else {
            let has_text = !label.is_empty()
                || error.is_some()
                || parts
                    .iter()
                    .any(|p| matches!(p, Part::Text(s) if !s.is_empty()));
            Some(Row {
                identifier,
                label,
                parts,
                color,
                scale: number(fd, "editorDisplayScale", 1.) * self.options.ui_scale,
                has_text,
                vertical,
                wrap: array && kind == "Point",
                error: error.clone(),
                label_brighten: if mode == "NameAndValue" { 0.3 } else { 0. },
                value_brighten: if matches!(mode, "NameAndValue" | "ValueOnly") {
                    0.25
                } else {
                    0.
                },
            })
        }
    }
    fn part_size(&self, part: &Part, icon_size: f32, max_width: f32) -> Vec2 {
        match part {
            Part::Text(s) => bitmap_font::measure_flow(self.ctx, s, 1., max_width),
            Part::Icon(tile) => {
                let w = number(tile, "w", 16.);
                let h = number(tile, "h", 16.);
                vec2(w, h) * (icon_size / w.max(h).max(1.))
            }
            Part::Color(_) => Vec2::splat(icon_size),
        }
    }
    fn measure_row(&self, row: Row, max_width: f32) -> MeasuredRow {
        let icon = if row.parts.len() > 1 { 16. } else { 24. };
        let mut positions = Vec::with_capacity(row.parts.len());
        let density = self.ctx.pixels_per_point();
        let mut pen = Vec2::ZERO;
        let mut size = Vec2::ZERO;
        let mut line_height = 0f32;
        for part in &row.parts {
            let p = self.part_size(part, icon, max_width);
            if row.wrap && pen.x > 0. && pen.x + p.x > max_width {
                pen.x = 0.;
                pen.y += line_height;
                line_height = 0.;
            }
            positions.push((pen, p));
            size.x = size.x.max(pen.x + p.x);
            size.y = size.y.max(pen.y + p.y);
            line_height = line_height.max(p.y);
            if row.vertical {
                pen.y += p.y + 8. / density;
            } else {
                pen.x += p.x + 2. / density;
            }
        }
        if !row.vertical && !row.wrap {
            // Horizontal h2d.Flow vertically centers each item on its line.
            for (pos, p) in &mut positions {
                pos.y = (size.y - p.y) * 0.5;
            }
        }
        if let Some(error) = &row.error {
            let err = bitmap_font::measure_flow(self.ctx, &format!("<{error}>"), 1., f32::INFINITY);
            let height = size.y.max(err.y);
            for (pos, _) in &mut positions {
                pos.x += err.x;
                pos.y += (height - size.y) * 0.5;
            }
            size.x += err.x;
            size.y = height;
        }
        MeasuredRow {
            label_size: bitmap_font::measure_flow(self.ctx, &row.label, 1., max_width),
            row,
            value_size: size,
            positions,
        }
    }
    fn measure_rows(&self, rows: Vec<Row>, max_width: f32) -> FieldLayout {
        let mut layout = FieldLayout {
            rows: Vec::with_capacity(rows.len()),
            label_width: 0.,
            value_width: 0.,
            max_width,
        };
        for row in rows {
            let measured = self.measure_row(row, max_width);
            layout.label_width = layout.label_width.max(measured.label_size.x);
            if self.options.fields_table || !measured.row.label.is_empty() {
                layout.value_width = layout.value_width.max(measured.value_size.x);
            }
            layout.rows.push(measured);
        }
        layout
    }
    fn rows_size(&self, layout: &FieldLayout) -> Vec2 {
        let density = self.ctx.pixels_per_point();
        let rounded = |size: f32| (size * density).ceil() / density;
        let mut total = Vec2::ZERO;
        for (i, measured) in layout.rows.iter().enumerate() {
            let row = &measured.row;
            let width = if !row.label.is_empty() {
                layout.label_width + 6. / density + layout.value_width
            } else if self.options.fields_table && layout.label_width > 0. {
                layout.label_width + 2. * self.options.ui_scale / density + layout.value_width
            } else {
                measured.value_size.x
            };
            let height = measured.label_size.y.max(measured.value_size.y);
            let padding = if row.label.is_empty() {
                0.
            } else {
                2. / density
            };
            total.x = total.x.max(rounded(width * row.scale));
            total.y += rounded((height + padding) * row.scale);
            if i + 1 < layout.rows.len() && self.options.fields_table {
                total.y += (2. * self.options.ui_scale).round() / density;
            }
        }
        total
    }
    fn paint_rows(
        &mut self,
        painter: &Painter,
        layout: FieldLayout,
        anchor: Pos2,
        align_y: f32,
        base_color: Color32,
    ) -> Rect {
        let gpu_outline = !self.options.fields_table && super::outline::available();
        let opacity = painter.opacity();
        let mut unfiltered = painter.clone();
        if gpu_outline {
            unfiltered.set_opacity(1.);
        }
        let size = self.rows_size(&layout);
        let FieldLayout {
            rows,
            label_width,
            max_width,
            ..
        } = layout;
        let min = anchor - vec2(size.x * 0.5, size.y * align_y);
        let mut bounds = Rect::from_min_size(min, size);
        if !self.options.fields_table && rows.iter().any(|r| r.row.has_text) {
            let pad = vec2(5., 2.) * self.options.ui_scale;
            bounds = Rect::from_min_size(min - pad, size + pad * 2.);
            painter.rect_filled(bounds, 2., super::label_backing(base_color));
        }
        let painter = &unfiltered;
        if self.options.fields_table && !rows.is_empty() {
            let background = |percent: u16| {
                let channel = |value: u8| ((u16::from(value) * percent + 50) / 100) as u8;
                let [r, g, b, a] = base_color.to_array();
                Color32::from_rgba_premultiplied(channel(r), channel(g), channel(b), a)
            };
            let pad = vec2(4. * self.options.ui_scale, 2. * self.options.ui_scale)
                / self.ctx.pixels_per_point();
            bounds = Rect::from_min_size(
                min - pad + vec2(0., 1. / self.ctx.pixels_per_point()),
                size + pad * 2.,
            );
            painter.rect_filled(bounds, 0., background(35));
            if label_width > 0. {
                painter.rect_filled(
                    Rect::from_min_size(
                        bounds.min,
                        vec2(
                            label_width * self.options.ui_scale + pad.x * 2.,
                            size.y + pad.y * 2.,
                        ),
                    ),
                    0.,
                    background(15),
                );
            }
        }
        let mut y = min.y;
        let density = self.ctx.pixels_per_point();
        for MeasuredRow {
            row,
            label_size,
            value_size,
            positions,
        } in rows
        {
            let content_height = label_size.y.max(value_size.y);
            let h = (content_height * row.scale * density).ceil() / density;
            super::identifier_hint(
                painter,
                Rect::from_min_size(egui::pos2(min.x, y), vec2(size.x, h)),
                row.identifier.as_deref(),
            );
            // Flow centers its children in local font pixels before the
            // parent rounds the scaled row's occupied height.
            let center_y = |height: f32| {
                y + ((content_height - height) * 0.5 * density).trunc() * row.scale / density
            };
            if !row.label.is_empty() {
                let first = super::blur::begin(painter);
                let label_origin = egui::pos2(
                    min.x + (label_width - label_size.x) * row.scale,
                    center_y(label_size.y),
                );
                bitmap_font::paint_field(
                    self.ctx,
                    painter,
                    self.assets,
                    label_origin
                        - vec2(
                            0.,
                            (2. * self.options.ui_scale).round() / self.ctx.pixels_per_point()
                                * row.scale,
                        ),
                    &row.label,
                    full_brightness(row.color.lerp_to_gamma(Color32::WHITE, row.label_brighten)),
                    row.scale,
                    max_width * row.scale,
                    (!self.options.fields_table && !gpu_outline).then_some(row.color),
                );
                if gpu_outline {
                    super::outline::finish(
                        painter,
                        first,
                        darken(row.color, 0.66),
                        opacity,
                        label_origin,
                        row.scale,
                    );
                }
            }
            let first = super::blur::begin(painter);
            let value_origin = egui::pos2(
                if row.label.is_empty() && !self.options.fields_table {
                    anchor.x - value_size.x * row.scale * 0.5
                } else {
                    min.x
                        + (label_width
                            + if label_width > 0. {
                                if row.label.is_empty() {
                                    2. * self.options.ui_scale / self.ctx.pixels_per_point()
                                } else {
                                    6. / self.ctx.pixels_per_point()
                                }
                            } else {
                                0.
                            })
                            * row.scale
                },
                center_y(value_size.y),
            );
            if let Some(error) = &row.error {
                let text = format!("<{error}>");
                let size = bitmap_font::measure_flow(self.ctx, &text, row.scale, f32::INFINITY);
                bitmap_font::paint_field(
                    self.ctx,
                    painter,
                    self.assets,
                    value_origin
                        + vec2(
                            0.,
                            (value_size.y * row.scale - size.y) * 0.5
                                - (2. * self.options.ui_scale).round()
                                    / self.ctx.pixels_per_point()
                                    * row.scale,
                        ),
                    &text,
                    Color32::from_rgb(255, 68, 0),
                    row.scale,
                    f32::INFINITY,
                    (!self.options.fields_table && !gpu_outline).then_some(row.color),
                );
            }
            for (part, (offset, part_size)) in row.parts.iter().zip(positions) {
                let p = value_origin + offset * row.scale;
                let size = part_size * row.scale;
                match part {
                    Part::Text(value) => {
                        bitmap_font::paint_field(
                            self.ctx,
                            painter,
                            self.assets,
                            p - vec2(
                                0.,
                                (2. * self.options.ui_scale).round() / self.ctx.pixels_per_point()
                                    * row.scale,
                            ),
                            value,
                            full_brightness(
                                row.color.lerp_to_gamma(Color32::WHITE, row.value_brighten),
                            ),
                            row.scale,
                            max_width * row.scale,
                            (!self.options.fields_table && !gpu_outline).then_some(row.color),
                        );
                    }
                    Part::Color(color) => {
                        painter.circle(
                            p + size * 0.5,
                            size.x * 0.5,
                            *color,
                            Stroke::new(1.0_f32, Color32::BLACK.gamma_multiply(0.8)),
                        );
                    }
                    Part::Icon(tile) => {
                        if let Some(atlas) = tile["tilesetUid"]
                            .as_i64()
                            .and_then(|id| self.project.tileset(id))
                            && let Some(texture) = self.texture(atlas)
                        {
                            let source = Rect::from_min_size(
                                [number(tile, "x", 0.), number(tile, "y", 0.)].into(),
                                vec2(number(tile, "w", 16.), number(tile, "h", 16.)),
                            );
                            painter.image(
                                texture.id(),
                                Rect::from_min_size(p, size),
                                Rect::from_min_max(
                                    (source.min.to_vec2() / texture.size_vec2()).to_pos2(),
                                    (source.max.to_vec2() / texture.size_vec2()).to_pos2(),
                                ),
                                Color32::WHITE,
                            );
                        }
                    }
                }
            }
            if gpu_outline {
                super::outline::finish(
                    painter,
                    first,
                    darken(row.color, 0.66),
                    opacity,
                    value_origin,
                    row.scale,
                );
            }
            y +=
                h + if row.label.is_empty() {
                    0.
                } else {
                    2. * row.scale / self.ctx.pixels_per_point()
                } + if self.options.fields_table {
                    (2. * self.options.ui_scale).round() / self.ctx.pixels_per_point()
                } else {
                    0.
                };
        }
        bounds
    }

    fn region_tile(def: &Value) -> Option<&Value> {
        let tile = &def["uiTileRect"];
        if number(tile, "w", 0.) <= 0. || number(tile, "h", 0.) <= 0. {
            return None;
        }
        // Shapes and nine-slice frames represent areas. Ordinary sprites
        // already show their artwork and shouldn't repeat it above the tile.
        match text(def, "renderMode", "Rectangle") {
            "Rectangle" | "Ellipse" => Some(tile),
            "Tile" if def["tileRenderMode"] == "NineSlice" => Some(tile),
            _ => None,
        }
    }

    fn paint_region_icon(
        &mut self,
        painter: &Painter,
        tile: &Value,
        bounds: Rect,
        scale: f32,
    ) -> Option<Rect> {
        use egui::emath::GuiRounding;

        let (texture, uv, source) =
            super::preview_tile_texture(self.ctx, self.project, tile, self.assets)?;
        // Keep the caption and its backing centered on the area.
        let size = source * (super::LABEL_SIZE * scale / source.max_elem());
        let center = bounds.left_center() - vec2(4. * scale + size.x * 0.5, 0.);
        let dst = Rect::from_center_size(center, size).round_to_pixels(self.ctx.pixels_per_point());
        painter.image(texture.id(), dst, uv, Color32::WHITE);
        Some(dst)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn entity_fields(
        &mut self,
        painter: &Painter,
        titles: &mut RegionTitles,
        entity: &Value,
        def: &Value,
        layer_def: &Value,
        transform: Transform,
        color: Color32,
        key: LevelKey,
        alpha: f32,
        active: bool,
    ) {
        let bounds = entity_bounds(entity, def);
        let rect = self.screen(transform.rect(bounds));
        let mut text_painter = painter.clone();
        text_painter.multiply_opacity(alpha);
        let tile = Self::region_tile(def);
        let mut record_title =
            |label: Rect, icon: Option<Rect>, start: usize, identifier: Option<&str>| {
                if text_painter.opacity() <= 0. {
                    return;
                }
                if let Some(icon) = icon {
                    titles.0.push(RegionTitle {
                        label,
                        bounds: label.union(icon),
                        shapes: start..super::blur::begin(&text_painter),
                        identifier: identifier.map(str::to_owned),
                        active,
                    });
                } else {
                    super::identifier_hint(&text_painter, label, identifier);
                }
            };
        let mut name_height = 0.;
        if def["showName"] == true && rect.expand(60.).intersects(self.canvas) {
            let name = crate::app::definition_names::display_name(entity)
                .unwrap_or_else(|| {
                    crate::app::definition_names::label(def, text(entity, "__identifier", "Entity"))
                })
                .chars()
                .take(16)
                .collect::<String>();
            let start = tile.map_or(0, |_| super::blur::begin(&text_painter));
            let gap = if tile.is_some() { 5. } else { 2. };
            let bounds = super::caption(
                &text_painter,
                &name,
                self.smart_color_bright(entity, def, true),
                self.options.ui_scale,
                rect.center_top() - vec2(0., gap * self.options.ui_scale),
                1.,
                false,
            );
            let icon = tile.and_then(|tile| {
                self.paint_region_icon(&text_painter, tile, bounds, self.options.ui_scale)
            });
            name_height = bounds.height();
            record_title(
                bounds,
                icon,
                start,
                def["identifier"].as_str().filter(|id| *id != name),
            );
        }
        let labels_visible = rect
            .expand(300. * self.options.ui_scale)
            .intersects(self.canvas);
        let fields = self.prepare_fields(entity, values(&def["fieldDefs"]), labels_visible);
        let invalid: HashSet<_> = fields
            .iter()
            .filter(|field| field.error.is_some())
            .map(|field| field.position)
            .collect();
        let group_color = |pos: &str| {
            if invalid.contains(pos) {
                Color32::RED
            } else {
                color
            }
        };
        if labels_visible {
            for pos in ["Above", "Center", "Beneath"] {
                let color = group_color(pos);
                let mut rows = fields
                    .iter()
                    .filter(|field| field.position == pos)
                    .filter_map(|field| self.row(field, color))
                    .collect::<Vec<_>>();
                if rows.is_empty() {
                    continue;
                }
                let gap = vec2(0., 5. * self.options.ui_scale);
                let (anchor, align) = match pos {
                    "Above" => (rect.center_top() - vec2(0., name_height) - gap, 1.),
                    "Center" => (rect.center(), 0.5),
                    _ => (rect.center_bottom() + gap, 0.),
                };
                // When the name is hidden, a single value above the area
                // can serve as its title. Leave secondary fields alone.
                let mut title_icon = None;
                if let [row] = rows.as_slice()
                    && row.label.is_empty()
                    && row.error.is_none()
                    && let [Part::Text(value)] = row.parts.as_slice()
                    && !value.is_empty()
                {
                    if pos == "Above" && def["showName"] != true {
                        title_icon = tile.map(|tile| (tile, row.scale));
                    }
                    if !self.options.fields_table
                        && !value.contains('\n')
                        && value.chars().count() <= 24
                    {
                        let start = title_icon.map_or(0, |_| super::blur::begin(&text_painter));
                        let bounds = super::caption(
                            &text_painter,
                            value,
                            full_brightness(row.color),
                            row.scale,
                            anchor,
                            align,
                            false,
                        );
                        let icon = title_icon.and_then(|(tile, scale)| {
                            self.paint_region_icon(&text_painter, tile, bounds, scale)
                        });
                        record_title(bounds, icon, start, row.identifier.as_deref());
                        continue;
                    }
                }
                for row in &mut rows {
                    if row.has_text {
                        row.scale = super::label_scale(self.ctx, row.scale);
                    }
                }
                let title = title_icon.map(|scale| {
                    (
                        scale,
                        rows[0].identifier.take(),
                        super::blur::begin(&text_painter),
                    )
                });
                let bounds = self.paint_rows(
                    &text_painter,
                    self.measure_rows(rows, text_width(self.ctx, false)),
                    anchor,
                    align,
                    color,
                );
                if let Some(((tile, scale), identifier, start)) = title {
                    let icon = self.paint_region_icon(&text_painter, tile, bounds, scale);
                    record_title(bounds, icon, start, identifier.as_deref());
                }
            }
        }
        if let Some(iid) = entity["iid"].as_str()
            && let Some(refs) = self.scene_index.incoming(iid)
        {
            for &(source_key, source_layer, source, fd) in refs {
                if source_key == key {
                    continue;
                }
                let source_level = self.project.level_summary(source_key).unwrap();
                let target_level = self.project.level_summary(key).unwrap();
                let Some(source_transform) =
                    self.linked_layer_transform(source_level, source_layer, target_level)
                else {
                    continue;
                };
                let source_def = self.scene_index.definition(source).unwrap_or(&Value::Null);
                let center = fd["editorDisplayMode"] == "RefLinkBetweenCenters";
                let source_point = if center {
                    entity_bounds(source, source_def).center().into()
                } else {
                    pair(&source["px"], [0.; 2])
                };
                let target_point = if center {
                    bounds.center().into()
                } else {
                    pair(&entity["px"], [0.; 2])
                };
                let start = self.point(source_transform.point(source_point));
                let end = self.point(transform.point(target_point));
                let cut = source_key.world != key.world
                    || source_level["worldDepth"] != target_level["worldDepth"];
                render_link(
                    painter,
                    start,
                    end,
                    self.smart_color(source, source_def),
                    text(fd, "editorLinkStyle", "CurvedArrow"),
                    self.view.zoom,
                    if cut {
                        LinkEnding::CutTarget
                    } else {
                        LinkEnding::Full
                    },
                );
            }
        }
        let graphic_alpha = alpha
            * if active {
                1.
            } else {
                number(layer_def, "inactiveOpacity", 1.)
            };
        for field in &fields {
            if field.displayed && draws_geometry(field.def) {
                self.field_graphics(
                    painter,
                    entity,
                    def,
                    layer_def,
                    field,
                    transform,
                    group_color(field.position).gamma_multiply(graphic_alpha),
                    key,
                );
            }
        }
    }
    pub(super) fn level_color(&self, level: &Value) -> Color32 {
        level_smart_color(self.project, level)
    }
    pub(super) fn level_fields(
        &mut self,
        painter: &Painter,
        level: &Value,
        origin: [f32; 2],
        title_height: f32,
    ) {
        let bounds = self.screen([
            origin[0],
            origin[1],
            origin[0] + number(level, "pxWid", 256.),
            origin[1] + number(level, "pxHei", 256.),
        ]);
        let defs = values(&self.project.json["defs"]["levelFields"]);
        let fields = self.prepare_fields(level, defs, true);
        let color = if fields.iter().any(|field| field.error.is_some()) {
            Color32::RED
        } else {
            let [r, g, b] = self.project.level_smart_color(level, true);
            Color32::from_rgb(r, g, b)
        };
        let rows = fields
            .iter()
            .filter_map(|field| self.row(field, color))
            .collect::<Vec<_>>();
        let mut fields = self.measure_rows(rows, text_width(self.ctx, true));
        let size = self.rows_size(&fields);
        if size.x <= 0. || size.y <= 0. {
            return;
        }
        let layout = self
            .options
            .selected
            .world
            .and_then(|i| self.project.json["worlds"].get(i))
            .unwrap_or(&self.project.json);
        let layout = text(layout, "worldLayout", "Free");
        let fit = if self.options.world && layout == "LinearHorizontal" {
            bounds.width() / size.x
        } else if self.options.world && layout == "LinearVertical" {
            bounds.height() / size.y
        } else {
            (bounds.width() / size.x).min(bounds.height() / size.y)
        }
        .min(1.);
        for measured in &mut fields.rows {
            measured.row.scale *= fit;
        }
        let mut painter = painter.clone();
        if self.options.world {
            let backing_zoom = self.view.zoom * self.ctx.pixels_per_point();
            painter.multiply_opacity(((backing_zoom - 0.1) / 0.1).clamp(0., 1.));
        }
        let (anchor, align) = if self.options.world {
            let [x, y] = origin;
            let width = number(level, "pxWid", 256.);
            let height = number(level, "pxHei", 256.);
            let display_size = size * fit;
            let level_size = display_size / self.view.zoom;
            let left = (x + width * 0.5).round() - level_size.x * 0.5;
            let position = match layout {
                "LinearHorizontal" => [left, y + height + 32.],
                // WorldRender adds worldX twice in this layout.
                "LinearVertical" => [
                    2. * x + width + 32.,
                    (y + height * 0.5).round() - level_size.y * 0.5,
                ],
                _ => [left, y + height - level_size.y],
            };
            (
                self.level_annotation_point(position.map(f32::trunc))
                    + vec2(display_size.x * 0.5, 0.),
                0.,
            )
        } else {
            let size = size * fit;
            let zoom = self.view.zoom;
            let center = (number(level, "worldX", 0.) + number(level, "pxWid", 256.) * 0.5).round();
            let left = (center - size.x * 0.5 / zoom).trunc();
            let top = (number(level, "worldY", 0.) - self.level_title_gap() - size.y / zoom)
                .trunc()
                - title_height / zoom
                - 3. * self.options.ui_scale;
            (
                self.level_annotation_point([left, top]) + vec2(size.x * 0.5, 0.),
                0.,
            )
        };
        self.paint_rows(&painter, fields, anchor, align, color);
    }

    // The other endpoint bypasses the canvas layer loop. Apply its own
    // visibility and transform for both incoming and outgoing links.
    fn linked_layer_transform(
        &self,
        level: &Value,
        layer: &Value,
        current_level: &Value,
    ) -> Option<Transform> {
        let uid = layer["layerDefUid"].as_i64().unwrap_or(-1);
        if self.options.hidden.contains(&uid) || layer["visible"].as_bool() == Some(false) {
            return None;
        }
        let mut origin = [number(level, "worldX", 0.), number(level, "worldY", 0.)];
        if !self.options.world {
            origin[0] -= number(current_level, "worldX", 0.);
            origin[1] -= number(current_level, "worldY", 0.);
        }
        let def = self.project.layer_def(uid).unwrap_or(&Value::Null);
        Some(self.layer_transform(level, layer, def, origin).offset([
            number(layer, "__pxTotalOffsetX", 0.),
            number(layer, "__pxTotalOffsetY", 0.),
        ]))
    }

    #[allow(clippy::too_many_arguments)]
    fn field_graphics(
        &self,
        painter: &Painter,
        entity: &Value,
        def: &Value,
        layer_def: &Value,
        field: &PreparedField<'_>,
        transform: Transform,
        base: Color32,
        key: LevelKey,
    ) {
        let fd = field.def;
        let mode = text(fd, "editorDisplayMode", "Hidden");
        let color = fd["editorDisplayColor"]
            .as_str()
            .map(theme::color)
            .unwrap_or(base);
        let value = &field.value;
        let items = field_items(fd, value);
        let grid = number(layer_def, "gridSize", 16.).max(1.);
        let pivot = pair(&entity["px"], [0.; 2]);
        if mode == "RadiusPx" || mode == "RadiusGrid" {
            let radius =
                value.as_f64().unwrap_or(0.) as f32 * if mode == "RadiusGrid" { grid } else { 1. };
            if radius > 0. {
                painter.circle_stroke(
                    self.point(transform.point(pivot)),
                    radius * transform.scale * self.view.zoom,
                    Stroke::new(2.0_f32, color.gamma_multiply(0.33)),
                );
            }
            return;
        }
        if mode.starts_with("RefLinkBetween") {
            let start = if mode == "RefLinkBetweenCenters" {
                entity_bounds(entity, def).center().into()
            } else {
                pivot
            };
            let start = self.point(transform.point(start));
            for reference in items {
                let Some(iid) = reference["entityIid"]
                    .as_str()
                    .or_else(|| reference.as_str())
                else {
                    continue;
                };
                let Some((target_key, target_layer, target)) = self.scene_index.target(iid) else {
                    continue;
                };
                let from = self.project.level_summary(key).unwrap();
                let to = self.project.level_summary(target_key).unwrap();
                let Some(target_transform) = self.linked_layer_transform(to, target_layer, from)
                else {
                    continue;
                };
                let local = if mode == "RefLinkBetweenCenters" {
                    let target_def = self.scene_index.definition(target).unwrap_or(&Value::Null);
                    entity_bounds(target, target_def).center().into()
                } else {
                    pair(&target["px"], [0.; 2])
                };
                let end = self.point(target_transform.point(local));
                let cut = key.world != target_key.world || from["worldDepth"] != to["worldDepth"];
                render_link(
                    painter,
                    start,
                    end,
                    color,
                    text(fd, "editorLinkStyle", "CurvedArrow"),
                    self.view.zoom,
                    if cut {
                        LinkEnding::CutOrigin
                    } else {
                        LinkEnding::Full
                    },
                );
            }
            return;
        }
        if !matches!(mode, "Points" | "PointStar" | "PointPath" | "PointPathLoop") {
            return;
        }
        let origin = super::entities::point_origin(entity, def, grid);
        let start = self.point(transform.point(origin));
        let mut previous = start;
        for point in items {
            if point.is_null() {
                continue;
            }
            let target = self.point(transform.point([
                (number(point, "cx", 0.) + 0.5) * grid,
                (number(point, "cy", 0.) + 0.5) * grid,
            ]));
            if mode != "Points" {
                render_link(
                    painter,
                    previous,
                    target,
                    color,
                    text(fd, "editorLinkStyle", "CurvedArrow"),
                    self.view.zoom,
                    LinkEnding::None,
                );
            }
            let r = 4. * transform.scale * self.view.zoom;
            painter.add(egui::Shape::convex_polygon(
                vec![
                    target + vec2(0., -r),
                    target + vec2(r, 0.),
                    target + vec2(0., r),
                    target + vec2(-r, 0.),
                ],
                darken(color, 0.6),
                Stroke::new(1.0_f32, color.gamma_multiply(0.66)),
            ));
            if mode == "PointPath" || mode == "PointPathLoop" {
                previous = target;
            }
        }
        if mode == "PointPathLoop" && items.len() > 1 {
            render_link(
                painter,
                previous,
                start,
                color,
                text(fd, "editorLinkStyle", "CurvedArrow"),
                self.view.zoom,
                LinkEnding::None,
            );
        }
    }
}
/// Source temporary links use the same geometry and Full endpoints as stored links.
pub(crate) fn draw_entity_ref_link(
    painter: &Painter,
    start: Pos2,
    end: Pos2,
    color: Color32,
    style: &str,
    zoom: f32,
) {
    render_link(painter, start, end, color, style, zoom, LinkEnding::Full);
}

#[derive(Clone, Copy, PartialEq)]
enum LinkEnding {
    None,
    Full,
    CutOrigin,
    CutTarget,
}
fn render_link(
    painter: &Painter,
    mut start: Pos2,
    mut end: Pos2,
    color: Color32,
    style: &str,
    zoom: f32,
    ending: LinkEnding,
) {
    let len = start.distance(end);
    if len < 0.001 {
        return;
    }
    let dir = (end - start) / len;
    let normal = vec2(-dir.y, dir.x);
    if ending == LinkEnding::CutOrigin {
        end = start + dir * len.min(60. * zoom);
        painter.line_segment(
            [end - normal * 4. * zoom, end + normal * 4. * zoom],
            Stroke::new(1.0_f32, color.gamma_multiply(0.5)),
        );
    } else if ending == LinkEnding::CutTarget {
        start = end - dir * len.min(60. * zoom);
        painter.line_segment(
            [start - normal * 4. * zoom, start + normal * 4. * zoom],
            Stroke::new(1.0_f32, color),
        );
    } else if ending == LinkEnding::Full
        && matches!(style, "ZigZag" | "DashedLine" | "ArrowsLine")
        && len >= 12. * zoom
    {
        start += dir * 3. * zoom;
        end -= dir * 4. * zoom;
    } else if ending == LinkEnding::Full && len >= 20. * zoom {
        end -= dir * 4. * zoom;
    }
    let len = start.distance(end);
    let count = (len / (4. * zoom.max(0.01))).clamp(8., 30.);
    let dash = len / count;
    let mut previous = start;
    let mut last_dir = dir;
    if style == "ArrowsLine" {
        let count = len / 16.;
        for n in 0..count.ceil() as usize {
            let r = n as f32 / (count - 1.);
            let p = start + dir * n as f32 * 16.;
            let size = 9.;
            let left = (-dir + normal) * size * std::f32::consts::FRAC_1_SQRT_2;
            let right = (-dir - normal) * size * std::f32::consts::FRAC_1_SQRT_2;
            let stroke = Stroke::new(
                (4. - 2. * r).max(0.),
                color.gamma_multiply((1. - 0.5 * r).max(0.)),
            );
            painter.line_segment([p + left, p], stroke);
            painter.line_segment([p, p + right], stroke);
        }
        return;
    }
    for n in 0..count.ceil() as usize {
        let r = n as f32 / (count - 1.).max(1.);
        let mut next = start + dir * (n as f32 * dash);
        match style {
            "ZigZag" => {
                next += normal
                    * if n % 2 == 0 { 1. } else { -1. }
                    * 2.1
                    * zoom
                    * (1. - r)
                    * (r / 0.05).min(1.);
                painter.line_segment(
                    [previous, next],
                    Stroke::new(2. - r, color.gamma_multiply(1. - 0.7 * r)),
                );
            }
            "DashedLine" => {
                painter.line_segment(
                    [previous, previous + dir * dash * 0.6],
                    Stroke::new(4. - 2. * r, color.gamma_multiply(1. - 0.6 * r)),
                );
            }
            _ => {
                if style == "CurvedArrow" {
                    next += normal
                        * (len / zoom.max(0.01) / 200.).clamp(2., 15.)
                        * zoom
                        * (r * std::f32::consts::PI).sin();
                }
                painter.line_segment(
                    [previous, next],
                    Stroke::new(1. + r * 3., color.gamma_multiply(0.4 + 0.6 * r)),
                );
            }
        }
        if next.distance(previous) > 0.001 {
            last_dir = (next - previous).normalized();
        }
        previous = next;
    }
    if style == "ZigZag" {
        painter.line_segment(
            [previous, end],
            Stroke::new(1.0_f32, color.gamma_multiply(0.3)),
        );
    }
    if style == "CurvedArrow" || style == "StraightArrow" {
        let side = vec2(-last_dir.y, last_dir.x);
        let size = if len <= 32. * zoom { 10. } else { 12. };
        let ca = (std::f32::consts::PI * 0.8).cos();
        let sa = (std::f32::consts::PI * 0.8).sin();
        painter.add(egui::Shape::convex_polygon(
            vec![
                previous + (last_dir * ca + side * sa) * size,
                previous + last_dir * 2.,
                previous + (last_dir * ca - side * sa) * size,
            ],
            color,
            Stroke::NONE,
        ));
    }
}

pub(crate) fn level_smart_color(project: &Project, level: &Value) -> Color32 {
    let [r, g, b] = project.level_smart_color(level, false);
    Color32::from_rgb(r, g, b)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn source_flow_measures_last_line_baseline_not_font_line_height() {
        let ctx = egui::Context::default();
        ctx.set_pixels_per_point(2.);
        let _ = ctx.run(egui::RawInput::default(), |_| {});
        assert_eq!(
            bitmap_font::measure_flow(&ctx, "10 HP", 1., f32::INFINITY),
            vec2(23.5, 10.5)
        );
        assert_eq!(
            bitmap_font::measure_flow(&ctx, "10 HP\n10 HP", 1., f32::INFINITY),
            vec2(23.5, 23.5)
        );
    }
    #[test]
    fn source_local_enum_lookup_cleans_legacy_identifiers_but_external_is_literal() {
        let mut project = Project::new();
        project.json["identifierStyle"] = json!("Capitalize");
        project.json["defs"]["enums"] = json!([{"uid":5,"identifier":"ItemType","externalRelPath":null,"iconTilesetUid":99,"values":[{"id":"Sword","tileRect":{"x":16,"y":432,"w":16,"h":16}},{"id":"Heavy_sword","tileRect":{"x":80,"y":432,"w":16,"h":16}}]}]);
        let fd = json!({"__type":"Array<LocalEnum.ItemType>","type":"F_Enum(5)"});
        assert_eq!(
            enum_value(&project, &fd, &json!("Heavy sword")).unwrap()["id"],
            "Heavy_sword"
        );
        assert_eq!(
            value_icon(&project, &fd, &json!("Heavy sword")).unwrap()["x"],
            80
        );
        project.json["defs"]["enums"][0]["externalRelPath"] = json!("external.cdb");
        assert!(enum_value(&project, &fd, &json!("Heavy sword")).is_none());
    }
    #[test]
    fn enum_icons_and_colors_use_uid_before_the_cached_type_name() {
        let mut project = Project::new();
        project.json["defs"]["enums"] = json!([
            {"uid":1,"identifier":"Old","iconTilesetUid":11,
             "values":[{"id":"Fire","color":1,"tileRect":{"x":0}}]},
            {"uid":2,"identifier":"Renamed","iconTilesetUid":22,
             "values":[{"id":"Fire","color":2,"tileRect":{"x":16}}]}
        ]);
        let mut field = json!({"__type":"Array<LocalEnum.Old>","type":"F_Enum(2)"});
        let value = json!("Fire");
        assert_eq!(enum_value(&project, &field, &value).unwrap()["color"], 2);
        assert_eq!(
            value_icon(&project, &field, &value).unwrap(),
            json!({"x":16,"tilesetUid":22})
        );
        field["type"] = json!("F_Enum(3)");
        assert!(value_icon(&project, &field, &value).is_none());
        field["type"] = Value::Null;
        assert_eq!(enum_value(&project, &field, &value).unwrap()["color"], 1);
    }
    #[test]
    fn source_field_width_is_in_bitmap_pixels_at_retina_dpi() {
        let ctx = egui::Context::default();
        ctx.set_pixels_per_point(2.);
        let _ = ctx.run(egui::RawInput::default(), |_| {});
        assert_eq!(text_width(&ctx, false), 125.);
        assert_eq!(text_width(&ctx, true), 400.);
        let text = "\"A door to the right was opened by some hidden mechanism.\"";
        let size = bitmap_font::measure(&ctx, text, 1., text_width(&ctx, false));
        let line = bitmap_font::measure(&ctx, "A", 1., f32::INFINITY).y;
        assert_eq!(size.y, line * 3.);
    }
    fn with_field_scene(project: &Project, check: impl FnOnce(&Scene<'_, '_>)) {
        let ctx = egui::Context::default();
        let view = crate::viewport::Viewport::default();
        let hidden = std::collections::HashSet::new();
        let options = super::super::render_tests::options(
            &hidden,
            LevelKey {
                world: None,
                level: 0,
            },
        );
        let mut assets = crate::assets::Assets::default();
        let scene = Scene {
            ctx: &ctx,
            project,
            view: &view,
            canvas: Rect::EVERYTHING,
            projection_origin: Rect::EVERYTHING.min.into(),
            options: &options,
            assets: &mut assets,
            scene_index: &super::super::SceneIndex::new(project),
            file_states: Default::default(),
            next_tile_change_ms: None,
        };
        check(&scene);
    }

    #[test]
    fn validation_labels_match_installed_original_js_vectors() {
        let oracle: Value =
            serde_json::from_str(include_str!("../docs/status/renderer-oracle.json")).unwrap();
        let mut project = Project::new();
        project.json["defs"]["entities"] =
            json!([{"uid":1,"identifier":"Owner"},{"uid":2,"identifier":"Target","tags":[]}]);
        project.json["levels"] =
            json!([{"layerInstances":[{"entityInstances":[{"iid":"exists","defUid":2}]}]}]);
        with_field_scene(&project, |scene| {
            for case in values(&oracle["fields"]) {
                let owner =
                    json!({"defUid":1,"fieldInstances":[{"defUid":3,"__value":case["value"]}]});
                let fd = json!({"uid":3,"__type":case["kind"],"isArray":case["isArray"],"canBeNull":case["canBeNull"].as_bool().unwrap_or(true),"arrayMinLength":case["arrayMinLength"],"arrayMaxLength":case["arrayMaxLength"],"allowedRefs":case["allowedRefs"].as_str().unwrap_or("Any"),"allowedRefsEntityUid":1,"allowedRefTags":["allowed"]});
                assert_eq!(
                    scene
                        .field_error(&owner, &fd, &field_value(&owner, &fd))
                        .as_deref(),
                    case["expected"].as_str(),
                    "{case}"
                );
            }
        });
    }
    #[test]
    fn enum_field_names_do_not_select_builtin_rendering() {
        let project = Project::new();
        with_field_scene(&project, |scene| {
            let owner = json!({"fieldInstances":[{"defUid":1,"__value":["Ocean"]}]});
            for kind in [
                "LocalEnum.MapColor",
                "ExternEnum.EntityRefKind",
                "LocalEnum.StringPoint",
            ] {
                let fd = json!({"uid":1,"__type":format!("Array<{kind}>"),"isArray":true,
                    "editorDisplayMode":"ValueOnly"});
                let row = scene
                    .row(
                        &scene.prepare_fields(&owner, std::slice::from_ref(&fd), true)[0],
                        Color32::WHITE,
                    )
                    .unwrap();
                assert!(
                    matches!(&row.parts[..], [Part::Text(s)] if s == "Ocean"),
                    "{kind}"
                );
                assert!(!row.vertical && !row.wrap, "{kind}");
            }
            assert!(!scene.scene_index.has_records());
        });
    }

    #[test]
    #[ignore = "manual world and palette enum appearance benchmark"]
    fn benchmark_enum_appearance() {
        use std::time::{Duration, Instant};
        let mut project = Project::new();
        let variants: Vec<_> = (0..512).map(|i| json!({
            "id":format!("Variant{i}"), "color":0x123456, "tileRect":{"x":i,"y":0,"w":16,"h":16}
        })).collect();
        project.json["defs"]["enums"] =
            json!([{"identifier":"Style","uid":5, "iconTilesetUid":9, "values":variants}]);
        let def = json!({"fieldDefs":[{"uid":1,"__type":"LocalEnum.Style", "type":"F_Enum(5)",
            "useForSmartColor":true, "editorDisplayMode":"EntityTile"}]});
        let owners: Vec<_> = (0..1024)
            .map(|i| {
                json!({"fieldInstances":[
            {"defUid":1,"__value":format!("Variant{}", i % 512)}]})
            })
            .collect();
        let mut times = [Duration::ZERO; 5];
        for time in &mut times {
            with_field_scene(&project, |scene| {
                let start = Instant::now();
                for (i, owner) in owners.iter().enumerate() {
                    assert_eq!(
                        scene.smart_color(owner, &def),
                        Color32::from_rgb(0x12, 0x34, 0x56)
                    );
                    let tile = scene.smart_tile(owner, &def).unwrap();
                    assert_eq!(tile["x"], i % 512);
                    assert_eq!(tile["tilesetUid"], 9);
                }
                *time = start.elapsed();
            });
        }
        times.sort_unstable();
        eprintln!("Enum appearance 1024 entities: median {:?}", times[2]);
    }

    #[test]
    fn enum_smart_colors_match_export_for_numeric_and_hex_values() {
        let mut project = Project::new();
        project.json["defs"]["enums"] = json!([{"identifier":"MapColor","uid":5,
            "values":[{"id":"Ocean","color":0x1234AB},{"id":"Sand","color":"#F4A012"}]}]);
        for (kind, value, expected) in [
            ("LocalEnum.MapColor", json!("Ocean"), "#1234AB"),
            ("Array<LocalEnum.MapColor>", json!(["Sand"]), "#F4A012"),
            ("Array<Color>", json!(["#567812"]), "#567812"),
        ] {
            let def = json!({"fieldDefs":[{"uid":1,"__type":kind,
                "isArray":value.is_array(),"useForSmartColor":true}]});
            let owner = json!({"fieldInstances":[{"defUid":1,"__value":value}]});
            with_field_scene(&project, |scene| {
                assert_eq!(
                    scene.smart_color(&owner, &def),
                    theme::color(expected),
                    "{kind}"
                );
            });
            assert_eq!(
                super::super::entities::entity_smart_color(&project, &owner, &def, false),
                theme::color(expected),
                "{kind}"
            );
        }
    }

    #[test]
    fn invalid_hidden_fields_remain_visible_and_array_errors_take_priority() {
        let project = Project::new();
        with_field_scene(&project, |scene| {
            let owner = json!({"fieldInstances":[{"defUid":1,"__value":null}]});
            let mut fd = json!({"uid":1,"identifier":"Target","__type":"EntityRef","editorDisplayMode":"Hidden","canBeNull":false});
            let row = scene
                .row(
                    &scene.prepare_fields(&owner, std::slice::from_ref(&fd), true)[0],
                    Color32::RED,
                )
                .unwrap();
            assert_eq!(row.error.as_deref(), Some("Value required"));
            assert_eq!(row.label, "Target");
            fd["__type"] = json!("Int");
            assert!(
                scene
                    .field_error(&owner, &fd, &field_value(&owner, &fd))
                    .is_none()
            );
            fd["__type"] = json!("Array<EntityRef>");
            fd["isArray"] = json!(true);
            fd["arrayMinLength"] = json!(2);
            let owner =
                json!({"fieldInstances":[{"defUid":1,"__value":[{"entityIid":"missing"}]}]});
            assert_eq!(
                scene
                    .field_error(&owner, &fd, &field_value(&owner, &fd))
                    .as_deref(),
                Some("Array too short")
            );
            fd["arrayMinLength"] = json!(0);
            assert_eq!(
                scene
                    .field_error(&owner, &fd, &field_value(&owner, &fd))
                    .as_deref(),
                Some("Lost reference!")
            );
        });
    }
    #[test]
    fn offscreen_geometry_preserves_group_errors_without_resolving_unrelated_fields() {
        let project = Project::new();
        with_field_scene(&project, |scene| {
            let owner = json!({"fieldInstances":[
                {"defUid":1,"__value":20},
                {"defUid":2,"__value":null},
                {"defUid":3,"__value":"unrelated.png"},
                {"defUid":4,"__value":{"entityIid":"missing"}}
            ]});
            let defs = json!([
                {"uid":1,"__type":"Int","editorDisplayMode":"RadiusPx","editorAlwaysShow":true},
                {"uid":2,"__type":"EntityRef","editorDisplayMode":"Hidden","canBeNull":false},
                {"uid":3,"__type":"FilePath","editorDisplayMode":"ValueOnly","editorDisplayPos":"Center"},
                {"uid":4,"__type":"EntityRef","editorDisplayMode":"RefLinkBetweenCenters","editorDisplayPos":"Beneath"}
            ]);
            let fields = scene.prepare_fields(&owner, values(&defs), false);
            assert_eq!(fields.len(), 2);
            assert!(fields[0].displayed);
            assert_eq!(fields[1].error.as_deref(), Some("Value required"));
            assert!(scene.file_states.borrow().is_empty());
            assert!(!scene.scene_index.has_records());
            let fields = scene.prepare_fields(&owner, values(&defs), true);
            assert_eq!(fields.len(), 4);
            assert_eq!(fields[3].error.as_deref(), Some("Lost reference!"));
            assert_eq!(scene.file_states.borrow().len(), 1);
        });
    }

    #[test]
    fn indexed_fields_keep_first_instance_and_definition_order() {
        let project = Project::new();
        with_field_scene(&project, |scene| {
            let defs: Vec<_> = (0..12).map(|n| json!({"uid":n,"__type":"Int"})).collect();
            let mut instances: Vec<_> = (0..12)
                .rev()
                .map(|n| json!({"defUid":n,"__value":n}))
                .collect();
            instances.push(json!({"defUid":0,"__value":99}));
            let owner = json!({"fieldInstances":instances});
            let fields = scene.prepare_fields(&owner, &defs, true);
            assert_eq!(fields.len(), defs.len());
            for (field, def) in fields.iter().zip(&defs) {
                assert_eq!(field.value.as_ref(), &def["uid"]);
            }
        });
    }

    #[test]
    fn arrows_line_clamps_source_out_of_range_alpha_on_short_links() {
        let ctx = egui::Context::default();
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            let painter = ctx.layer_painter(egui::LayerId::background());
            for len in [0., 1., 15., 16., 16.1, 17., 31., 32., 33.] {
                render_link(
                    &painter,
                    Pos2::ZERO,
                    egui::pos2(len, 0.),
                    Color32::WHITE,
                    "ArrowsLine",
                    1.,
                    LinkEnding::None,
                );
            }
        });
    }
    #[test]
    fn field_display_respects_default_state_not_value_equality() {
        let fd = json!({"uid":1,"editorDisplayMode":"NameAndValue","editorAlwaysShow":false});
        let mut owner =
            json!({"fieldInstances":[{"defUid":1,"__value":5,"realEditorValues":[null]}]});
        assert!(!displayed(Some(&owner["fieldInstances"][0]), &fd, false));
        owner["fieldInstances"][0]["realEditorValues"] = json!([{"id":"V_Int","params":[5]}]);
        assert!(displayed(Some(&owner["fieldInstances"][0]), &fd, false));
    }
    #[test]
    fn canvas_field_label_preserves_literal_backslashes_and_line_breaks() {
        assert_eq!(
            display_value(
                &json!(r"C:\\new\\notes\n下一行"),
                &json!({"__type":"Multilines"})
            ),
            "\"C:\\new\\notes\n下一行\""
        );
    }
    #[test]
    fn numeric_prefix_and_boolean_value_labels_match_source() {
        assert_eq!(
            display_value(
                &json!(42),
                &json!({"__type":"Int","editorTextPrefix":"HP:","editorTextSuffix":"%"})
            ),
            "HP:42%"
        );
        assert_eq!(
            display_value(
                &json!(false),
                &json!({"__type":"Bool","editorDisplayMode":"ValueOnly","identifier":"locked"})
            ),
            "-locked"
        );
    }
}
