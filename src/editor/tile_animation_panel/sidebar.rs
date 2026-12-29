use super::super::panels::panel_layout::{definition_sidebar::*, source_definition_menu};
use super::*;

#[derive(Clone, Copy)]
struct RowDrag {
    uid: i64,
    base: i64,
}

pub(super) fn show(
    ui: &mut egui::Ui,
    state: &mut TileAnimationEditor,
    definitions: &[&TileAnimation],
    sheet: &Sheet,
    editable: bool,
    edits: &mut Vec<Edit>,
) {
    let uid = state.tileset.unwrap();
    ui.spacing_mut().item_spacing = egui::vec2(4., 4.);
    ui.add_space(3.);
    let width = ui.available_width();
    if state.picking_base {
        if source_controls::add_sized_button(
            ui,
            [width, 41.],
            egui::Button::new(locale::tr(ui, "Cancel base tile selection")),
        )
        .clicked()
        {
            state.picking_base = false;
            state.atlas_press = None;
        }
    } else {
        let add = ui
            .add_enabled_ui(editable, |ui| definition_list_add(ui, [width, 41.]))
            .inner;
        let label = locale::tr(ui, "Create tile animation");
        add.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, editable, label));
        if add.action_tooltip(label).clicked() {
            state.picking_base = true;
            state.playing_since = None;
            state.atlas_press = None;
        }
    }
    let filter = definition_list_search(ui, ("animations", uid));
    let height = (ui.available_height() - 10.).max(30.);
    definition_list_frame().show(ui, |ui| {
        ui.set_width((width - 10.).max(1.));
        egui::ScrollArea::vertical()
            .id_salt(("animations", uid))
            .max_height(height)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if state.picking_base {
                    ui.disable();
                }
                let editable = editable && ui.is_enabled();
                ui.set_min_height(height);
                egui::Frame::new().inner_margin(4).show(ui, |ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(8., 1.);
                    let mut matches = 0;
                    for (index, &a) in definitions.iter().enumerate() {
                        let base = a.base_tile_id;
                        let label =
                            locale::format(ui, "Base tile #{id}", &[("id", &base.to_string())]);
                        let label = a
                            .display_name
                            .as_deref()
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map_or(label, |name| format!("{name} · #{base}"));
                        if !filter.is_empty() && !label.to_lowercase().contains(&filter) {
                            continue;
                        }
                        matches += 1;
                        let active = state.active_base() == Some(base);
                        let fill = if active { theme::ACCENT } else { theme::MEDIUM };
                        let entry = ui
                            .push_id(base, |ui| {
                                egui::Frame::new()
                                    .fill(fill)
                                    .inner_margin(egui::Margin::symmetric(4, 3))
                                    .show(ui, |ui| {
                                        ui.horizontal(|ui| {
                                            row_contents(
                                                ui, a, &label, sheet, state, editable, edits,
                                            );
                                        })
                                    })
                            })
                            .inner;
                        let rect = entry.response.rect;
                        if !active && entry.response.contains_pointer() {
                            ui.painter().rect_stroke(
                                rect,
                                0.,
                                Stroke::new(2_f32, Color32::from_white_alpha(166)),
                                StrokeKind::Inside,
                            );
                        }
                        if editable
                            && let Some(drag) = egui::DragAndDrop::payload::<RowDrag>(ui.ctx())
                            && drag.uid == uid
                            && drag.base != base
                            && ui.rect_contains_pointer(rect)
                            && let Some(from) =
                                definitions.iter().position(|a| a.base_tile_id == drag.base)
                        {
                            let after = ui
                                .input(|i| i.pointer.interact_pos())
                                .is_some_and(|p| p.y >= rect.center().y);
                            ui.painter().hline(
                                rect.x_range(),
                                if after { rect.bottom() } else { rect.top() },
                                Stroke::new(2_f32, theme::ACCENT),
                            );
                            if ui.input(|i| i.pointer.primary_released()) {
                                let slot = index + usize::from(after);
                                let destination = slot - usize::from(from < slot);
                                if from != destination {
                                    edits.push(Edit::Reorder(uid, drag.base, destination));
                                }
                            }
                        }
                    }
                    if matches == 0 {
                        ui.weak(locale::tr(
                            ui,
                            if definitions.is_empty() {
                                "This atlas has no animations"
                            } else {
                                "No matching animations"
                            },
                        ));
                    }
                });
            });
    });
}

fn row_contents(
    ui: &mut egui::Ui,
    a: &TileAnimation,
    label: &str,
    sheet: &Sheet,
    state: &mut TileAnimationEditor,
    editable: bool,
    edits: &mut Vec<Edit>,
) {
    let uid = a.tileset_uid;
    let base = a.base_tile_id;
    let active = state.active_base() == Some(base);
    let ink = if active { Color32::BLACK } else { theme::TEXT };
    let grip = compact_definition_grip(ui, 27.);
    if editable {
        grip.on_hover_cursor(egui::CursorIcon::Grab)
            .dnd_set_drag_payload(RowDrag { uid, base });
    }
    let (body_rect, body) = compact_definition_body(ui, 27., 18.);
    let thumb = Rect::from_center_size(
        body_rect.left_center() + egui::vec2(12., 0.),
        Vec2::splat(24.),
    );
    sheet.draw(ui.painter(), thumb, base);
    let font = FontId::proportional(14.);
    let text_area = body_rect.with_min_x(thumb.right() + 6.);
    let count = frame_count(ui, a.frames.len());
    let count_galley = ui
        .painter()
        .layout_no_wrap(count.clone(), FontId::proportional(12.), ink);
    let count_rect = Align2::RIGHT_CENTER.align_size_within_rect(count_galley.size(), text_area);
    let compact = format!("#{base}");
    let width = |s: &str| {
        ui.painter()
            .layout_no_wrap(s.to_owned(), font.clone(), ink)
            .size()
            .x
    };
    let available = count_rect.left() - 4. - text_area.left();
    // Keep distinguishing suffixes visible before spending room on frame count or tile ID.
    let name = a
        .display_name
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty());
    let show_count = width(name.unwrap_or(&compact)) <= available;
    let name_rect = if show_count {
        ui.painter_at(text_area)
            .galley(count_rect.min, count_galley, ink);
        text_area.with_max_x(count_rect.left() - 4.)
    } else {
        text_area
    };
    let visible = if width(label) <= name_rect.width() {
        label
    } else {
        name.unwrap_or(&compact)
    };
    if source_controls::single_line_text(ui, name_rect, Align2::LEFT_CENTER, visible, font, ink)
        || visible != label
        || !show_count
    {
        body.clone().detail_tooltip(format!("{label} · {count}"));
    }
    body.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, active, label)
    });
    if body.clicked() {
        state.select(Some(base), false);
    }
    ui.add_enabled_ui(editable, |ui| {
        source_definition_menu(ui, Some(egui::vec2(18., 27.)), &body, |ui| {
            row_menu(ui, a, state, edits);
        })
    });
}

fn row_menu(
    ui: &mut egui::Ui,
    a: &TileAnimation,
    state: &mut TileAnimationEditor,
    edits: &mut Vec<Edit>,
) {
    let uid = a.tileset_uid;
    let base = a.base_tile_id;
    if source_controls::context_menu_item(ui, "Reverse frames").clicked() {
        let mut updated = a.clone();
        updated.frames.reverse();
        if updated != *a {
            if state.base == Some(base) {
                state.select_frame(a.frames.len().saturating_sub(state.selected_frame + 1));
            }
            edits.push(Edit::Set(updated));
        }
        ui.close();
    }
    source_controls::context_submenu(ui, "Set all frame durations", |ui| {
        let key = ui.id().with(("all durations", uid, base));
        // Both the value and any uncommitted text belong to this opening only.
        let frame = ui.ctx().cumulative_frame_nr();
        let (_, opened, mut ms) = ui
            .data(|d| d.get_temp::<(u64, u64, u64)>(key))
            .filter(|(last, _, _)| frame <= last + 1)
            .unwrap_or((frame, frame, a.frames[0].duration_ms));
        ui.scope_builder(
            egui::UiBuilder::new()
                .id_salt((key, opened))
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
            |ui| {
                let entered = source_controls::number_input_sized(
                    ui,
                    "ms",
                    &ms.to_string(),
                    source_controls::NumberStyle::IntegerSlider {
                        min: 1.,
                        max: u64::MAX as f64,
                        speed: 1.,
                        placeholder: None,
                    },
                    84.,
                );
                if let Some(value) = entered.and_then(|v| v.parse::<u64>().ok()) {
                    ms = value.max(1);
                }
                ui.label(RichText::new("ms").font(theme::TextRole::FormValue.font()));
                if project_dialogs::action_with_width(ui, "Apply", true, 72.).clicked() {
                    if a.frames.iter().any(|f| f.duration_ms != ms) {
                        let mut updated = a.clone();
                        updated.frames.iter_mut().for_each(|f| f.duration_ms = ms);
                        edits.push(Edit::Set(updated));
                        if state.base == Some(base) {
                            state.select_frame(state.selected_frame);
                        }
                    }
                    ui.close();
                }
            },
        );
        ui.data_mut(|d| d.insert_temp(key, (frame, opened, ms)));
    });
    if source_controls::context_menu_item(ui, "Delete animation").clicked() {
        edits.push(Edit::Remove(uid, base));
        if state.base == Some(base) {
            state.select(None, false);
        }
        ui.close();
    }
}
