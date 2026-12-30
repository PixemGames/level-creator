use super::*;
use crate::app::panels::source_controls::{self, PICKER_TEXT_ROW_HEIGHT};
use std::ops::Range;

#[derive(Clone, Copy, PartialEq)]
enum Choice {
    Null,
    Default,
    Value(usize),
}

#[derive(Clone)]
struct Picker {
    id: egui::Id,
    frame: u64,
    keyboard_opened: bool,
    query: String,
    focus: Option<Choice>,
    columns: usize,
    list_height: Option<f32>,
}

#[derive(Clone, Default)]
struct LayoutChange {
    project: Option<String>,
    key: String,
    columns: usize,
}

fn picker_id() -> egui::Id {
    egui::Id::new("enum-picker")
}

pub(in crate::app) fn is_open(ctx: &egui::Context) -> bool {
    ctx.data(|data| data.get_temp::<Picker>(picker_id()))
        .is_some_and(|picker| ctx.cumulative_frame_nr() <= picker.frame + 1)
}

pub(super) fn prepare(app: &mut EditorApp, ctx: &egui::Context) {
    if let Some(change) = ctx.data_mut(|data| data.remove_temp::<LayoutChange>(picker_id())) {
        if change.columns == 1 {
            app.settings
                .delete_ui_state(&change.key, change.project.as_deref());
        } else {
            app.settings.set_ui_state_int(
                &change.key,
                change.project.as_deref(),
                change.columns as i64,
            );
        }
    }
    ctx.data_mut(|data| {
        data.insert_temp(
            picker_id().with("layouts"),
            app.settings.value["uiStates"].clone(),
        );
    });
}

pub(super) fn show(
    ui: &mut egui::Ui,
    project: &Project,
    enumeration: &Value,
    field: &Value,
    current: &Value,
    using_default: bool,
) -> Option<Value> {
    let values = enumeration["values"]
        .as_array()
        .map_or(&[][..], Vec::as_slice);
    let stored_id = current.as_str().unwrap_or_default();
    let uid = enumeration["uid"].as_i64().unwrap_or(-1);
    let current_value = project.enum_value(uid, stored_id);
    let current_id = current_value.map_or(stored_id, |value| text(value, "id", stored_id));
    let current_label = current_value.map_or(std::borrow::Cow::Borrowed(current_id), |v| {
        definition_names::choice(v, current_id)
    });
    let null_label = locale::tr(
        ui,
        if field["canBeNull"] == true {
            "-- null --"
        } else {
            "[ Value required ]"
        },
    );
    let has_default = !field["defaultOverride"].is_null();
    let default_selected = using_default && has_default;
    let label = if default_selected {
        locale::format(
            ui,
            "{value} (default)",
            &[("value", current_label.as_ref())],
        )
    } else if current_id.is_empty() {
        null_label.to_owned()
    } else {
        current_label.into_owned()
    };
    let width = ui.available_width().max(20.);
    let icon = current_value.and_then(|value| enum_icon(project, enumeration, value));
    let color = current_value
        .filter(|_| !using_default)
        .and_then(|v| v["color"].as_u64())
        .map(|rgb| Color32::from_rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8));
    let fill = color.map(|c| c.lerp_to_gamma(Color32::BLACK, 0.5));
    let caption = definition_names::choice_job(
        ui,
        &label,
        egui::TextStyle::Button.resolve(ui.style()),
        color.map_or(ui.visuals().text_color(), |c| {
            c.lerp_to_gamma(Color32::WHITE, 0.7)
        }),
        fill.unwrap_or(theme::MEDIUM),
    );
    let button = match icon {
        Some(icon) => egui::Button::new((icon, caption)),
        None => egui::Button::new(caption),
    };
    let mut button = button
        .right_text("▾")
        .min_size(egui::vec2(width, 33.))
        .truncate();
    if let Some(fill) = fill {
        button = button.fill(fill);
    }
    let button = ui.add(button);
    let picker = begin(&button)?;
    let show_null = field["canBeNull"] == true || current_value.is_none();
    let default_value = has_default
        .then(|| {
            let mut scalar = field.clone();
            scalar["isArray"] = json!(false);
            let instance = project.make_field_instance(&scalar).ok()?;
            project.enum_value(uid, instance["__value"].as_str()?)
        })
        .flatten();
    let default_label = default_value.map(|value| {
        locale::format(
            ui,
            "{value} (default)",
            &[("value", definition_names::choice(value, "").as_ref())],
        )
    });
    let selected = if default_selected && default_value.is_some() {
        Some(Choice::Default)
    } else if current_value.is_none() {
        Some(Choice::Null)
    } else {
        values
            .iter()
            .position(|value| value["id"].as_str() == Some(current_id))
            .map(Choice::Value)
    };
    let has_icons = enumeration["iconTilesetUid"].is_number()
        && values.iter().any(|value| value["tileRect"].is_object());
    let captions: Vec<_> = values
        .iter()
        .map(|value| definition_names::choice(value, ""))
        .collect();
    let labels: Vec<_> = captions.iter().map(|s| s.as_ref()).collect();
    let picked = show_popup(
        ui,
        &button,
        picker,
        Options {
            labels: &labels,
            null_label: show_null.then_some(null_label),
            default_label: default_label.as_deref(),
            selected,
            grid: has_icons.then(|| (format!("fieldInstance_{uid}"), project.json["iid"].as_str())),
        },
        |choice| {
            let value = match choice {
                Choice::Null => None,
                Choice::Default => default_value,
                Choice::Value(index) => Some(&values[index]),
            };
            let icon = value.and_then(|value| enum_icon(project, enumeration, value));
            let tint = value
                .filter(|_| choice != Choice::Default)
                .and_then(|value| value["color"].as_u64())
                .map(|rgb| {
                    Color32::from_rgba_unmultiplied(
                        (rgb >> 16) as u8,
                        (rgb >> 8) as u8,
                        rgb as u8,
                        77,
                    )
                });
            (icon, tint)
        },
    );
    match picked {
        Some(Choice::Default) => Some(Value::Null),
        Some(Choice::Null) if !current.is_null() => Some(Value::Null),
        Some(Choice::Value(index)) if Some(Choice::Value(index)) != selected => {
            Some(values[index]["id"].clone())
        }
        _ => None,
    }
}

pub(in crate::app) fn show_text<'a>(
    ui: &mut egui::Ui,
    choices: &'a [(&'a str, &str)],
    current: &str,
) -> Option<&'a str> {
    let selected = choices.iter().position(|(value, _)| *value == current);
    let labels: Vec<_> = choices
        .iter()
        .map(|(_, label)| locale::tr(ui, label))
        .collect();
    let label = selected.map_or(current, |index| labels[index]);
    let width = ui.available_width();
    let (rect, button) = ui.allocate_exact_size(egui::vec2(width, 30.), Sense::click());
    let button = button.on_hover_cursor(egui::CursorIcon::PointingHand);
    let picker = begin(&button);
    source_controls::paint_select_button(ui, rect, &button, picker.is_some(), label, None);
    let picker = picker?;
    let picked = show_popup(
        ui,
        &button,
        picker,
        Options {
            labels: &labels,
            null_label: None,
            default_label: None,
            selected: selected.map(Choice::Value),
            grid: None,
        },
        |_| (None, None),
    );
    match picked {
        Some(Choice::Value(index)) if Some(index) != selected => Some(choices[index].0),
        _ => None,
    }
}

struct Options<'a> {
    labels: &'a [&'a str],
    null_label: Option<&'a str>,
    default_label: Option<&'a str>,
    selected: Option<Choice>,
    grid: Option<(String, Option<&'a str>)>,
}

impl Options<'_> {
    fn label(&self, choice: Choice) -> &str {
        match choice {
            Choice::Null => self.null_label.unwrap_or_default(),
            Choice::Default => self.default_label.unwrap_or_default(),
            Choice::Value(index) => self.labels[index],
        }
    }
}

const PICKER_BORDER: Color32 = Color32::from_rgb(115, 127, 157);

fn begin(button: &egui::Response) -> Option<Picker> {
    let ctx = &button.ctx;
    let id = button.id.with("enum-picker");
    let frame = ctx.cumulative_frame_nr();
    let stored = ctx.data(|data| data.get_temp::<Picker>(picker_id()));
    if let Some(mut picker) = stored.filter(|picker| picker.id == id && frame <= picker.frame + 1) {
        picker.frame = frame;
        Some(picker)
    } else {
        // egui registers the trigger behind the closing modal for one more pass.
        if button.enabled()
            && button.lost_focus()
            && ctx.memory(|m| {
                m.focused().is_none()
                    && m.top_modal_layer() == Some(egui::LayerId::new(egui::Order::Foreground, id))
            })
        {
            button.request_focus();
        }
        button.clicked().then(|| Picker {
            id,
            frame,
            keyboard_opened: !button.clicked_by(egui::PointerButton::Primary),
            query: String::new(),
            focus: None,
            columns: 1,
            list_height: None,
        })
    }
}

fn show_popup(
    ui: &egui::Ui,
    button: &egui::Response,
    mut picker: Picker,
    options: Options<'_>,
    visuals: impl Fn(Choice) -> (Option<egui::Image<'static>>, Option<Color32>),
) -> Option<Choice> {
    let ctx = ui.ctx();
    let id = picker.id;
    let opening = button.clicked();
    let has_icons = options.grid.is_some();
    if opening {
        picker.focus = options.selected;
        if let Some((key, project_iid)) = options.grid.as_ref() {
            let layout = ctx.data(|data| data.get_temp::<Value>(picker_id().with("layouts")));
            if let Some(layout) = layout {
                let settings =
                    super::super::settings::Settings::in_memory(json!({"uiStates":layout}));
                picker.columns = settings.ui_state_int(key, *project_iid, 1).clamp(1, 10) as usize;
            }
        }
    }
    let screen = ctx.content_rect().shrink(8.);
    let previous_query = picker.query.trim().to_lowercase();
    let mut width = button.rect.width() - 4.;
    if !has_icons {
        for label in options
            .labels
            .iter()
            .copied()
            .filter(|label| matches_query(label, &previous_query))
        {
            let text_width = ui
                .painter()
                .layout_job(definition_names::choice_job(
                    ui,
                    label,
                    theme::TextRole::DialogBody.font(),
                    Color32::WHITE,
                    theme::LIGHT,
                ))
                .size()
                .x;
            width = width.max(text_width + 10.);
        }
    }
    let width = width
        .max(picker.columns as f32 * 64.)
        .min(screen.width() - 4.);
    let max_list_height = (ctx.content_rect().height() * 0.8).min(screen.height() - 36.);
    let list_height = picker.list_height.unwrap_or_else(|| {
        let row_count = options.labels.len().div_ceil(picker.columns) as f32;
        let row_height = if picker.columns > 1 {
            72.
        } else if has_icons {
            42.
        } else {
            PICKER_TEXT_ROW_HEIGHT
        };
        row_count * row_height
            + if options.null_label.is_some() {
                PICKER_TEXT_ROW_HEIGHT
            } else {
                0.
            }
            + if options.default_label.is_some() {
                row_height
            } else {
                0.
            }
    });
    let popup_height = list_height.min(max_list_height) + 38.;
    let position = egui::pos2(
        button.rect.left().clamp(
            screen.left(),
            (screen.right() - width - 4.).max(screen.left()),
        ),
        button.rect.top().clamp(
            screen.top(),
            (screen.bottom() - popup_height).max(screen.top()),
        ),
    );
    let search_id = id.with("search");
    let area = egui::Area::new(id)
        .kind(egui::UiKind::Modal)
        .order(egui::Order::Foreground)
        .sense(Sense::hover())
        .fixed_pos(position)
        .constrain(false)
        .default_width(width)
        .fade_in(false);
    let response = egui::Modal::new(id)
        .area(area)
        .backdrop_color(Color32::TRANSPARENT)
        .frame(
            egui::Frame::new()
                .fill(theme::DARK)
                .stroke(Stroke::new(1_f32, PICKER_BORDER))
                .inner_margin(1)
                .corner_radius(3),
        )
        .show(ctx, |ui| {
            ui.set_width(width);
            ui.spacing_mut().item_spacing = Vec2::splat(1.);
            let mut recenter = opening;
            let layout_popup = id.with("layout-popup");
            let layout_open = egui::Popup::is_id_open(ctx, layout_popup);
            let keyboard =
                !layout_open && ui.memory(|memory| memory.top_modal_layer() == Some(ui.layer_id()));
            let keys = if keyboard {
                source_controls::select_navigation(ui, true, |key| {
                    matches!(key, Key::Escape | Key::PageUp | Key::PageDown)
                        || (picker.columns > 1
                            && picker.focus.is_some()
                            && matches!(key, Key::ArrowLeft | Key::ArrowRight))
                })
            } else {
                Vec::new()
            };
            ui.horizontal(|ui| {
                let input = ui
                    .scope(|ui| {
                        let widgets = &mut ui.visuals_mut().widgets;
                        for style in [
                            &mut widgets.inactive,
                            &mut widgets.hovered,
                            &mut widgets.active,
                        ] {
                            style.corner_radius = 0.into();
                            style.expansion = 0.;
                            style.bg_stroke = Stroke::new(1_f32, theme::LIGHT);
                        }
                        let width = (width - if has_icons { 33. } else { 0. }).max(1.);
                        ui.add(
                            source_controls::form_text_box(&mut picker.query)
                                .id(search_id)
                                .return_key(None)
                                .hint_text(
                                    egui::RichText::new(locale::tr(ui, "Search"))
                                        .color(Color32::from_gray(117)),
                                )
                                .text_color(Color32::WHITE)
                                .background_color(theme::DARK)
                                .min_size(egui::vec2(width, 33.))
                                .desired_width(width),
                        )
                    })
                    .inner;
                recenter |= input.changed();
                if keyboard
                    && !input.has_focus()
                    && !keys
                        .iter()
                        .any(|key| matches!(key, Key::Escape | Key::Enter))
                {
                    input.request_focus();
                }
                if let Some((key, project_iid)) = options.grid.as_ref() {
                    let button = ui.add_sized(
                        [32., 28.],
                        egui::Button::image(
                            source_controls::columns_icon(picker.columns)
                                .fit_to_exact_size(Vec2::splat(16.)),
                        )
                        .frame(false),
                    );
                    if let Some(columns) = source_controls::select_picker_columns_menu(
                        &button,
                        picker.columns,
                        layout_popup,
                    ) {
                        picker.columns = columns;
                        recenter = true;
                        input.request_focus();
                        ctx.data_mut(|data| {
                            data.insert_temp(
                                picker_id(),
                                LayoutChange {
                                    project: project_iid.map(str::to_owned),
                                    key: key.clone(),
                                    columns,
                                },
                            )
                        });
                    }
                }
            });

            let query = picker.query.trim().to_lowercase();
            if !previous_query.is_empty() && query.is_empty() {
                picker.focus = options.selected;
            }
            let mut choices = Vec::with_capacity(options.labels.len() + 2);
            if options
                .null_label
                .is_some_and(|label| matches_query(label, &query))
            {
                choices.push(Choice::Null);
            }
            if options
                .default_label
                .is_some_and(|label| matches_query(label, &query))
            {
                choices.push(Choice::Default);
            }
            choices.extend(
                options
                    .labels
                    .iter()
                    .enumerate()
                    .filter_map(|(index, label)| {
                        matches_query(label, &query).then_some(Choice::Value(index))
                    }),
            );
            let columns = if has_icons { picker.columns } else { 1 };
            let rows = rows(&choices, columns, has_icons);
            let height = rows.last().map_or(PICKER_TEXT_ROW_HEIGHT, Row::bottom);
            if picker.list_height != Some(height) {
                picker.list_height = Some(height);
                ctx.request_repaint();
            }
            let mut index = picker
                .focus
                .and_then(|focus| choices.iter().position(|choice| *choice == focus))
                .unwrap_or(0);
            let mut picked = None;
            let mut escape = false;
            for key in keys {
                match key {
                    Key::Enter => {
                        picked = choices.get(index).copied();
                        break;
                    }
                    Key::Escape => {
                        escape = true;
                        break;
                    }
                    _ if !rows.is_empty() => {
                        index = move_choice(&rows, index, key);
                        recenter = true;
                    }
                    _ => {}
                }
            }
            let keyboard_closed = escape || picked.is_some();
            picker.focus = choices.get(index).copied();

            if rows.is_empty() {
                source_controls::no_search_matches(ui, width);
            } else {
                let viewport_height = height.min(max_list_height);
                ui.spacing_mut().item_spacing.y = 0.;
                ui.spacing_mut().scroll = theme::scroll_style();
                let mut scroll = egui::ScrollArea::vertical()
                    .id_salt("options")
                    .max_height(viewport_height)
                    .min_scrolled_height(viewport_height)
                    .auto_shrink([false, true]);
                if recenter {
                    let row = &rows[row_at(&rows, index)];
                    scroll = scroll.vertical_scroll_offset(
                        (row.top - viewport_height * 0.5).clamp(0., height - viewport_height),
                    );
                }
                let pointer_moved =
                    !recenter && ui.input(|input| input.pointer.delta() != Vec2::ZERO);
                scroll.show_viewport(ui, |ui, viewport| {
                    let first = rows.partition_point(|row| row.bottom() < viewport.min.y);
                    let end = rows.partition_point(|row| row.top <= viewport.max.y);
                    let visible_rows = &rows[first..end];
                    if pointer_moved
                        && let Some(hovered) = ctx.interaction_snapshot(|input| {
                            visible_rows
                                .iter()
                                .flat_map(|row| row.choices.clone())
                                .find(|index| input.hovered.contains(&id.with(index)))
                        })
                    {
                        picker.focus = Some(choices[hovered]);
                    }
                    ui.add_space(rows.get(first).map_or(height, |row| row.top));
                    for row in visible_rows {
                        let (rect, _) = ui.allocate_exact_size(
                            egui::vec2(ui.available_width(), row.height),
                            Sense::hover(),
                        );
                        let span =
                            row.choices.len() == 1 && choices[row.choices.start] == Choice::Default;
                        let cell_width = if span {
                            rect.width()
                        } else {
                            rect.width() / columns as f32
                        };
                        for (col, index) in row.choices.clone().enumerate() {
                            let choice = choices[index];
                            let rect = Rect::from_min_size(
                                rect.min + egui::vec2(col as f32 * cell_width, 0.),
                                egui::vec2(cell_width, rect.height()),
                            );
                            let response = ui
                                .interact(rect, id.with(index), Sense::click())
                                .on_hover_cursor(egui::CursorIcon::PointingHand);
                            if response.clicked() {
                                picked = Some(choice);
                            }
                            let label = options.label(choice);
                            let (icon, tint) = visuals(choice);
                            response.widget_info(|| {
                                egui::WidgetInfo::labeled(
                                    egui::WidgetType::SelectableLabel,
                                    true,
                                    label,
                                )
                            });
                            paint_choice(
                                ui,
                                &response,
                                label,
                                icon,
                                tint,
                                choice,
                                has_icons,
                                columns > 1,
                                Some(choice) == picker.focus,
                                Some(choice) == options.selected,
                            );
                        }
                    }
                    ui.add_space(height - rows.get(end).map_or(height, |row| row.top));
                });
            }
            (picked, keyboard_closed)
        });

    let (picked, keyboard_closed) = response.inner;
    if keyboard_closed || picked.is_some() || response.should_close() {
        if picker.keyboard_opened && keyboard_closed {
            button.request_focus();
            ctx.request_discard("Return enum picker focus to the form");
        } else {
            ctx.memory_mut(|memory| memory.surrender_focus(search_id));
        }
        ctx.data_mut(|data| data.remove::<Picker>(picker_id()));
        ctx.request_repaint();
    } else {
        ctx.data_mut(|data| data.insert_temp(picker_id(), picker));
    }
    picked
}

fn matches_query(label: &str, query: &str) -> bool {
    if query.is_empty() {
        return true;
    }
    let mut haystack = label.trim().chars().flat_map(char::to_lowercase);
    query.chars().all(|needle| haystack.any(|ch| ch == needle))
}

fn move_choice(rows: &[Row], index: usize, key: Key) -> usize {
    let row = row_at(rows, index);
    let cells = &rows[row].choices;
    let target = match key {
        Key::ArrowLeft => return index.saturating_sub(1).max(cells.start),
        Key::ArrowRight => return (index + 1).min(cells.end - 1),
        Key::ArrowUp => row.saturating_sub(1),
        Key::ArrowDown => (row + 1).min(rows.len() - 1),
        Key::PageUp => row.saturating_sub(3),
        Key::PageDown => (row + 3).min(rows.len() - 1),
        _ => return index,
    };
    let destination = &rows[target].choices;
    (destination.start + (index - cells.start)).min(destination.end - 1)
}

struct Row {
    choices: Range<usize>,
    top: f32,
    height: f32,
}

impl Row {
    fn bottom(&self) -> f32 {
        self.top + self.height
    }
}

fn row_at(rows: &[Row], choice: usize) -> usize {
    rows.partition_point(|row| row.choices.end <= choice)
}

fn rows(choices: &[Choice], columns: usize, has_icons: bool) -> Vec<Row> {
    let mut rows = Vec::new();
    let mut start = 0;
    let mut top = 0.;
    while start < choices.len() {
        let end = (start + columns).min(choices.len());
        let end = match choices[start..end]
            .iter()
            .position(|choice| *choice == Choice::Default)
        {
            Some(0) => start + 1,
            Some(offset) => start + offset,
            None => end,
        };
        let height = match &choices[start..end] {
            [Choice::Null] => PICKER_TEXT_ROW_HEIGHT,
            [Choice::Default] if columns > 1 => 34.,
            _ if columns > 1 => 72.,
            _ if has_icons => 42.,
            _ => PICKER_TEXT_ROW_HEIGHT,
        };
        rows.push(Row {
            choices: start..end,
            top,
            height,
        });
        top += height;
        start = end;
    }
    rows
}

#[allow(clippy::too_many_arguments)]
fn paint_choice(
    ui: &egui::Ui,
    response: &egui::Response,
    label: &str,
    icon: Option<egui::Image<'static>>,
    tint: Option<Color32>,
    choice: Choice,
    has_icons: bool,
    grid: bool,
    focused: bool,
    selected: bool,
) {
    let rect = response.rect;
    let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    painter.rect_filled(rect, 0., theme::LIGHT);
    if choice == Choice::Null {
        stripes(ui, rect);
    }
    if let Some(tint) = tint {
        painter.rect_filled(rect, 0., tint);
    }
    painter.hline(
        rect.x_range(),
        rect.top(),
        Stroke::new(1_f32, PICKER_BORDER),
    );
    if grid {
        painter.vline(rect.left(), rect.y_range(), Stroke::new(1_f32, theme::DARK));
    }
    if focused {
        painter.rect_filled(rect, 0., theme::ACCENT);
        if !selected {
            painter.rect_stroke(
                rect.shrink(1.),
                0.,
                Stroke::new(1_f32, Color32::from_rgb(255, 255, 68)),
                egui::StrokeKind::Inside,
            );
        }
    }
    if selected {
        let border = rect.shrink(2.);
        painter.extend(egui::Shape::dashed_line(
            &[
                border.left_top(),
                border.right_top(),
                border.right_bottom(),
                border.left_bottom(),
                border.left_top(),
            ],
            Stroke::new(if has_icons { 2. } else { 1_f32 }, Color32::WHITE),
            4.,
            3.,
        ));
    }
    let is_default = choice == Choice::Default;
    let has_picture = has_icons && choice != Choice::Null;
    let vertical = grid && !is_default;
    let image_size = if vertical {
        48.
    } else if grid {
        24.
    } else {
        32.
    };
    let font_size = if vertical {
        11.
    } else if is_default {
        12.
    } else {
        14.667
    };
    let color = if focused {
        Color32::BLACK
    } else {
        Color32::WHITE
    };
    let mut label = definition_names::choice_job(
        ui,
        label,
        FontId::proportional(font_size),
        color,
        if focused { theme::ACCENT } else { theme::LIGHT },
    );
    if is_default {
        for section in &mut label.sections {
            section.format.italics = true;
        }
    }
    let leading = if has_picture {
        image_size + if is_default { 4. } else { 8. }
    } else {
        0.
    };
    let width = rect.width() - 10. - if vertical { 0. } else { leading };
    let label = source_controls::truncated_galley(ui, width, label);
    if label.elided {
        response.clone().choice_tooltip(label.text());
    }
    let row_left = if is_default {
        rect.center().x - (leading + label.size().x) / 2.
    } else {
        rect.left() + 5.
    };
    if has_picture {
        let center = if vertical {
            egui::pos2(rect.center().x, rect.top() + 5. + image_size / 2.)
        } else {
            egui::pos2(row_left + image_size / 2., rect.center().y)
        };
        let icon_rect = Rect::from_center_size(center, Vec2::splat(image_size)).intersect(rect);
        if let Some(icon) = icon {
            icon.paint_at(ui, icon_rect);
        } else {
            stripes(ui, icon_rect);
        }
    }
    let label_pos = if vertical {
        rect.center_bottom() - egui::vec2(label.size().x / 2., label.size().y + 5.)
    } else {
        egui::pos2(row_left + leading, rect.center().y - label.size().y / 2.)
    };
    painter.galley(label_pos, label, color);
}

fn stripes(ui: &egui::Ui, rect: Rect) {
    egui::Image::new(egui::include_image!("../../assets/img/stripes.png"))
        .texture_options(egui::TextureOptions::NEAREST_REPEAT)
        .uv(Rect::from_min_size(egui::Pos2::ZERO, rect.size() / 8.))
        .paint_at(ui, rect);
}

#[cfg(test)]
mod tests {
    use super::*;

    const LONG_NAME: &str = "Waterfall_Upper_Terrace_At_The_Edge_Of_The_Lake";

    fn open_grid() -> impl FnMut(Vec<egui::Event>) -> (egui::FullOutput, Option<Choice>) {
        let ctx = egui::Context::default();
        theme::configure(&ctx);
        ctx.style_mut(|s| s.interaction.tooltip_delay = 0.);
        ctx.data_mut(|data| {
            data.insert_temp(picker_id().with("layouts"), json!([{"id":"grid","val":3}]))
        });
        let mut time = 0.;
        let mut draw = move |events| {
            time += 0.25;
            let mut picked = None;
            let output = ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(420., 420.),
                    )),
                    time: Some(time),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        let button = ui.add_sized([210., 30.], egui::Button::new("Terrain"));
                        if let Some(picker) = begin(&button) {
                            picked = show_popup(
                                ui,
                                &button,
                                picker,
                                Options {
                                    labels: &["River", LONG_NAME, "Lake", "Cliff"],
                                    null_label: Some("None"),
                                    default_label: Some("River (default)"),
                                    selected: Some(Choice::Value(0)),
                                    grid: Some(("grid".into(), None)),
                                },
                                |_| (None, None),
                            );
                        }
                    });
                },
            );
            (output, picked)
        };
        let button = egui::pos2(40., 20.);
        draw(vec![]);
        for pressed in [true, false] {
            draw(vec![
                egui::Event::PointerMoved(button),
                egui::Event::PointerButton {
                    pos: button,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                },
            ]);
        }
        draw
    }

    fn press(key: Key, modifiers: egui::Modifiers) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        }
    }

    #[test]
    fn enum_grid_reveals_long_names_and_navigates_to_the_adjacent_default_row() {
        let mut draw = open_grid();
        let long = LONG_NAME;
        let (menu, _) = draw(vec![]);
        let cell = menu
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == long => Some(s.clip_rect.center()),
                _ => None,
            })
            .expect("second grid cell");
        let (moved, _) = draw(vec![egui::Event::PointerMoved(cell)]);
        let focused = moved
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Text(t)
                    if ["River", long, "Lake", "Cliff"].contains(&t.galley.text())
                        && t.galley.job.sections[0].format.color == Color32::BLACK =>
                {
                    Some(t.galley.text())
                }
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(
            focused,
            [long],
            "only the hovered value has the focus color"
        );
        draw(vec![]);
        let (hover, _) = draw(vec![]);
        let labels: Vec<_> = hover
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == long => Some(t.galley.elided),
                _ => None,
            })
            .collect();
        assert_eq!(labels, [true, false], "short caption and full hover text");
        let keys = [Key::ArrowUp, Key::Enter].map(|key| press(key, egui::Modifiers::NONE));
        assert!(matches!(draw(keys.to_vec()).1, Some(Choice::Default)));
    }

    #[test]
    fn enum_grid_search_edits_text_with_modified_arrows() {
        for (modifiers, query, replacement) in [
            (egui::Modifiers::SHIFT, "Cli", "iff"),
            (
                egui::Modifiers::ALT | egui::Modifiers::SHIFT,
                "Lake",
                "Cliff",
            ),
        ] {
            let mut draw = open_grid();
            draw(vec![]);
            draw(vec![egui::Event::Text(query.into())]);
            draw(vec![press(Key::ArrowLeft, modifiers)]);
            draw(vec![egui::Event::Text(replacement.into())]);
            assert!(matches!(
                draw(vec![press(Key::Enter, egui::Modifiers::NONE)]).1,
                Some(Choice::Value(3))
            ));
        }
    }

    #[test]
    fn unmodified_arrows_navigate_matching_enum_cells() {
        let mut draw = open_grid();
        draw(vec![]);
        draw(vec![egui::Event::Text("i".into())]);
        draw(vec![press(Key::ArrowRight, egui::Modifiers::NONE)]);
        assert!(matches!(
            draw(vec![press(Key::Enter, egui::Modifiers::NONE)]).1,
            Some(Choice::Value(3))
        ));
    }

    #[test]
    fn enum_grid_search_can_correct_a_typo_when_no_cells_match() {
        let mut draw = open_grid();
        draw(vec![]);
        draw(vec![egui::Event::Text("Clxiff".into())]);
        draw(vec![press(Key::Home, egui::Modifiers::NONE)]);
        for _ in 0..2 {
            draw(vec![press(Key::ArrowRight, egui::Modifiers::NONE)]);
        }
        draw(vec![press(Key::Delete, egui::Modifiers::NONE)]);
        assert!(matches!(
            draw(vec![press(Key::Enter, egui::Modifiers::NONE)]).1,
            Some(Choice::Value(3))
        ));
    }
}
