use super::{selection_click::Element, tools::Gesture, *};
use egui::text::LayoutJob;

const COORDINATE_FONT: FontId = FontId::monospace(12.);

// Align each number to the widest value visible on that axis, including the sign.
// Layout spacing keeps the localized text intact without padding it with spaces.
fn append_pair(job: &mut LayoutJob, template: &str, [value, min, max]: [[i64; 2]; 3], digit: f32) {
    let format = egui::TextFormat::simple(COORDINATE_FONT, Color32::WHITE);
    let width = |n: i64| n.unsigned_abs().checked_ilog10().unwrap_or(0) + 1 + u32::from(n < 0);
    for part in template.split(['{', '}']).filter(|s| !s.is_empty()) {
        let axis = match part {
            "x" => 0,
            "y" => 1,
            _ => {
                job.append(part, 0., format.clone());
                continue;
            }
        };
        let columns = width(min[axis]).max(width(max[axis]));
        let number = value[axis].to_string();
        let gap = columns.saturating_sub(number.len() as u32);
        job.append(&number, gap as f32 * digit, format.clone());
    }
}

impl EditorApp {
    pub(super) fn draw_canvas_status(
        &self,
        ui: &egui::Ui,
        canvas_rect: Rect,
        response: &egui::Response,
        key: LevelKey,
    ) {
        if self.canvas_input_blocked(ui.ctx())
            || self.panel.is_some_and(|panel| panel != Panel::Entity)
            || !response.contains_pointer()
        {
            return;
        }
        let Some((pointer, project)) = ui
            .input(|input| input.pointer.hover_pos())
            .zip(self.project.as_ref())
        else {
            return;
        };
        let density = ui.ctx().pixels_per_point();
        let samples = [pointer, canvas_rect.min, canvas_rect.max]
            .map(|point| self.canvas_pointer_pixels(project, key, canvas_rect, point, density));
        let position = samples[0].0;
        let digit = ui.fonts_mut(|fonts| fonts.glyph_width(&COORDINATE_FONT, '0'));
        let coordinates = |label, values| {
            let mut job = LayoutJob::default();
            append_pair(&mut job, locale::tr(ui, label), values, digit);
            job
        };
        let mut right = canvas_rect.right() - 3.;
        let top = canvas_rect.bottom() - 25.;
        let mut badge = |label: LayoutJob, foreground: Color32, background: Color32| {
            let galley = ui.painter().layout_job(label);
            let left = right - galley.size().x - 16.;
            let rect = Rect::from_min_max(egui::pos2(left, top), egui::pos2(right, top + 22.));
            ui.painter().rect_filled(rect, 6., background);
            let text_pos = egui::pos2(left + 8., rect.center().y - galley.size().y / 2.);
            ui.painter().galley_with_override_text_color(
                text_pos + egui::vec2(0., 1.),
                galley.clone(),
                Color32::from_black_alpha(160),
            );
            ui.painter().galley(text_pos, galley, foreground);
            right = left - 8.;
        };
        badge(
            coordinates(
                "World = {x},{y}",
                samples.map(|(_, world)| world.map(|v| v as i64)),
            ),
            Color32::WHITE,
            Color32::from_rgba_unmultiplied(35, 51, 115, 102),
        );
        if !self.world {
            badge(
                coordinates(
                    "Level = {x},{y}",
                    samples.map(|(level, _)| level.map(|v| v as i64)),
                ),
                Color32::WHITE,
                Color32::from_rgba_unmultiplied(37, 115, 97, 102),
            );
            if let Some(layer) = project.layer(key, self.layer) {
                let grid = number(layer, "__gridSize", 16.).max(1.);
                let cells = samples.map(|(level, _)| {
                    canvas::pointer_to_layer(project, key, self.layer, &self.viewport, level)
                        .map(|v| (v / grid).floor() as i64)
                });
                let mut label = coordinates("Grid = {x},{y}", cells);
                if let Some(Gesture::Rectangle { start, end, .. }) = self.gesture {
                    let sizes = [end, cells[1].map(|v| v as i32), cells[2].map(|v| v as i32)].map(
                        |point| std::array::from_fn(|i| i64::from(start[i].abs_diff(point[i])) + 1),
                    );
                    append_pair(&mut label, " / {x} x {y}", sizes, digit);
                }
                badge(
                    label,
                    Color32::WHITE,
                    Color32::from_rgba_unmultiplied(63, 195, 165, 102),
                );
            }
        }
        let element = if self.world {
            None
        } else {
            self.generic_element_at(position, self.single_layer)
                .and_then(|(index, cell, element)| {
                    status_element(ui.ctx(), project, project.layer(key, index)?, cell, element)
                })
        };
        let (label, color) = element.unwrap_or_else(|| ("--".into(), None));
        let (foreground, background) = color
            .map_or((Color32::WHITE, Color32::from_black_alpha(102)), |color| {
                (canvas::lighten(color, 0.66), canvas::darken(color, 0.5))
            });
        badge(
            LayoutJob::simple_singleline(label, FontId::proportional(12.), foreground),
            foreground,
            background,
        );
    }
}

pub(super) fn status_element(
    ctx: &egui::Context,
    project: &Project,
    layer: &Value,
    cell: [i32; 2],
    element: Element,
) -> Option<(String, Option<Color32>)> {
    if let Element::Grid = element {
        if layer["__type"] == "Tiles" {
            return Some((selection_click::tile_stack_label(ctx, layer, cell), None));
        }
        let width = layer["__cWid"].as_i64()?;
        let value = layer["intGridCsv"]
            .get((i64::from(cell[0]) + i64::from(cell[1]) * width) as usize)?
            .as_i64()?;
        let def = project.layer_def(layer["layerDefUid"].as_i64()?)?;
        let entry = canvas::values(&def["intGridValues"])
            .iter()
            .find(|entry| entry["value"] == value)?;
        let name = definition_names::display_name(entry)
            .or_else(|| entry["identifier"].as_str())
            .map_or_else(|| value.to_string(), |name| format!("{name} ({value})"));
        return Some((
            locale::format_ctx(ctx, "{name} (IntGrid)", &[("name", &name)]),
            entry["color"].as_str().map(theme::color),
        ));
    }
    let (index, field) = match element {
        Element::Entity(index) => (index, None),
        Element::Point { entity, field, .. } => (entity, Some(field)),
        Element::Grid => unreachable!(),
    };
    let entity = layer["entityInstances"].get(index)?;
    let def = canvas::values(&project.json["defs"]["entities"])
        .iter()
        .find(|def| def["uid"] == entity["defUid"])?;
    let name = definition_names::entity(project, entity);
    let label = if let Some(field) = field {
        let field = canvas::values(&def["fieldDefs"])
            .iter()
            .find(|def| def["uid"] == field)?;
        let field = definition_names::label(field, "Field");
        locale::format_ctx(
            ctx,
            "{name}.{field} (Entity point)",
            &[("name", name), ("field", field)],
        )
    } else {
        locale::format_ctx(ctx, "{name} (Entity)", &[("name", name)])
    };
    Some((
        label,
        Some(canvas::entity_smart_color(project, entity, def, false)),
    ))
}
