//! Context menu style and action rows shared by canvas, sidebar and inspectors.
use super::*;
use egui::containers::menu::{MenuConfig, SubMenu};

pub(in crate::app) fn context_menu_frame(style: &egui::Style) -> egui::Frame {
    egui::Frame::popup(style)
        .fill(theme::DARK)
        .stroke(Stroke::new(1_f32, theme::LIGHT))
        .corner_radius(2.)
        .inner_margin(0.)
}

/// Rich menu rows lay out their own icons and secondary text.
pub(in crate::app) fn paint_menu_row(
    ui: &egui::Ui,
    response: &egui::Response,
    fill: Color32,
) -> Color32 {
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let (background, ink) = if response.hovered() || response.has_focus() {
        if fill == theme::button::DANGER {
            (theme::button::hover(fill), Color32::WHITE)
        } else {
            (theme::ACCENT, theme::DARK)
        }
    } else {
        (fill, theme::ACCENT)
    };
    if background != Color32::TRANSPARENT {
        ui.painter().rect_filled(response.rect, 0., background);
    }
    ink
}

pub(in crate::app) fn context_menu_item(ui: &mut egui::Ui, label: &str) -> egui::Response {
    literal_menu_item(ui, locale::tr(ui, label))
}

pub(in crate::app) fn literal_menu_item(ui: &mut egui::Ui, label: &str) -> egui::Response {
    styled_menu_item(ui, label, |ui, button| ui.add(button))
}

pub(in crate::app) fn context_submenu(
    ui: &mut egui::Ui,
    label: &str,
    contents: impl FnOnce(&mut egui::Ui),
) {
    use egui::containers::menu::{MenuConfig, SubMenuButton};
    styled_menu_item(ui, locale::tr(ui, label), |ui, button| {
        // SubMenu takes its frame from the parent style, unlike Popup::menu.
        let frame = context_menu_frame(ui.style());
        let visuals = ui.visuals_mut();
        visuals.window_fill = frame.fill;
        visuals.window_stroke = frame.stroke;
        visuals.menu_corner_radius = frame.corner_radius;
        let config = MenuConfig::new()
            .style(egui::style::StyleModifier::default())
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
        SubMenuButton::from_button(button.right_text(SubMenuButton::RIGHT_ARROW))
            .config(config)
            .ui(ui, contents)
            .0
    });
}

fn styled_menu_item(
    ui: &mut egui::Ui,
    label: &str,
    show: impl FnOnce(&mut egui::Ui, egui::Button<'_>) -> egui::Response,
) -> egui::Response {
    ui.spacing_mut().item_spacing.y = 0.;
    ui.scope(|ui| {
        ui.spacing_mut().button_padding = egui::vec2(20., 0.);
        let visuals = ui.visuals_mut();
        visuals.override_text_color = None;
        let widgets = &mut visuals.widgets;
        for (state, fill, text) in [
            (&mut widgets.inactive, Color32::TRANSPARENT, theme::ACCENT),
            (&mut widgets.hovered, theme::ACCENT, theme::DARK),
            (&mut widgets.active, theme::ACCENT, theme::DARK),
            (&mut widgets.open, theme::button::PRIMARY, Color32::WHITE),
        ] {
            state.weak_bg_fill = fill;
            state.fg_stroke.color = text;
            state.expansion = 0.;
        }
        show(
            ui,
            egui::Button::new(RichText::new(label).font(theme::TextRole::FormValue.font()))
                .min_size(egui::vec2(0., 31.))
                .stroke(Stroke::NONE)
                .corner_radius(0.),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand)
    })
    .inner
}

pub(super) struct Row<A> {
    pub label: String,
    pub enabled: bool,
    pub detail: Option<String>,
    action: Option<A>,
    icon: Option<egui::ImageSource<'static>>,
    hint: String,
    children: Vec<Self>,
    danger: bool,
}

impl<A> Row<A> {
    pub fn new(label: impl Into<String>, action: A) -> Self {
        Self {
            label: label.into(),
            action: Some(action),
            enabled: true,
            detail: None,
            icon: None,
            hint: String::new(),
            children: Vec::new(),
            danger: false,
        }
    }

    pub fn translated(ctx: &egui::Context, label: &str, action: A) -> Self {
        Self::new(locale::tr_ctx(ctx, label).to_uppercase(), action)
    }

    pub fn submenu(label: impl Into<String>, children: Vec<Self>) -> Self {
        Self {
            label: label.into(),
            action: None,
            enabled: !children.is_empty(),
            detail: None,
            icon: None,
            hint: "›".into(),
            children,
            danger: false,
        }
    }

    pub fn icon(mut self, icon: egui::ImageSource<'static>) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn hint(mut self, hint: &str) -> Self {
        self.hint = hint.to_owned();
        self
    }

    pub fn danger(mut self) -> Self {
        self.danger = true;
        self
    }

    fn height(&self) -> f32 {
        if self.detail.is_some() {
            47.
        } else if self.icon.is_some() {
            38.
        } else {
            31.
        }
    }
}

fn popup_frame(style: &egui::Style) -> egui::Frame {
    context_menu_frame(style).shadow(egui::epaint::Shadow {
        offset: [0, 4],
        blur: 16,
        spread: 0,
        color: Color32::BLACK,
    })
}

pub(super) struct Menu<'a, A> {
    pub rows: &'a [Row<A>],
    pub heading: Option<(usize, &'a str)>,
    pub covered: bool,
    pub busy: bool,
}

pub(super) struct Outcome<A> {
    pub chosen: Option<A>,
    pub hovered: Option<A>,
    pub open: bool,
}

impl<'a, A: Copy> Menu<'a, A> {
    pub fn new(rows: &'a [Row<A>]) -> Self {
        Self {
            rows,
            heading: None,
            covered: false,
            busy: false,
        }
    }

    fn size(&self, ctx: &egui::Context) -> Vec2 {
        let width = ctx.fonts_mut(|fonts| {
            let mut measure = |s: &str, font: FontId| {
                fonts
                    .layout_no_wrap(s.to_owned(), font, Color32::WHITE)
                    .size()
                    .x
            };
            let mut width = self
                .heading
                .map_or(0., |(_, s)| measure(s, title_font()) + 40.);
            for row in self.rows {
                let mut text = measure(&row.label, FontId::proportional(13.333));
                if !row.hint.is_empty() {
                    text += 24. + measure(&row.hint, FontId::proportional(12.));
                }
                if let Some(detail) = &row.detail {
                    text = text.max(measure(detail, FontId::proportional(12.)));
                }
                width = width.max(text + if row.icon.is_some() { 70. } else { 40. });
            }
            width
        });
        let height = self
            .rows
            .iter()
            .enumerate()
            .map(|(i, row)| row.height() + f32::from(self.separator(i)))
            .sum::<f32>()
            + if self.heading.is_some() { 33. } else { 0. };
        egui::vec2(width.ceil(), height)
    }

    fn separator(&self, i: usize) -> bool {
        i > 0 && self.heading.is_none_or(|(at, _)| i != at)
    }

    fn position(ctx: &egui::Context, anchor: egui::Pos2, size: Vec2) -> egui::Pos2 {
        let screen = ctx.content_rect();
        let size = size.min((screen.size() - Vec2::splat(34.)).max(Vec2::splat(1.)));
        let x = if anchor.x >= screen.left() + screen.width() * 0.6 {
            anchor.x - size.x
        } else {
            anchor.x
        };
        let y = if anchor.y >= screen.top() + screen.height() * 0.7 {
            anchor.y - 12. - size.y
        } else {
            anchor.y + 10.
        };
        egui::pos2(
            x.clamp(
                screen.left(),
                (screen.right() - size.x - 2.).max(screen.left()),
            ),
            y.clamp(
                screen.top() + 16.,
                (screen.bottom() - size.y - 18.).max(screen.top() + 16.),
            ),
        )
    }

    // Layer-list menus need a backdrop to block the controls underneath.
    // Canvas popups let the editor continue to handle shortcuts and search.
    pub fn modal(&self, response: &egui::Response, anchor: egui::Pos2, id: egui::Id) -> Outcome<A> {
        let ctx = &response.ctx;
        let size = self.size(ctx);
        let position = Self::position(ctx, anchor, size);
        let menu = egui::Modal::new(id)
            .area(
                egui::Area::new(id)
                    .kind(egui::UiKind::Modal)
                    .order(egui::Order::Foreground)
                    .sense(Sense::hover())
                    .fixed_pos(position)
                    .fade_in(false),
            )
            .backdrop_color(Color32::TRANSPARENT)
            .frame(popup_frame(&ctx.style()))
            .show(ctx, |ui| self.draw(ui, size));
        let closed = menu.should_close() || menu.backdrop_response.secondary_clicked();
        let mut result = menu.inner;
        result.open = !closed && result.chosen.is_none();
        result
    }

    pub fn popup(&self, response: &egui::Response, anchor: egui::Pos2, id: egui::Id) -> Outcome<A> {
        let ctx = &response.ctx;
        let size = self.size(ctx);
        let position = Self::position(ctx, anchor, size);
        // Opening on press must consume the matching right-button release.
        let close = if self.covered
            || ctx.input(|i| {
                i.pointer.secondary_down()
                    || i.pointer.button_released(egui::PointerButton::Secondary)
            }) {
            egui::PopupCloseBehavior::IgnoreClicks
        } else {
            egui::PopupCloseBehavior::CloseOnClickOutside
        };
        let mut open = true;
        let mut result = Outcome {
            chosen: None,
            hovered: None,
            open: true,
        };
        egui::Popup::menu(response)
            .id(id)
            .at_position(position)
            .align(egui::RectAlign::BOTTOM_START)
            .align_alternatives(&[])
            .gap(0.)
            .width(size.x.min((ctx.content_rect().width() - 34.).max(1.)) + 2.)
            .frame(popup_frame(&ctx.style()))
            .open_bool(&mut open)
            .close_behavior(close)
            .show(|ui| result = self.draw(ui, size));
        result.open = open && result.chosen.is_none();
        result
    }

    fn draw(&self, ui: &mut egui::Ui, size: Vec2) -> Outcome<A> {
        let ctx = ui.ctx().clone();
        let max = (ctx.content_rect().size() - Vec2::splat(34.)).max(Vec2::splat(1.));
        let width = size.x.min(max.x);
        ui.set_width(width);
        ui.spacing_mut().item_spacing.y = 0.;
        ui.spacing_mut().menu_margin = egui::Margin::ZERO;
        let frame = popup_frame(ui.style());
        ui.visuals_mut().window_fill = frame.fill;
        ui.visuals_mut().window_stroke = frame.stroke;
        ui.visuals_mut().menu_corner_radius = frame.corner_radius;
        let mut result = Outcome {
            chosen: None,
            hovered: None,
            open: true,
        };
        let mut draw = |ui: &mut egui::Ui| {
            for (i, row) in self.rows.iter().enumerate() {
                if let Some((at, heading)) = self.heading
                    && at == i
                {
                    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, 33.), Sense::hover());
                    ui.painter().rect_filled(rect, 0., theme::MEDIUM);
                    ui.painter().text(
                        rect.left_center() + egui::vec2(20., 0.),
                        Align2::LEFT_CENTER,
                        heading,
                        title_font(),
                        Color32::WHITE,
                    );
                }
                let enabled = row.enabled && !self.covered && !self.busy;
                let separator = self.separator(i);
                let (rect, response) = ui.allocate_exact_size(
                    egui::vec2(width, row.height() + f32::from(separator)),
                    if enabled {
                        Sense::click()
                    } else {
                        Sense::hover()
                    },
                );
                response.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, &row.label)
                });
                let painter = ui.painter_at(rect);
                let color = if !row.enabled {
                    panels::source_controls::disabled_hatch(ui, rect);
                    theme::LIGHT
                } else if enabled && (response.hovered() || response.has_focus()) {
                    if response.hovered() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                        result.hovered = row.action;
                    }
                    painter.rect_filled(
                        rect,
                        0.,
                        if row.danger {
                            theme::button::DANGER
                        } else {
                            theme::ACCENT
                        },
                    );
                    if row.danger {
                        Color32::WHITE
                    } else {
                        Color32::BLACK
                    }
                } else {
                    theme::ACCENT
                };
                if separator {
                    painter.hline(
                        rect.x_range(),
                        rect.top() + 0.5,
                        Stroke::new(1_f32, theme::MEDIUM),
                    );
                }
                let mut origin = rect.left_center() + egui::vec2(20., f32::from(separator) * 0.5);
                if let Some(icon) = &row.icon {
                    egui::Image::new(icon.clone())
                        .tint(if color == Color32::BLACK {
                            color
                        } else {
                            Color32::WHITE.gamma_multiply(0.75)
                        })
                        .paint_at(
                            ui,
                            Rect::from_min_size(origin - egui::vec2(0., 10.), Vec2::splat(20.)),
                        );
                    origin.x += 30.;
                }
                if row.detail.is_some() {
                    origin.y -= 8.;
                }
                let mut right = rect.right() - 20.;
                if !row.hint.is_empty() {
                    right = painter
                        .text(
                            egui::pos2(right, origin.y),
                            Align2::RIGHT_CENTER,
                            &row.hint,
                            FontId::proportional(if row.action.is_none() { 20. } else { 12. }),
                            color,
                        )
                        .left()
                        - 15.;
                }
                let text = |label: &str, y: f32, size: f32, color| {
                    let mut label = RichText::new(label)
                        .font(FontId::proportional(size))
                        .color(color);
                    if !row.enabled {
                        label = label.italics();
                    }
                    let galley = egui::WidgetText::from(label).into_galley(
                        ui,
                        Some(egui::TextWrapMode::Truncate),
                        (right - origin.x).max(1.),
                        egui::TextStyle::Body,
                    );
                    painter.galley(
                        egui::pos2(origin.x, y - galley.size().y / 2.),
                        galley,
                        color,
                    );
                };
                text(&row.label, origin.y, 13.333, color);
                if let Some(detail) = &row.detail {
                    text(
                        detail,
                        origin.y + 16.5,
                        12.,
                        if color == Color32::BLACK {
                            theme::DARK
                        } else {
                            Color32::from_rgb(147, 160, 190)
                        },
                    );
                }
                if enabled && !row.children.is_empty() {
                    let config = MenuConfig::new()
                        .style(egui::style::StyleModifier::default())
                        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
                    if let Some(child) = SubMenu::new().config(config).show(ui, &response, |ui| {
                        let child = Menu::new(&row.children);
                        child.draw(ui, child.size(&ctx))
                    }) {
                        result = child.inner;
                    }
                } else if enabled && response.clicked() {
                    result.chosen = row.action;
                }
            }
        };
        if size.y > max.y {
            ui.set_height(max.y);
            egui::ScrollArea::vertical()
                .max_height(max.y)
                .auto_shrink([false, true])
                .show(ui, draw);
        } else {
            draw(ui);
        }
        result
    }
}

fn title_font() -> FontId {
    FontId::new(14.667, egui::FontFamily::Name("body-bold".into()))
}
