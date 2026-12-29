//! Palette cells keep their layout and interaction IDs while scrolled out of view.
use super::*;

pub(super) enum PaletteKind {
    Entity,
    IntGrid,
}

pub(super) struct Cell {
    pub(super) response: egui::Response,
    rect: Rect,
    size: Vec2,
    list: bool,
}

impl PaletteKind {
    pub(super) fn show(
        self,
        ui: &mut egui::Ui,
        columns: usize,
        group: &[&Value],
        mut show_item: impl FnMut(&mut egui::Ui, &Value, Cell),
    ) {
        let list = columns == 1;
        let width = (ui.available_width() - (columns - 1) as f32) / columns as f32;
        let height = match (self, list) {
            (Self::Entity, true) => 44.,
            (Self::Entity, false) => width + 20.,
            (Self::IntGrid, true) => 46.,
            (Self::IntGrid, false) => width + 18.,
        };
        let size = egui::vec2(width, height);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::splat(1.);
            for value in group {
                let (rect, response) = ui.allocate_exact_size(size, Sense::click());
                show_item(
                    ui,
                    value,
                    Cell {
                        response,
                        rect,
                        size,
                        list,
                    },
                );
            }
        });
    }
}

impl Cell {
    pub(super) fn visible(&self, ui: &egui::Ui) -> bool {
        ui.is_rect_visible(self.rect.expand(2.)) || self.response.hovered()
    }

    fn background(&self, ui: &egui::Ui, value: &Value, selected: bool) -> (Color32, Color32) {
        let color = theme::color(text(value, "color", "#ffcc00"));
        let text_color = palette_item(
            ui.painter(),
            self.rect,
            color,
            selected,
            self.response.hovered(),
            self.list,
        );
        (color, text_color)
    }

    pub(super) fn paint_entity(
        &self,
        ui: &egui::Ui,
        index: &canvas::SceneIndex,
        def: &Value,
        selected: bool,
        assets: &mut Assets,
    ) {
        let (color, text_color) = self.background(ui, def, selected);
        let rect = self.rect;
        let (offset, side) = if self.list {
            (egui::vec2(14., 6.), 32.)
        } else {
            (Vec2::splat(2.), (self.size.x - 4.).max(4.))
        };
        let preview = Rect::from_min_size(rect.min + offset, Vec2::splat(side));
        canvas::entity_preview(ui.ctx(), ui.painter(), preview, index, def, assets);
        let caption = definition_names::Caption::entity(def, locale::tr(ui, "Entity"));
        let elided = if self.list {
            caption.paint(
                ui,
                label_rect(rect),
                egui::TextStyle::Body.resolve(ui.style()),
                text_color,
                palette_fill(color, selected),
            )
        } else {
            palette_caption(ui, rect, false, &caption.name, text_color)
        };
        if self.response.hovered() {
            caption.tooltip(&self.response, elided);
        }
    }

    pub(super) fn paint_int_grid(
        &self,
        ui: &egui::Ui,
        project: &Project,
        value: &Value,
        selected: bool,
        assets: &mut Assets,
    ) {
        let (color, text_color) = self.background(ui, value, selected);
        let rect = self.rect;
        let (center, side, border) = if self.list {
            (
                egui::pos2(rect.left() + 33., rect.center().y),
                34.,
                Stroke::new(1_f32, color.lerp_to_gamma(Color32::WHITE, 0.2)),
            )
        } else {
            (
                egui::pos2(rect.center().x, rect.top() + self.size.x / 2.),
                (self.size.x - 4.).max(4.),
                Stroke::NONE,
            )
        };
        let icon = Rect::from_center_size(center, Vec2::splat(side));
        ui.painter().rect(
            icon,
            2.,
            color.lerp_to_gamma(Color32::BLACK, 0.5),
            border,
            StrokeKind::Inside,
        );
        if !value["tile"].is_null() {
            paint_tile(
                ui.ctx(),
                ui.painter(),
                icon.shrink(border.width),
                project,
                &value["tile"],
                assets,
            );
        }
        let name = definition_names::label(value, "");
        if !name.is_empty()
            && (palette_caption(ui, rect, self.list, name, text_color)
                || definition_names::display_name(value).is_some())
        {
            self.response
                .clone()
                .detail_tooltip(definition_names::choice(value, name).as_ref());
        }
    }
}

fn label_rect(rect: Rect) -> Rect {
    rect.with_min_x(rect.left() + 58.)
        .with_max_x(rect.right() - 4.)
}

fn palette_fill(color: Color32, selected: bool) -> Color32 {
    if selected {
        color.lerp_to_gamma(Color32::WHITE, 0.66)
    } else {
        color.lerp_to_gamma(Color32::from_rgb(49, 56, 67), 0.72)
    }
}

fn palette_item(
    painter: &egui::Painter,
    rect: Rect,
    color: Color32,
    selected: bool,
    hovered: bool,
    list: bool,
) -> Color32 {
    let fill = palette_fill(color, selected);
    painter.rect_filled(rect, 0., fill);
    if list {
        painter.rect_filled(
            Rect::from_min_size(rect.min, egui::vec2(6., rect.height())),
            0.,
            color,
        );
    }
    if selected || hovered {
        painter.rect_stroke(
            rect,
            0.,
            Stroke::new(1_f32, Color32::WHITE),
            StrokeKind::Inside,
        );
    }
    if selected {
        Color32::BLACK
    } else {
        color.lerp_to_gamma(Color32::WHITE, 0.3)
    }
}

fn palette_caption(ui: &egui::Ui, rect: Rect, list: bool, name: &str, color: Color32) -> bool {
    let (area, align, style) = if list {
        (label_rect(rect), Align2::LEFT_CENTER, egui::TextStyle::Body)
    } else {
        (
            rect.with_min_y(rect.top() + rect.width())
                .shrink2(egui::vec2(2., 0.)),
            Align2::CENTER_CENTER,
            egui::TextStyle::Small,
        )
    };
    panels::source_controls::single_line_text(
        ui,
        area,
        align,
        name,
        style.resolve(ui.style()),
        color,
    )
}
