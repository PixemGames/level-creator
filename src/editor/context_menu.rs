//! Context menu style and action rows shared by canvas, sidebar and inspectors.
use super::*;
use egui::containers::menu::{MenuConfig, SubMenu};
use std::cell::{Cell, Ref, RefCell};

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
        let label = if label.contains(definition_names::ID_SEPARATOR) {
            let highlighted = ui
                .ctx()
                .read_response(ui.next_auto_id())
                .is_some_and(|r| r.hovered() || r.has_focus());
            egui::WidgetText::from(definition_names::choice_job(
                ui,
                label,
                theme::TextRole::FormValue.font(),
                Color32::PLACEHOLDER,
                if highlighted {
                    theme::ACCENT
                } else {
                    theme::DARK
                },
            ))
        } else {
            RichText::new(label)
                .font(theme::TextRole::FormValue.font())
                .into()
        };
        show(
            ui,
            egui::Button::new(label)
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
    children: Option<Box<Menu<A>>>,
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
            children: None,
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
            hint: if children.is_empty() {
                String::new()
            } else {
                "›".into()
            },
            children: (!children.is_empty()).then(|| Box::new(Menu::new(children))),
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

    fn hint_font(&self) -> FontId {
        FontId::proportional(if self.action.is_none() { 20. } else { 12. })
    }

    fn paint_text(
        &self,
        ui: &egui::Ui,
        response: &egui::Response,
        mut origin: egui::Pos2,
        color: Color32,
        fits_width: bool,
    ) {
        let rect = response.rect;
        let painter = ui.painter_at(rect);
        if self.detail.is_some() {
            origin.y -= 8.;
        }
        // A layer name may be longer than the action. Keep the action readable
        // and let the second line use the full width below shortcuts.
        let available = (rect.right() - 20. - origin.x).max(1.);
        let mut clipped = false;
        let fill = if color == Color32::BLACK {
            theme::ACCENT
        } else {
            theme::DARK
        };
        let mut draw_text = |value: &str, font: FontId, ink, width: f32, y: f32, right: bool| {
            let mut text = definition_names::choice_job(ui, value, font, ink, fill);
            if !self.enabled {
                for section in &mut text.sections {
                    section.format.italics = true;
                }
            }
            let galley = egui::WidgetText::from(text).into_galley(
                ui,
                Some(egui::TextWrapMode::Truncate),
                width.max(1.),
                egui::TextStyle::Body,
            );
            clipped |= galley.elided;
            let size = galley.size();
            let x = if right {
                origin.x + available - size.x
            } else {
                origin.x
            };
            painter.galley(egui::pos2(x, y - size.y / 2.), galley, ink);
            size.x
        };
        let mut space = available;
        if !self.hint.is_empty() {
            let hint_width = draw_text(
                &self.hint,
                self.hint_font(),
                color,
                if fits_width {
                    available
                } else {
                    (available * 0.45).max(18.)
                },
                origin.y,
                true,
            );
            space -= hint_width + 15.;
        }
        draw_text(
            &self.label,
            FontId::proportional(13.333),
            color,
            space,
            origin.y,
            false,
        );
        if let Some(detail) = &self.detail {
            let ink = if color == Color32::BLACK {
                theme::DARK
            } else if color == Color32::WHITE {
                Color32::WHITE
            } else {
                Color32::from_rgb(147, 160, 190)
            };
            draw_text(
                detail,
                FontId::proportional(12.),
                ink,
                available,
                origin.y + 16.5,
                false,
            );
        }
        if clipped && response.hovered() {
            let mut full = self.label.clone();
            if self.action.is_some() && !self.hint.is_empty() {
                full.push_str("    ");
                full.push_str(&self.hint);
            }
            if let Some(detail) = &self.detail {
                full.push('\n');
                full.push_str(detail);
            }
            response
                .clone()
                .on_hover_text(definition_names::choice_text(ui, &full));
        }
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

// A canvas menu and its submenus own a fixed snapshot of their rows. Measure
// each list only when it first opens, and again if the display scale changes.
pub(super) struct Menu<A> {
    rows: Vec<Row<A>>,
    heading: Option<(usize, String)>,
    layout: RefCell<Option<MenuLayout>>,
    reset_scroll: Cell<bool>,
    pub covered: bool,
    pub busy: bool,
}

struct MenuLayout {
    scale: f32,
    size: Vec2,
    icon_column: bool,
    // Heights include group headings and separators. The last offset is the end.
    offsets: Vec<f32>,
}

impl MenuLayout {
    fn visible(&self, viewport: Rect) -> std::ops::Range<usize> {
        let start = self
            .offsets
            .partition_point(|&y| y <= viewport.top())
            .saturating_sub(1);
        let end = self.offsets.partition_point(|&y| y < viewport.bottom());
        start..end.min(self.offsets.len() - 1)
    }
}

pub(super) struct Outcome<A> {
    pub chosen: Option<A>,
    pub hovered: Option<A>,
    pub open: bool,
}

impl<A> Menu<A> {
    pub fn new(rows: Vec<Row<A>>) -> Self {
        Self {
            rows,
            heading: None,
            layout: RefCell::default(),
            reset_scroll: Cell::new(true),
            covered: false,
            busy: false,
        }
    }

    pub fn allows(&self, action: A) -> bool
    where
        A: PartialEq,
    {
        !self.covered
            && !self.busy
            && self
                .rows
                .iter()
                .any(|r| r.enabled && r.action.as_ref() == Some(&action))
    }

    pub fn with_heading(mut self, at: usize, heading: Option<&str>) -> Self {
        self.heading = heading.map(|s| (at, s.to_owned()));
        self
    }

    fn layout(&self, ctx: &egui::Context) -> Ref<'_, MenuLayout> {
        let scale = ctx.pixels_per_point();
        if self
            .layout
            .borrow()
            .as_ref()
            .is_none_or(|m| m.scale != scale)
        {
            self.layout.replace(Some(self.measure(ctx, scale)));
        }
        Ref::map(self.layout.borrow(), |m| m.as_ref().unwrap())
    }

    fn measure(&self, ctx: &egui::Context, scale: f32) -> MenuLayout {
        let icon_column = self.rows.iter().any(|row| row.icon.is_some());
        let width = {
            let measure = |s: &str, font: FontId| {
                let job =
                    definition_names::choice_job_ctx(ctx, s, font, Color32::WHITE, theme::DARK);
                ctx.fonts_mut(|fonts| fonts.layout_job(job).size().x)
            };
            let mut width = self
                .heading
                .as_ref()
                .map_or(0., |(_, s)| measure(s, title_font()) + 40.);
            for row in &self.rows {
                let mut text = measure(&row.label, FontId::proportional(13.333));
                if !row.hint.is_empty() {
                    text += 24. + measure(&row.hint, row.hint_font());
                }
                if let Some(detail) = &row.detail {
                    text = text.max(measure(detail, FontId::proportional(12.)));
                }
                width = width.max(text + if icon_column { 70. } else { 40. });
            }
            width
        };
        let mut height = 0.;
        let mut offsets = Vec::with_capacity(self.rows.len() + 1);
        for (i, row) in self.rows.iter().enumerate() {
            offsets.push(height);
            if self.heading.as_ref().is_some_and(|(at, _)| *at == i) {
                height += 33.;
            }
            height += row.height() + f32::from(self.separator(i));
        }
        offsets.push(height);
        MenuLayout {
            scale,
            icon_column,
            size: egui::vec2(width.ceil(), height),
            offsets,
        }
    }

    fn separator(&self, i: usize) -> bool {
        i > 0 && self.heading.as_ref().is_none_or(|(at, _)| i != *at)
    }
}

impl<A: Copy> Menu<A> {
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
        let layout = self.layout(ctx);
        let size = layout.size;
        let position = Self::position(ctx, anchor, size);
        // The short sidebar menu is rebuilt by its owning layer on each frame.
        self.reset_scroll
            .set(response.secondary_clicked() || response.clicked());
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
            .show(ctx, |ui| self.draw(ui, &layout));
        let closed = menu.should_close() || menu.backdrop_response.secondary_clicked();
        let mut result = menu.inner;
        result.open = !closed && result.chosen.is_none();
        result
    }

    pub fn popup(&self, response: &egui::Response, anchor: egui::Pos2, id: egui::Id) -> Outcome<A> {
        let ctx = &response.ctx;
        let layout = self.layout(ctx);
        let size = layout.size;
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
            .show(|ui| result = self.draw(ui, &layout));
        result.open = open && result.chosen.is_none();
        result
    }

    fn draw(&self, ui: &mut egui::Ui, layout: &MenuLayout) -> Outcome<A> {
        let size = layout.size;
        let ctx = ui.ctx().clone();
        let max = (ctx.content_rect().size() - Vec2::splat(34.)).max(Vec2::splat(1.));
        let width = size.x.min(max.x);
        ui.set_width(width);
        // SubMenu expands its hit area by half the spacing. A tall popup can
        // otherwise open the row beside the original click before the mouse moves.
        ui.spacing_mut().item_spacing = Vec2::ZERO;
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
        let mut draw = |ui: &mut egui::Ui, range: std::ops::Range<usize>| {
            for i in range {
                let row = &self.rows[i];
                if let Some((at, heading)) = &self.heading
                    && *at == i
                {
                    let (rect, header) =
                        ui.allocate_exact_size(egui::vec2(width, 33.), Sense::hover());
                    let painter = ui.painter_at(rect);
                    painter.rect_filled(rect, 0., theme::MEDIUM);
                    let text = egui::WidgetText::from(
                        RichText::new(heading)
                            .font(title_font())
                            .color(Color32::WHITE),
                    )
                    .into_galley(
                        ui,
                        Some(egui::TextWrapMode::Truncate),
                        (width - 40.).max(1.),
                        egui::TextStyle::Body,
                    );
                    if text.elided {
                        header.on_hover_text(heading);
                    }
                    painter.galley(
                        rect.left_center() + egui::vec2(20., -text.size().y * 0.5),
                        text,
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
                }
                if layout.icon_column {
                    origin.x += 30.;
                }
                row.paint_text(ui, &response, origin, color, size.x <= max.x);
                if enabled && let Some(submenu) = &row.children {
                    let config = MenuConfig::new()
                        .style(egui::style::StyleModifier::default())
                        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
                    if let Some(child) = SubMenu::new()
                        .config(config)
                        .show(ui, &response, |ui| submenu.draw(ui, &submenu.layout(&ctx)))
                    {
                        result = child.inner;
                    }
                } else if enabled && response.clicked() {
                    result.chosen = row.action;
                }
            }
        };
        if size.y > max.y {
            ui.set_height(max.y);
            let mut scroll = egui::ScrollArea::vertical();
            // egui persists offsets by popup ID. A fresh target starts at the top.
            if self.reset_scroll.replace(false) {
                scroll = scroll.vertical_scroll_offset(0.);
            }
            scroll
                .max_height(max.y)
                .auto_shrink([false, true])
                .show_viewport(ui, |ui, viewport| {
                    let range = layout.visible(viewport);
                    let visible = viewport.translate(ui.max_rect().min.to_vec2());
                    ui.set_clip_rect(ui.clip_rect().intersect(visible));
                    ui.set_height(size.y);
                    // Preserve the same widget IDs when scrolling past mixed-height rows.
                    let skipped_heading = self
                        .heading
                        .as_ref()
                        .is_some_and(|(at, _)| *at < range.start);
                    ui.skip_ahead_auto_ids(range.start + usize::from(skipped_heading));
                    ui.add_space(layout.offsets[range.start]);
                    draw(ui, range);
                });
        } else {
            draw(ui, 0..self.rows.len());
        }
        result
    }
}

fn title_font() -> FontId {
    FontId::new(14.667, egui::FontFamily::Name("body-bold".into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_mixed_menu_visits_only_visible_rows_and_counts_heading_once() {
        let ctx = egui::Context::default();
        theme::configure(&ctx);
        let rows = (0..2_000)
            .map(|i| {
                let mut row = Row::new(format!("Item {i}"), i);
                if i % 2 == 1 {
                    row.detail = Some("Layer".to_owned());
                }
                row
            })
            .collect();
        let menu = Menu::new(rows).with_heading(2, Some("Worlds"));
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            let layout = menu.layout(ctx);
            let range =
                |y, h| layout.visible(Rect::from_min_size(egui::pos2(0., y), egui::vec2(280., h)));
            assert_eq!(range(0., 31.), 0..1);
            assert_eq!(range(31., 48.), 1..2);
            assert_eq!(range(79., 33.), 2..3);
            assert_eq!(range(142., 2.), 2..4);
            assert_eq!(range(layout.size.y - 48., 48.), 1999..2000);
            assert!(range(48_000., 400.).len() <= 12);
            assert!(std::ptr::eq(&*layout, &*menu.layout(ctx)));
        });
    }

    #[test]
    fn narrow_menu_keeps_action_visible_and_uses_full_detail_line() {
        let ctx = egui::Context::default();
        theme::configure(&ctx);
        let mut row = Row::new("CLEAR CELL", 1).hint(&"Terrain_".repeat(35));
        row.detail = Some("Ground + Scenery + Objects".to_owned());
        let menu = Menu::new(vec![row]);
        let out = ctx.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(320., 240.),
                )),
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    menu.draw(ui, &menu.layout(ctx));
                });
            },
        );
        let text = out
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Text(t) => Some(t),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(text.len(), 3);
        assert!(text[0].galley.elided);
        assert!(!text[1].galley.elided && !text[2].galley.elided);
        assert!(text[1].pos.x + text[1].galley.size().x < text[0].pos.x);
    }
}
