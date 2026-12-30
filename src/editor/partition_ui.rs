//! World-only Free layout operations. The preview is read-only until confirmation.
use super::*;

pub(super) struct Partition {
    key: LevelKey,
    other: Option<LevelKey>,
    vertical: bool,
    at: i64,
    conflicts: Vec<ldtk_core::SplitConflict>,
    confirm: bool,
    second: bool,
    name: String,
    error: String,
}

fn name(p: &Project, key: LevelKey) -> &str {
    text(p.level_summary(key).unwrap(), "identifier", "Level")
}
fn geometry(p: &Project, key: LevelKey) -> ([i64; 2], [i64; 2], i64) {
    let l = p.level_summary(key).unwrap();
    let read = |k: &str| l[k].as_i64().unwrap_or(0);
    (
        [read("worldX"), read("worldY")],
        [read("pxWid"), read("pxHei")],
        p.json["defaultGridSize"].as_i64().unwrap_or(16).max(1),
    )
}

impl Partition {
    fn form(&mut self, ui: &mut egui::Ui, project: &Project, title: &str) -> (bool, bool) {
        use source_controls::{
            FormSelectAppearance, PROPERTY_LABEL_WIDTH, form_choice, form_row, form_select,
            form_text_box,
        };

        let caption = |key| definition_names::choice(project.level_summary(key).unwrap(), "Level");
        let first = caption(self.key);
        let a = first.as_ref();
        let mut allowed = true;
        let (name_label, note) = if let Some(other) = self.other {
            let second = caption(other);
            let b = second.as_ref();
            source_controls::truncated_label(
                ui,
                definition_names::choice_job(
                    ui,
                    &format!("{a}  +  {b}"),
                    theme::TextRole::StrongBody.font(),
                    ui.visuals().text_color(),
                    theme::MEDIUM,
                ),
            );
            match project.merge_bounds(self.key, other) {
                Ok([_, _, w, h]) => {
                    let (_, s, g) = geometry(project, self.key);
                    let (_, t, _) = geometry(project, other);
                    let blank = w * h - s[0] * s[1] - t[0] * t[1];
                    let mut size = format!("{w} × {h} px");
                    if blank > 0 {
                        let fill = if blank % (g * g) == 0 {
                            locale::format(
                                ui,
                                "Empty cells to add: {count}",
                                &[("count", &(blank / (g * g)).to_string())],
                            )
                        } else {
                            locale::format(
                                ui,
                                "Empty area to add: {area} px²",
                                &[("area", &blank.to_string())],
                            )
                        };
                        size.push_str(&format!("  ·  {fill}"));
                    }
                    ui.label(size);
                }
                Err(e) => {
                    allowed = false;
                    ui.colored_label(
                        theme::FIELD_ERROR,
                        locale::language(ui.ctx()).edit_error(&e.to_string()),
                    );
                }
            }
            // Level identifiers are literal project data, even when they
            // happen to match translated menu entries.
            form_row(ui, "Keep level", None, PROPERTY_LABEL_WIDTH, |ui| {
                let current = usize::from(self.second);
                let levels = [(a, true), (b, true)];
                if let Some(index) = form_select(
                    ui,
                    "keep-level",
                    ui.spacing().interact_size.y,
                    &levels,
                    Some(current),
                    levels[current].0,
                    FormSelectAppearance::Normal,
                ) && index != current
                {
                    self.second = index == 1;
                    self.name = name(project, if self.second { other } else { self.key }).into();
                    self.error.clear();
                }
            });
            (
                "Merged name",
                "The other level will be removed. Check level fields and external name references.",
            )
        } else {
            source_controls::truncated_label(
                ui,
                definition_names::choice_job(
                    ui,
                    a,
                    theme::TextRole::StrongBody.font(),
                    ui.visuals().text_color(),
                    theme::MEDIUM,
                ),
            );
            ui.label(self.sizes(project));
            form_row(ui, "Keep original on", None, PROPERTY_LABEL_WIDTH, |ui| {
                let sides = if self.vertical {
                    [("near", "Left side"), ("far", "Right side")]
                } else {
                    [("near", "Top side"), ("far", "Bottom side")]
                };
                let current = if self.second { "far" } else { "near" };
                if let Some(side) = form_choice(
                    ui,
                    "keep-side",
                    ui.spacing().interact_size.y,
                    current,
                    sides.into_iter(),
                ) {
                    self.second = side == "far";
                }
            });
            (
                "New level name",
                "Point fields follow their location. Check spawn points and external name references.",
            )
        };
        form_row(ui, name_label, None, PROPERTY_LABEL_WIDTH, |ui| {
            let size = [ui.available_width(), ui.spacing().interact_size.y];
            if ui.add_sized(size, form_text_box(&mut self.name)).changed() {
                self.error.clear();
            }
        });
        ui.label(locale::tr(ui, note));
        if !self.error.is_empty() {
            ui.colored_label(
                theme::FIELD_ERROR,
                locale::language(ui.ctx()).edit_error(&self.error),
            );
        }
        ui.horizontal_wrapped(|ui| {
            let apply = ui
                .add_enabled_ui(allowed && !self.name.trim().is_empty(), |ui| {
                    project_dialogs::action(ui, title, true).clicked()
                })
                .inner;
            (
                apply,
                project_dialogs::action(ui, "Cancel", false).clicked(),
            )
        })
        .inner
    }

    fn sizes(&self, p: &Project) -> String {
        let (_, size, g) = geometry(p, self.key);
        let a = usize::from(!self.vertical);
        let mut first = size;
        let mut second = size;
        first[a] = self.at;
        second[a] -= self.at;
        let dims = |s: [i64; 2]| {
            if s.iter().all(|n| n % g == 0) {
                format!("{} × {}", s[0] / g, s[1] / g)
            } else {
                format!("{} × {} px", s[0], s[1])
            }
        };
        format!("{}   |   {}", dims(first), dims(second))
    }

    fn update_cut(&mut self, p: &Project, pointer: [f32; 2], toggle: bool) -> bool {
        let (origin, size, g) = geometry(p, self.key);
        if toggle {
            self.vertical = !self.vertical;
        }
        let a = usize::from(!self.vertical);
        let at = (((pointer[a] - origin[a] as f32) / g as f32).round() as i64 * g)
            .max(g)
            .min((size[a] - 1) / g * g);
        if at != self.at || toggle || self.at == 0 {
            self.at = at;
            self.error.clear();
            self.conflicts.clear();
            match p.split_conflicts(self.key, self.vertical, at) {
                Ok(list) => self.conflicts = list,
                Err(e) => self.error = e.to_string(),
            }
        }
        self.conflicts.is_empty()
            && self.error.is_empty()
            && (0..2).all(|i| {
                pointer[i] >= origin[i] as f32 && pointer[i] < (origin[i] + size[i]) as f32
            })
    }
}

impl EditorApp {
    pub(super) fn merge_partner(&self, key: LevelKey) -> Option<LevelKey> {
        if self.world_selection.len() != 2 || !self.world_selection_contains(key) {
            return None;
        }
        let p = self.project.as_ref()?;
        p.level_keys_in_world(key.world)
            .find(|&k| k != key && self.world_selection_contains(k))
    }

    pub(super) fn begin_partition(&mut self, key: LevelKey, other: Option<LevelKey>) {
        let p = self.project.as_ref().unwrap();
        let (_, size, g) = geometry(p, key);
        let id = name(p, key);
        self.world_context.partition = Some(Partition {
            key,
            other,
            vertical: size[0] > g,
            at: 0,
            conflicts: vec![],
            confirm: other.is_some(),
            second: false,
            name: if other.is_some() {
                id.into()
            } else {
                level_name(p, &format!("{id}_2"))
            },
            error: String::new(),
        });
        self.camera_motion.cancel();
    }

    pub(super) fn partition_input(
        &mut self,
        ctx: &egui::Context,
        rect: Rect,
        response: &egui::Response,
    ) {
        let mut tool = self.world_context.partition.take().unwrap();
        if !self.world || (!tool.confirm && ctx.input(|i| i.key_pressed(Key::Escape))) {
            return;
        }
        if !tool.confirm {
            if let Some(pos) = ctx.pointer_hover_pos() {
                let (pan, delta, click, toggle) = ctx.input(|i| {
                    (
                        i.pointer.middle_down()
                            || i.key_down(Key::Space) && i.pointer.primary_down(),
                        i.pointer.delta(),
                        i.pointer.primary_pressed(),
                        i.key_pressed(Key::Tab),
                    )
                });
                if response.hovered() {
                    if pan {
                        self.viewport.center[0] -= delta.x / self.viewport.zoom;
                        self.viewport.center[1] -= delta.y / self.viewport.zoom;
                    }
                    self.wheel_zoom(ctx, rect, pos);
                    ctx.set_cursor_icon(egui::CursorIcon::Crosshair);
                }
                let pointer = self.context_pointer(ctx, rect, pos);
                let valid = tool.update_cut(self.project.as_ref().unwrap(), pointer, toggle);
                if response.hovered() && !pan && click && valid {
                    tool.confirm = true;
                }
            }
            self.world_context.partition = Some(tool);
            return;
        }
        let p = self.project.as_ref().unwrap();
        let title = if tool.other.is_some() {
            "Merge levels"
        } else {
            "Split level"
        };
        let modal = project_dialogs::show_dialog(
            ctx,
            egui::Id::new(("world-partition", title)),
            title,
            480.,
            |ui| tool.form(ui, p, title),
        );
        let (apply, cancel) = modal.inner;
        if cancel || modal.should_close() {
            return;
        }
        if apply {
            let key = tool.key;
            let id = tool.name.trim();
            let result = if let Some(other) = tool.other {
                let (keep, drop) = if tool.second {
                    (other, key)
                } else {
                    (key, other)
                };
                self.edit_partition(title, keep, |p| p.merge_levels(keep, drop, id))
            } else {
                self.edit_partition(title, key, |p| {
                    p.split_level(key, tool.vertical, tool.at, tool.second, id)
                })
            };
            // A modal shows its own feedback in place of the generic status toast.
            app_log::record(
                ctx,
                self.settings.path.as_deref(),
                &self.status,
                self.status_error,
            );
            if let Some(key) = result {
                self.navigate_level(key, false);
                self.status.clear();
                self.report_canvas_notice(if tool.other.is_some() {
                    notifications::CanvasNotice::LevelsMerged
                } else {
                    notifications::CanvasNotice::LevelSplit
                });
                return;
            }
            tool.error = std::mem::take(&mut self.status);
            self.status_error = false;
        }
        self.world_context.partition = Some(tool);
    }

    pub(super) fn partition_overlay(&mut self, ui: &egui::Ui, rect: Rect) {
        let tool = self.world_context.partition.as_ref().unwrap();
        let p = self.project.as_ref().unwrap();
        let painter = ui.painter().with_clip_rect(rect);
        let origin = self
            .viewport
            .level_render_canvas_origin(rect, ui.ctx().pixels_per_point());
        let screen =
            |point| egui::Pos2::from(self.viewport.to_screen(point, origin, rect.size().into()));
        if let Some(other) = tool.other {
            if let Ok([x, y, w, h]) = p.merge_bounds(tool.key, other) {
                let area = Rect::from_min_max(
                    screen([x as f32, y as f32]),
                    screen([(x + w) as f32, (y + h) as f32]),
                );
                painter.rect_filled(area, 0., theme::ACCENT.gamma_multiply(0.1));
                field_tools::picker_frame(&painter, area);
            }
            return;
        }
        let (start, size, _) = geometry(p, tool.key);
        let point = |x: f32, y: f32| screen([start[0] as f32 + x, start[1] as f32 + y]);
        let at = tool.at as f32;
        let cut = if tool.vertical {
            [point(at, 0.), point(at, size[1] as f32)]
        } else {
            [point(0., at), point(size[0] as f32, at)]
        };
        let blocked = !tool.conflicts.is_empty() || !tool.error.is_empty();
        let color = if blocked {
            theme::picker::CONFLICT
        } else {
            theme::picker::VALID
        };
        painter.line_segment(cut, Stroke::new(5_f32, theme::DARK));
        painter.line_segment(cut, Stroke::new(2.5_f32, color));
        for c in &tool.conflicts {
            let [x, y, w, h] = c.rect;
            let bounds = Rect::from_min_max(point(x, y), point(x + w, y + h)).expand(2.);
            painter.rect_filled(bounds, 0., color.gamma_multiply(0.3));
            painter.rect_stroke(
                bounds,
                1.,
                Stroke::new(2_f32, color),
                egui::StrokeKind::Outside,
            );
            let mut prev = bounds.center();
            for [px, py] in &c.path {
                let next = point(*px, *py);
                painter.line_segment([prev, next], Stroke::new(2_f32, color));
                painter.circle_filled(next, 4., color);
                prev = next;
            }
        }
        if tool.confirm {
            return;
        }
        field_tools::picker_frame(&painter, rect.shrink(14.));
        let mut hint = if let Some(c) = tool.conflicts.first() {
            format!(
                "{}  × {}   ·   {}",
                c.name,
                tool.conflicts.len(),
                locale::tr(
                    ui,
                    if c.path.is_empty() {
                        "Cut crosses an entity"
                    } else {
                        "Cut crosses a path"
                    }
                )
            )
        } else if blocked {
            locale::language(ui.ctx()).edit_error(&tool.error)
        } else {
            tool.sizes(p)
        };
        hint.push('\n');
        hint.push_str(locale::tr(
            ui,
            if blocked {
                "Move cut · Tab to rotate"
            } else {
                "Click splits · Tab rotates"
            },
        ));
        if field_tools::picker_banner(
            ui.ctx(),
            "level-split-instructions",
            &hint,
            field_tools::PICKER_MESSAGE_WIDTH,
            blocked,
        ) {
            self.cancel_world_context();
        }
    }
}
