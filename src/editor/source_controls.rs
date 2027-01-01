//! Shared native rendering of source form help and button treatments.
use super::*;
use crate::app::chrome::ActionTooltip as _;
use crate::theme::HELP_TEXT;
use std::borrow::Cow;

/// Paint a single cell caption and return whether it needed an ellipsis.
pub(in crate::app) fn single_line_text(
    ui: &egui::Ui,
    rect: Rect,
    align: Align2,
    text: &str,
    font: FontId,
    color: Color32,
) -> bool {
    let galley = single_line_galley(ui, rect.width(), text, font, color);
    paint_line(ui, rect, align, galley, color)
}

pub(in crate::app) fn paint_line(
    ui: &egui::Ui,
    rect: Rect,
    align: Align2,
    galley: std::sync::Arc<egui::Galley>,
    color: Color32,
) -> bool {
    let elided = galley.elided;
    let pos = align.align_size_within_rect(galley.size(), rect).min;
    ui.painter_at(rect).galley(pos, galley, color);
    elided
}

pub(in crate::app) fn single_line_galley(
    ui: &egui::Ui,
    width: f32,
    text: &str,
    font: FontId,
    color: Color32,
) -> std::sync::Arc<egui::Galley> {
    truncated_galley(ui, width, RichText::new(text).font(font).color(color))
}

pub(in crate::app) fn truncated_galley(
    ui: &egui::Ui,
    width: f32,
    text: impl Into<egui::WidgetText>,
) -> std::sync::Arc<egui::Galley> {
    text.into().into_galley(
        ui,
        Some(egui::TextWrapMode::Truncate),
        width.max(0.),
        egui::TextStyle::Body,
    )
}

/// Reveal the original project text only when the visible label is shortened.
pub(in crate::app) fn truncated_label(
    ui: &mut egui::Ui,
    text: impl Into<egui::WidgetText>,
) -> egui::Response {
    let galley = truncated_galley(ui, ui.available_width(), text);
    let response = ui.add(egui::Label::new(galley.clone()).show_tooltip_when_elided(false));
    if galley.elided {
        response.choice_tooltip(galley.text())
    } else {
        response
    }
}

pub(in crate::app) fn css_ease_remaining(progress: f32) -> f32 {
    // Chromium's default CSS ease is cubic-bezier(0.25, 0.1, 0.25, 1).
    let (mut low, mut high) = (0., 1.);
    for _ in 0..12 {
        let t: f32 = (low + high) * 0.5;
        let x = 0.75 * (1. - t) * t + t.powi(3);
        if x < progress {
            low = t;
        } else {
            high = t;
        }
    }
    let t: f32 = (low + high) * 0.5;
    (1. - t).powi(2) * (1. + 1.7 * t)
}

// Eight points of padding plus the one-point form border.
pub(in crate::app) const FORM_TEXT_INSET: i8 = 9;

pub(in crate::app) fn form_text_box(value: &mut dyn egui::TextBuffer) -> egui::TextEdit<'_> {
    egui::TextEdit::singleline(value)
        .font(theme::TextRole::FormValue.font())
        .margin(egui::Margin::symmetric(FORM_TEXT_INSET, 2))
        .vertical_align(egui::Align::Center)
}

pub(in crate::app) enum SearchBox {
    Home,
    List(egui::Id),
}

impl SearchBox {
    /// Keep the user's spelling in the editor and normalize only the filter.
    pub(in crate::app) fn show(self, ui: &mut egui::Ui, width: f32) -> String {
        let (search_id, hint) = match self {
            Self::Home => (egui::Id::new("source-home-search"), "Search..."),
            Self::List(id) => (id, "Search…"),
        };
        let search_input = search_id.with("input");
        let mut search = ui
            .data(|data| data.get_temp::<String>(search_id))
            .unwrap_or_default();
        let escape = ui.memory(|mem| {
            mem.top_modal_layer().is_none()
                && (mem.has_focus(search_input) || mem.had_focus_last_frame(search_input))
        }) && !egui::Popup::is_any_open(ui.ctx())
            && ui.input_mut(|input| {
                input.focused && input.consume_key(egui::Modifiers::NONE, egui::Key::Escape)
            });
        if escape {
            search.clear();
            ui.memory_mut(|mem| match self {
                Self::Home => mem.request_focus(search_input),
                Self::List(_) => mem.surrender_focus(search_input),
            });
        }
        let search_glow = ui.painter().add(egui::Shape::Noop);
        let search_frame = ui.painter().add(egui::Shape::Noop);
        let cursor_stroke = ui.visuals().text_cursor.stroke;
        ui.visuals_mut().text_cursor.stroke = Stroke::new(1_f32, Color32::WHITE);
        let response = ui.add_sized(
            [width, 33.],
            form_text_box(&mut search)
                .id(search_input)
                .font(FontId::proportional(14.667))
                .text_color(Color32::WHITE)
                .hint_text(
                    RichText::new(locale::tr(ui, hint)).color(Color32::from_rgb(117, 117, 117)),
                )
                .frame(false)
                .margin(egui::Margin {
                    left: 29,
                    right: 36,
                    top: 0,
                    bottom: 0,
                }),
        );
        ui.visuals_mut().text_cursor.stroke = cursor_stroke;
        let mut changed = escape || response.changed();
        let focused = response.has_focus();
        if focused {
            // Keep Escape with the input until the editor has routed its shortcuts.
            ui.memory_mut(|mem| {
                mem.set_focus_lock_filter(
                    search_input,
                    egui::EventFilter {
                        horizontal_arrows: true,
                        vertical_arrows: true,
                        escape: true,
                        ..Default::default()
                    },
                )
            });
            ui.painter().set(
                search_glow,
                egui::epaint::Shadow {
                    offset: [0, 0],
                    blur: 4,
                    spread: 0,
                    color: theme::button::PRIMARY,
                }
                .as_shape(response.rect, 16.),
            );
        }
        ui.painter().set(
            search_frame,
            egui::epaint::RectShape::new(
                response.rect,
                16,
                theme::DARK,
                Stroke::new(1_f32, if focused { theme::ACCENT } else { theme::LIGHT }),
                egui::StrokeKind::Inside,
            ),
        );
        egui::Image::new(egui::include_image!("../../assets/icons/search.svg")).paint_at(
            ui,
            Rect::from_center_size(
                response.rect.left_center() + egui::vec2(17., 0.),
                Vec2::splat(16.),
            ),
        );
        if !search.is_empty() {
            let icon_size = 19.;
            let rect = Rect::from_center_size(
                response.rect.right_center() - egui::vec2(12. + icon_size * 0.5, 0.),
                egui::vec2(icon_size, response.rect.height()),
            );
            let clear_label = locale::tr(ui, "Clear");
            let clear = ui
                .interact(rect, search_id.with("clear"), Sense::click())
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .action_tooltip(clear_label);
            clear.widget_info(|| {
                egui::WidgetInfo::labeled(egui::WidgetType::Button, clear.enabled(), clear_label)
            });
            if clear.clicked() {
                changed = true;
                response.surrender_focus();
                search.clear();
                ui.ctx().request_repaint();
            } else {
                egui::Image::new(egui::include_image!("../../assets/icons/clear.svg"))
                    .tint(Color32::WHITE.gamma_multiply(if clear.hovered() { 1. } else { 0.5 }))
                    .paint_at(
                        ui,
                        Rect::from_center_size(rect.center(), Vec2::splat(icon_size)),
                    );
            }
        }
        let filter = search.trim().to_lowercase();
        if changed {
            ui.data_mut(|data| data.insert_temp(search_id, search));
        }
        filter
    }
}

pub(in crate::app) fn form_text_area(value: &mut dyn egui::TextBuffer) -> egui::TextEdit<'_> {
    egui::TextEdit::multiline(value)
        .font(theme::TextRole::FormValue.font())
        .margin(egui::Margin::same(FORM_TEXT_INSET))
}

pub(in crate::app) fn edit_text(
    ui: &mut egui::Ui,
    key: impl std::hash::Hash,
    current: &str,
    widget: impl FnOnce(&mut egui::Ui, &mut String, egui::Id) -> egui::Response,
) -> Option<String> {
    let id = ui.make_persistent_id(key);
    let (original, mut draft) = ui
        .data_mut(|d| d.get_temp::<(String, String)>(id))
        .filter(|(original, _)| original == current)
        .unwrap_or_else(|| (current.into(), current.into()));
    ui_commit::prepare_editor(ui.ctx(), id);
    let response = widget(ui, &mut draft, id);
    ui_commit::track_editor(ui.ctx(), &response);
    let commit = (response.lost_focus()
        || response.has_focus() && ui.input(|i| i.key_pressed(Key::Enter)))
        && draft != current;
    ui.data_mut(|d| {
        if commit {
            d.remove::<(String, String)>(id);
        } else {
            d.insert_temp(id, (original, draft.clone()));
        }
    });
    commit.then_some(draft)
}

#[derive(Clone, Copy)]
pub(in crate::app) enum NumberStyle {
    Plain {
        placeholder: Option<&'static str>,
    },
    Float,
    FieldSlider {
        integer: bool,
        default: Option<f64>,
        min: f64,
        max: f64,
        speed: f64,
    },
    Percent,
    PercentSlider {
        min: f64,
        max: f64,
    },
    IntegerSlider {
        min: f64,
        max: f64,
        speed: f64,
        placeholder: Option<&'static str>,
    },
}

pub(in crate::app) fn step_number(ui: &mut egui::Ui, id: egui::Id, draft: &mut String) -> bool {
    if !ui.is_enabled() || !ui.memory(|memory| memory.has_focus(id)) {
        return false;
    }
    let step = ui.input_mut(|input| {
        let up = input.count_and_consume_key(egui::Modifiers::NONE, Key::ArrowUp);
        let down = input.count_and_consume_key(egui::Modifiers::NONE, Key::ArrowDown);
        up as f64 - down as f64
    });
    if step == 0. {
        return false;
    }
    let value = draft
        .trim()
        .parse::<f64>()
        .ok()
        .filter(|value| value.is_finite());
    *draft = (value.unwrap_or(0.) + step).to_string();
    true
}

pub(in crate::app) fn select_text_input(ctx: &egui::Context, id: egui::Id, text: &str) {
    use egui::text::{CCursor, CCursorRange};
    if let Some(mut state) = egui::TextEdit::load_state(ctx, id) {
        state.cursor.set_char_range(Some(CCursorRange::two(
            CCursor::new(0),
            CCursor::new(text.chars().count()),
        )));
        state.store(ctx, id);
    }
}

pub(in crate::app) fn number_input(
    ui: &mut egui::Ui,
    key: &str,
    current: &str,
    style: NumberStyle,
) -> Option<String> {
    let width = if matches!(
        style,
        NumberStyle::Plain { placeholder: None } | NumberStyle::Float
    ) {
        60.
    } else {
        90.
    };
    number_input_sized(ui, key, current, style, width)
}

pub(in crate::app) fn number_input_sized(
    ui: &mut egui::Ui,
    key: &str,
    current: &str,
    style: NumberStyle,
    width: f32,
) -> Option<String> {
    let percent = matches!(
        style,
        NumberStyle::Percent | NumberStyle::PercentSlider { .. }
    );
    let slider_bounds = match style {
        NumberStyle::PercentSlider { min, max } => Some((min, max, 0.4)),
        NumberStyle::IntegerSlider {
            min, max, speed, ..
        }
        | NumberStyle::FieldSlider {
            min, max, speed, ..
        } => Some((min, max, speed)),
        _ => None,
    };
    let slider = slider_bounds.is_some();
    let mut immediate = None;
    let mut previewing = false;
    let id = ui.make_persistent_id(key);
    let typed = edit_text(ui, key, current, |ui, draft, id| {
        let gesture = id.with("slider-start");
        let (press_origin, held, released, position) = ui.input(|input| {
            let pointer = &input.pointer;
            (
                pointer.press_origin().filter(|_| pointer.primary_pressed()),
                pointer.primary_down(),
                pointer.primary_released(),
                pointer.interact_pos(),
            )
        });
        let distance = ui
            .data(|data| data.get_temp::<f32>(gesture))
            .zip(position)
            .map_or(0., |(start, current)| current.x - start);
        let mut preview = match slider_bounds {
            Some((min, max, speed))
                if ui.is_enabled() && (held || released) && distance.abs() >= 3. =>
            {
                let start = current.parse::<f64>().unwrap_or_else(|_| match style {
                    NumberStyle::FieldSlider { default, .. } => default.unwrap_or(0.),
                    _ => 0.,
                });
                let next = start + f64::from(distance) * speed;
                let next = match style {
                    NumberStyle::FieldSlider { integer: false, .. } => (next * 20.).round() / 20.,
                    NumberStyle::FieldSlider { integer: true, .. } => next.trunc(),
                    NumberStyle::PercentSlider { .. } => (next + 0.5).floor(),
                    _ => next.floor(),
                };
                Some(next.clamp(min, max).to_string())
            }
            _ => None,
        };
        previewing = preview.is_some();
        if !previewing
            && !matches!(
                style,
                NumberStyle::Float | NumberStyle::FieldSlider { integer: false, .. }
            )
            && step_number(ui, id, draft)
        {
            immediate = Some(draft.clone());
        }
        let text = preview.as_mut().unwrap_or(draft);
        let mut edit = form_text_box(text)
            .id(id)
            .margin(egui::Margin {
                left: FORM_TEXT_INSET,
                right: if percent || slider && ui.is_enabled() {
                    22
                } else {
                    FORM_TEXT_INSET
                },
                top: 0,
                bottom: 0,
            })
            .interactive(!previewing);
        let glow = previewing.then(|| shadow(ui));
        if previewing {
            edit = edit.text_color(theme::ACCENT);
        }
        let placeholder = match style {
            NumberStyle::Plain { placeholder } | NumberStyle::IntegerSlider { placeholder, .. } => {
                placeholder
            }
            _ => None,
        };
        if let Some(placeholder) = placeholder {
            edit = edit.hint_text(locale::tr(ui, placeholder));
        } else if let NumberStyle::FieldSlider {
            default: Some(value),
            ..
        } = style
        {
            edit = edit.hint_text(value.to_string());
        }
        let response = input_help(ui.add_sized([width, 33.], edit), key);
        if slider
            && response.enabled()
            && response.is_pointer_button_down_on()
            && let Some(origin) = press_origin
        {
            ui.data_mut(|data| data.insert_temp(gesture, origin.x));
        }
        if percent || slider && response.enabled() {
            let (icon, size) = if slider && response.enabled() {
                (egui::include_image!("../../assets/icons/slide.svg"), 18.)
            } else {
                (
                    egui::include_image!("../../assets/icons/percent.svg"),
                    13.333,
                )
            };
            egui::Image::new(icon).paint_at(
                ui,
                Rect::from_center_size(
                    response.rect.right_center() - egui::vec2(4. + size / 2., 0.),
                    Vec2::splat(size),
                ),
            );
        }
        if let Some(glow) = glow {
            ui.painter().set(
                glow,
                egui::epaint::Shadow {
                    offset: [0, 0],
                    blur: 8,
                    spread: 0,
                    color: Color32::from_rgb(213, 105, 50),
                }
                .as_shape(response.rect, 0.),
            );
            let rect = response.rect.shrink(0.5);
            ui.painter().extend(egui::Shape::dashed_line(
                &[
                    rect.left_top(),
                    rect.right_top(),
                    rect.right_bottom(),
                    rect.left_bottom(),
                    rect.left_top(),
                ],
                Stroke::new(1_f32, theme::ACCENT),
                3.,
                2.,
            ));
        }
        if !held {
            ui.data_mut(|data| data.remove::<f32>(gesture));
        }
        if released && previewing {
            immediate = preview;
            ui.memory_mut(|memory| memory.surrender_focus(id));
        } else if !previewing && (response.gained_focus() || slider && response.clicked()) {
            select_text_input(ui.ctx(), id, draft);
        }
        if slider {
            response.on_hover_cursor(egui::CursorIcon::ResizeHorizontal)
        } else {
            response
        }
    });
    if immediate.is_some() {
        ui.data_mut(|data| data.remove::<(String, String)>(id));
        immediate
    } else if previewing {
        None
    } else {
        typed
    }
}

/// Keep project order within each exact tag, with untagged rows first.
pub(in crate::app) fn group_by_tags<'a>(
    rows: impl IntoIterator<Item = &'a Value>,
) -> Vec<(Option<&'a str>, Vec<&'a Value>)> {
    let mut groups = std::collections::BTreeMap::<Option<&str>, Vec<&Value>>::new();
    for row in rows {
        let mut tags = row["tags"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .peekable();
        if tags.peek().is_none() {
            groups.entry(None).or_default().push(row);
        }
        for tag in tags {
            let group = groups.entry(Some(tag)).or_default();
            // Duplicate tags on a single definition must not duplicate its row.
            if group.last().is_none_or(|last| !std::ptr::eq(*last, row)) {
                group.push(row);
            }
        }
    }
    let mut groups = groups.into_iter().collect::<Vec<_>>();
    groups.sort_by_cached_key(|(tag, _)| tag.map(str::to_lowercase));
    groups
}

pub(in crate::app) enum ListGroup {
    Palette(Color32),
    Definition,
    Tileset,
}

impl ListGroup {
    pub(in crate::app) fn header(
        self,
        ui: &mut egui::Ui,
        settings: &mut Settings,
        key: &str,
        title: &str,
    ) -> (bool, bool) {
        let (height, icon, font, color) = match self {
            Self::Palette(color) => (17., 15., 12., color),
            Self::Definition => (20., 20., 14., theme::ACCENT),
            Self::Tileset => (18., 20., 14., theme::ACCENT),
        };
        let mut open = settings.ui_state_int(key, None, 1) != 0;
        let (rect, response) = disclosure_bar(ui, open, height, icon);
        let hovered = response.hovered();
        response.widget_info(|| {
            egui::WidgetInfo::selected(
                egui::WidgetType::CollapsingHeader,
                response.enabled(),
                open,
                title,
            )
        });
        if response.clicked() {
            open = !open;
            settings.set_ui_state_int(key, None, i64::from(open));
        }
        // Tag identity is case sensitive. Match the spelling used by the palette and tag editor.
        let rect = rect.with_min_x(rect.left() + 24.);
        let font = FontId::new(font, egui::FontFamily::Name("panel-title".into()));
        let ink = if hovered { Color32::BLACK } else { color };
        let galley = if matches!(self, Self::Palette(_)) {
            let fill = disclosure_fill(hovered, open);
            truncated_galley(
                ui,
                rect.width(),
                definition_names::choice_job(ui, title, font, ink, fill),
            )
        } else {
            single_line_galley(ui, rect.width(), title, font, ink)
        };
        if paint_line(ui, rect, Align2::LEFT_CENTER, galley, ink) {
            response.choice_tooltip(title);
        }
        (open, hovered)
    }
}

fn disclosure_fill(hovered: bool, open: bool) -> Color32 {
    if hovered {
        theme::ACCENT
    } else if open {
        theme::GROUP_BAR
    } else {
        theme::LIGHT
    }
}

pub(super) fn disclosure_bar(
    ui: &mut egui::Ui,
    open: bool,
    height: f32,
    icon_size: f32,
) -> (Rect, egui::Response) {
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), height), Sense::click());
    // The source custom collapse cursor uses zoom-out as its native fallback.
    let response = response.on_hover_cursor(if open {
        egui::CursorIcon::ZoomOut
    } else {
        egui::CursorIcon::Cell
    });
    ui.painter()
        .rect_filled(rect, 0., disclosure_fill(response.hovered(), open));
    disclosure_icon(open).paint_at(
        ui,
        Rect::from_center_size(
            rect.left_center() + egui::vec2(12., 0.),
            Vec2::splat(icon_size),
        ),
    );
    (rect, response)
}

pub(in crate::app) fn disclosure_icon(open: bool) -> egui::Image<'static> {
    egui::Image::new(if open {
        egui::include_image!("../../assets/icons/expanded.svg")
    } else {
        egui::include_image!("../../assets/icons/collapsed.svg")
    })
}

pub(in crate::app) fn columns_icon(columns: usize) -> egui::Image<'static> {
    egui::Image::new(if columns == 1 {
        egui::include_image!("../../assets/icons/listView.svg")
    } else {
        egui::include_image!("../../assets/icons/gridView.svg")
    })
}

pub(in crate::app) fn palette_columns_menu(
    button: &egui::Response,
    current: usize,
) -> Option<usize> {
    columns_menu(button, current, None)
}

pub(in crate::app) fn select_picker_columns_menu(
    button: &egui::Response,
    current: usize,
    id: egui::Id,
) -> Option<usize> {
    columns_menu(button, current, Some(id))
}

fn columns_menu(
    button: &egui::Response,
    current: usize,
    picker_id: Option<egui::Id>,
) -> Option<usize> {
    let popup = egui::Popup::menu(button);
    let popup = match picker_id {
        Some(id) => popup.id(id),
        None => popup,
    };
    let help = locale::tr_ctx(&button.ctx, "Choose list or grid view");
    button.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::ComboBox, button.enabled(), help)
    });
    if !popup.is_open() && !button.clicked() {
        button.clone().action_tooltip(help);
    }
    popup
        .frame(
            egui::Frame::new()
                .fill(theme::DARK)
                .stroke(Stroke::new(1_f32, theme::LIGHT))
                .shadow(egui::Shadow {
                    offset: [0, 3],
                    blur: 10,
                    spread: 1,
                    color: Color32::from_black_alpha(180),
                }),
        )
        .show(|ui| {
            ui.spacing_mut().item_spacing.y = 0.;
            let mut choice = None;
            for columns in 1..=10 {
                if columns == 2 && picker_id.is_some() {
                    let (rect, _) = ui.allocate_exact_size(egui::vec2(158., 33.), Sense::hover());
                    ui.painter().rect_filled(rect, 0., theme::MEDIUM);
                    ui.painter().text(
                        rect.left_center() + egui::vec2(22., 0.),
                        Align2::LEFT_CENTER,
                        locale::tr(ui, "Grid view"),
                        FontId::proportional(14.),
                        Color32::WHITE,
                    );
                }
                let (rect, response) =
                    ui.allocate_exact_size(egui::vec2(158., 39.), Sense::click());
                let label = match columns {
                    1 if picker_id.is_some() => locale::tr(ui, "List view").into(),
                    1 => locale::tr(ui, "List").into(),
                    _ => locale::format(
                        ui,
                        "{columns} columns",
                        &[("columns", &columns.to_string())],
                    ),
                };
                response.widget_info(|| {
                    egui::WidgetInfo::selected(
                        egui::WidgetType::SelectableLabel,
                        response.enabled(),
                        columns == current,
                        &label,
                    )
                });
                if response.hovered() || response.has_focus() {
                    ui.painter().rect_filled(rect, 0., theme::MEDIUM);
                }
                if columns == current {
                    paint_checkmark(
                        ui.painter(),
                        Rect::from_center_size(
                            rect.left_center() + egui::vec2(12., 0.),
                            Vec2::splat(16.),
                        ),
                        theme::ACCENT,
                    );
                }
                columns_icon(columns)
                    .tint(Color32::from_gray(180))
                    .paint_at(
                        ui,
                        Rect::from_center_size(
                            rect.left_center() + egui::vec2(31., 0.),
                            Vec2::splat(17.),
                        ),
                    );
                ui.painter().text(
                    rect.left_center() + egui::vec2(50., 0.),
                    Align2::LEFT_CENTER,
                    label.to_uppercase(),
                    FontId::proportional(14.),
                    theme::ACCENT,
                );
                if columns < 10 {
                    ui.painter().hline(
                        rect.x_range(),
                        rect.bottom(),
                        Stroke::new(1_f32, theme::MEDIUM),
                    );
                }
                if response.clicked() {
                    choice = Some(columns);
                }
            }
            if choice.is_some() {
                ui.close();
            }
            choice
        })
        .and_then(|menu| menu.inner)
}

pub(in crate::app) fn pivot_grid(ui: &mut egui::Ui, pivot: [f64; 2]) -> Option<[f64; 2]> {
    pivot_grid_sized(ui, pivot, 20.)
}

pub(super) fn pivot_grid_sized(ui: &mut egui::Ui, pivot: [f64; 2], cell: f32) -> Option<[f64; 2]> {
    let (grid, _) = ui.allocate_exact_size(Vec2::splat(cell * 3.), Sense::hover());
    let mut selected = None;
    for y in 0..3 {
        for x in 0..3 {
            let ratio = [f64::from(x) * 0.5, f64::from(y) * 0.5];
            let rect = Rect::from_min_size(
                grid.min + egui::vec2(x as f32 * cell, y as f32 * cell),
                Vec2::splat(cell),
            );
            ui.painter().rect_filled(
                rect,
                0.,
                if pivot == ratio {
                    theme::ACCENT
                } else {
                    theme::MEDIUM
                },
            );
            ui.painter().rect_stroke(
                rect,
                0.,
                Stroke::new(1_f32, Color32::from_rgb(117, 130, 164)),
                StrokeKind::Inside,
            );
            if ui
                .interact(rect, ui.id().with(("pivot", x, y)), Sense::click())
                .clicked()
            {
                selected = Some(ratio);
            }
        }
    }
    selected
}

const HELP_CARD_MARGIN: egui::Margin = egui::Margin {
    left: 61,
    right: 11,
    top: 11,
    bottom: 11,
};

fn help_paragraph_font() -> FontId {
    FontId::new(16., egui::FontFamily::Name("panel-title".into()))
}

pub(in crate::app) fn help_paragraph(ui: &mut egui::Ui, message: &str) {
    ui.add(
        egui::Label::new(
            RichText::new(locale::tr(ui, message))
                .font(help_paragraph_font())
                .color(HELP_TEXT),
        )
        .wrap(),
    );
}

pub(in crate::app) fn help_card(
    ui: &mut egui::Ui,
    width: f32,
    height: f32,
    content: impl FnOnce(&mut egui::Ui),
) -> Rect {
    let rect = egui::Frame::new()
        .inner_margin(HELP_CARD_MARGIN)
        .show(ui, |ui| {
            ui.set_width(width - 72.);
            ui.set_min_height((height - 22.).max(0.));
            content(ui);
        })
        .response
        .rect;
    paint_help_card(ui, rect, rect.top() + 30.);
    rect
}

pub(in crate::app) fn centered_help_card(
    ui: &mut egui::Ui,
    width: f32,
    height: f32,
    message: &str,
) {
    let margin = HELP_CARD_MARGIN;
    let paragraph = ui.painter().layout(
        locale::tr(ui, message).into(),
        help_paragraph_font(),
        HELP_TEXT,
        (width - margin.sum().x).max(1.),
    );
    let height = height.max(paragraph.size().y + margin.sum().y);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, height), Sense::hover());
    paint_help_card(ui, rect, rect.center().y);
    ui.painter().galley(
        rect.left_center() + egui::vec2(f32::from(margin.left), -paragraph.size().y * 0.5),
        paragraph,
        HELP_TEXT,
    );
}

fn paint_help_card(ui: &egui::Ui, rect: Rect, icon_center_y: f32) {
    let points = [
        rect.left_top(),
        rect.right_top(),
        rect.right_bottom(),
        rect.left_bottom(),
        rect.left_top(),
    ];
    ui.painter().extend(egui::Shape::dashed_line(
        &points,
        Stroke::new(1_f32, HELP_TEXT),
        2.,
        2.,
    ));
    egui::Image::new(egui::include_image!("../../assets/icons/helpBg.svg")).paint_at(
        ui,
        Rect::from_center_size(
            egui::pos2(rect.left() + 30., icon_center_y),
            Vec2::splat(48.),
        ),
    );
}

pub(in crate::app) fn scroll_visuals(ui: &mut egui::Ui) -> egui::Visuals {
    ui.spacing_mut().scroll = theme::scroll_style();
    let content_visuals = ui.visuals().clone();
    let visuals = ui.visuals_mut();
    visuals.clip_rect_margin = 0.;
    visuals.extreme_bg_color = theme::MEDIUM;
    visuals.widgets.inactive.bg_fill = theme::GROUP_BAR;
    visuals.widgets.hovered.bg_fill = theme::TEXT;
    visuals.widgets.active.bg_fill = theme::TEXT;
    visuals.widgets.inactive.corner_radius = 0.into();
    visuals.widgets.hovered.corner_radius = 0.into();
    visuals.widgets.active.corner_radius = 0.into();
    content_visuals
}

/// Uppercase source form title and its divider.
pub(in crate::app) fn form_heading(ui: &mut egui::Ui, name: &str) {
    ui.add_space(16.);
    form_heading_line(ui, name);
    ui.add_space(8.);
}

pub(in crate::app) fn form_heading_line(ui: &mut egui::Ui, name: &str) {
    let title = RichText::new(locale::tr(ui, name).to_uppercase())
        .color(theme::ACCENT)
        .font(theme::TextRole::SectionTitle.font());
    let response = if let Some(help) = HELP["__info__"][name].as_str() {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.;
            ui.vertical(|ui| {
                ui.set_width((ui.available_width() - 32.).max(0.));
                ui.add(egui::Label::new(title).wrap());
            });
            help_badge(ui, help, false);
        })
        .response
    } else {
        ui.label(title)
    };
    ui.painter().hline(
        ui.max_rect().x_range(),
        response.rect.bottom() + 2.,
        Stroke::new(1_f32, theme::ACCENT),
    );
}

pub(in crate::app) fn form_row_left_wrapped<R>(
    ui: &mut egui::Ui,
    label: &str,
    key: &str,
    width: f32,
    body: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    form_row_inner(
        ui,
        label,
        Some(key),
        egui::vec2(width, 30.),
        FormLabel::LeftWrapped,
        body,
    )
}

/// Standard two-column property row. Pass no help key for a plain caption.
pub(in crate::app) fn form_row<'a, R>(
    ui: &mut egui::Ui,
    label: &'a str,
    key: impl Into<Option<&'a str>>,
    label_width: f32,
    body: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    form_row_inner(
        ui,
        label,
        key.into(),
        egui::vec2(label_width, 30.),
        FormLabel::Wrapped,
        body,
    )
}

pub(in crate::app) fn form_row_sized<R>(
    ui: &mut egui::Ui,
    label: &str,
    key: &str,
    label_size: Vec2,
    body: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    form_row_inner(ui, label, Some(key), label_size, FormLabel::Wrapped, body)
}

pub(in crate::app) fn form_grid_row<R>(
    ui: &mut egui::Ui,
    label: &str,
    key: &str,
    size: Vec2,
    body: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    form_row_inner(ui, label, Some(key), size, FormLabel::Grid, body)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FormLabel {
    Wrapped,
    Grid,
    LeftAligned,
    LeftWrapped,
}

fn form_row_inner<R>(
    ui: &mut egui::Ui,
    label: &str,
    key: Option<&str>,
    label_size: Vec2,
    layout: FormLabel,
    body: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    let row = |ui: &mut egui::Ui| {
        ui.spacing_mut().item_spacing.x = FORM_COLUMN_GAP;
        if layout == FormLabel::Wrapped {
            ui.spacing_mut().interact_size.y = label_size.y;
        }
        let caption = FormCaption::new(ui, label, key, label_size, layout);
        let (id, mut label_rect) = ui.allocate_space(caption.size);
        let background = caption.info.map(|_| ui.painter().add(egui::Shape::Noop));
        let width = ui.available_width();
        let value = ui.allocate_ui_with_layout(
            egui::vec2(width, caption.size.y),
            egui::Layout::left_to_right(egui::Align::Center),
            body,
        );
        // Grid labels follow the first line of compound controls such as world coordinates.
        if layout != FormLabel::Grid {
            label_rect.min.y = label_rect.top().min(value.response.rect.top());
            label_rect.max.y = label_rect.bottom().max(value.response.rect.bottom());
        }
        let response = ui.interact(label_rect, id, Sense::hover());
        if caption.paint(ui, response)
            && let Some(background) = background
        {
            let rect = Rect::from_min_size(
                value.response.rect.min,
                egui::vec2(width, value.response.rect.height()),
            );
            ui.painter().set(
                background,
                egui::Shape::rect_filled(rect, 3., theme::HELP_FILL),
            );
            ui.painter().rect_stroke(
                rect.expand(2.),
                3.,
                Stroke::new(1_f32, Color32::from_rgb(94, 171, 107)),
                egui::StrokeKind::Outside,
            );
        }
        value.inner
    };
    if layout == FormLabel::Grid {
        ui.horizontal_top(row)
    } else {
        ui.horizontal(row)
    }
    .inner
}

use std::sync::LazyLock;
static HELP: LazyLock<Value> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../assets/forms/source-help.json"))
        .expect("bundled source form help")
});
fn help_text(key: &str, label: &str) -> Option<&'static str> {
    let alias = match key {
        "editorDisplayMode" => "displayMode",
        "editorDisplayPos" => "displayPos",
        "identifier" => "eName",
        "uiColor" => "uiColor",
        "tileGridSize" => "gridSize",
        _ => key,
    };
    HELP[alias]
        .as_str()
        .or_else(|| HELP[key].as_str())
        .or_else(|| HELP[label].as_str())
}
pub(in crate::app) const FORM_COLUMN_GAP: f32 = 8.;
pub(in crate::app) const PROPERTY_LABEL_WIDTH: f32 = 124.;
pub(in crate::app) fn property_label_left_aligned(
    ui: &mut egui::Ui,
    label: &str,
    key: &str,
    width: f32,
) {
    FormCaption::new(
        ui,
        label,
        Some(key),
        egui::vec2(width, 24.),
        FormLabel::LeftAligned,
    )
    .show(ui);
}
pub(in crate::app) fn property_label_intrinsic_width(ui: &egui::Ui, label: &str, key: &str) -> f32 {
    let (_, reserve) = property_label_help(label, Some(key));
    ui.painter()
        .layout_no_wrap(
            locale::tr(ui, label).to_owned(),
            theme::TextRole::PropertyLabel.font(),
            ui.visuals().text_color(),
        )
        .size()
        .x
        + reserve
}

fn property_label_help(label: &str, key: Option<&str>) -> (Option<&'static str>, f32) {
    let info = key.and_then(|key| {
        HELP["__info__"][key]
            .as_str()
            .or_else(|| HELP["__info__"][label].as_str())
    });
    (info, if info.is_some() { 32. } else { 8. })
}

struct FormCaption<'a> {
    label: &'a str,
    key: Option<&'a str>,
    layout: FormLabel,
    info: Option<&'static str>,
    reserve: f32,
    galley: std::sync::Arc<egui::Galley>,
    size: Vec2,
}

impl<'a> FormCaption<'a> {
    fn new(
        ui: &egui::Ui,
        label: &'a str,
        key: Option<&'a str>,
        label_size: Vec2,
        layout: FormLabel,
    ) -> Self {
        let wrap = matches!(
            layout,
            FormLabel::Wrapped | FormLabel::Grid | FormLabel::LeftWrapped
        );
        let grid = layout == FormLabel::Grid;
        let left_aligned = matches!(layout, FormLabel::LeftAligned | FormLabel::LeftWrapped);
        let (info, reserve) = property_label_help(label, key);
        let width = ui.available_width().min(label_size.x);
        let text_width = (width - reserve).max(0.);
        let font = theme::TextRole::PropertyLabel.font();
        let color = if left_aligned {
            Color32::WHITE
        } else {
            ui.visuals().text_color()
        };
        let displayed = locale::tr(ui, label);
        let mut job =
            egui::text::LayoutJob::simple(displayed.to_owned(), font.clone(), color, f32::INFINITY);
        if grid {
            job.sections[0].format.line_height = Some(15.);
        }
        let single_line = ui.painter().layout_job(job.clone());
        let galley = if wrap && single_line.size().x > text_width {
            // Keep whole English words together; CJK labels can break between characters.
            job.wrap.max_width = if displayed.is_ascii() {
                displayed
                    .split_whitespace()
                    .map(|word| {
                        ui.painter()
                            .layout_no_wrap(word.to_owned(), font.clone(), color)
                            .size()
                            .x
                    })
                    .fold(text_width, f32::max)
            } else {
                text_width
            };
            if !left_aligned {
                job.halign = egui::Align::RIGHT;
            }
            ui.painter().layout_job(job)
        } else {
            single_line
        };
        let height = (galley.size().y + if grid { 4. } else { 0. }).max(label_size.y);
        Self {
            label,
            key,
            layout,
            info,
            reserve,
            galley,
            size: egui::vec2(width, height),
        }
    }

    fn show(self, ui: &mut egui::Ui) {
        let (_, response) = ui.allocate_exact_size(self.size, Sense::hover());
        self.paint(ui, response);
    }

    fn paint(self, ui: &mut egui::Ui, response: egui::Response) -> bool {
        let Self {
            label,
            key,
            layout,
            info,
            reserve,
            galley,
            ..
        } = self;
        let rect = response.rect;
        let right = rect.right() - reserve;
        let left_aligned = matches!(layout, FormLabel::LeftAligned | FormLabel::LeftWrapped);
        let position = if layout == FormLabel::LeftWrapped {
            rect.left_center() - egui::vec2(0., galley.size().y * 0.5)
        } else if left_aligned {
            rect.left_top() + egui::vec2(0., 1.)
        } else {
            egui::pos2(
                right - galley.rect.right(),
                rect.center().y - galley.size().y * 0.5,
            )
        };
        let highlighted = if let Some(help) = info {
            let badge = Rect::from_center_size(
                egui::pos2(rect.right() - 12., rect.center().y),
                egui::vec2(24., 16.),
            );
            let mut child = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(badge)
                    .layout(egui::Layout::left_to_right(egui::Align::Center)),
            );
            help_badge(&mut child, help, key == Some("simplifiedExport")).hovered()
        } else {
            if let Some(help) = key.and_then(|key| help_text(key, label)) {
                help_tooltip(response, help, false);
            }
            false
        };
        let painter = ui.painter().with_clip_rect(
            Rect::from_min_max(rect.min, egui::pos2(right, rect.bottom()))
                .intersect(ui.clip_rect()),
        );
        if highlighted && !left_aligned {
            painter.galley_with_override_text_color(position, galley, HELP_TEXT);
        } else {
            painter.galley(position, galley, ui.visuals().text_color());
        }
        highlighted
    }
}

pub(in crate::app) fn input_help(response: egui::Response, key: &str) -> egui::Response {
    if let Some(help) = HELP[key].as_str() {
        help_tooltip(response, help, false)
    } else {
        response
    }
}

pub(in crate::app) fn help_tooltip(
    response: egui::Response,
    help: &str,
    below: bool,
) -> egui::Response {
    if response.hovered() && response.ctx.input(|input| input.focused) {
        chrome::source_tooltip_popup(
            &response,
            below.then_some(egui::emath::RectAlign::BOTTOM_START),
        )
        .show(|ui| {
            let text = locale::tr(ui, help).replace("\\n", "\n");
            // Tab-separated terms share a column. Measure the translated text in the
            // actual heading font so the descriptions stay aligned at any UI scale.
            let term_width = |ui: &egui::Ui, line: &str| {
                let (term, _) = line.strip_prefix("**")?.split_once("**\t")?;
                Some(
                    ui.painter()
                        .layout_no_wrap(
                            term.to_owned(),
                            theme::TextRole::TooltipHeading.font(),
                            Color32::WHITE,
                        )
                        .size()
                        .x,
                )
            };
            let column = text
                .lines()
                .filter_map(|line| term_width(ui, line))
                .fold(0., f32::max);
            let width = if column > 0. {
                (ui.ctx().content_rect().width() - theme::TOOLTIP_PADDING.sum().x).clamp(1., 344.)
            } else {
                chrome::tooltip_text_width(ui.ctx(), 0.)
            };
            ui.set_max_width(width);
            ui.spacing_mut().item_spacing.y = 0.;
            for (row, paragraph) in text.lines().enumerate() {
                let term = term_width(ui, paragraph);
                if row > 0 {
                    ui.add_space(if term.is_some() { 2. } else { 7. });
                }
                let mut job = egui::text::LayoutJob::default();
                for (index, part) in paragraph.split("**").enumerate() {
                    let bold = index % 2 == 1;
                    let (part, indent) = match (term, part.strip_prefix('\t')) {
                        (Some(width), Some(rest)) => (rest, column - width + 14.),
                        _ => (part, 0.),
                    };
                    job.append(
                        part,
                        indent,
                        egui::TextFormat {
                            font_id: if bold {
                                theme::TextRole::TooltipHeading.font()
                            } else {
                                theme::TextRole::TooltipBody.font()
                            },
                            color: if bold { Color32::WHITE } else { HELP_TEXT },
                            ..Default::default()
                        },
                    );
                }
                ui.add(egui::Label::new(job).wrap());
            }
        });
    }
    response
}

fn help_badge(ui: &mut egui::Ui, help: &str, below: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(24., 16.), Sense::hover());
    let hovered = response.hovered();
    ui.painter().rect_filled(
        rect,
        8.,
        if hovered {
            HELP_TEXT
        } else {
            Color32::from_rgba_unmultiplied(84, 93, 115, 115)
        },
    );
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        "?",
        FontId::new(12., egui::FontFamily::Name("heading".into())),
        if hovered {
            Color32::WHITE
        } else {
            Color32::from_rgba_unmultiplied(30, 34, 41, 115)
        },
    );
    help_tooltip(
        response.on_hover_cursor(egui::CursorIcon::Help),
        help,
        below,
    )
}

pub(super) fn field_instance_label(
    ui: &mut egui::Ui,
    name: &str,
    response: egui::Response,
    definition: &Value,
    using_default: bool,
    has_error: bool,
) -> egui::Response {
    let rect = response.rect;
    let help = definition["doc"].as_str();
    let reserve = if help.is_some() { 40. } else { 8. };
    let mut label = RichText::new(name).color(theme::TEXT);
    if has_error {
        label = label.color(Color32::from_rgb(255, 163, 134));
    } else if using_default {
        label = label.italics().color(theme::TEXT.gamma_multiply(0.9));
    }
    let galley = egui::WidgetText::from(label).into_galley(
        ui,
        Some(egui::TextWrapMode::Truncate),
        (rect.width() - reserve).max(0.),
        theme::TextRole::PropertyLabel.font(),
    );
    let truncated = galley.elided;
    ui.painter().galley(
        Align2::RIGHT_CENTER
            .anchor_size(rect.right_center() - egui::vec2(reserve, 0.), galley.size())
            .min,
        galley,
        theme::TEXT,
    );
    let help_hovered = if let Some(help) = help {
        let badge = Rect::from_center_size(
            rect.right_center() - egui::vec2(20., 0.),
            egui::vec2(24., 16.),
        );
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(badge));
        help_badge(&mut child, help, false).hovered()
    } else {
        false
    };
    // The help badge sits inside the clickable label. Give it sole ownership of its tooltip.
    if help_hovered {
        response
    } else if definition_names::display_name(definition).is_some() {
        response.choice_tooltip(definition_names::choice(definition, name))
    } else if truncated {
        response.detail_tooltip(name)
    } else {
        response
    }
}

pub(in crate::app) fn menu_trigger(ui: &egui::Ui, button: egui::Response, open: bool, label: &str) {
    let button = button.on_hover_cursor(egui::CursorIcon::PointingHand);
    let focused = open || button.has_focus();
    let border = if focused {
        theme::ACCENT
    } else {
        Color32::from_black_alpha(51)
    };
    ui.painter().rect(
        button.rect,
        2.,
        Color32::from_black_alpha(if focused || button.hovered() { 128 } else { 26 }),
        Stroke::new(1_f32, border),
        egui::StrokeKind::Inside,
    );
    let icon = if open {
        egui::include_image!("../../assets/icons/contextMenuOpen.svg")
    } else {
        egui::include_image!("../../assets/icons/contextMenu.svg")
    };
    let side = button.rect.size().min_elem().min(24.);
    egui::Image::new(icon).paint_at(
        ui,
        Rect::from_center_size(button.rect.center(), Vec2::splat(side)),
    );
    let label = locale::tr(ui, label);
    button.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, button.enabled(), label)
    });
    if !open {
        button.action_tooltip(label);
    }
}

pub(in crate::app) use crate::app::context_menu::{
    context_menu_frame, context_menu_item, context_submenu, literal_menu_item, paint_menu_row,
};

pub(super) const FORM_OPTION_HIGHLIGHT: Color32 = Color32::from_rgb(30, 144, 255);

fn select_chevron(ui: &egui::Ui, center: egui::Pos2, color: Color32) {
    ui.painter().add(egui::Shape::line(
        vec![
            center + egui::vec2(-3., -1.5),
            center + egui::vec2(0., 1.5),
            center + egui::vec2(3., -1.5),
        ],
        Stroke::new(1.5_f32, color),
    ));
}

fn form_combo(salt: impl std::hash::Hash) -> egui::ComboBox {
    egui::ComboBox::from_id_salt(salt).popup_style(egui::style::StyleModifier::new(|style| {
        style.spacing.menu_margin = egui::Margin::ZERO;
        style
            .text_styles
            .insert(egui::TextStyle::Button, theme::TextRole::FormValue.font());
        let visuals = &mut style.visuals;
        visuals.window_fill = theme::LIGHT;
        visuals.window_stroke = Stroke::new(1_f32, Color32::from_gray(118));
        visuals.menu_corner_radius = 2.into();
        visuals.popup_shadow = egui::epaint::Shadow::NONE;
        visuals.override_text_color = None;
        visuals.selection.bg_fill = FORM_OPTION_HIGHLIGHT;
        visuals.selection.stroke.color = Color32::WHITE;
        visuals.widgets.inactive.fg_stroke.color = theme::ACCENT;
        for state in [&mut visuals.widgets.hovered, &mut visuals.widgets.active] {
            state.weak_bg_fill = FORM_OPTION_HIGHLIGHT;
            state.fg_stroke.color = Color32::WHITE;
        }
    }))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::app) enum FormSelectAppearance {
    Normal,
    Guided(&'static str),
    Unassigned,
    Required,
}

pub(in crate::app) fn select_navigation(
    ui: &egui::Ui,
    searchable: bool,
    extra_key: impl Fn(Key) -> bool,
) -> Vec<Key> {
    ui.input_mut(|input| {
        let mut keys = Vec::new();
        input.events.retain(|event| {
            let egui::Event::Key {
                key,
                modifiers,
                pressed: true,
                ..
            } = event
            else {
                return true;
            };
            let modifiers_match = match key {
                Key::ArrowLeft | Key::ArrowRight | Key::ArrowUp | Key::ArrowDown if searchable => {
                    modifiers.is_none()
                }
                _ => modifiers.matches_logically(egui::Modifiers::NONE),
            };
            if modifiers_match
                && (matches!(key, Key::ArrowUp | Key::ArrowDown | Key::Enter) || extra_key(*key))
            {
                keys.push(*key);
                false
            } else {
                true
            }
        });
        keys
    })
}

fn tab_leaves_select(ctx: &egui::Context) -> bool {
    ctx.input(|input| {
        input.events.iter().any(|event| {
            matches!(event,
                egui::Event::Key { key: Key::Tab, pressed: true, modifiers, .. }
                if *modifiers == egui::Modifiers::NONE || *modifiers == egui::Modifiers::SHIFT
            )
        })
    })
}

fn select_highlight(keys: &[Key], mut index: usize, last: usize) -> (usize, bool) {
    for key in keys {
        index = match key {
            Key::ArrowUp => index.saturating_sub(1),
            Key::ArrowDown => (index + 1).min(last),
            Key::Home => 0,
            Key::End => last,
            Key::Enter => return (index, true),
            _ => index,
        };
    }
    (index, false)
}

/// Limit the field to the standard combo width when a row also has sibling controls.
pub(super) fn inline_select<R>(ui: &mut egui::Ui, body: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let width = ui.spacing().combo_width.min(ui.available_width()).max(40.);
    ui.allocate_ui(egui::vec2(width, 30.), body).inner
}

/// Show translated labels for fixed project values, returning the stored key on change.
pub(in crate::app) fn form_choice<'key, 'label>(
    ui: &mut egui::Ui,
    salt: impl std::hash::Hash + Copy,
    height: f32,
    current: &str,
    mut choices: impl Iterator<Item = (&'key str, &'label str)> + Clone,
) -> Option<&'key str> {
    let index = choices.clone().position(|(key, _)| key == current);
    let rows: Vec<_> = choices
        .clone()
        .map(|(_, label)| (locale::tr(ui, label), None))
        .collect();
    let title = index.map_or(current, |index| rows[index].0);
    let picked = form_select(
        ui,
        salt,
        height,
        &rows,
        index,
        title,
        FormSelectAppearance::Normal,
    )?;
    choices
        .nth(picked)
        .map(|(key, _)| key)
        .filter(|&key| key != current)
}

#[derive(Clone, Copy)]
pub(in crate::app) struct FormSelectOption<'a> {
    pub(super) label: &'a str,
    pub(super) heading: Option<&'a str>,
    pub(super) enabled: bool,
}

impl<'a> From<(&'a str, Option<&'a str>)> for FormSelectOption<'a> {
    fn from((label, heading): (&'a str, Option<&'a str>)) -> Self {
        Self {
            label,
            heading,
            enabled: true,
        }
    }
}

impl<'a> From<(&'a str, bool)> for FormSelectOption<'a> {
    fn from((label, enabled): (&'a str, bool)) -> Self {
        Self {
            label,
            heading: None,
            enabled,
        }
    }
}

// Keep option indices independent of the extra visual rows that group headings occupy.
// Flat, indexed lists have no metadata allocations and only format the visible labels.
struct SelectHeading<'a> {
    row: usize,
    option: usize,
    title: &'a str,
}

struct SelectRows<'f, 'a> {
    count: usize,
    label: &'f dyn Fn(usize) -> Cow<'a, str>,
    headings: Vec<SelectHeading<'a>>,
    disabled: Vec<usize>,
}

impl<'f, 'a> SelectRows<'f, 'a> {
    fn flat(count: usize, label: &'f dyn Fn(usize) -> Cow<'a, str>) -> Self {
        Self {
            count,
            label,
            headings: Vec::new(),
            disabled: Vec::new(),
        }
    }

    fn enabled(&self, index: usize) -> bool {
        index < self.count && self.disabled.binary_search(&index).is_err()
    }

    fn navigate(&self, current: Option<usize>, keys: &[Key]) -> (Option<usize>, bool) {
        if self.disabled.is_empty() {
            let last = self.count.saturating_sub(1);
            let (index, enter) = select_highlight(keys, current.unwrap_or(0).min(last), last);
            return ((index < self.count).then_some(index), enter);
        }
        let enabled = |&i: &usize| self.enabled(i);
        let first = || (0..self.count).find(enabled);
        let Some(mut index) = current.filter(enabled).or_else(first) else {
            return (None, false);
        };
        for key in keys {
            index = match key {
                Key::ArrowUp => (0..index).rfind(enabled),
                Key::ArrowDown => (index + 1..self.count).find(enabled),
                Key::Home => first(),
                Key::End => (0..self.count).rfind(enabled),
                Key::Enter => return (Some(index), true),
                _ => None,
            }
            .unwrap_or(index);
        }
        (Some(index), false)
    }

    fn row(&self, index: usize) -> usize {
        index + self.headings.partition_point(|h| h.option <= index)
    }

    fn option_at(&self, row: usize) -> Option<usize> {
        let group = self.headings.partition_point(|h| h.row < row);
        if self.headings.get(group).is_some_and(|h| h.row == row) {
            return None;
        }
        let index = row - group;
        self.enabled(index).then_some(index)
    }
}

/// A flat menu whose labels can be expensive. Resolve just the current title and
/// the viewport, even when keyboard navigation jumps directly to the last row.
pub(in crate::app) fn indexed_form_select<'a>(
    ui: &mut egui::Ui,
    salt: impl std::hash::Hash + Copy,
    height: f32,
    count: usize,
    current: Option<usize>,
    placeholder: &str,
    label: impl Fn(usize) -> Cow<'a, str>,
) -> Option<usize> {
    let current = current.filter(|&i| i < count);
    let title = current.map(&label);
    show_form_select(
        ui,
        salt,
        height,
        SelectRows::flat(count, &label),
        current,
        title.as_deref().unwrap_or(placeholder),
        FormSelectAppearance::Normal,
    )
}

/// Options can introduce group headings or remain visible while unavailable.
pub(in crate::app) fn form_select<'a>(
    ui: &mut egui::Ui,
    salt: impl std::hash::Hash + Copy,
    height: f32,
    options: &[impl Copy + Into<FormSelectOption<'a>>],
    current: Option<usize>,
    name: &str,
    appearance: FormSelectAppearance,
) -> Option<usize> {
    let label = |i: usize| Cow::Borrowed(options[i].into().label);
    let mut rows = SelectRows::flat(options.len(), &label);
    for (i, option) in options.iter().copied().enumerate() {
        let option = option.into();
        if let Some(heading) = option.heading {
            rows.headings.push(SelectHeading {
                row: i + rows.headings.len(),
                option: i,
                title: heading,
            });
        }
        if !option.enabled {
            rows.disabled.push(i);
        }
    }
    show_form_select(ui, salt, height, rows, current, name, appearance)
}

fn show_form_select(
    ui: &mut egui::Ui,
    salt: impl std::hash::Hash + Copy,
    height: f32,
    rows: SelectRows<'_, '_>,
    current: Option<usize>,
    name: &str,
    appearance: FormSelectAppearance,
) -> Option<usize> {
    let id = ui.make_persistent_id(egui::Id::new(salt));
    let mut selected = None;
    let highlighted_id = id.with("highlighted");
    let open = egui::ComboBox::is_open(ui.ctx(), id);
    let mut highlighted = current;
    let mut keyboard_moved = false;
    if open && tab_leaves_select(ui.ctx()) {
        egui::Popup::close_all(ui.ctx());
    } else if open {
        highlighted = ui.data(|data| data.get_temp(highlighted_id)).or(current);
        let keys = select_navigation(ui, false, |key| matches!(key, Key::Home | Key::End));
        if !keys.is_empty() {
            let (next, enter) = rows.navigate(highlighted, &keys);
            highlighted = next;
            keyboard_moved = keys[0] != Key::Enter;
            if enter && highlighted.is_some() {
                selected = highlighted;
                egui::Popup::close_all(ui.ctx());
            }
        }
    }
    let previous_style = ui.style().clone();
    let font = theme::TextRole::FormValue.font();
    let text_height = ui.fonts_mut(|fonts| fonts.row_height(&font));
    let spacing = ui.spacing_mut();
    spacing.interact_size.y = height;
    let padding_y = ((height - text_height.max(spacing.icon_width)) * 0.5)
        .floor()
        .max(0.);
    spacing.button_padding = egui::vec2(f32::from(FORM_TEXT_INSET), padding_y);
    let inactive = !open && !ui.memory(|memory| memory.has_focus(id));
    let invalid = inactive && appearance == FormSelectAppearance::Required;
    let striped = inactive && appearance == FormSelectAppearance::Unassigned;
    if striped {
        let rect = Rect::from_min_size(
            ui.available_rect_before_wrap().min,
            egui::vec2(ui.available_width(), height),
        );
        ui.painter().rect_filled(rect, 3., theme::LIGHT);
        let interior = rect.shrink(1.);
        egui::Image::new(egui::include_image!("../../assets/img/stripes.png"))
            .texture_options(egui::TextureOptions::NEAREST_REPEAT)
            .uv(Rect::from_min_size(egui::Pos2::ZERO, interior.size() / 8.))
            .paint_at(ui, interior);
    }
    let widgets = &mut ui.visuals_mut().widgets;
    for (style, border) in [
        (&mut widgets.inactive, theme::GROUP_BAR),
        (&mut widgets.hovered, Color32::WHITE),
        (&mut widgets.active, Color32::WHITE),
        (&mut widgets.open, Color32::WHITE),
    ] {
        style.weak_bg_fill = if invalid {
            Color32::from_rgb(121, 17, 5)
        } else if striped {
            Color32::TRANSPARENT
        } else {
            theme::LIGHT
        };
        style.bg_stroke = Stroke::new(
            1_f32,
            if invalid {
                Color32::from_rgb(227, 77, 0)
            } else {
                border
            },
        );
        style.fg_stroke.color = Color32::WHITE;
        style.expansion = 0.;
        style.corner_radius = 3.into();
    }
    const ROW_HEIGHT: f32 = 17.;
    let row_count = rows.count + rows.headings.len();
    let screen = ui.ctx().content_rect();
    let field_width = ui.available_width();
    let max_menu_width = field_width
        .max(ui.spacing().menu_width)
        .min((ui.clip_rect().intersect(screen).width() - 2.).max(0.));
    let anchor = ui.next_widget_position().y;
    let available = (anchor - screen.top()).max(screen.bottom() - anchor - height) - 2.;
    let popup_height = (row_count as f32 * ROW_HEIGHT).clamp(ROW_HEIGHT, available.max(ROW_HEIGHT));
    let ink = ui
        .visuals()
        .override_text_color
        .unwrap_or(Color32::PLACEHOLDER);
    let title =
        |ui: &egui::Ui| definition_names::choice_job(ui, name, font.clone(), ink, theme::LIGHT);
    let menu = form_combo(salt)
        .width(field_width)
        .height(popup_height)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .truncate()
        .icon(|ui, rect, visuals, _| select_chevron(ui, rect.center(), visuals.text_color()))
        .selected_text(title(ui))
        .show_ui(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.;
            if !highlighted.is_some_and(|i| rows.enabled(i)) {
                highlighted = (0..rows.count).find(|&i| rows.enabled(i));
            }
            let start = ui.next_widget_position();
            if let Some(pointer) = ui.input(|input| {
                input
                    .pointer
                    .hover_pos()
                    .filter(|_| input.pointer.is_moving())
            }) && ui.clip_rect().contains(pointer)
                && pointer.y >= start.y
                && let Some(index) = rows.option_at(((pointer.y - start.y) / ROW_HEIGHT) as usize)
            {
                highlighted = Some(index);
            }

            // ComboBox already supplies a ScrollArea. Keep its full height and scroll to
            // the logical target even when that row is outside this frame's viewport.
            let y = |row: usize| start.y + row as f32 * ROW_HEIGHT;
            if (keyboard_moved || !open)
                && let Some(index) = highlighted
            {
                let target = Rect::from_min_size(
                    egui::pos2(start.x, y(rows.row(index))),
                    egui::vec2(1., ROW_HEIGHT),
                );
                ui.scroll_to_rect_animation(target, None, egui::style::ScrollAnimation::none());
            }
            let clip = ui.clip_rect();
            let first = (((clip.top() - start.y) / ROW_HEIGHT).floor() as usize).min(row_count);
            let last = (((clip.bottom() - start.y) / ROW_HEIGHT).ceil() as usize).min(row_count);
            let mut width = ui.available_width();
            let mut caption = |text: egui::WidgetText, left: f32| {
                let galley = truncated_galley(ui, max_menu_width - left - 9., text);
                width = width.max(left + galley.size().x + 9.);
                galley
            };
            let mut group = rows.headings.partition_point(|h| h.row < first);
            let visible: Vec<_> = (first..last)
                .map(|row| {
                    let index = row - group;
                    if let Some(heading) = rows.headings.get(group)
                        && heading.row == row
                    {
                        group += 1;
                        let title =
                            RichText::new(heading.title).font(theme::TextRole::OptionTitle.font());
                        return (None, 11., caption(title.into(), 11.));
                    }
                    let indent = if group == 0 { 9. } else { 30. };
                    let fill = if Some(index) == highlighted {
                        FORM_OPTION_HIGHLIGHT
                    } else {
                        theme::LIGHT
                    };
                    let job = definition_names::choice_job(
                        ui,
                        &(rows.label)(index),
                        font.clone(),
                        Color32::PLACEHOLDER,
                        fill,
                    );
                    (Some(index), indent, caption(job.into(), indent))
                })
                .collect();
            // A scrolled popup must not change width as differently sized rows appear.
            ui.set_min_width(if row_count as f32 * ROW_HEIGHT > popup_height {
                max_menu_width
            } else {
                width.min(max_menu_width)
            });
            ui.set_height(row_count as f32 * ROW_HEIGHT);
            ui.skip_ahead_auto_ids(first);
            ui.add_space(first as f32 * ROW_HEIGHT);
            for (index, indent, label) in visible {
                let enabled = index.is_some_and(|i| rows.enabled(i));
                let (rect, response) = ui.allocate_exact_size(
                    egui::vec2(ui.available_width(), ROW_HEIGHT),
                    if enabled {
                        Sense::click()
                    } else {
                        Sense::hover()
                    },
                );
                let active = enabled && index == highlighted;
                if index.is_some() {
                    response.widget_info(|| {
                        egui::WidgetInfo::selected(
                            egui::WidgetType::SelectableLabel,
                            enabled && ui.is_enabled(),
                            active,
                            label.text(),
                        )
                    });
                }
                let painter = ui.painter_at(rect);
                if active {
                    painter.rect_filled(rect, 0., FORM_OPTION_HIGHLIGHT);
                }
                if enabled && response.clicked() {
                    selected = index;
                    ui.close();
                } else if label.elided {
                    response.choice_tooltip(label.text());
                }
                let color = if index.is_none() || active {
                    Color32::WHITE
                } else if enabled {
                    theme::ACCENT
                } else {
                    theme::TEXT
                };
                painter.galley(
                    rect.left_center() + egui::vec2(indent, -label.size().y * 0.5),
                    label,
                    color,
                );
            }
            if let Some(index) = highlighted {
                ui.data_mut(|data| data.insert_temp(highlighted_id, index));
            }
        });
    if !open && menu.inner.is_some() {
        menu.response.request_focus();
    }
    if menu.response.has_focus() {
        let menu_open = egui::ComboBox::is_open(ui.ctx(), id);
        ui.memory_mut(|m| {
            m.set_focus_lock_filter(
                id,
                egui::EventFilter {
                    vertical_arrows: menu_open,
                    escape: menu_open,
                    ..Default::default()
                },
            );
        });
    }
    if menu.inner.is_none() && menu.response.hovered() {
        let spacing = ui.spacing();
        let text_width = menu.response.rect.width()
            - 2. * spacing.button_padding.x
            - spacing.icon_width
            - spacing.icon_spacing;
        let title = ui.painter().layout_job(title(ui));
        let clipped = title.size().x > text_width;
        if let FormSelectAppearance::Guided(help) = appearance {
            let help = locale::tr(ui, help);
            if clipped {
                menu.response.choice_tooltip(format!("{name}\n{help}"));
            } else {
                menu.response.action_tooltip(help);
            }
        } else if clipped {
            menu.response.choice_tooltip(name);
        }
    }
    ui.set_style(previous_style);
    selected
}

/// Only existing atlas IDs are valid here. Unlike the definition picker, these
/// fields cannot create an embedded tileset.
pub(in crate::app) fn tileset_uid_select(
    ui: &mut egui::Ui,
    salt: impl std::hash::Hash + Copy,
    project: &Project,
    current: i64,
    allow_default: bool,
) -> Option<i64> {
    let placeholder = locale::tr(
        ui,
        if allow_default {
            "Choose tileset"
        } else {
            "Select tileset"
        },
    );
    let default_label = locale::tr(ui, "None / use default");
    let fallback = locale::tr(ui, "Tileset");
    let tilesets = canvas::values(&project.json["defs"]["tilesets"]);
    let offset = usize::from(allow_default);
    let index = if current == -1 {
        None
    } else {
        tilesets
            .iter()
            .position(|d| d["uid"] == current)
            .map(|i| i + offset)
    };
    let picked = indexed_form_select(
        ui,
        salt,
        30.,
        tilesets.len() + offset,
        index,
        placeholder,
        |i| match i.checked_sub(offset) {
            None => default_label.into(),
            Some(i) => definition_names::choice(&tilesets[i], fallback),
        },
    )?;
    let next = match picked.checked_sub(offset) {
        None => -1,
        Some(i) => tilesets[i]["uid"].as_i64()?,
    };
    (next != current).then_some(next)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::app) enum TilesetChoice {
    Unassigned,
    Existing(i64),
    EmbeddedIcons,
}

pub(super) const EMBEDDED_ICONS_LABEL: &str = if MAC_APP_STORE {
    "⚙ Level Creator icons"
} else {
    "⚙ Internal icons"
};

pub(super) const EMBEDDED_TILESETS_LABEL: &str = if MAC_APP_STORE {
    "Integrated Level Creator tilesets"
} else {
    "Integrated LDtk tilesets"
};

type GroupedTilesetChoice<'a> = (TilesetChoice, (Cow<'a, str>, Option<&'a str>));

pub(super) fn grouped_tileset_choices<'a>(
    ui: &egui::Ui,
    tilesets: &'a [Value],
) -> Vec<GroupedTilesetChoice<'a>> {
    let internal_icons = locale::tr(ui, EMBEDDED_ICONS_LABEL);
    let groups = group_by_tags(tilesets.iter().filter(|tileset| tileset["uid"].is_i64()));
    let single_group = groups.len() == 1;
    let mut candidates = Vec::new();
    for (tag, choices) in groups {
        let heading = if single_group {
            locale::tr(ui, "All tilesets")
        } else {
            tag.unwrap_or_else(|| locale::tr(ui, "Untagged"))
        };
        for (index, tileset) in choices.into_iter().enumerate() {
            let uid = tileset["uid"]
                .as_i64()
                .expect("filtered to tilesets with a UID");
            let label = if tileset["embedAtlas"] == "LdtkIcons"
                && definition_names::display_name(tileset).is_none()
            {
                Cow::Borrowed(internal_icons)
            } else {
                definition_names::choice(tileset, locale::tr(ui, "Tileset"))
            };
            candidates.push((
                TilesetChoice::Existing(uid),
                (label, (index == 0).then_some(heading)),
            ));
        }
    }
    if !tilesets
        .iter()
        .any(|tileset| tileset["embedAtlas"] == "LdtkIcons")
    {
        candidates.push((
            TilesetChoice::EmbeddedIcons,
            (
                Cow::Borrowed(internal_icons),
                Some(locale::tr(ui, EMBEDDED_TILESETS_LABEL)),
            ),
        ));
    }
    candidates
}

pub(super) fn tileset_picker(
    ui: &mut egui::Ui,
    width: f32,
    tilesets: &[Value],
    current: Option<i64>,
    placeholder: &str,
    required: bool,
) -> Option<TilesetChoice> {
    let salt = ("form-tileset", placeholder);
    let placeholder = locale::tr(ui, placeholder);
    let mut candidates = vec![(
        TilesetChoice::Unassigned,
        (Cow::Borrowed(placeholder), None),
    )];
    candidates.extend(grouped_tileset_choices(ui, tilesets));
    let selection = current.map_or(TilesetChoice::Unassigned, TilesetChoice::Existing);
    let index = candidates
        .iter()
        .position(|(choice, _)| *choice == selection);
    let options: Vec<_> = candidates
        .iter()
        .map(|(_, (label, heading))| (label.as_ref(), *heading))
        .collect();
    let title = index.map_or(placeholder, |i| options[i].0);
    let appearance = if required {
        FormSelectAppearance::Required
    } else if current.is_none() {
        FormSelectAppearance::Unassigned
    } else {
        FormSelectAppearance::Normal
    };
    let width = width.max(40.);
    ui.allocate_ui_with_layout(
        egui::vec2(width, 29.),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.set_max_width(width);
            form_select(ui, salt, 29., &options, index, title, appearance)
        },
    )
    .inner
    .map(|index| candidates[index].0)
    .filter(|choice| *choice != selection)
}

pub(in crate::app) fn select_popup(
    response: &egui::Response,
    id: egui::Id,
    selected: usize,
    options: &[(impl AsRef<str>, Color32)],
) -> Option<usize> {
    select_popup_with_max_width(
        response,
        id,
        selected,
        options,
        response.ctx.content_rect().width(),
    )
}

pub(in crate::app) fn select_popup_with_max_width(
    response: &egui::Response,
    id: egui::Id,
    selected: usize,
    options: &[(impl AsRef<str>, Color32)],
    max_width: f32,
) -> Option<usize> {
    select_popup_contents(
        response,
        id,
        selected,
        options,
        |(name, color)| (name.as_ref(), *color, None),
        false,
        max_width,
    )
    .map(|(index, _)| index)
}

pub(in crate::app) fn paint_select_button(
    ui: &egui::Ui,
    rect: Rect,
    response: &egui::Response,
    open: bool,
    title: &str,
    compact_title: Option<&str>,
) {
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::ComboBox, response.enabled(), title)
    });
    ui.painter().rect(
        rect,
        3.,
        theme::LIGHT,
        Stroke::new(
            1_f32,
            if open || response.hovered() || response.has_focus() {
                Color32::WHITE
            } else {
                theme::GROUP_BAR
            },
        ),
        StrokeKind::Inside,
    );
    let text_rect = rect
        .shrink2(egui::vec2(f32::from(FORM_TEXT_INSET), 0.))
        .with_max_x(rect.right() - 18.);
    let color = ui.visuals().text_color();
    let caption = |text| {
        let job = definition_names::choice_job(
            ui,
            text,
            theme::TextRole::FormValue.font(),
            color,
            theme::LIGHT,
        );
        truncated_galley(ui, text_rect.width(), job)
    };
    let mut galley = caption(title);
    if galley.elided {
        if let Some(short) = compact_title.filter(|short| *short != title) {
            galley = caption(short);
        }
        if !open && !response.clicked() {
            response.clone().choice_tooltip(title);
        }
    }
    paint_line(ui, text_rect, Align2::LEFT_CENTER, galley, color);
    let arrow = rect.right_center() - egui::vec2(8., 0.);
    select_chevron(ui, arrow, color);
}

pub(in crate::app) fn searchable_select(
    ui: &mut egui::Ui,
    salt: impl std::hash::Hash,
    width: f32,
    title: &str,
    selected: usize,
    options: &[&str],
) -> Option<(usize, bool)> {
    let trigger = ui.next_auto_id();
    let id = trigger.with(salt);
    if egui::Popup::is_id_open(ui.ctx(), id) && tab_leaves_select(ui.ctx()) {
        // Traverse from the form field before egui registers it, even when its search box has focus.
        ui.memory_mut(|m| m.request_focus(trigger));
    }
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, 30.), Sense::click());
    paint_select_button(
        ui,
        rect,
        &response,
        egui::Popup::is_id_open(ui.ctx(), id),
        title,
        None,
    );
    select_popup_contents(
        &response,
        id,
        selected,
        options,
        |&label| (label, theme::ACCENT, None),
        true,
        ui.ctx().content_rect().width(),
    )
}

pub(in crate::app) const PICKER_TEXT_ROW_HEIGHT: f32 = 27.;

pub(in crate::app) fn no_search_matches(ui: &mut egui::Ui, width: f32) {
    let text = RichText::new(locale::tr(ui, "No matches"))
        .font(theme::TextRole::FormValue.font())
        .color(theme::TEXT);
    ui.add_sized(
        [width, PICKER_TEXT_ROW_HEIGHT],
        egui::Label::new(text).selectable(false).truncate(),
    );
}

pub(super) fn select_popup_contents<T>(
    response: &egui::Response,
    id: egui::Id,
    selected: usize,
    options: &[T],
    row: impl Fn(&T) -> (&str, Color32, Option<&str>),
    searchable: bool,
    max_width: f32,
) -> Option<(usize, bool)> {
    let last_option = options.len().checked_sub(1)?;
    let ctx = &response.ctx;
    if !response.enabled() {
        egui::Popup::close_id(ctx, id);
        return None;
    }
    let open = egui::Popup::is_id_open(ctx, id);
    if open && tab_leaves_select(ctx) {
        egui::Popup::close_id(ctx, id);
        return None;
    }
    let cursor_id = id.with("highlighted");
    let search_id = id.with("search");
    let keyboard_session = id.with("keyboard-opened");
    let pointer_click = response.clicked_by(egui::PointerButton::Primary);
    let keyboard_open = !open && response.clicked() && !pointer_click;
    if !open {
        ctx.data_mut(|data| {
            data.remove::<usize>(cursor_id);
            data.remove::<String>(search_id);
            if keyboard_open {
                data.insert_temp(keyboard_session, true);
            } else {
                data.remove::<bool>(keyboard_session);
            }
        });
    }
    let mut choice = None;
    let popup = egui::Popup::menu(response)
        .id(id)
        .open_memory((keyboard_open || pointer_click).then_some(egui::SetOpenCommand::Toggle))
        .width(response.rect.width())
        .frame(egui::Frame::new().fill(theme::LIGHT));
    let popup = if searchable {
        popup
            .anchor(response.rect.left_top())
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .frame(context_menu_frame(&ctx.style()).fill(theme::LIGHT))
    } else {
        popup
    };
    popup.show(|ui| {
        if searchable {
            // The popup remembers its filtered height. Let the full list grow back around its anchor.
            let screen = ctx.content_rect();
            let anchor = response.rect.top();
            let available = (screen.bottom() - anchor).max(anchor - screen.top());
            ui.set_max_height((available - 2.).max(0.));
        } else if !open {
            response.request_focus();
        }
        let pointer_moved = ui.input(|input| input.pointer.delta() != Vec2::ZERO);
        let (font, highlight, ink) = if searchable {
            (
                theme::TextRole::FormValue.font(),
                FORM_OPTION_HIGHLIGHT,
                Color32::WHITE,
            )
        } else {
            (FontId::proportional(14.667), theme::ACCENT, Color32::BLACK)
        };
        let caption = |ui: &egui::Ui, label: &str, color, fill| {
            definition_names::choice_job(ui, label, font.clone(), color, fill)
        };
        let width = options
            .iter()
            .map(&row)
            .map(|(label, color, _)| {
                ui.painter()
                    .layout_job(caption(ui, label, color, theme::LIGHT))
                    .size()
                    .x
                    + 16.
            })
            .fold(response.rect.width(), f32::max)
            .min(max_width.min(ctx.content_rect().width()));

        let mut navigation = select_navigation(ui, searchable, |key| {
            (!searchable && matches!(key, Key::Home | Key::End))
                || (keyboard_open && key == Key::Space)
        });
        if keyboard_open
            && let Some(activation) = navigation
                .iter()
                .position(|key| matches!(key, Key::Enter | Key::Space))
        {
            navigation.drain(..=activation);
        }
        // egui queues directional focus before widgets consume the arrow keys.
        if navigation
            .iter()
            .any(|key| matches!(key, Key::ArrowUp | Key::ArrowDown))
            && !ui.input(|i| i.key_pressed(Key::Tab))
        {
            ui.memory_mut(|m| m.move_focus(egui::FocusDirection::None));
        }
        let mut search = String::new();
        let mut reveal_cursor = !open || !navigation.is_empty();
        if searchable {
            search = ui
                .data(|data| data.get_temp::<String>(search_id))
                .unwrap_or_default();
            let was_filtered = !search.trim().is_empty();
            let edit = ui.add_sized(
                [width, 34.],
                form_text_box(&mut search)
                    .id(search_id)
                    .hint_text(locale::tr(ui, "Search")),
            );
            if !open {
                edit.request_focus();
            }
            if edit.changed() {
                reveal_cursor = true;
                ui.data_mut(|data| {
                    if was_filtered && search.trim().is_empty() {
                        data.remove::<usize>(cursor_id);
                    }
                    data.insert_temp(search_id, search.clone());
                });
            }
        }
        let search = search.trim().to_lowercase();
        let visible = options
            .iter()
            .map(&row)
            .enumerate()
            .filter_map(|(index, (label, _, _))| {
                if search.is_empty() {
                    return Some(index);
                }
                let label = label.to_lowercase();
                let mut label_chars = label.chars();
                search
                    .chars()
                    .all(|needle| label_chars.by_ref().any(|ch| ch == needle))
                    .then_some(index)
            })
            .collect::<Vec<_>>();
        let Some(last) = visible.len().checked_sub(1) else {
            no_search_matches(ui, width);
            return;
        };
        let previous = ui
            .data(|data| data.get_temp::<usize>(cursor_id))
            .unwrap_or(selected)
            .min(last_option);
        let index = visible
            .iter()
            .position(|&index| index == previous)
            .unwrap_or(0);
        let (index, confirm) = select_highlight(&navigation, index, last);
        let mut cursor = visible[index];
        reveal_cursor |= cursor != previous;
        if confirm {
            choice = Some((cursor, true));
            ui.close();
        }
        egui::ScrollArea::vertical()
            .max_height(250.)
            .animated(false)
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.;
                for index in visible {
                    let (label, color, detail) = row(&options[index]);
                    let (rect, option) = ui.allocate_exact_size(
                        egui::vec2(
                            width,
                            if searchable {
                                PICKER_TEXT_ROW_HEIGHT
                            } else {
                                32.
                            },
                        ),
                        Sense::click(),
                    );
                    option.widget_info(|| {
                        egui::WidgetInfo::selected(
                            egui::WidgetType::SelectableLabel,
                            true,
                            index == selected,
                            label,
                        )
                    });
                    if index == cursor && reveal_cursor {
                        option.scroll_to_me(None);
                    }
                    if !reveal_cursor && pointer_moved && option.hovered() {
                        cursor = index;
                    }
                    let highlighted = index == cursor;
                    let (color, fill) = if highlighted {
                        ui.painter().rect_filled(rect, 0., highlight);
                        (ink, highlight)
                    } else {
                        (color, theme::LIGHT)
                    };
                    let rect = rect.shrink2(egui::vec2(8., 0.));
                    let galley =
                        truncated_galley(ui, rect.width(), caption(ui, label, color, fill));
                    let elided = paint_line(ui, rect, Align2::LEFT_CENTER, galley, color);
                    if let Some(text) = detail.or(elided.then_some(label)) {
                        option.clone().choice_tooltip(text);
                    }
                    if option.clicked() {
                        choice = Some((index, false));
                        ui.close();
                    }
                }
            });
        ui.data_mut(|data| data.insert_temp(cursor_id, cursor));
    });
    if (choice.is_some_and(|(_, keyboard)| keyboard)
        || (open && ctx.input(|i| i.key_pressed(Key::Escape))))
        && !egui::Popup::is_id_open(ctx, id)
        && ctx
            .data(|data| data.get_temp::<bool>(keyboard_session))
            .unwrap_or(false)
    {
        response.request_focus();
    }
    choice
}

pub(in crate::app) fn disabled_hatch(ui: &egui::Ui, rect: Rect) {
    egui::Image::new(egui::include_image!("../../assets/img/stripesLight.png"))
        .texture_options(egui::TextureOptions::NEAREST_REPEAT)
        .uv(Rect::from_min_size(egui::Pos2::ZERO, rect.size() / 8.))
        .paint_at(ui, rect);
}

pub(in crate::app) fn decorate(ui: &egui::Ui, response: &egui::Response) {
    let rect = response.rect;
    if !response.enabled() {
        disabled_hatch(ui, rect);
        ui.painter().rect_stroke(
            rect,
            2.,
            Stroke::new(1_f32, Color32::from_rgb(115, 127, 157)),
            StrokeKind::Inside,
        );
        return;
    }
    ui.painter().rect_stroke(
        rect.shrink(0.5),
        0.,
        Stroke::new(1_f32, Color32::from_white_alpha(56)),
        StrokeKind::Inside,
    );
    ui.painter().line_segment(
        [
            rect.left_bottom() - egui::vec2(0., 1.),
            rect.right_bottom() - egui::vec2(0., 1.),
        ],
        Stroke::new(2_f32, Color32::from_black_alpha(77)),
    );
}
fn shadow(ui: &mut egui::Ui) -> egui::layers::ShapeIdx {
    ui.painter().add(egui::Shape::Noop)
}
fn finish(ui: &egui::Ui, index: egui::layers::ShapeIdx, response: &egui::Response) {
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if response.enabled() {
        ui.painter().set(
            index,
            egui::epaint::Shadow {
                offset: [0, 2],
                blur: 2,
                spread: 0,
                color: Color32::from_black_alpha(77),
            }
            .as_shape(response.rect, 0.),
        );
    }
    decorate(ui, response);
}
pub(in crate::app) fn button(
    ui: &mut egui::Ui,
    label: impl Into<egui::WidgetText>,
) -> egui::Response {
    let index = shadow(ui);
    let response = ui.button(locale::widget(ui, label.into()));
    finish(ui, index, &response);
    response
}
pub(in crate::app) fn small_button(
    ui: &mut egui::Ui,
    label: impl Into<egui::WidgetText>,
) -> egui::Response {
    let index = shadow(ui);
    let response = ui.small_button(locale::widget(ui, label.into()));
    finish(ui, index, &response);
    response
}
pub(in crate::app) fn add_sized_button(
    ui: &mut egui::Ui,
    size: impl Into<Vec2>,
    button: impl egui::Widget,
) -> egui::Response {
    let index = shadow(ui);
    let response = ui.add_sized(size, button);
    finish(ui, index, &response);
    response
}

pub(in crate::app) fn colored_button(
    ui: &mut egui::Ui,
    size: impl Into<Vec2>,
    button: egui::Button<'_>,
    fill: Color32,
) -> egui::Response {
    // add_sized creates a child Ui, so the palette stays local to this button.
    add_sized_button(ui, size, |ui: &mut egui::Ui| {
        let enabled = ui.is_enabled();
        let widgets = &mut ui.visuals_mut().widgets;
        widgets.inactive.weak_bg_fill = if enabled { fill } else { theme::DARK };
        for state in [&mut widgets.hovered, &mut widgets.active] {
            state.weak_bg_fill = theme::button::hover(fill);
            state.expansion = 0.;
        }
        ui.add(button)
    })
}

pub(in crate::app) const FORM_ICON_SIZE: f32 = 30.;

pub(in crate::app) fn form_icon_button(
    ui: &mut egui::Ui,
    icon: egui::ImageSource<'static>,
    label: &str,
    enabled: bool,
) -> egui::Response {
    sized_icon_button(
        ui,
        icon.into(),
        locale::tr(ui, label),
        Vec2::splat(FORM_ICON_SIZE),
        None,
        enabled,
    )
}

pub(in crate::app) fn icon_button(
    ui: &mut egui::Ui,
    icon: impl Into<egui::Image<'static>>,
    label: &str,
    size: impl Into<Vec2>,
    fill: Color32,
) -> egui::Response {
    let label = locale::tr(ui, label);
    sized_icon_button(ui, icon.into(), label, size.into(), Some(fill), true).action_tooltip(label)
}

fn sized_icon_button(
    ui: &mut egui::Ui,
    icon: egui::Image<'static>,
    label: &str,
    size: Vec2,
    fill: Option<Color32>,
    enabled: bool,
) -> egui::Response {
    let response = ui
        .add_enabled_ui(enabled, |ui| {
            ui.spacing_mut().button_padding = egui::vec2(3., 2.);
            // Button::image caps the icon at the surrounding text's font size.
            let button =
                egui::Button::new(icon.fit_to_exact_size(Vec2::splat(16.))).corner_radius(2.);
            colored_button(ui, size, button, fill.unwrap_or(theme::MEDIUM))
        })
        .inner;
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, response.enabled(), label)
    });
    response
}

pub(in crate::app) fn copy_iid_button(ui: &mut egui::Ui, iid: &str, help: &str, size: Vec2) {
    let icon = egui::Image::new(egui::include_image!("../../assets/icons/copy.svg"))
        .fit_to_exact_size(Vec2::splat(20.));
    let label = locale::tr(ui, help);
    let response =
        colored_button(ui, size, egui::Button::new(icon), theme::LIGHT).action_tooltip(label);
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, response.enabled(), label)
    });
    if response.clicked() {
        ui.ctx().copy_text(iid.to_owned());
    }
}

pub(in crate::app) fn underlined_link(label: egui::Label) -> impl egui::Widget {
    move |ui: &mut egui::Ui| {
        let (pos, galley, response) = label.sense(Sense::click()).layout_in_ui(ui);
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Link, ui.is_enabled(), galley.text())
        });
        if ui.is_rect_visible(response.rect) {
            let underline = Stroke::new(1_f32, theme::ACCENT);
            if ui.style().interaction.selectable_labels {
                egui::text_selection::LabelSelectionState::label_text_selection(
                    ui,
                    &response,
                    pos,
                    galley,
                    theme::ACCENT,
                    underline,
                );
            } else {
                ui.painter().add(
                    egui::epaint::TextShape::new(pos, galley, theme::ACCENT)
                        .with_underline(underline),
                );
            }
        }
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    }
}

pub(in crate::app) fn hyperlink(ui: &mut egui::Ui, label: &str, url: &str) -> egui::Response {
    let label = egui::Label::new(locale::tr(ui, label)).wrap();
    let response = ui.add(underlined_link(label));
    if response.clicked_with_open_in_background() {
        ui.ctx().open_url(egui::OpenUrl::new_tab(url));
    } else if response.clicked() {
        ui.ctx().open_url(egui::OpenUrl::same_tab(url));
    }
    if ui.style().url_in_tooltip {
        response.detail_tooltip(url)
    } else {
        response
    }
}

pub(in crate::app) fn form_help_link(ui: &mut egui::Ui, width: f32, label: &str, url: &str) {
    ui.scope(|ui| {
        let normal = Color32::from_rgb(73, 141, 85);
        let hover = Color32::from_rgb(94, 171, 107);
        ui.spacing_mut().button_padding = egui::vec2(8., 2.);
        let widgets = &mut ui.visuals_mut().widgets;
        for (style, fill) in [
            (&mut widgets.inactive, normal),
            (&mut widgets.hovered, hover),
            (&mut widgets.active, hover),
        ] {
            style.weak_bg_fill = fill;
            style.bg_stroke = Stroke::NONE;
            style.corner_radius = 0.into();
        }
        let title = locale::tr(ui, label);
        let response = add_sized_button(
            ui,
            [width, 22.],
            egui::Button::new(RichText::new(title).color(Color32::WHITE).size(14.667)).truncate(),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .detail_tooltip(url);
        response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Link, true, title));
        if response.clicked() || response.middle_clicked() {
            ui.ctx().open_url(egui::OpenUrl::new_tab(url));
        }
    });
}
pub(in crate::app) fn add_enabled_button(
    ui: &mut egui::Ui,
    enabled: bool,
    button: egui::Button<'_>,
) -> egui::Response {
    let index = shadow(ui);
    let response = ui.add_enabled(enabled, button);
    finish(ui, index, &response);
    response
}
pub(in crate::app) const CHECKBOX_WIDTH: f32 = 24.;

pub(in crate::app) fn checkbox(ui: &mut egui::Ui, value: &mut bool, label: &str) -> egui::Response {
    checkbox_with_help(ui, value, label, label)
}

pub(in crate::app) fn checkbox_with_help(
    ui: &mut egui::Ui,
    value: &mut bool,
    label: &str,
    key: &str,
) -> egui::Response {
    let response = literal_checkbox(ui, value, locale::tr(ui, label));
    if let Some(help) = help_text(key, label) {
        help_tooltip(response, help, false)
    } else {
        response
    }
}

/// Use for project data such as enum identifiers, which may also be translation keys.
pub(in crate::app) fn literal_checkbox(
    ui: &mut egui::Ui,
    value: &mut bool,
    label: &str,
) -> egui::Response {
    let size = Vec2::splat(CHECKBOX_WIDTH);
    let icon = egui::Id::new("check-box");
    let caption = if label.contains(definition_names::ID_SEPARATOR) {
        definition_names::choice_text(ui, label).into()
    } else {
        egui::WidgetText::from(label)
    };
    let layout = egui::AtomLayout::new((egui::Atom::custom(icon, size), caption))
        .sense(Sense::click())
        .min_size(Vec2::splat(ui.spacing().interact_size.y))
        .fallback_text_color(ui.visuals().strong_text_color())
        .show(ui);
    let rect = layout.rect(icon);
    let mut response = layout.response;
    if response.clicked() {
        *value = !*value;
        response.mark_changed();
    }
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Checkbox, ui.is_enabled(), *value, label)
    });
    if let Some(rect) = rect {
        let blue = Color32::from_rgb(0, 117, 255);
        let (fill, edge) = if *value {
            (blue, blue)
        } else {
            (Color32::WHITE, Color32::GRAY)
        };
        ui.painter()
            .rect(rect, 2., fill, Stroke::new(1_f32, edge), StrokeKind::Inside);
        if *value {
            paint_checkmark(ui.painter(), rect, Color32::WHITE);
        }
        if !response.enabled() {
            disabled_hatch(ui, rect);
        } else if response.hovered() || response.has_focus() {
            ui.painter().rect_stroke(
                rect,
                2.,
                Stroke::new(1_f32, theme::ACCENT),
                StrokeKind::Outside,
            );
        }
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

pub(in crate::app) fn paint_checkmark(painter: &egui::Painter, rect: Rect, ink: Color32) {
    let point = |x, y| rect.min + egui::vec2(x, y) * (rect.width() / CHECKBOX_WIDTH);
    painter.add(egui::Shape::line(
        vec![point(4., 11.5), point(9.75, 17.25), point(20., 4.75)],
        Stroke::new(rect.width() * 0.15, ink),
    ));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tileset_choices_keep_distinct_ids_for_duplicate_names_and_fall_back_when_blank() {
        let ctx = egui::Context::default();
        let tilesets = serde_json::json!([
            {"uid":1, "identifier":"East", "levelEditor":{"displayName":"矿井"}},
            {"uid":2, "identifier":"West", "levelEditor":{"displayName":"矿井"}},
            {"uid":3, "identifier":"Sky", "levelEditor":{"displayName":"  "}}
        ]);
        theme::configure(&ctx);
        let output = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let tilesets = tilesets.as_array().unwrap();
                let choices = grouped_tileset_choices(ui, tilesets);
                for (id, expected) in [
                    (1, "矿井 ·\u{2009}East"),
                    (2, "矿井 ·\u{2009}West"),
                    (3, "Sky"),
                ] {
                    assert!(choices.iter().any(|(choice, (label, _))| *choice
                        == TilesetChoice::Existing(id)
                        && label == expected));
                }
                assert!(
                    choices
                        .iter()
                        .any(|(choice, _)| *choice == TilesetChoice::EmbeddedIcons)
                );
                tileset_picker(ui, 210., tilesets, Some(1), "Choose tileset", false);
            });
        });
        let caption = output
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == "矿井 ·\u{2009}East" => {
                    Some(&t.galley.job)
                }
                _ => None,
            })
            .expect("selected tileset");
        let name = &caption.sections[0].format;
        let id = &caption.sections.last().unwrap().format;
        assert!(id.font_id.size < name.font_id.size);
        assert_ne!(id.color, name.color);
    }

    #[test]
    fn compact_icons_stay_centered_at_the_same_size_in_small_text_rows() {
        let ctx = egui::Context::default();
        theme::configure(&ctx);
        let mut buttons = Vec::new();
        let output = ctx.run(egui::RawInput::default(), |ctx| {
            buttons.clear();
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.style_mut().override_font_id = Some(FontId::proportional(10.));
                ui.horizontal(|ui| {
                    let icon = egui::include_image!("../../assets/icons/refresh.svg");
                    let restart = form_icon_button(ui, icon.clone(), "Restart", false);
                    let reload =
                        icon_button(ui, icon, "Manually reload file", [23., 24.], theme::MEDIUM);
                    assert!(!restart.enabled() && reload.enabled());
                    assert_eq!(restart.rect.size(), Vec2::splat(30.));
                    assert_eq!(reload.rect.size(), egui::vec2(23., 24.));
                    buttons.extend([restart.rect, reload.rect]);
                });
            });
        });
        for button in buttons {
            assert!(
                output.shapes.iter().any(|shape| matches!(&shape.shape,
                    egui::Shape::Rect(rect) if rect.fill_texture_id() != egui::TextureId::default()
                        && rect.rect.size() == Vec2::splat(16.)
                        && rect.rect.center().distance(button.center()) <= 1.
                )),
                "missing centered icon in {button:?}"
            );
        }
    }

    fn property_label(ui: &mut egui::Ui, label: &str, key: &str) {
        FormCaption::new(
            ui,
            label,
            Some(key),
            egui::vec2(PROPERTY_LABEL_WIDTH, 30.),
            FormLabel::Wrapped,
        )
        .show(ui);
    }

    #[test]
    fn single_line_captions_respect_the_cell_and_parent_clip() {
        let ctx = egui::Context::default();
        theme::configure(&ctx);
        let name = "长名称 Mixed atlas identifier";
        let cell = Rect::from_min_size(egui::pos2(20., 20.), egui::vec2(54., 30.));
        let visible = cell.with_max_x(cell.right() - 4.);
        let out = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.set_clip_rect(visible);
                assert!(single_line_text(
                    ui,
                    cell,
                    Align2::CENTER_CENTER,
                    name,
                    theme::TextRole::FormValue.font(),
                    theme::TEXT
                ));
            });
        });
        let (shape, text) = out
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(text) if text.galley.text() == name => Some((s, text)),
                _ => None,
            })
            .unwrap();
        assert_eq!(shape.clip_rect, visible);
        assert_eq!(text.galley.rows.len(), 1);
        assert!(text.galley.size().x <= cell.width());
        assert!((text.pos + text.galley.size() * 0.5).distance(cell.center()) < 1.);
    }

    #[test]
    fn standard_form_rows_wrap_and_center_in_both_languages() {
        let ctx = egui::Context::default();
        for language in [
            locale::Language::English,
            locale::Language::SimplifiedChinese,
        ] {
            theme::configure_for_language(&ctx, language == locale::Language::SimplifiedChinese);
            locale::set(&ctx, language);
            for width in [240., 62.] {
                let mut control = Rect::NOTHING;
                let mut label = String::new();
                let output = ctx.run(egui::RawInput::default(), |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        label = locale::tr(ui, "Display in editor").to_owned();
                        form_row(ui, "Display in editor", "editorDisplayMode", width, |ui| {
                            control = ui
                                .add_sized([100., 46.], form_text_box(&mut String::new()))
                                .rect;
                        });
                    });
                });
                let text = output
                    .shapes
                    .iter()
                    .find_map(|s| match &s.shape {
                        egui::Shape::Text(t) if t.galley.text().replace('\n', " ") == label => {
                            Some(t)
                        }
                        _ => None,
                    })
                    .unwrap();
                assert_eq!(
                    text.galley.rows.len() > 1,
                    width < 100.,
                    "{label} at {width}"
                );
                let bounds = text.galley.rect.translate(text.pos.to_vec2());
                assert!(
                    (bounds.center().y - control.center().y).abs() <= 1.,
                    "{label} at {width}: {bounds:?}, {control:?}"
                );
                assert!(bounds.right() < control.left());
            }
        }
    }

    #[test]
    fn wrapped_form_labels_center_on_the_control_at_different_widths() {
        let ctx = egui::Context::default();
        theme::configure(&ctx);
        let label = "Display the selected value in the editor";
        for width in [310., 90.] {
            let mut control = Rect::NOTHING;
            let output = ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    form_row_sized(
                        ui,
                        label,
                        "editorDisplayMode",
                        egui::vec2(width, 32.),
                        |ui| {
                            control = form_combo("display")
                                .selected_text("Replace entity tile")
                                .show_ui(ui, |_| {})
                                .response
                                .rect;
                        },
                    );
                });
            });
            let text = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(t) if t.galley.text().replace('\n', " ") == label => Some(t),
                    _ => None,
                })
                .unwrap();
            if width < 100. {
                assert!(text.galley.rows.len() >= 3);
            } else {
                assert_eq!(text.galley.rows.len(), 1);
            }
            let bounds = text.galley.rect.translate(text.pos.to_vec2());
            assert!(
                (bounds.center().y - control.center().y).abs() <= 1.,
                "{bounds:?} vs {control:?}"
            );
        }
    }

    #[test]
    fn checkboxes_translate_tool_labels_and_keep_project_values_literal() {
        let ctx = egui::Context::default();
        theme::configure(&ctx);
        locale::set(&ctx, locale::Language::SimplifiedChinese);
        let mut literal_value = false;
        let mut render = |input, focus: bool| {
            ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    checkbox(ui, &mut false, "Array");
                    let response = literal_checkbox(ui, &mut literal_value, "Array");
                    if focus {
                        response.request_focus();
                    }
                });
            })
        };
        let output = render(egui::RawInput::default(), true);
        for expected in ["数组", "Array"] {
            assert!(output.shapes.iter().any(|shape| {
                matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text() == expected)
            }), "missing checkbox label {expected}");
        }
        let _ = render(
            egui::RawInput {
                events: vec![egui::Event::Key {
                    key: Key::Space,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }],
                ..Default::default()
            },
            false,
        );
        assert!(literal_value, "Space must toggle the focused checkbox");
    }

    #[test]
    fn truncated_project_field_name_has_a_shared_tooltip_with_literal_text() {
        let ctx = egui::Context::default();
        theme::configure(&ctx);
        locale::set(&ctx, locale::Language::SimplifiedChinese);
        ctx.style_mut(|style| {
            style.interaction.tooltip_delay = 0.;
            style.animation_time = 0.;
        });
        let name = r"**Example** field\nwith literal markers";
        let pointer = egui::pos2(45., 20.);
        let mut output = egui::FullOutput::default();
        for frame in 0..5 {
            output = ctx.run(
                egui::RawInput {
                    events: vec![egui::Event::PointerMoved(pointer)],
                    time: Some(f64::from(frame) * 0.25),
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        let (_, response) =
                            ui.allocate_exact_size(egui::vec2(72., 24.), Sense::click());
                        field_instance_label(ui, name, response, &Value::Null, false, false);
                    });
                },
            );
        }
        fn contains_tooltip_background(shape: &egui::Shape) -> bool {
            match shape {
                egui::Shape::Rect(rect) => rect.fill == Color32::from_rgb(60, 97, 72),
                egui::Shape::Vec(shapes) => shapes.iter().any(contains_tooltip_background),
                _ => false,
            }
        }
        assert!(output.shapes.iter().any(|shape| {
            matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text() == name)
        }));
        assert!(
            output
                .shapes
                .iter()
                .any(|shape| contains_tooltip_background(&shape.shape))
        );
    }

    #[test]
    fn elided_label_reveals_its_literal_name_in_a_wrapped_tooltip() {
        let long_name = "**Willow** Lake ".repeat(12);
        for (name, needs_tip) in [("Tree", false), (long_name.as_str(), true)] {
            let ctx = egui::Context::default();
            theme::configure(&ctx);
            ctx.style_mut(|style| {
                style.interaction.tooltip_delay = 0.;
                style.animation_time = 0.;
            });
            let mut output = egui::FullOutput::default();
            for frame in 0..5 {
                output = ctx.run(
                    egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(240., 400.),
                        )),
                        events: vec![egui::Event::PointerMoved(egui::pos2(18., 17.))],
                        time: Some(f64::from(frame) * 0.25),
                        ..Default::default()
                    },
                    |ctx| {
                        egui::CentralPanel::default().show(ctx, |ui| {
                            ui.set_width(70.);
                            truncated_label(ui, name);
                        });
                    },
                );
            }
            let tip = output.shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Text(text)
                    if text.galley.text() == name
                        && text.galley.job.sections[0].format.color == theme::HELP_TEXT =>
                {
                    Some(text)
                }
                _ => None,
            });
            assert_eq!(tip.is_some(), needs_tip);
            if let Some(tip) = tip {
                assert!(tip.galley.rows.len() > 1);
                assert!(tip.pos.x >= 0. && tip.pos.x + tip.galley.rect.right() <= 240.);
            }
        }
    }

    #[test]
    fn centered_help_card_keeps_wrapped_text_centered_as_the_card_grows() {
        let ctx = egui::Context::default();
        theme::configure(&ctx);
        let message = "Project settings may affect compatibility with older game APIs.";
        for (width, wraps) in [(720., false), (215., true)] {
            let mut card = Rect::NOTHING;
            let output = ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    card = ui
                        .scope(|ui| centered_help_card(ui, width, 56., message))
                        .response
                        .rect;
                });
            });
            let paragraph = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.text() == message => Some(text),
                    _ => None,
                })
                .unwrap();
            let rect = Rect::from_min_size(paragraph.pos, paragraph.galley.size());
            assert_eq!(paragraph.galley.rows.len() > 1, wraps);
            assert_eq!(card.height() > 56., wraps);
            assert!((rect.center().y - card.center().y).abs() < 0.5);
            assert!((rect.top() - card.top()) >= 11.);
            assert!((card.bottom() - rect.bottom()) >= 11.);
        }
    }

    #[test]
    fn identifier_help_reserves_file_naming_for_levels() {
        for label in [
            "Identifier",
            "Enum identifier",
            "Field identifier",
            "Level identifier",
        ] {
            let info = property_label_help(label, Some("identifier")).0.unwrap();
            assert_eq!(
                info.contains("level file name"),
                label == "Level identifier",
                "{label}"
            );
        }
    }

    #[test]
    fn guide_grid_color_has_its_own_help_badge() {
        let (info, _) = property_label_help("Guide grid color", Some("Guide grid color"));
        assert!(info.unwrap().contains("background color"));
    }

    #[test]
    fn bundled_form_help_has_simplified_chinese_translations() {
        let ctx = egui::Context::default();
        locale::set(&ctx, locale::Language::SimplifiedChinese);
        let messages = HELP
            .as_object()
            .unwrap()
            .values()
            .chain(HELP["__info__"].as_object().unwrap().values())
            .filter_map(Value::as_str)
            .filter(|message| !message.is_empty());
        let mut missing = messages
            .filter(|message| locale::tr_ctx(&ctx, message) == *message)
            .collect::<Vec<_>>();
        missing.sort_unstable();
        missing.dedup();
        assert!(missing.is_empty(), "untranslated form help: {missing:#?}");
    }

    #[test]
    fn tab_leaves_open_selects_without_committing_the_highlight() {
        for picker in ["grouped", "plain", "searchable"] {
            for reverse in [false, true] {
                let ctx = egui::Context::default();
                theme::configure(&ctx);
                let draw = |events, modifiers| {
                    let mut neighbors = [egui::Id::NULL; 2];
                    let mut clicked = [false; 2];
                    let _ = ctx.run(
                        egui::RawInput {
                            events,
                            modifiers,
                            ..Default::default()
                        },
                        |ctx| {
                            egui::CentralPanel::default().show(ctx, |ui| {
                                let before = ui.button("Previous field");
                                let choice = match picker {
                                    "grouped" => form_select(
                                        ui,
                                        "terrain",
                                        29.,
                                        &[("Grass", Some("Terrain")), ("Snow", None)],
                                        Some(0),
                                        "Grass",
                                        FormSelectAppearance::Normal,
                                    ),
                                    "plain" => select_popup(
                                        &ui.button("Grass"),
                                        egui::Id::new("terrain"),
                                        0,
                                        &[("Grass", theme::TEXT), ("Snow", theme::TEXT)],
                                    ),
                                    _ => searchable_select(
                                        ui,
                                        "terrain",
                                        160.,
                                        "Grass",
                                        0,
                                        &["Grass", "Snow"],
                                    )
                                    .map(|(i, _)| i),
                                };
                                assert_eq!(
                                    choice, None,
                                    "{picker} committed an unconfirmed choice"
                                );
                                let after = ui.button("Next field");
                                neighbors = [before.id, after.id];
                                clicked = [before.clicked(), after.clicked()];
                            });
                        },
                    );
                    (neighbors, clicked)
                };
                let key = |key, modifiers| {
                    draw(
                        vec![egui::Event::Key {
                            key,
                            physical_key: None,
                            pressed: true,
                            repeat: false,
                            modifiers,
                        }],
                        modifiers,
                    )
                };
                let none = egui::Modifiers::NONE;
                let (neighbors, _) = draw(vec![], none);
                key(Key::Tab, none);
                key(Key::Tab, none);
                key(Key::Enter, none);
                for mouse in [false, true] {
                    if mouse {
                        let pos = ctx.read_response(neighbors[0]).unwrap().rect.left_bottom()
                            + egui::vec2(10., 12.);
                        for pressed in [true, false] {
                            draw(
                                vec![
                                    egui::Event::PointerMoved(pos),
                                    egui::Event::PointerButton {
                                        pos,
                                        button: egui::PointerButton::Primary,
                                        pressed,
                                        modifiers: none,
                                    },
                                ],
                                none,
                            );
                        }
                    }
                    assert!(
                        egui::Popup::is_any_open(&ctx),
                        "open {picker}, mouse={mouse}"
                    );
                    draw(vec![], none);
                    if picker == "searchable" {
                        draw(vec![egui::Event::Text("Sn".into())], none);
                    }
                    key(Key::ArrowDown, none);
                    key(
                        Key::Tab,
                        if reverse {
                            egui::Modifiers::SHIFT
                        } else {
                            none
                        },
                    );
                    assert!(
                        !egui::Popup::is_any_open(&ctx),
                        "{picker} stayed open after Tab"
                    );
                    draw(vec![], none);
                    let target = usize::from(!reverse);
                    assert!(
                        ctx.memory(|m| m.has_focus(neighbors[target])),
                        "{picker} reverse={reverse} mouse={mouse}"
                    );
                    assert!(
                        key(Key::Enter, none).1[target],
                        "activate the adjacent field"
                    );
                }
            }
        }
    }

    #[test]
    fn select_popup_keyboard_activation_returns_to_the_trigger() {
        for searchable in [false, true] {
            let ctx = egui::Context::default();
            let id = egui::Id::new("terrain-menu");
            let frame = |keys: &[Key]| {
                let mut choice = None;
                let mut trigger = egui::Id::NULL;
                let _ = ctx.run(
                    egui::RawInput {
                        events: keys
                            .iter()
                            .map(|&key| egui::Event::Key {
                                key,
                                physical_key: None,
                                pressed: true,
                                repeat: false,
                                modifiers: Default::default(),
                            })
                            .collect(),
                        ..Default::default()
                    },
                    |ctx| {
                        egui::CentralPanel::default().show(ctx, |ui| {
                            let button = ui.button("Terrain");
                            trigger = button.id;
                            choice = select_popup_contents(
                                &button,
                                id,
                                0,
                                &["Grass", "Snow"],
                                |&label| (label, theme::TEXT, None),
                                searchable,
                                160.,
                            );
                            let _ = ui.button("Next field");
                        });
                    },
                );
                (trigger, choice)
            };
            let (trigger, _) = frame(&[]);
            frame(&[Key::Tab]);
            assert!(ctx.memory(|m| m.has_focus(trigger)));
            assert_eq!(frame(&[Key::Enter]).1, None, "opening must not commit");
            assert!(egui::Popup::is_id_open(&ctx, id));
            frame(&[]);
            frame(&[Key::ArrowDown]);
            let expected_focus = if searchable {
                id.with("search")
            } else {
                trigger
            };
            assert!(
                ctx.memory(|m| m.has_focus(expected_focus)),
                "navigation keeps focus"
            );
            assert_eq!(frame(&[Key::Escape]).1, None);
            assert!(!egui::Popup::is_id_open(&ctx, id));
            frame(&[]);
            assert!(ctx.memory(|m| m.has_focus(trigger)), "cancel returns focus");
            frame(&[Key::Space]);
            frame(&[]);
            assert_eq!(frame(&[Key::ArrowDown, Key::Enter]).1, Some((1, true)));
            frame(&[]);
            assert!(
                ctx.memory(|m| m.has_focus(trigger)),
                "confirm returns focus"
            );
        }
    }

    #[test]
    fn clicking_popup_search_keeps_it_open_and_an_outside_click_focuses_its_target() {
        let ctx = egui::Context::default();
        let id = egui::Id::new("terrain-menu");
        let mut note = String::new();
        let outside = egui::Id::new("note");
        let mut frame = |events| {
            let mut trigger = Rect::NOTHING;
            let mut choice = None;
            let _ = ctx.run(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        ui.horizontal(|ui| {
                            let button = ui.button("Terrain");
                            trigger = button.rect;
                            choice = select_popup_contents(
                                &button,
                                id,
                                0,
                                &["Grass", "Snow"],
                                |&label| (label, theme::TEXT, None),
                                true,
                                160.,
                            );
                            ui.add(egui::TextEdit::singleline(&mut note).id(outside));
                        });
                    });
                },
            );
            assert_eq!(choice, None);
            trigger
        };
        let trigger = frame(vec![]);
        let mut click = |pos| {
            for pressed in [true, false] {
                frame(vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: Default::default(),
                    },
                ]);
            }
            frame(vec![]);
        };
        click(trigger.center());
        let search = id.with("search");
        click(ctx.read_response(search).unwrap().rect.center());
        assert!(
            egui::Popup::is_id_open(&ctx, id),
            "editing the query keeps the menu open"
        );
        assert!(ctx.memory(|m| m.has_focus(search)));
        click(ctx.read_response(outside).unwrap().rect.right_center() - egui::vec2(8., 0.));
        assert!(!egui::Popup::is_id_open(&ctx, id));
        assert!(ctx.memory(|m| m.has_focus(outside)));
    }

    #[test]
    fn long_select_menus_keep_the_current_row_in_view_on_open_and_after_search() {
        for searchable in [false, true] {
            let options: Vec<_> = (0..40).map(|i| format!("Terrain {i:02}")).collect();
            let ctx = egui::Context::default();
            theme::configure(&ctx);
            let id = egui::Id::new("terrain-list");
            let mut time = 0.;
            let mut draw = |events| {
                time += 0.25;
                let mut choice = None;
                let out = ctx.run(
                    egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(480., 400.),
                        )),
                        time: Some(time),
                        events,
                        ..Default::default()
                    },
                    |ctx| {
                        egui::CentralPanel::default().show(ctx, |ui| {
                            let button = ui.button("Pick terrain");
                            choice = select_popup_contents(
                                &button,
                                id,
                                32,
                                &options,
                                |s| (s, theme::TEXT, None),
                                searchable,
                                180.,
                            );
                        });
                    },
                );
                (out, choice)
            };
            let key = |key, modifiers| egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers,
            };
            let pos = egui::pos2(23., 16.);
            let click = |pressed| {
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ]
            };
            let visible = |out: &egui::FullOutput, name: &str| {
                out.shapes.iter().any(|s| {
                    matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == name
                    && s.clip_rect.contains_rect(Rect::from_min_size(t.pos, t.galley.size())))
                })
            };
            draw(vec![]);
            for pressed in [true, false] {
                assert_eq!(draw(click(pressed)).1, None);
            }
            draw(vec![]);
            assert!(
                visible(&draw(vec![]).0, &options[32]),
                "opening long list (searchable={searchable})"
            );
            if searchable {
                draw(vec![egui::Event::Text("03".into())]);
                let (out, choice) = draw(vec![]);
                assert!(visible(&out, &options[3]) && !visible(&out, &options[32]));
                assert_eq!(choice, None);
                draw(vec![
                    key(Key::A, egui::Modifiers::COMMAND),
                    key(Key::Backspace, egui::Modifiers::NONE),
                ]);
            } else {
                assert_eq!(draw(vec![key(Key::Home, egui::Modifiers::NONE)]).1, None);
                draw(vec![]);
                assert!(visible(&draw(vec![]).0, &options[0]));
                draw(vec![key(Key::Escape, egui::Modifiers::NONE)]);
                assert!(!egui::Popup::is_id_open(&ctx, id));
                for pressed in [true, false] {
                    draw(click(pressed));
                }
            }
            draw(vec![]);
            let (restored, _) = draw(vec![]);
            if searchable {
                let visible_rows = options
                    .iter()
                    .filter(|name| visible(&restored, name))
                    .count();
                assert!(
                    visible_rows >= 8,
                    "clearing the filter only showed {visible_rows} full rows"
                );
            }
            assert!(
                visible(&restored, &options[32]),
                "restoring unfiltered selection"
            );
            assert_eq!(
                draw(vec![
                    key(Key::ArrowUp, egui::Modifiers::NONE),
                    key(Key::Enter, egui::Modifiers::NONE)
                ])
                .1,
                Some((31, true))
            );
        }
    }

    #[test]
    fn select_popup_reveals_an_elided_option_on_hover() {
        let ctx = egui::Context::default();
        theme::configure(&ctx);
        ctx.style_mut(|style| style.interaction.tooltip_delay = 0.);
        let name = "RiverBank_Lakeside_山崖_转角".repeat(3);
        let id = egui::Id::new("long-menu-option");
        let mut pointer = egui::pos2(10., 10.);
        let mut output = egui::FullOutput::default();
        for frame in 0..8 {
            output = ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(240., 260.),
                    )),
                    time: Some(f64::from(frame) * 0.25),
                    events: vec![egui::Event::PointerMoved(pointer)],
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        let button = ui.button("Choose");
                        if frame == 0 {
                            egui::Popup::open_id(ctx, id);
                        }
                        select_popup(&button, id, 0, &[(&name, theme::TEXT)]);
                    });
                },
            );
            if let Some(pos) = output.shapes.iter().find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == name => Some(t.pos),
                _ => None,
            }) {
                pointer = pos + egui::vec2(5., 5.);
            }
        }
        let labels: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == name => Some(t.galley.elided),
                _ => None,
            })
            .collect();
        assert_eq!(labels, [true, false], "truncated row and full hover text");
    }

    #[test]
    fn closed_select_shows_complete_titles_and_guidance_on_hover() {
        use FormSelectAppearance::{Guided, Normal};
        let long = "上方 / Above the selected entity";
        for (name, clipped, appearance) in [
            ("North", false, Normal),
            (long, true, Normal),
            ("North", false, Guided("Direction help")),
            (long, true, Guided("Direction help")),
        ] {
            let ctx = egui::Context::default();
            theme::configure(&ctx);
            ctx.style_mut(|style| style.interaction.tooltip_delay = 0.);
            let mut output = egui::FullOutput::default();
            for frame in 0..5 {
                output = ctx.run(
                    egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(320., 200.),
                        )),
                        time: Some(f64::from(frame) * 0.25),
                        events: vec![egui::Event::PointerMoved(egui::pos2(36., 22.))],
                        ..Default::default()
                    },
                    |ctx| {
                        egui::CentralPanel::default().show(ctx, |ui| {
                            ui.allocate_ui_with_layout(
                                egui::vec2(115., 30.),
                                egui::Layout::left_to_right(egui::Align::Center),
                                |ui| {
                                    form_select(
                                        ui,
                                        "direction",
                                        30.,
                                        &[(name, None)],
                                        Some(0),
                                        name,
                                        appearance,
                                    );
                                },
                            );
                        });
                    },
                );
            }
            let captions: Vec<_> = output
                .shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.text() == name => Some(t.galley.elided),
                    _ => None,
                })
                .collect();
            assert_eq!(captions.first(), Some(&clipped));
            assert_eq!(
                captions.get(1),
                (clipped && appearance == Normal).then_some(&false),
                "full title on hover"
            );
            if let Guided(help) = appearance {
                let expected = if clipped {
                    format!("{name}\n{help}")
                } else {
                    help.into()
                };
                assert!(
                    output.shapes.iter().any(|s| matches!(&s.shape,
                        egui::Shape::Text(t) if t.galley.text() == expected && !t.galley.elided
                    )),
                    "missing guidance: {expected}"
                );
            }
        }
    }

    #[test]
    fn grouped_select_elides_long_rows_and_reveals_their_full_names_on_hover() {
        let heading = "地形 / Terrain classification — ".repeat(7);
        let name = "Waterfall_Spring_Upper_Terrace_".repeat(6);
        let unavailable = "External_Autumn_Cliff_Path_".repeat(6);
        let options = [
            FormSelectOption::from(("Terrain", None)),
            FormSelectOption::from((name.as_str(), Some(heading.as_str()))),
            FormSelectOption::from((unavailable.as_str(), false)),
        ];
        let ctx = egui::Context::default();
        theme::configure(&ctx);
        ctx.style_mut(|s| {
            s.interaction.tooltip_delay = 0.;
            s.spacing.menu_width = 220.;
        });
        let mut time = 0.;
        let mut draw = |events| {
            time += 0.25;
            let mut choice = None;
            let out = ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(560., 320.),
                    )),
                    time: Some(time),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        ui.scope(|ui| {
                            ui.set_width(160.);
                            ui.set_clip_rect(ui.clip_rect().with_max_x(288.));
                            choice = form_select(
                                ui,
                                "grouped",
                                29.,
                                &options,
                                Some(0),
                                "Terrain",
                                FormSelectAppearance::Normal,
                            );
                        });
                    });
                },
            );
            (out, choice)
        };
        draw(vec![]);
        let pointer = |pos, pressed| {
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ]
        };
        for pressed in [true, false] {
            draw(pointer(egui::pos2(55., 20.), pressed));
        }
        let (menu, _) = draw(vec![]);
        let mut option_pos = egui::Pos2::ZERO;
        for caption in [&heading, &unavailable, &name] {
            let row = menu
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.text() == caption => Some(t),
                    _ => None,
                })
                .expect("visible menu row");
            assert!(
                row.galley.elided && row.galley.size().x < 220.,
                "elide {caption} within the panel"
            );
            let pos = row.pos + egui::vec2(5., 7.);
            draw(vec![egui::Event::PointerMoved(pos)]);
            draw(vec![]);
            let (hover, _) = draw(vec![]);
            assert!(hover.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Text(t)
                if t.galley.text() == caption && !t.galley.elided && t.galley.job.sections[0].format.color == theme::HELP_TEXT
            )), "full hover text for {caption}");
            if caption == &name {
                option_pos = pos;
            } else {
                for pressed in [true, false] {
                    assert_eq!(draw(pointer(pos, pressed)).1, None);
                }
                assert!(egui::Popup::is_any_open(&ctx));
            }
        }
        draw(pointer(option_pos, true));
        assert_eq!(draw(pointer(option_pos, false)).1, Some(1));
    }

    #[test]
    fn indexed_select_formats_only_the_viewport_and_reveals_keyboard_jumps() {
        let ctx = egui::Context::default();
        theme::configure(&ctx);
        const COUNT: usize = 100_000;
        let draw = |events| {
            let mut label_count = 0;
            let mut selected = None;
            let output = ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(420., 300.),
                    )),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        let calls = std::cell::Cell::new(0);
                        selected = indexed_form_select(
                            ui,
                            "large",
                            30.,
                            COUNT,
                            Some(COUNT - 2),
                            "",
                            |index| {
                                calls.set(calls.get() + 1);
                                format!("Item_{index}").into()
                            },
                        );
                        label_count = calls.get();
                    });
                },
            );
            assert!(
                label_count <= 22,
                "formatted {label_count} labels in a 300-point window"
            );
            (output, selected, label_count)
        };
        let key = |key| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        let visible_count = |name: &str| {
            // ScrollArea applies its offset after laying out the next frame.
            draw(vec![]);
            let (output, _, _) = draw(vec![]);
            output
                .shapes
                .iter()
                .filter(|s| {
                    matches!(&s.shape, egui::Shape::Text(t)
                        if t.galley.text() == name && s.clip_rect.contains(t.pos + t.galley.size() * 0.5))
                })
                .count()
        };
        assert_eq!(draw(vec![]).2, 1);
        draw(vec![key(Key::Tab)]);
        draw(vec![key(Key::Enter)]);
        assert_eq!(
            visible_count("Item_99998"),
            2,
            "current item in both field and viewport"
        );
        draw(vec![key(Key::Home)]);
        assert_eq!(visible_count("Item_0"), 1, "Home scrolls to the first item");
        draw(vec![key(Key::End)]);
        assert_eq!(
            visible_count("Item_99999"),
            1,
            "End scrolls past unrendered rows"
        );
        assert_eq!(draw(vec![key(Key::Enter)]).1, Some(COUNT - 1));
        assert!(!egui::Popup::is_any_open(&ctx));
    }

    #[test]
    fn form_select_replays_navigation_keys_in_input_order() {
        let ctx = egui::Context::default();
        theme::configure(&ctx);
        let draw = |events| {
            let mut selected = None;
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(400., 300.),
                    )),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        selected = form_select(
                            ui,
                            "test-picker",
                            29.,
                            &[
                                FormSelectOption::from(("First", Some("Group"))),
                                FormSelectOption::from(("Unavailable", false)),
                                FormSelectOption::from(("Second", None)),
                                FormSelectOption::from(("Third", None)),
                            ],
                            Some(3),
                            "Third",
                            FormSelectAppearance::Normal,
                        );
                    });
                },
            );
            selected
        };
        draw(vec![]);
        let pos = egui::pos2(40., 20.);
        for pressed in [true, false] {
            draw(vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ]);
        }
        let events = [Key::Home, Key::ArrowDown, Key::Enter]
            .into_iter()
            .map(|key| egui::Event::Key {
                key,
                physical_key: Some(key),
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            })
            .collect();
        assert_eq!(draw(events), Some(2));
    }

    #[test]
    fn form_help_follows_preview_anchor_and_uses_localized_export_descriptions() {
        fn popup_rect(shape: &egui::Shape) -> Option<Rect> {
            match shape {
                egui::Shape::Rect(rect) if rect.fill == Color32::from_rgb(60, 97, 72) => {
                    Some(rect.rect)
                }
                egui::Shape::Vec(shapes) => shapes.iter().find_map(popup_rect),
                _ => None,
            }
        }
        for (key, label, left, top, above, right_aligned) in [
            ("png", "Export as PNG", 40., 280., true, false),
            (
                "simplifiedExport",
                "Super simple export ❤",
                40.,
                280.,
                false,
                false,
            ),
            ("jsonStyle", "JSON indent style", 525., 285., true, true),
            ("jsonStyle", "JSON indent style", 40., 8., false, false),
            ("tiled", "Export Tiled TMX", 40., 280., true, false),
        ] {
            let ctx = egui::Context::default();
            theme::configure(&ctx);
            if key == "tiled" {
                locale::set(&ctx, locale::Language::SimplifiedChinese);
            }
            ctx.style_mut(|style| style.interaction.tooltip_delay = 0.);
            let cell = Rect::from_min_size(egui::pos2(left, top), egui::vec2(250., 30.));
            let screen = Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900., 700.));
            let badge = Rect::from_center_size(
                egui::pos2(cell.right() - 12., cell.center().y),
                egui::vec2(24., 16.),
            );
            let mut output = egui::FullOutput::default();
            for index in 0..5 {
                output = ctx.run(
                    egui::RawInput {
                        screen_rect: Some(screen),
                        events: if index == 0 {
                            vec![egui::Event::PointerMoved(badge.center())]
                        } else {
                            vec![]
                        },
                        time: Some(f64::from(index) * 0.25),
                        ..Default::default()
                    },
                    |ctx| {
                        egui::CentralPanel::default().show(ctx, |ui| {
                            ui.scope_builder(egui::UiBuilder::new().max_rect(cell), |ui| {
                                form_row(ui, label, key, cell.width(), |_| {});
                            });
                        });
                    },
                );
            }
            let popup = output
                .shapes
                .iter()
                .rev()
                .find_map(|shape| popup_rect(&shape.shape))
                .unwrap_or_else(|| panic!("{key} hover did not show its help"));
            let gap = if above {
                badge.top() - popup.bottom()
            } else {
                popup.top() - badge.bottom()
            };
            let expected_gap = if key == "simplifiedExport" { 10. } else { 8. };
            assert!((gap - expected_gap).abs() <= 1., "{key} gap was {gap}");
            let offset = if right_aligned {
                popup.right() - badge.right()
            } else {
                popup.left() - badge.left()
            };
            assert!(offset.abs() <= 1., "{key} horizontal offset was {offset}");
            if key == "png" {
                assert!(output.shapes.iter().any(|shape| matches!(
                    &shape.shape,
                    egui::Shape::Text(text) if text.galley.job.text.contains("flattened")
                )));
            }
            if key == "tiled" {
                assert!(output.shapes.iter().any(|shape| matches!(
                    &shape.shape,
                    egui::Shape::Text(text) if text.galley.job.text.contains("子文件夹中生成 Tiled TMX 文件")
                )));
            }
        }
    }

    #[test]
    fn narrow_property_label_cannot_paint_over_the_previous_column() {
        let ctx = egui::Context::default();
        crate::theme::configure(&ctx);
        let cell = Rect::from_min_size(egui::pos2(240., 40.), egui::vec2(108., 80.));
        let output = ctx.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(500., 300.),
                )),
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    ui.scope_builder(egui::UiBuilder::new().max_rect(cell), |ui| {
                        property_label(ui, "Documentation", "Documentation")
                    });
                });
            },
        );
        let (shape, clip) = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.job.text == "Documentation" => {
                    Some((text, shape.clip_rect))
                }
                _ => None,
            })
            .unwrap();
        let visible = shape
            .galley
            .rect
            .translate(shape.pos.to_vec2())
            .intersect(clip);
        assert!(
            visible.left() >= cell.left(),
            "label paints outside its column: {visible:?}"
        );
        assert!(
            visible.right() <= cell.right() - 32.,
            "label paints over its help badge: {visible:?}"
        );
    }
    #[test]
    fn rtl_form_label_keeps_documentation_on_one_line_and_help_on_the_right() {
        let ctx = egui::Context::default();
        theme::configure(&ctx);
        let output = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.allocate_ui_with_layout(
                    egui::vec2(124., 30.),
                    egui::Layout::right_to_left(egui::Align::Center),
                    |ui| property_label(ui, "Documentation", "Documentation"),
                );
            });
        });
        let label = output
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.job.text == "Documentation" => Some(t),
                _ => None,
            })
            .unwrap();
        assert_eq!(
            label.galley.rows.len(),
            1,
            "source label must not wrap inside a word"
        );
        let badge = output
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Rect(r) if r.rect.size() == egui::vec2(24., 16.) => Some(r.rect),
                _ => None,
            })
            .unwrap();
        assert!(
            badge.left() >= label.pos.x + label.galley.rect.right(),
            "source info follows label even inside RTL owner"
        );
    }
    #[test]
    fn source_info_pill_and_checkbox_title_preserve_click_target() {
        let ctx = egui::Context::default();
        crate::theme::configure(&ctx);
        let output = ctx.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(500., 300.),
                )),
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| property_label(ui, "Tags", "Tags"));
            },
        );
        assert!(output.shapes.iter().any(|shape| matches!(&shape.shape,egui::Shape::Rect(rect) if rect.rect.size()==egui::vec2(24.,16.))),"source explicit info must have its 24×16 pill");
        let mut value = false;
        let mut checkbox_rect = Rect::NOTHING;
        let mut raw_width = 0.;
        let mut changed = false;
        let mut frame = |events| {
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(500., 300.),
                    )),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        ui.spacing_mut().icon_width = 24.;
                        ui.spacing_mut().icon_width_inner = 18.;
                        raw_width = ui.checkbox(&mut false, "Hollow").rect.width();
                        property_label(ui, "Tags", "Tags");
                        let response = checkbox(ui, &mut value, "Hollow");
                        checkbox_rect = response.rect;
                        changed = response.changed();
                    });
                },
            );
            (checkbox_rect, raw_width, changed, value)
        };
        let (rect, width, _, _) = frame(vec![]);
        assert!(
            (rect.width() - width).abs() < 0.1,
            "source title tooltip must not add a badge to checkboxes"
        );
        assert_eq!(
            HELP["__info__"]["Tags"],
            "Tags are used to group entities in custom categories. Multiple tags can be assigned to a single entity. You may also use tags in Layers settings to filter which entities are allowed and which are not. Example: add an \"Actor\" tag to some entities and create an Entity layer that only accepts \"Actors\" entities in it."
        );
        let point = rect.left_center() + egui::vec2(12., 0.);
        for pressed in [true, false] {
            let (_, _, changed, value) = frame(vec![
                egui::Event::PointerMoved(point),
                egui::Event::PointerButton {
                    pos: point,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                },
            ]);
            if !pressed {
                assert!(
                    changed && value,
                    "shared help wrapper must preserve checkbox edit response"
                );
            }
        }
    }
}
