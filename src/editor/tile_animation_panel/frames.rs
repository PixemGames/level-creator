use super::*;
use crate::canvas::animation::Timeline;

#[derive(Clone, Copy)]
pub(super) enum Drag {
    Tile(i64),
    Frame(usize),
}

pub(super) enum FrameEdit {
    Append(Vec<i64>),
    RemoveTiles(Vec<i64>),
    Drop(Drag, usize),
    Remove(usize),
    Duration(usize, u64),
}

pub(super) fn apply(a: &mut TileAnimation, state: &mut TileAnimationEditor, edit: FrameEdit) {
    let frames = &mut a.frames;
    let before = frames.len();
    let current = state.selected_frame.min(before.saturating_sub(1));
    let selected = match edit {
        FrameEdit::Append(ids) => {
            let mut used: HashSet<_> = frames.iter().map(|f| f.tile_id).collect();
            frames.extend(
                ids.into_iter()
                    .filter(|id| used.insert(*id))
                    .map(|tile_id| AnimationFrame {
                        tile_id,
                        duration_ms: 100,
                    }),
            );
            if before == frames.len() {
                return;
            }
            frames.len() - 1
        }
        FrameEdit::RemoveTiles(ids) => {
            let removed: HashSet<_> = ids.into_iter().collect();
            let remaining_before = frames
                .iter()
                .take(current)
                .filter(|f| !removed.contains(&f.tile_id))
                .count();
            frames.retain(|f| !removed.contains(&f.tile_id));
            if before == frames.len() {
                return;
            }
            remaining_before.min(frames.len().saturating_sub(1))
        }
        FrameEdit::Drop(drag, mut at) => {
            if at > before {
                return;
            }
            let frame = match drag {
                Drag::Tile(tile_id) => AnimationFrame {
                    tile_id,
                    duration_ms: 100,
                },
                Drag::Frame(from) if from < before => {
                    at -= usize::from(from < at);
                    if from == at {
                        return;
                    }
                    frames.remove(from)
                }
                Drag::Frame(_) => return,
            };
            frames.insert(at, frame);
            at
        }
        FrameEdit::Remove(index) => {
            frames.remove(index);
            (current - usize::from(index < current)).min(frames.len().saturating_sub(1))
        }
        FrameEdit::Duration(index, ms) => {
            if frames[index].duration_ms == ms {
                return;
            }
            frames[index].duration_ms = ms;
            current
        }
    };
    state.select_frame(selected);
}

fn drop_target(ui: &egui::Ui, row: Rect, index: usize, append: bool) -> Option<FrameEdit> {
    if !ui.rect_contains_pointer(row) || !egui::DragAndDrop::has_payload_of_type::<Drag>(ui.ctx()) {
        return None;
    }
    let after = !append
        && ui
            .input(|i| i.pointer.interact_pos())
            .is_some_and(|p| p.y >= row.center().y);
    let y = if after {
        row.bottom() - 1.
    } else {
        row.top() + 1.
    };
    ui.painter()
        .hline(row.x_range(), y, Stroke::new(3_f32, theme::ACCENT));
    if ui.input(|i| i.pointer.primary_released()) {
        egui::DragAndDrop::take_payload::<Drag>(ui.ctx())
            .map(|d| FrameEdit::Drop(*d, index + usize::from(after)))
    } else {
        None
    }
}

pub(super) fn show(
    ui: &mut egui::Ui,
    area: Rect,
    sheet: &Sheet,
    state: &mut TileAnimationEditor,
    a: Option<&mut TileAnimation>,
    editable: bool,
) {
    let mut column = child(
        ui,
        ("animation sequence", state.tileset, state.active_base()),
        area,
    );
    let (heading, hover) =
        column.allocate_exact_size(egui::vec2(area.width(), 34.), Sense::hover());
    let title_rect = column.painter().text(
        heading.left_center(),
        Align2::LEFT_CENTER,
        locale::tr(ui, "Frame sequence"),
        theme::TextRole::SectionTitle.font(),
        theme::ACCENT,
    );
    let Some(a) = a else { return };
    let count = frame_count(ui, a.frames.len());
    let total: u128 = a.frames.iter().map(|f| u128::from(f.duration_ms)).sum();
    let summary = format!("{count} · {total} ms");
    let weak = column.visuals().weak_text_color();
    for label in [&summary, &count] {
        let galley = column.painter().layout_no_wrap(
            label.clone(),
            theme::TextRole::PropertyLabel.font(),
            weak,
        );
        if galley.size().x <= heading.right() - title_rect.right() - 5. {
            column.painter().galley(
                Align2::RIGHT_CENTER
                    .anchor_size(heading.right_center(), galley.size())
                    .min,
                galley,
                weak,
            );
            break;
        }
    }
    hover.detail_tooltip(&summary);
    let height = column
        .available_height()
        .min(a.frames.len() as f32 * 46. + 42.)
        .max(40.);
    let viewport = column
        .allocate_exact_size(egui::vec2(area.width(), height), Sense::hover())
        .0;
    backdrop(&column, viewport);
    let mut list = child(&mut column, "frame rows", viewport.shrink(4.));
    let mut edits = vec![];
    egui::ScrollArea::vertical()
        .id_salt("sequence")
        .auto_shrink([false, false])
        .scroll_source(egui::scroll_area::ScrollSource {
            drag: false,
            ..Default::default()
        })
        .show(&mut list, |ui| {
            ui.spacing_mut().item_spacing.y = 2.;
            for (index, frame) in a.frames.iter().enumerate() {
                let row = ui
                    .allocate_exact_size(egui::vec2(ui.available_width(), 44.), Sense::hover())
                    .0;
                if !ui.is_rect_visible(row) {
                    continue;
                }
                let thumb = Rect::from_min_size(row.min + egui::vec2(3., 2.), Vec2::splat(40.));
                let current = index == state.selected_frame;
                if current {
                    ui.painter()
                        .rect_filled(row, 1., theme::ACCENT.gamma_multiply(0.13));
                }
                ui.painter().rect_filled(thumb, 1., theme::MEDIUM);
                sheet.draw(ui.painter(), thumb.shrink(2.), frame.tile_id);
                ui.painter().rect_stroke(
                    thumb,
                    1.,
                    if current {
                        Stroke::new(2_f32, theme::ACCENT)
                    } else {
                        Stroke::new(1_f32, theme::LIGHT)
                    },
                    StrokeKind::Inside,
                );
                let label = locale::format(
                    ui,
                    "Frame {index} · Tile #{id}",
                    &[
                        ("index", &(index + 1).to_string()),
                        ("id", &frame.tile_id.to_string()),
                    ],
                );
                let picture = ui
                    .interact(
                        thumb,
                        ui.id().with(("frame thumbnail", index)),
                        Sense::click_and_drag(),
                    )
                    .detail_tooltip(&label);
                picture.widget_info(|| {
                    egui::WidgetInfo::selected(
                        egui::WidgetType::SelectableLabel,
                        true,
                        current,
                        &label,
                    )
                });
                if editable {
                    picture.dnd_set_drag_payload(Drag::Frame(index));
                }
                if picture.clicked() {
                    state.select_frame(index);
                    ui.ctx().request_repaint();
                }
                let delete_size = egui::vec2(28., 32.);
                let delete_rect = Rect::from_center_size(
                    row.right_center() - egui::vec2(3. + delete_size.x / 2., 0.),
                    delete_size,
                );
                let field_width = (delete_rect.left() - thumb.right() - 37.).clamp(30., 64.);
                let input_rect = Rect::from_min_size(
                    egui::pos2(thumb.right() + 6., row.center().y - 16.5),
                    egui::vec2(field_width, 33.),
                );
                let mut number = child(ui, ("duration", index), input_rect);
                let entered = number
                    .add_enabled_ui(editable, |ui| {
                        source_controls::number_input_sized(
                            ui,
                            "ms",
                            &frame.duration_ms.to_string(),
                            source_controls::NumberStyle::Plain { placeholder: None },
                            field_width,
                        )
                    })
                    .inner;
                if let Some(value) = entered
                    .and_then(|v| v.parse::<u64>().ok())
                    .filter(|n| *n > 0)
                {
                    edits.push(FrameEdit::Duration(index, value));
                }
                ui.painter().text(
                    input_rect.right_center() + egui::vec2(5., 0.),
                    Align2::LEFT_CENTER,
                    "ms",
                    theme::TextRole::FormValue.font(),
                    theme::TEXT,
                );
                let mut actions = child(ui, ("delete frame", index), delete_rect.expand(1.));
                actions.spacing_mut().button_padding = Vec2::splat(4.);
                let delete = actions
                    .add_enabled_ui(editable, |ui| {
                        let icon = egui::Image::new(egui::include_image!(
                            "../../../assets/icons/delete.svg"
                        ))
                        .fit_to_exact_size(Vec2::splat(18.));
                        source_controls::colored_button(
                            ui,
                            delete_size,
                            egui::Button::image(icon).corner_radius(2.),
                            theme::button::DANGER,
                        )
                    })
                    .inner;
                let label = locale::format(
                    ui,
                    "Delete frame {index}",
                    &[("index", &(index + 1).to_string())],
                );
                delete.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::WidgetType::Button, editable, &label)
                });
                if delete.action_tooltip(label).clicked() {
                    edits.push(FrameEdit::Remove(index));
                }
                ui.painter().hline(
                    row.x_range(),
                    row.bottom(),
                    Stroke::new(1_f32, theme::MEDIUM),
                );
                if editable && let Some(drop) = drop_target(ui, row, index, false) {
                    edits.push(drop);
                }
            }
            let end = ui
                .allocate_exact_size(egui::vec2(ui.available_width(), 32.), Sense::hover())
                .0;
            let dragging = egui::DragAndDrop::has_payload_of_type::<Drag>(ui.ctx());
            if dragging {
                ui.painter()
                    .rect_filled(end, 1., theme::ACCENT.gamma_multiply(0.1));
                ui.painter().rect_stroke(
                    end,
                    1.,
                    Stroke::new(1_f32, theme::ACCENT),
                    StrokeKind::Inside,
                );
            }
            let label = if a.frames.is_empty() && !dragging {
                "Choose the first frame in the atlas"
            } else {
                "Drop at end"
            };
            ui.painter().text(
                end.center(),
                Align2::CENTER_CENTER,
                locale::tr(ui, label),
                theme::TextRole::PropertyLabel.font(),
                if dragging { theme::ACCENT } else { weak },
            );
            if editable && let Some(drop) = drop_target(ui, end, a.frames.len(), true) {
                edits.push(drop);
            }
        });
    for edit in edits {
        apply(a, state, edit);
    }
}

pub(super) fn tiling_width(ui: &egui::Ui) -> f32 {
    let label = egui::WidgetText::from(locale::tr(ui, "Tiled preview")).into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        f32::INFINITY,
        egui::TextStyle::Body,
    );
    // The preview child uses a six-point item gap independently of the outer panel.
    (source_controls::CHECKBOX_WIDTH + 6. + label.size().x + 2.).max(94.)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn preview(
    ui: &mut egui::Ui,
    header: Rect,
    image: Rect,
    toolbar: Rect,
    size: f32,
    sheet: &Sheet,
    state: &mut TileAnimationEditor,
    a: Option<&TileAnimation>,
) {
    let title = ui.painter().text(
        header.left_center(),
        Align2::LEFT_CENTER,
        locale::tr(ui, "Tile preview"),
        theme::TextRole::SectionTitle.font(),
        theme::ACCENT,
    );
    let mut toggle = child(
        ui,
        "preview tiling",
        header.with_min_x((header.right() - tiling_width(ui)).max(title.right() + 4.)),
    );
    let has_frames = a.is_some_and(|a| !a.frames.is_empty());
    toggle.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
        ui.add_enabled_ui(has_frames, |ui| {
            source_controls::checkbox(ui, &mut state.tiled, "Tiled preview")
        })
    });
    backdrop(ui, image);
    let now = ui.input(|i| i.time);
    let mut elapsed = 0.;
    if let Some(a) = a.filter(|a| !a.frames.is_empty()) {
        let timeline = Timeline::new(a);
        elapsed = state.playing_since.map_or_else(
            || {
                state
                    .paused_ms
                    .unwrap_or_else(|| timeline.frame_start_ms(state.selected_frame))
            },
            |since| (now - since) * 1000.,
        );
        let current = timeline.sample_sync(elapsed);
        if state.playing_since.is_some() {
            state.selected_frame = current.index;
        }
        let surface = Rect::from_center_size(
            egui::pos2(image.center().x.round(), image.center().y.round()),
            Vec2::splat(size),
        );
        ui.painter()
            .rect_filled(surface.expand(4.), 0., theme::MEDIUM);
        atlas::checkerboard(ui, surface, surface.size());
        let side = if state.tiled { 3 } else { 1 };
        let cell_size = size / side as f32;
        let mut next = current.next_frame_ms;
        for y in 0..side {
            for x in 0..side {
                let sample = timeline.sample_preview(elapsed, [x, y]);
                if let Some(delay) = sample.next_change_ms {
                    next = next.min(delay);
                }
                let rect = Rect::from_min_size(
                    surface.min + egui::vec2(x as f32, y as f32) * cell_size,
                    Vec2::splat(cell_size),
                );
                sheet.draw(ui.painter(), rect, sample.tile_id);
            }
        }
        if state.playing_since.is_some() && a.frames.len() > 1 {
            canvas::animation::request_repaint_after_ms(ui.ctx(), next);
        }
    } else {
        let text = if state.picking_base {
            "Pick a base tile in the atlas"
        } else {
            "No frames to preview"
        };
        let galley = ui.painter().layout(
            locale::tr(ui, text).to_owned(),
            theme::TextRole::PropertyLabel.font(),
            ui.visuals().weak_text_color(),
            image.width() - 12.,
        );
        ui.painter().galley(
            Align2::CENTER_CENTER
                .anchor_size(image.center(), galley.size())
                .min,
            galley,
            ui.visuals().weak_text_color(),
        );
    }
    let mut bar = child(ui, "playback", toolbar.expand(1.));
    let playing = state.playing_since.is_some();
    let action = locale::tr(
        ui,
        if playing {
            "Pause tile preview"
        } else {
            "Play tile preview"
        },
    );
    let button = bar
        .add_enabled_ui(has_frames, |ui| {
            source_controls::add_sized_button(ui, egui::vec2(34., 32.), egui::Button::new(""))
        })
        .inner;
    button.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, has_frames, action));
    let ink = if has_frames {
        Color32::WHITE
    } else {
        ui.visuals().weak_text_color()
    };
    let c = button.rect.center();
    if playing {
        for x in [-3.5, 3.5] {
            ui.painter().rect_filled(
                Rect::from_center_size(c + egui::vec2(x, 0.), egui::vec2(3., 12.)),
                0.,
                ink,
            );
        }
    } else {
        ui.painter().add(egui::Shape::convex_polygon(
            vec![
                c + egui::vec2(-3., -6.),
                c + egui::vec2(6., 0.),
                c + egui::vec2(-3., 6.),
            ],
            ink,
            Stroke::NONE,
        ));
    }
    if button.action_tooltip(action).clicked() {
        if playing {
            state.playing_since = None;
            state.paused_ms = Some(elapsed);
        } else {
            state.playing_since = Some(now - elapsed / 1000.);
        }
        ui.ctx().request_repaint();
    }
}
