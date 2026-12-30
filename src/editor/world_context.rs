//! World canvas context actions and the source level-location picker.
use super::{
    context_menu::{Menu, Row},
    panels::source_controls,
    *,
};
use serde_json::json;
#[path = "partition_ui.rs"]
mod partition_ui;

fn regular_click(modifiers: egui::Modifiers) -> bool {
    modifiers.is_none() || cfg!(target_os = "macos") && modifiers == egui::Modifiers::CTRL
}

enum RightGesture {
    Pending,
    Click,
    Pan,
    Cancel,
}

// Track the whole path, including a press and release delivered in one frame.
// Returning to the press point after a pan must not open the menu.
fn right_gesture(ctx: &egui::Context, anchor: egui::Pos2) -> RightGesture {
    let tolerance = ctx.options(|o| o.input_options.max_click_dist);
    ctx.input(|input| {
        let mut drag = false;
        for event in &input.events {
            match event {
                egui::Event::PointerMoved(pos) => drag |= anchor.distance(*pos) > tolerance,
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Secondary,
                    pressed,
                    ..
                } => {
                    if *pressed {
                        drag = false;
                    } else {
                        drag |= anchor.distance(*pos) > tolerance;
                        break;
                    }
                }
                egui::Event::PointerGone | egui::Event::WindowFocused(false) => {
                    return RightGesture::Cancel;
                }
                _ => {}
            }
        }
        if drag {
            RightGesture::Pan
        } else if input.pointer.secondary_released() {
            RightGesture::Click
        } else if input.pointer.secondary_down() {
            RightGesture::Pending
        } else {
            RightGesture::Cancel
        }
    })
}

#[derive(Default)]
pub(super) struct WorldContext {
    menu: Option<WorldMenu>,
    right_press: Option<egui::Pos2>,
    canvas: Option<canvas_context::CanvasMenu>,
    world_actions: Option<Menu<MenuAction>>,
    partition: Option<partition_ui::Partition>,
    pub(super) picking: bool,
    duplicate_source: Option<LevelKey>,
    preview: Option<PlacementPreview>,
}
impl WorldContext {
    pub(super) fn partition_active(&self) -> bool {
        self.partition.is_some()
    }

    pub(super) fn menu_open(&self) -> bool {
        self.menu.is_some()
    }

    pub(super) fn outside_level_menu(&self) -> bool {
        self.menu.is_some_and(|menu| menu.level.is_none())
    }
}

#[derive(Clone, Copy)]
struct WorldMenu {
    screen: egui::Pos2,
    position: [f32; 2],
    level: Option<LevelKey>,
}
#[derive(Clone, Copy)]
enum MenuAction {
    New,
    PlayHere([i32; 2]),
    SetPlaytestPoint(LevelKey, [i32; 2]),
    Split(LevelKey),
    Merge(LevelKey, LevelKey),
    Duplicate(LevelKey),
    Delete(LevelKey),
    World(usize),
    Move(LevelKey, usize),
}

struct PlacementPreview {
    position: [f32; 2],
    grid: bool,
    depth: i64,
    spot: Spot,
}

#[derive(Clone, Copy, Debug)]
struct Spot {
    rect: [f32; 4],
    size: [i32; 2],
    index: Option<usize>,
    overlaps: bool,
}

pub(super) fn container(p: &Project, world: Option<usize>) -> &Value {
    world
        .and_then(|i| p.json["worlds"].get(i))
        .unwrap_or(&p.json)
}
fn round(value: f32) -> f32 {
    value.round()
}
fn overlaps(a: [f32; 4], b: [f32; 4]) -> bool {
    a[0] < b[2] && a[0] + a[2] > b[0] && a[1] < b[3] && a[1] + a[3] > b[1]
}
fn normalize_linear(p: &mut Project, world: Option<usize>) {
    if text(container(p, world), "worldLayout", "Free").starts_with("Linear") {
        for key in p.level_keys_in_world(world) {
            if let Some(level) = p.level_mut(key) {
                level["worldX"] = json!(-1);
                level["worldY"] = json!(-1);
            }
        }
    }
}
fn level_name(p: &Project, base: &str) -> String {
    panels::unique_name(
        &p.cleanup_identifier(base),
        p.level_keys()
            .into_iter()
            .filter_map(|key| p.level_summary(key)?["identifier"].as_str()),
    )
}
impl EditorApp {
    fn context_placements(&self) -> Vec<(LevelKey, [f32; 4])> {
        self.project
            .as_ref()
            .map(|p| {
                canvas::placements(
                    p,
                    LevelKey {
                        world: self.active_world,
                        level: 0,
                    },
                )
            })
            .unwrap_or_default()
    }
    fn context_pointer(&self, ctx: &egui::Context, rect: Rect, pointer: egui::Pos2) -> [f32; 2] {
        if let (Some(project), Some(key)) = (&self.project, self.selected) {
            self.canvas_pointer_pixels(project, key, rect, pointer, ctx.pixels_per_point())
                .1
        } else {
            // An empty world has no level to use as the coordinate origin.
            self.viewport.pointer_pixel(
                pointer.into(),
                rect.min.into(),
                rect.size().into(),
                [0.; 2],
                ctx.pixels_per_point(),
            )
        }
    }
    // Display shortcuts may hide entities, restrict picking to one layer or
    // clear a selection. Keep the popup anchored but refresh its legal actions.
    pub(super) fn refresh_canvas_menu(&mut self, ctx: &egui::Context) {
        if let Some(menu) = self.world_context.menu
            && let Some(key) = self.world_context.canvas.as_ref().map(|c| c.key)
            && self.selected == Some(key)
        {
            self.world_context.canvas = Some(self.canvas_menu(ctx, key, menu.position));
        }
    }

    pub(super) fn world_context_menu(
        &mut self,
        ctx: &egui::Context,
        rect: Rect,
        response: &egui::Response,
    ) -> bool {
        let busy = self.is_busy();
        let keep_menu_during_save = self.world_context.menu_open()
            && (self.saving.is_some() || self.holding_save_completion());
        let covered_by_search = self.command_palette && self.world_context.menu_open();
        if self.project.as_deref().is_none_or(Project::is_backup)
            || self.picking_entity_ref()
            || self
                .panel
                .is_some_and(|panel| !matches!(panel, Panel::Entity | Panel::World))
            || busy && !keep_menu_during_save
            || self.pending.is_some()
            || self.crash.is_some()
            || self.clicktrap
            || text_editor::is_open(ctx)
            || world_form_dialog::is_open(ctx)
            || help::changelog_is_open(ctx)
            || self.command_palette && !covered_by_search
            || self.command_open
            || !self.resource_missing.is_empty()
            || self.layer_dialog.is_some()
            || !self.atlas_remaps.is_empty()
        {
            self.cancel_world_context();
            return false;
        }
        if self.world_context.partition_active() {
            self.partition_input(ctx, rect, response);
            return true;
        }
        if self.world_context.picking {
            if !self.world {
                self.cancel_world_context();
                return false;
            }
            if self.fit {
                self.camera_motion.cancel();
                if let (Some(p), Some(key)) = (&self.project, self.selected) {
                    self.viewport.fit_world(
                        canvas::bounds(p, key, true),
                        rect.size().into(),
                        ctx.pixels_per_point(),
                    );
                }
                self.fit = false;
            }
            if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                self.cancel_world_context();
                return true;
            }
            if response.hovered()
                && let Some(pointer) = ctx.pointer_hover_pos()
            {
                let (pan, delta, primary, space) = ctx.input(|i| {
                    (
                        i.pointer.button_down(egui::PointerButton::Middle),
                        i.pointer.delta(),
                        i.pointer.primary_pressed(),
                        i.key_down(egui::Key::Space),
                    )
                });
                if pan || (space && ctx.input(|i| i.pointer.primary_down())) {
                    if delta.length_sq() > 0.0 {
                        self.camera_motion.cancel_pan();
                    }
                    self.viewport.center[0] -= delta.x / self.viewport.zoom;
                    self.viewport.center[1] -= delta.y / self.viewport.zoom;
                }
                self.wheel_zoom(ctx, rect, pointer);
                if !self.world_context.picking {
                    return true;
                }
                let position = self.context_pointer(ctx, rect, pointer);
                ctx.set_cursor_icon(egui::CursorIcon::Cell);
                // Revalidate against live data on click. Idle repaints need no world scan.
                if primary && !space && !pan && self.create_level_at(position) {
                    return true;
                }
                if primary
                    || self.world_context.preview.as_ref().is_none_or(|p| {
                        p.position != position || p.grid != self.grid || p.depth != self.world_depth
                    })
                {
                    self.world_context.preview =
                        self.level_insert_spot(position)
                            .map(|spot| PlacementPreview {
                                position,
                                grid: self.grid,
                                depth: self.world_depth,
                                spot,
                            });
                }
            }
            return true;
        }
        let canvas_ready = !self.world
            && !self.picking_field()
            && !self.picking_map_brush
            && !self.stroke
            && self.gesture.is_none()
            && self.level_resize.is_none()
            && self.camera_drag.is_none();
        let select = canvas_ready && self.active_tool() == EditTool::Select;
        let mut trigger = ctx.input(tools::context_press).filter(|(pos, _)| {
            response.interact_rect.contains(*pos)
                && ctx
                    .layer_id_at(*pos)
                    .is_none_or(|layer| layer == response.layer_id)
        });
        // Only a plain right click in selection mode waits for release.
        if select && !self.world_context.menu_open() {
            if let Some((pos, mods)) = trigger
                && regular_click(mods)
            {
                self.world_context.right_press = Some(pos);
                trigger = None;
            }
            if let Some(anchor) = self.world_context.right_press.take() {
                match right_gesture(ctx, anchor) {
                    RightGesture::Pan => {
                        self.camera_drag = Some(tools::CameraDrag::right_pan(anchor));
                        return false;
                    }
                    RightGesture::Click => trigger = Some((anchor, egui::Modifiers::NONE)),
                    RightGesture::Pending => {
                        self.world_context.right_press = Some(anchor);
                        return true;
                    }
                    RightGesture::Cancel => return false,
                }
            }
        } else {
            self.world_context.right_press = None;
        }
        if !busy
            && !covered_by_search
            && response.hovered()
            && let Some((pointer, modifiers)) = trigger
            && rect.contains(pointer)
        {
            let regular = regular_click(modifiers);
            let local_menu =
                canvas_ready && (modifiers == egui::Modifiers::ALT || select && regular);
            if local_menu || regular {
                let position = self.context_pointer(ctx, rect, pointer);
                let hit = if local_menu {
                    self.selected.filter(|&key| {
                        let project = self.project.as_ref().unwrap();
                        let origin = navigation::level_world_origin(project, key);
                        entity_tools::placement_in_level(
                            project,
                            key,
                            [position[0] - origin[0], position[1] - origin[1]],
                        )
                    })
                } else {
                    self.level_at_world(position)
                };
                // World view has a menu everywhere. In level view use the regular
                // menu outside a level and the canvas menu inside the active one.
                if self.world
                    || (local_menu && hit.is_some())
                    || (regular
                        && hit.is_none()
                        && (!local_menu || self.level_at_world(position).is_none()))
                {
                    if self.world
                        && let Some(key) = hit
                        && self.merge_partner(key).is_none()
                    {
                        self.navigate_level(key, false);
                    }
                    // This press bypasses canvas_controls. Commit the previous brush
                    // stroke before a menu action starts its own undo snapshot.
                    if local_menu && !self.settle_deferred_auto_paint() {
                        return true;
                    }
                    self.world_context.canvas = if local_menu {
                        hit.map(|key| self.canvas_menu(ctx, key, position))
                    } else {
                        None
                    };
                    self.world_context.world_actions = None;
                    self.world_context.menu = Some(WorldMenu {
                        screen: pointer,
                        position,
                        level: hit,
                    });
                }
            }
        }
        let Some(menu) = self.world_context.menu else {
            return false;
        };
        if let Some(canvas) = self.world_context.canvas.as_mut() {
            if self.world || Some(canvas.key) != self.selected {
                self.cancel_world_context();
                return true;
            }
            let outcome = canvas.show(response, menu.screen, covered_by_search, busy);
            if !outcome.open {
                self.world_context.menu = None;
                let canvas = self.world_context.canvas.take().unwrap();
                if let Some(action) = outcome.chosen {
                    self.run_canvas_action(ctx, &canvas, action);
                }
            }
            return true;
        }
        if self.world_context.world_actions.is_none() {
            self.world_context.world_actions = Some(self.world_menu_actions(ctx, menu));
        }
        let popup = self.world_context.world_actions.as_mut().unwrap();
        popup.covered = covered_by_search;
        popup.busy = busy;
        let outcome = popup.popup(response, menu.screen, egui::Id::new("world-context-menu"));
        if !outcome.open {
            self.world_context.menu = None;
            self.world_context.world_actions = None;
        }
        match outcome.chosen {
            Some(MenuAction::PlayHere(point)) => self.request_playtest_at(ctx, Some(point)),
            Some(MenuAction::SetPlaytestPoint(key, point)) => {
                self.set_default_playtest_point(key, Some(point))
            }
            Some(MenuAction::New) => self.start_level_spot_picker(),
            Some(MenuAction::Split(key)) => self.begin_partition(key, None),
            Some(MenuAction::Merge(key, other)) => self.begin_partition(key, Some(other)),
            Some(MenuAction::Duplicate(key)) => self.start_duplicate_level_picker(key),
            Some(MenuAction::Delete(key)) => self.delete_context_level(key),
            Some(MenuAction::World(world)) => self.switch_world(Some(world), !self.world),
            Some(MenuAction::Move(key, world)) => self.move_context_level(key, world),
            None => {}
        }
        true
    }
    fn world_menu_actions(&self, ctx: &egui::Context, menu: WorldMenu) -> Menu<MenuAction> {
        let basic = |label, action| Row::translated(ctx, label, action);
        let mut rows = vec![basic("New level", MenuAction::New)];
        if let (Some(key), Some(project)) = (menu.level, self.project.as_deref()) {
            let name = |k| {
                project
                    .level_summary(k)
                    .map_or("", |level| crate::app::definition_names::label(level, ""))
            };
            let mut duplicate = basic("Duplicate", MenuAction::Duplicate(key));
            let mut delete = basic("Delete", MenuAction::Delete(key)).danger();
            if self.world_selection.len() > 1 {
                duplicate.detail = Some(name(key).into());
            }
            delete.detail = Some(name(key).into());
            delete.enabled = project.level_keys_in_world(key.world).nth(1).is_some();
            rows.extend([duplicate, delete]);
            if text(container(project, key.world), "worldLayout", "Free") == "Free" {
                if let Some(other) = self.merge_partner(key) {
                    let mut merge = basic("Merge levels", MenuAction::Merge(key, other));
                    merge.detail = Some([key, other].map(name).join(" + "));
                    rows.push(merge);
                } else {
                    rows.push(basic("Split level", MenuAction::Split(key)));
                }
            }
            if !MAC_APP_STORE && let Some(origin) = canvas::level_origin(project, key) {
                let point = std::array::from_fn(|i| (menu.position[i] - origin[i]) as i32);
                let mut row = basic("Play from here", MenuAction::PlayHere(point));
                row.enabled = Some(key) == self.selected && self.playtest.can_launch();
                rows.push(row);
                let mut set = basic(
                    "Set default playtest position",
                    MenuAction::SetPlaytestPoint(key, point),
                );
                set.enabled = Some(key) == self.selected;
                rows.push(set);
            }
        }
        let world_rows_start = rows.len();
        let heading = self
            .project
            .as_ref()
            .and_then(|p| p.json["worlds"].as_array())
            .filter(|worlds| worlds.len() > 1)
            .map(|worlds| {
                rows.extend(worlds.iter().enumerate().map(|(index, world)| {
                    let name = crate::app::definition_names::uppercase_choice(world, "World");
                    let count = world["levels"].as_array().map_or(0, Vec::len);
                    let action = menu
                        .level
                        .map_or(MenuAction::World(index), |key| MenuAction::Move(key, index));
                    let mut row = Row::new(
                        if menu.level.is_some() {
                            format!("➔ {name}")
                        } else {
                            name
                        },
                        action,
                    );
                    row.detail = Some(locale::format_ctx(
                        ctx,
                        "{count} level(s)",
                        &[("count", &count.to_string())],
                    ));
                    row.enabled = Some(index) != self.active_world;
                    row
                }));
                locale::tr_ctx(
                    ctx,
                    if menu.level.is_some() {
                        "Move this level to:"
                    } else {
                        "Go to world:"
                    },
                )
            });
        Menu::new(rows).with_heading(world_rows_start, heading)
    }
    pub(super) fn world_context_overlay(&mut self, ui: &egui::Ui, rect: Rect) {
        if let Some(menu) = &self.world_context.canvas {
            menu.highlight(self, ui, rect);
            return;
        }
        if self.world_context.partition_active() {
            self.partition_overlay(ui, rect);
            return;
        }
        if !self.world_context.picking {
            return;
        }
        let painter = ui.painter().with_clip_rect(rect);
        field_tools::picker_frame(&painter, rect.shrink(14.));
        if let Some(PlacementPreview { spot, .. }) = &self.world_context.preview {
            let [x, y, w, h] = spot.rect;
            let density = ui.ctx().pixels_per_point();
            let origin = self.viewport.level_render_canvas_origin(rect, density);
            let size = rect.size().into();
            let a = self.viewport.to_screen([x, y], origin, size);
            let b = self.viewport.to_screen([x + w, y + h], origin, size);
            let preview = Rect::from_min_max(a.into(), b.into());
            let color = if spot.overlaps {
                theme::picker::CONFLICT
            } else {
                theme::picker::VALID
            };
            let scale = self.viewport.zoom * density;
            painter.rect_filled(preview, 0., color.gamma_multiply(0.3));
            painter.rect_stroke(
                preview,
                0.,
                Stroke::new(2. * scale, color.gamma_multiply(0.7)),
                egui::StrokeKind::Middle,
            );
            let radius = preview.size().min_elem() * 0.2;
            let center = preview.center();
            for axis in [egui::vec2(radius, 0.), egui::vec2(0., radius)] {
                painter.line_segment(
                    [center - axis, center + axis],
                    Stroke::new(10. * scale, color),
                );
            }
        }
        if field_tools::picker_banner(
            ui.ctx(),
            "level-spot-picker-instructions",
            locale::tr(
                ui,
                if self.world_context.duplicate_source.is_some() {
                    "Pick a spot for the level copy"
                } else {
                    "Pick a spot for a new level"
                },
            ),
            174.,
            false,
        ) {
            self.cancel_world_context();
        }
    }
    pub(super) fn cancel_world_context(&mut self) {
        self.world_context = WorldContext::default();
    }
    pub(super) fn start_level_spot_picker(&mut self) {
        if self.project.as_deref().is_none_or(Project::is_backup) {
            return;
        }
        self.finish_gesture();
        self.finish_stroke();
        if !self.world {
            self.world = true;
            self.fit = true;
        }
        self.world_context = WorldContext {
            picking: true,
            ..Default::default()
        };
    }
    fn level_insert_spot(&self, position: [f32; 2]) -> Option<Spot> {
        let p = self.project.as_ref()?;
        let world = container(p, self.active_world);
        let source = self.world_context.duplicate_source;
        let size = if let Some(key) = source {
            let level = p.level_summary(key)?;
            if key.world != self.active_world
                || number(level, "worldDepth", 0.) as i64 != self.world_depth
            {
                return None;
            }
            [
                number(level, "pxWid", 256.) as i32,
                number(level, "pxHei", 256.) as i32,
            ]
        } else {
            [
                number(world, "defaultLevelWidth", 256.) as i32,
                number(world, "defaultLevelHeight", 256.) as i32,
            ]
        };
        let [w, h] = size.map(|v| v as f32);
        let position = position.map(round);
        let mut spot = Spot {
            rect: [position[0] - w * 0.5, position[1] - h * 0.5, w, h],
            size,
            index: None,
            overlaps: false,
        };
        let layout = text(world, "worldLayout", "Free");
        if layout.starts_with("Linear") {
            let axis = usize::from(layout == "LinearVertical");
            let placements = self.context_placements();
            let mut points: Vec<_> = placements
                .iter()
                .enumerate()
                .map(|(index, (_, b))| (index, b[axis]))
                .collect();
            points.push((
                placements.len(),
                placements.last().map_or(0., |(_, b)| b[axis + 2]),
            ));
            let (index, coord) = points.into_iter().min_by(|a, b| {
                (position[axis] - a.1)
                    .abs()
                    .total_cmp(&(position[axis] - b.1).abs())
            })?;
            spot.index = Some(index);
            if axis == 0 {
                spot.rect = [coord - w * 0.5, -h * 0.1, w, h + (h * 0.2).trunc()];
            } else {
                spot.rect = [-w * 0.1, coord - h * 0.5, w + (w * 0.2).trunc(), h];
            }
        } else {
            let anchor = LevelKey {
                world: self.active_world,
                level: 0,
            };
            let same_depth = || {
                canvas::iter_placements(p, anchor)
                    .filter(|(_, level, _)| {
                        number(level, "worldDepth", 0.) as i64 == self.world_depth
                    })
                    .map(|(_, _, bounds)| bounds)
            };
            if source.is_none() {
                // Keep the existing edge snap for new levels, ignoring other depths.
                let placements: Vec<_> = same_depth().collect();
                let inside = placements.iter().any(|b| {
                    position[0] >= b[0]
                        && position[0] < b[2]
                        && position[1] >= b[1]
                        && position[1] < b[3]
                });
                if !inside {
                    for b in &placements {
                        if overlaps(spot.rect, *b) {
                            let center = [round((b[0] + b[2]) * 0.5), round((b[1] + b[3]) * 0.5)];
                            let bw = b[2] - b[0];
                            let bh = b[3] - b[1];
                            let slope = (spot.rect[1] + h * 0.5 - center[1])
                                / (spot.rect[0] + w * 0.5 - center[0]);
                            if slope * bw * 0.5 >= -bh * 0.5 && slope * bw * 0.5 <= bh * 0.5 {
                                spot.rect[0] = if spot.rect[0] < center[0] {
                                    b[0] - w
                                } else {
                                    b[2]
                                };
                            } else {
                                spot.rect[1] = if spot.rect[1] < center[1] {
                                    b[1] - h
                                } else {
                                    b[3]
                                };
                            }
                        }
                    }
                }
            }
            if layout == "GridVania" || self.grid {
                let grid = if layout == "GridVania" {
                    [
                        number(world, "worldGridWidth", 256.),
                        number(world, "worldGridHeight", 256.),
                    ]
                } else {
                    [number(&p.json, "defaultGridSize", 16.); 2]
                };
                for (axis, grid) in grid.into_iter().enumerate() {
                    spot.rect[axis] = round(spot.rect[axis] / grid.max(1.)) * grid.max(1.);
                }
            }
            // Preview and commit check the same final footprint. Edge contact is legal.
            spot.overlaps = same_depth().any(|bounds| overlaps(spot.rect, bounds));
        }
        Some(spot)
    }
    fn create_level_at(&mut self, position: [f32; 2]) -> bool {
        let Some(spot) = self.level_insert_spot(position) else {
            return false;
        };
        let source = self.world_context.duplicate_source;
        if spot.overlaps {
            return false;
        }
        let world = self.active_world;
        let depth = self.world_depth as i32;
        let previous_origin = self.context_level_origin();
        let label = if source.is_some() {
            "Duplicate level"
        } else {
            "Create level"
        };
        let key = self.edit(label, |p| {
            let mut key = if let Some(source) = source {
                world_tools::duplicate_world_level(p, source)?
            } else {
                let name = level_name(p, "Level1");
                p.add_level(world, &name, spot.size[0], spot.size[1])?
            };
            if let Some(index) = spot.index {
                key = p.move_level_to_world(key, world, index)?;
                normalize_linear(p, world);
            } else {
                p.move_level(
                    key,
                    round(spot.rect[0]) as i32,
                    round(spot.rect[1]) as i32,
                    depth,
                )?;
            }
            if source.is_none() {
                p.level_mut(key).unwrap()["useAutoIdentifier"] = json!(true);
            }
            p.finish_level_placement(&[key])?;
            Ok(key)
        });
        if let Some(key) = key {
            self.scroll_to_context_level(key, previous_origin);
            true
        } else {
            false
        }
    }
    fn context_level_origin(&self) -> [f32; 2] {
        if self.world {
            [0.; 2]
        } else {
            self.project
                .as_ref()
                .zip(self.selected)
                .map_or([0.; 2], |(project, key)| {
                    navigation::level_world_origin(project, key)
                })
        }
    }
    pub(super) fn scroll_to_context_level(&mut self, key: LevelKey, previous_origin: [f32; 2]) {
        let ctx = self.repaint.clone().unwrap_or_default();
        if self.defer_ui_action(
            &ctx,
            ui_commit::DeferredUiAction::ScrollToLevel {
                key,
                previous_origin,
            },
        ) {
            return;
        }
        self.navigate_level(key, false);
        if let Some((_, b)) = self
            .context_placements()
            .into_iter()
            .find(|(k, _)| *k == key)
        {
            let origin = if self.world { [0.; 2] } else { [b[0], b[1]] };
            // The source keeps the camera in world coordinates when the level changes.
            for axis in 0..2 {
                self.viewport.center[axis] += previous_origin[axis] - origin[axis];
            }
            self.camera_motion.scroll_to(std::array::from_fn(|axis| {
                ((b[axis] + b[axis + 2]) * 0.5).round() - origin[axis]
            }));
        }
    }
    pub(super) fn start_duplicate_level_picker(&mut self, key: LevelKey) {
        if self.active_world != key.world {
            return;
        }
        self.start_level_spot_picker();
        if self.world_context.picking {
            self.world_context.duplicate_source = Some(key);
        }
    }
    pub(super) fn delete_context_level(&mut self, key: LevelKey) {
        let placements = self.context_placements();
        if placements.len() <= 1 {
            self.status = "You can't delete the last level.".into();
            return;
        }
        let Some((_, b)) = placements.iter().find(|(k, _)| *k == key) else {
            return;
        };
        let closest = placements
            .iter()
            .filter(|(k, _)| *k != key)
            .min_by(|(_, a), (_, c)| {
                let distance = |a: &[f32; 4]| {
                    ((a[0] - b[2]).max(0.) + (b[0] - a[2]).max(0.))
                        .max((a[1] - b[3]).max(0.) + (b[1] - a[3]).max(0.))
                };
                distance(a).total_cmp(&distance(c))
            })
            .map(|(k, _)| *k)
            .unwrap();
        let next = LevelKey {
            level: closest.level - usize::from(closest.level > key.level),
            ..closest
        };
        let previous_origin = self.context_level_origin();
        if self
            .edit_recoverable("Delete level", |p| p.remove_level(key))
            .is_some()
        {
            self.scroll_to_context_level(next, previous_origin);
        }
    }
    fn move_context_level(&mut self, key: LevelKey, world: usize) {
        if let Some(target) = self.edit("Move level to world", |p| {
            let count = p.level_keys_in_world(Some(world)).len();
            let origin = canvas::level_origin(p, key).map(|point| point.map(|v| v as i32));
            let target = p.move_level_to_world(key, Some(world), count)?;
            if !text(container(p, Some(world)), "worldLayout", "Free").starts_with("Linear")
                && let Some(origin) = origin
            {
                // Linear JSON uses -1; World.moveToWorld keeps the source runtime position.
                let level = p.level_mut(target).unwrap();
                level["worldX"] = json!(origin[0]);
                level["worldY"] = json!(origin[1]);
            }
            normalize_linear(p, key.world);
            normalize_linear(p, Some(world));
            p.refresh_derived_data()?;
            Ok(target)
        }) {
            self.navigate_level(target, true);
            self.show_panel(None);
            self.fit = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const K: LevelKey = LevelKey {
        world: None,
        level: 0,
    };
    fn editor() -> EditorApp {
        let mut a = EditorApp::empty();
        a.set_project(Project::new());
        a.world = true;
        a.fit = false;
        a
    }
    #[test]
    fn free_and_gridvania_spots_match_source_deinterlace_and_grid_rounding() {
        let mut a = editor();
        let spot = a.level_insert_spot([300., 128.]).unwrap();
        assert_eq!(spot.rect, [256., 0., 256., 256.]);
        assert!(!spot.overlaps);
        assert!(a.level_insert_spot([128., 128.]).unwrap().overlaps);
        let p = a.project.as_mut().unwrap();
        p.json["worldLayout"] = json!("GridVania");
        p.json["worldGridWidth"] = json!(128);
        p.json["worldGridHeight"] = json!(64);
        p.json["defaultLevelWidth"] = json!(128);
        p.json["defaultLevelHeight"] = json!(64);
        assert_eq!(
            a.level_insert_spot([330., 300.]).unwrap().rect,
            [256., 256., 128., 64.]
        );
        assert_eq!(
            a.level_insert_spot([-128., -64.]).unwrap().rect,
            [-256., -128., 128., 64.]
        );
        assert!(a.create_level_at([-128., -64.]));
        let created = a
            .project
            .as_ref()
            .unwrap()
            .level(a.selected.unwrap())
            .unwrap();
        assert_eq!(created["worldX"], -256);
        assert_eq!(created["worldY"], -128);
    }
    #[test]
    fn linear_picker_inserts_at_nearest_boundary_and_reorganizes_both_axes() {
        for (layout, point, axis) in [
            ("LinearHorizontal", [290., 0.], 0),
            ("LinearVertical", [0., 290.], 1),
        ] {
            let mut a = editor();
            let p = a.project.as_mut().unwrap();
            p.add_level(None, "Second", 128, 128).unwrap();
            p.json["worldLayout"] = json!(layout);
            p.json["defaultLevelWidth"] = json!(96);
            p.json["defaultLevelHeight"] = json!(96);
            assert_eq!(a.level_insert_spot(point).unwrap().index, Some(1));
            assert!(a.create_level_at(point));
            let p = a.project.as_ref().unwrap();
            let key = a.selected.unwrap();
            assert_eq!(key.level, 1);
            assert_eq!(p.level(key).unwrap()["pxWid"], 96);
            assert_eq!(p.level(key).unwrap()["useAutoIdentifier"], true);
            let coord = if axis == 0 { "worldX" } else { "worldY" };
            assert_eq!(p.level(key).unwrap()[coord], -1);
            let placements = canvas::placements(p, key);
            assert_eq!(placements[1].1[axis], 304.);
            assert_eq!(placements[2].1[axis], 448.);
            assert!(a.world);
            assert!(a.history.can_undo());
        }
    }
    #[test]
    fn new_level_rechecks_after_snapping_and_separates_depths() {
        let mut a = editor();
        assert!(!a.create_level_at([128., 128.]));
        assert!(!a.dirty && !a.history.can_undo());
        a.grid = true;
        a.project.as_mut().unwrap().move_level(K, 5, 0, 0).unwrap();
        // Pushed to x=261 then rounded to x=256, overlapping by five pixels.
        let spot = a.level_insert_spot([300., 128.]).unwrap();
        assert!(spot.overlaps);
        assert!(!a.create_level_at([300., 128.]));
        a.world_depth = 1;
        assert!(a.create_level_at([128., 128.]));
        assert_eq!(a.project.as_ref().unwrap().level_keys().len(), 2);
    }
    #[test]
    fn context_level_changes_scroll_from_the_previous_world_camera_position() {
        let canvas = Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800., 600.));
        for world in [false, true] {
            let mut app = editor();
            app.world = world;
            app.grid = false;
            app.viewport.zoom = 1.5;
            let project = app.project.as_mut().unwrap();
            project.move_level(K, 512, -256, 0).unwrap();
            app.viewport.center = if world { [587., -166.] } else { [75., 90.] };

            assert!(app.create_level_at([900., 360.]));
            let created = app.selected.unwrap();
            let start = if world { [587., -166.] } else { [-185., -398.] };
            let end = if world { [900., 360.] } else { [128., 128.] };
            assert_eq!(app.viewport.center, start);
            assert!(
                app.camera_motion
                    .tick(&mut app.viewport, canvas, [0.; 2], 1., 1, 1. / 60.)
            );
            let moved = std::array::from_fn(|i| start[i] + (end[i] - start[i]) * 0.15);
            assert_eq!(app.viewport.center, moved);
            assert_eq!(app.viewport.zoom, 1.5);

            app.delete_context_level(created);
            assert_eq!(app.selected, Some(K));
            let start = if world {
                moved
            } else {
                [moved[0] + 260., moved[1] + 488.]
            };
            let end = if world { [640., -128.] } else { [128., 128.] };
            assert_eq!(app.viewport.center, start);
            assert!(
                app.camera_motion
                    .tick(&mut app.viewport, canvas, [0.; 2], 1., 2, 1. / 60.)
            );
            assert_eq!(
                app.viewport.center,
                std::array::from_fn(|i| start[i] + (end[i] - start[i]) * 0.15)
            );
            assert_eq!(app.viewport.zoom, 1.5);
        }
    }

    #[test]
    fn duplicate_picker_allows_touching_and_delete_preserves_recovery() {
        let mut a = editor();
        a.start_duplicate_level_picker(K);
        assert!(!a.create_level_at([256., 128.]));
        assert!(a.create_level_at([384., 128.]));
        let p = a.project.as_ref().unwrap();
        assert_eq!(p.level_keys().len(), 2);
        assert_eq!(p.level(a.selected.unwrap()).unwrap()["worldX"], 256);
        a.delete_context_level(a.selected.unwrap());
        assert_eq!(a.project.as_ref().unwrap().level_keys().len(), 1);
        assert!(a.last_chance.is_some());
        a.delete_context_level(K);
        assert_eq!(a.project.as_ref().unwrap().level_keys().len(), 1);
        a.restore_last_chance();
        assert_eq!(a.project.as_ref().unwrap().level_keys().len(), 2);
    }
    fn frame(
        a: &mut EditorApp,
        ctx: &egui::Context,
        events: Vec<egui::Event>,
        modifiers: egui::Modifiers,
    ) -> egui::FullOutput {
        a.repaint = Some(ctx.clone());
        ctx.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(800., 600.),
                )),
                events,
                modifiers,
                ..Default::default()
            },
            |ctx| {
                a.shortcuts(ctx);
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE)
                    .show(ctx, |ui| {
                        let (rect, response) =
                            ui.allocate_exact_size(egui::vec2(800., 600.), Sense::click_and_drag());
                        a.canvas_input(ctx, rect, &response);
                        a.update_world_hover(ctx, rect, response.hovered());
                        a.world_context_overlay(ui, rect);
                    });
                a.palette_dialog(ctx);
            },
        )
    }
    fn button(
        pos: egui::Pos2,
        button: egui::PointerButton,
        pressed: bool,
        modifiers: egui::Modifiers,
    ) -> egui::Event {
        egui::Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers,
        }
    }
    fn label_center(output: &egui::FullOutput, label: &str) -> egui::Pos2 {
        fn find(shape: &egui::epaint::Shape, label: &str) -> Option<egui::Pos2> {
            match shape {
                egui::epaint::Shape::Text(t) if t.galley.job.text == label => {
                    Some(t.pos + t.galley.size() * 0.5)
                }
                egui::epaint::Shape::Vec(shapes) => shapes.iter().find_map(|s| find(s, label)),
                _ => None,
            }
        }
        output
            .shapes
            .iter()
            .find_map(|s| find(&s.shape, label))
            .unwrap_or_else(|| panic!("missing menu label {label}"))
    }
    fn right_click(a: &mut EditorApp, ctx: &egui::Context, pos: egui::Pos2) -> egui::FullOutput {
        frame(
            a,
            ctx,
            vec![egui::Event::PointerMoved(pos)],
            egui::Modifiers::NONE,
        );
        frame(
            a,
            ctx,
            vec![button(
                pos,
                egui::PointerButton::Secondary,
                true,
                egui::Modifiers::NONE,
            )],
            egui::Modifiers::NONE,
        );
        frame(
            a,
            ctx,
            vec![button(
                pos,
                egui::PointerButton::Secondary,
                false,
                egui::Modifiers::NONE,
            )],
            egui::Modifiers::NONE,
        );
        // V opens on release. Wait for the popup to measure and position its rows.
        frame(a, ctx, vec![], egui::Modifiers::NONE)
    }
    fn click(a: &mut EditorApp, ctx: &egui::Context, pos: egui::Pos2) {
        frame(
            a,
            ctx,
            vec![egui::Event::PointerMoved(pos)],
            egui::Modifiers::NONE,
        );
        frame(
            a,
            ctx,
            vec![button(
                pos,
                egui::PointerButton::Primary,
                true,
                egui::Modifiers::NONE,
            )],
            egui::Modifiers::NONE,
        );
        frame(
            a,
            ctx,
            vec![button(
                pos,
                egui::PointerButton::Primary,
                false,
                egui::Modifiers::NONE,
            )],
            egui::Modifiers::NONE,
        );
    }
    #[test]
    fn preview_154_fractional_world_edges_agree_for_context_click_and_marquee() {
        let mut app = editor();
        app.viewport.zoom = 1.5;
        app.viewport.center = [253.6, 128.];
        let project = app.project.as_mut().unwrap();
        let neighbor = project.add_level(None, "Neighbor", 128, 128).unwrap();
        project.move_level(neighbor, 320, 64, 0).unwrap();
        let ctx = egui::Context::default();
        let outside = egui::pos2(499., 300.);
        let inside = egui::pos2(500., 300.);

        // At 1.5x the rendered camera origin is x=20, before snapping it is x=19.6.
        let output = right_click(&mut app, &ctx, outside);
        label_center(&output, "NEW LEVEL");
        assert!(app.world_context.menu.unwrap().level.is_none());
        assert_eq!(app.selected, Some(K));
        app.cancel_world_context();

        let primary = egui::PointerButton::Primary;
        let none = egui::Modifiers::NONE;
        frame(
            &mut app,
            &ctx,
            vec![egui::Event::PointerMoved(outside)],
            none,
        );
        frame(
            &mut app,
            &ctx,
            vec![button(outside, primary, true, none)],
            none,
        );
        assert!(matches!(
            app.gesture,
            Some(tools::Gesture::WorldRectangle { .. })
        ));
        let end = egui::pos2(501., 303.);
        frame(&mut app, &ctx, vec![egui::Event::PointerMoved(end)], none);
        assert!(matches!(
            app.gesture,
            Some(tools::Gesture::WorldRectangle {
                corners: Some([[319., 128.], [321., 130.]]),
                ..
            })
        ));
        frame(
            &mut app,
            &ctx,
            vec![button(end, primary, false, none)],
            none,
        );
        app.world_selection.clear();
        click(&mut app, &ctx, inside);
        assert_eq!(app.selected, Some(neighbor));
        assert!(app.world);

        // With x=20.4 before snapping, x=501 hits the level only through the rendered origin.
        app.navigate_level(K, false);
        app.viewport.center[0] = 253.06667;
        app.project
            .as_mut()
            .unwrap()
            .move_level(neighbor, 321, 64, 0)
            .unwrap();
        click(&mut app, &ctx, egui::pos2(501., 300.));
        assert_eq!(app.selected, Some(neighbor));
    }

    #[test]
    fn actual_world_right_click_menu_duplicates_and_deletes_with_last_chance() {
        let mut a = editor();
        a.viewport.center = [128., 128.];
        let ctx = egui::Context::default();
        theme::configure(&ctx);
        let pos = egui::pos2(400., 300.);
        let output = right_click(&mut a, &ctx, pos);
        let duplicate = label_center(&output, "DUPLICATE");
        click(&mut a, &ctx, duplicate);
        assert!(a.world_context.picking);
        click(&mut a, &ctx, pos);
        assert!(a.world_context.picking && !a.dirty && !a.history.can_undo());
        click(&mut a, &ctx, egui::pos2(692., 300.));
        assert!(!a.world_context.picking);
        assert_eq!(a.project.as_ref().unwrap().level_keys().len(), 2);
        let output = right_click(&mut a, &ctx, pos);
        let delete = label_center(&output, "DELETE");
        click(&mut a, &ctx, delete);
        assert_eq!(a.project.as_ref().unwrap().level_keys().len(), 1);
        assert!(a.last_chance.is_some());
        let output = right_click(&mut a, &ctx, pos);
        let delete = label_center(&output, "DELETE");
        click(&mut a, &ctx, delete);
        assert_eq!(a.project.as_ref().unwrap().level_keys().len(), 1);
        assert!(a.last_chance.is_some());
    }
    #[test]
    fn multi_selection_names_the_clicked_level_and_the_merge_pair() {
        let mut a = editor();
        let project = a.project.as_mut().unwrap();
        let second = project.add_level(None, "Lab", 256, 256).unwrap();
        project.move_level(second, 256, 0, 0).unwrap();
        let first = project.level(K).unwrap()["identifier"]
            .as_str()
            .unwrap()
            .to_owned();
        a.world_toggle_selection(K);
        a.world_toggle_selection(second);
        a.viewport.center = [256., 128.];
        let ctx = egui::Context::default();
        theme::configure(&ctx);
        let out = right_click(&mut a, &ctx, egui::pos2(516., 300.));
        label_center(&out, "Lab");
        label_center(&out, &format!("Lab + {first}"));
        click(&mut a, &ctx, label_center(&out, "DUPLICATE"));
        assert_eq!(a.world_context.duplicate_source, Some(second));
    }

    #[test]
    fn free_world_split_merge_actions_and_undo() {
        let mut a = editor();
        a.viewport.center = [128., 128.];
        let ctx = egui::Context::default();
        theme::configure(&ctx);
        let pos = egui::pos2(400., 300.);
        let output = right_click(&mut a, &ctx, pos);
        click(&mut a, &ctx, label_center(&output, "SPLIT LEVEL"));
        assert!(a.world_context.partition_active());
        click(&mut a, &ctx, pos);
        let confirm = |a: &mut EditorApp| {
            frame(a, &ctx, vec![], egui::Modifiers::NONE);
            let out = frame(a, &ctx, vec![], egui::Modifiers::NONE);
            let cancel = label_center(&out, "Cancel");
            click(a, &ctx, cancel - egui::vec2(118., 0.));
            assert!(!a.world_context.partition_active());
        };
        confirm(&mut a);
        let keys = a.project.as_ref().unwrap().level_keys();
        assert_eq!(keys.len(), 2);
        for key in keys {
            a.world_toggle_selection(key);
        }
        let output = right_click(&mut a, &ctx, pos - egui::vec2(16., 0.));
        click(&mut a, &ctx, label_center(&output, "MERGE LEVELS"));
        confirm(&mut a);
        assert_eq!(a.project.as_ref().unwrap().level_keys().len(), 1);
        a.undo_action(false);
        assert_eq!(a.project.as_ref().unwrap().level_keys().len(), 2);
        a.undo_action(true);
        assert_eq!(a.project.as_ref().unwrap().level_keys().len(), 1);
    }
    #[test]
    fn partition_selects_localize_choices_and_preserve_identifiers() {
        for (language, left, right) in [
            (locale::Language::English, "Left side", "Right side"),
            (locale::Language::SimplifiedChinese, "左侧", "右侧"),
        ] {
            let ctx = egui::Context::default();
            theme::configure(&ctx);
            locale::set(&ctx, language);
            let mut a = editor();
            a.viewport.center = [128., 128.];
            let idle = |a: &mut EditorApp| frame(a, &ctx, vec![], egui::Modifiers::NONE);
            let press = |a: &mut EditorApp, key| {
                for pressed in [true, false] {
                    frame(
                        a,
                        &ctx,
                        vec![egui::Event::Key {
                            key,
                            physical_key: None,
                            pressed,
                            repeat: false,
                            modifiers: egui::Modifiers::NONE,
                        }],
                        egui::Modifiers::NONE,
                    );
                }
            };
            a.begin_partition(K, None);
            click(&mut a, &ctx, egui::pos2(400., 300.));
            idle(&mut a);
            let out = idle(&mut a);
            click(&mut a, &ctx, label_center(&out, left));
            assert!(egui::Popup::is_any_open(&ctx));
            press(&mut a, Key::Escape);
            assert!(!egui::Popup::is_any_open(&ctx));
            assert!(a.world_context.partition_active());
            let out = idle(&mut a);
            click(&mut a, &ctx, label_center(&out, left));
            press(&mut a, Key::ArrowDown);
            press(&mut a, Key::Enter);
            label_center(&idle(&mut a), right);
            press(&mut a, Key::Escape);
            assert!(!a.world_context.partition_active());
            let p = a.project.as_mut().unwrap();
            assert_eq!(p.level_keys(), [K]);
            p.level_mut(K).unwrap()["useAutoIdentifier"] = json!(false);
            p.level_mut(K).unwrap()["identifier"] = json!("Reset");
            let second = p.add_level(None, "Playtest", 64, 128).unwrap();
            p.move_level(second, 256, 0, 0).unwrap();
            assert_eq!(p.level(K).unwrap()["identifier"], "Reset");
            a.begin_partition(K, Some(second));
            idle(&mut a);
            idle(&mut a);
            let out = idle(&mut a);
            click(&mut a, &ctx, label_center(&out, "Reset"));
            assert!(egui::Popup::is_any_open(&ctx));
            let out = idle(&mut a);
            click(&mut a, &ctx, label_center(&out, "Playtest"));
            label_center(&idle(&mut a), "Playtest");
        }
    }

    #[test]
    fn chinese_world_menu_keeps_level_actions_available() {
        let mut a = editor();
        a.viewport.center = [128., 128.];
        let ctx = egui::Context::default();
        theme::configure(&ctx);
        locale::set(&ctx, locale::Language::SimplifiedChinese);
        let output = right_click(&mut a, &ctx, egui::pos2(400., 300.));
        label_center(&output, "新建关卡");
        label_center(&output, "删除");
        let duplicate = label_center(&output, "复制");
        click(&mut a, &ctx, duplicate);
        assert!(a.world_context.picking);
        let out = frame(
            &mut a,
            &ctx,
            vec![egui::Event::PointerMoved(egui::pos2(692., 300.))],
            egui::Modifiers::NONE,
        );
        label_center(&out, "选择关卡副本的放置位置");
        frame(
            &mut a,
            &ctx,
            vec![egui::Event::Key {
                key: Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            egui::Modifiers::NONE,
        );
        assert!(!a.world_context.picking && !a.dirty && !a.history.can_undo());
        assert_eq!(a.project.as_ref().unwrap().level_keys().len(), 1);
    }
    #[test]
    fn level_spot_picker_draws_source_preview_and_has_priority_over_world_hover() {
        let mut app = editor();
        app.grid = false;
        app.viewport.center = [128., 128.];
        app.viewport.zoom = 0.75;
        let ctx = egui::Context::default();
        theme::configure(&ctx);
        app.start_level_spot_picker();
        let _ = frame(&mut app, &ctx, vec![], egui::Modifiers::NONE);
        for (pos, color) in [
            (egui::pos2(400., 300.), Color32::from_rgb(255, 68, 0)),
            (egui::pos2(740., 150.), theme::picker::VALID),
        ] {
            let output = frame(
                &mut app,
                &ctx,
                vec![egui::Event::PointerMoved(pos)],
                egui::Modifiers::NONE,
            );
            assert!(app.world_hover.is_none());
            assert_eq!(output.platform_output.cursor_icon, egui::CursorIcon::Cell);
            assert!(output.shapes.iter().any(|shape| {
                matches!(&shape.shape, egui::Shape::Rect(r) if
                    r.fill == color.gamma_multiply(0.3))
            }));
            assert!(output.shapes.iter().any(|shape| {
                matches!(&shape.shape, egui::Shape::Rect(r) if
                    r.stroke == Stroke::new(1.5_f32, color.gamma_multiply(0.7)))
            }));
            let cross = output.shapes.iter().filter(|shape| {
                matches!(&shape.shape, egui::Shape::LineSegment { points, stroke } if
                    *stroke == Stroke::new(7.5_f32, color) &&
                    ((points[0].distance(points[1])) - 76.8).abs() < 0.01)
            });
            assert_eq!(cross.count(), 2);
            let text = label_center(&output, "Pick a spot for a new level");
            assert!(text.y > 600. * 0.85);
            let instructions = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text)
                        if text.galley.text() == "Pick a spot for a new level" =>
                    {
                        Some(&text.galley)
                    }
                    _ => None,
                })
                .expect("picker instruction banner");
            assert_eq!(instructions.job.wrap.max_width, 174.);
            assert_eq!(instructions.job.halign, egui::Align::Center);
            assert!(!instructions.elided);
            assert!(instructions.size().x <= 174.);
        }
    }

    #[test]
    fn actual_picker_rejects_occupied_click_then_creates_at_preview_in_all_layouts() {
        for layout in ["Free", "GridVania", "LinearHorizontal", "LinearVertical"] {
            let mut a = editor();
            a.project.as_mut().unwrap().json["worldLayout"] = json!(layout);
            a.viewport.center = [128., 128.];
            let ctx = egui::Context::default();
            theme::configure(&ctx);
            a.start_level_spot_picker();
            if matches!(layout, "Free" | "GridVania") {
                click(&mut a, &ctx, egui::pos2(400., 300.));
                assert!(a.world_context.picking);
                assert_eq!(a.project.as_ref().unwrap().level_keys().len(), 1);
            }
            let pos = egui::pos2(720., 560.);
            let world = a.context_pointer(
                &ctx,
                Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800., 600.)),
                pos,
            );
            let spot = a.level_insert_spot(world).unwrap();
            assert!(!spot.overlaps);
            click(&mut a, &ctx, pos);
            assert!(!a.world_context.picking, "{layout}");
            assert_eq!(
                a.project.as_ref().unwrap().level_keys().len(),
                2,
                "{layout}"
            );
            assert!(a.dirty);
            let level = a
                .project
                .as_ref()
                .unwrap()
                .level(a.selected.unwrap())
                .unwrap();
            assert_eq!(level["useAutoIdentifier"], true);
        }
    }
    #[test]
    fn brush_context_menu_requires_unmodified_world_or_empty_space_and_backup_stays_readonly() {
        let mut a = editor();
        a.world = false;
        a.set_edit_tool(EditTool::Brush);
        a.viewport.center = [128., 128.];
        let ctx = egui::Context::default();
        let inside = egui::pos2(400., 300.);
        right_click(&mut a, &ctx, inside);
        assert!(a.world_context.menu.is_none());
        let outside = egui::pos2(760., 560.);
        let output = right_click(&mut a, &ctx, outside);
        label_center(&output, "NEW LEVEL");
        a.cancel_world_context();
        let modifiers = egui::Modifiers {
            alt: true,
            ..Default::default()
        };
        frame(
            &mut a,
            &ctx,
            vec![button(
                outside,
                egui::PointerButton::Secondary,
                true,
                modifiers,
            )],
            modifiers,
        );
        assert!(a.world_context.menu.is_none());
        a.project.as_mut().unwrap().path = Some(std::path::PathBuf::from(
            "/private/tmp/backup_2026-11-16_12-00-00/world.ldtk",
        ));
        assert!(a.project.as_ref().unwrap().is_backup());
        a.world = true;
        right_click(&mut a, &ctx, inside);
        assert!(a.world_context.menu.is_none());
        a.start_level_spot_picker();
        assert!(!a.world_context.picking);
    }
    #[test]
    fn world_menu_moves_level_with_iid_intact_and_goes_to_empty_world() {
        let mut a = editor();
        let p = a.project.as_mut().unwrap();
        p.add_world("Other").unwrap();
        p.json["worlds"][1]["levelEditor"] = json!({"displayName": "矿区"});
        a.active_world = Some(0);
        a.selected = Some(LevelKey {
            world: Some(0),
            level: 0,
        });
        a.viewport.center = [128., 128.];
        let iid = a
            .project
            .as_ref()
            .unwrap()
            .level(a.selected.unwrap())
            .unwrap()["iid"]
            .clone();
        let ctx = egui::Context::default();
        theme::configure(&ctx);
        let output = right_click(&mut a, &ctx, egui::pos2(400., 300.));
        let target = label_center(&output, "➔ 矿区 ·\u{2009}Other");
        click(&mut a, &ctx, target);
        assert_eq!(a.active_world, Some(1));
        assert!(!a.world);
        assert_eq!(
            a.project
                .as_ref()
                .unwrap()
                .level(a.selected.unwrap())
                .unwrap()["iid"],
            iid
        );
        a.fit = false;
        a.viewport.center = [128., 128.];
        let output = right_click(&mut a, &ctx, egui::pos2(760., 560.));
        let target = label_center(&output, "World_0");
        click(&mut a, &ctx, target);
        assert_eq!(a.active_world, Some(0));
        assert!(a.selected.is_none());
        assert!(a.world);
        a.start_level_spot_picker();
        assert!(a.create_level_at([0., 0.]));
        assert_eq!(a.selected.unwrap().world, Some(0));
    }
    #[test]
    fn new_menu_on_an_occupied_level_previews_until_a_valid_click() {
        let mut app = editor();
        app.viewport.center = [128., 128.];
        let ctx = egui::Context::default();
        theme::configure(&ctx);
        let pos = egui::pos2(400., 300.);
        let out = right_click(&mut app, &ctx, pos);
        click(&mut app, &ctx, label_center(&out, "NEW LEVEL"));
        click(&mut app, &ctx, pos);
        assert!(app.world_context.picking && !app.dirty && !app.history.can_undo());
        click(&mut app, &ctx, egui::pos2(692., 300.));
        assert!(!app.world_context.picking);
        assert_eq!(app.project.as_ref().unwrap().level_keys().len(), 2);
    }

    fn level_canvas(p: Project) -> (EditorApp, egui::Context) {
        let mut a = EditorApp::empty();
        a.set_project(p);
        a.world = false;
        a.fit = false;
        a.viewport.center = [128., 128.];
        a.viewport.zoom = 1.;
        let ctx = egui::Context::default();
        theme::configure(&ctx);
        (a, ctx)
    }

    fn alt_right(a: &mut EditorApp, ctx: &egui::Context, pos: egui::Pos2) -> egui::FullOutput {
        let alt = egui::Modifiers::ALT;
        frame(a, ctx, vec![egui::Event::PointerMoved(pos)], alt);
        for pressed in [true, false] {
            frame(
                a,
                ctx,
                vec![button(pos, egui::PointerButton::Secondary, pressed, alt)],
                alt,
            );
            assert!(!a.stroke);
        }
        assert!(a.world_context.menu_open());
        frame(a, ctx, vec![], egui::Modifiers::NONE)
    }

    fn submenu(
        a: &mut EditorApp,
        ctx: &egui::Context,
        parent: &egui::FullOutput,
        name: &str,
    ) -> egui::FullOutput {
        let pos = label_center(parent, name);
        frame(
            a,
            ctx,
            vec![egui::Event::PointerMoved(pos)],
            egui::Modifiers::NONE,
        );
        frame(a, ctx, vec![], egui::Modifiers::NONE)
    }

    #[test]
    fn selection_secondary_click_opens_menu_but_drag_only_pans() {
        let mut p = Project::new();
        p.add_layer("Ground", "IntGrid", 16).unwrap();
        p.paint_int_grid(K, 0, 4, 4, 1).unwrap();
        let (mut app, ctx) = level_canvas(p);
        let none = egui::Modifiers::NONE;
        let start = egui::pos2(344., 244.);
        let end = start + egui::vec2(34., 20.);
        let right = |pos, pressed| button(pos, egui::PointerButton::Secondary, pressed, none);
        frame(&mut app, &ctx, vec![egui::Event::PointerMoved(start)], none);
        frame(&mut app, &ctx, vec![right(start, true)], none);
        assert!(!app.world_context.menu_open());
        let out = frame(&mut app, &ctx, vec![egui::Event::PointerMoved(end)], none);
        assert_eq!(out.platform_output.cursor_icon, egui::CursorIcon::Grabbing);
        assert_eq!(app.viewport.center, [94., 108.]);
        frame(&mut app, &ctx, vec![right(end, false)], none);
        assert!(!app.world_context.menu_open() && app.camera_drag.is_none());
        assert_eq!(app.viewport.zoom, 1.);
        // Out and back in a single batch is still a drag.
        frame(
            &mut app,
            &ctx,
            vec![
                right(end, true),
                egui::Event::PointerMoved(start),
                right(end, false),
            ],
            none,
        );
        assert!(!app.world_context.menu_open());
        frame(&mut app, &ctx, vec![right(end, true)], none);
        frame(
            &mut app,
            &ctx,
            vec![right(end + egui::vec2(1., 1.), false)],
            none,
        );
        assert_eq!(app.world_context.menu.unwrap().screen, end);
        assert!(app.world_context.canvas.is_some());
        frame(&mut app, &ctx, vec![], none);
        assert!(app.world_context.menu_open());
        assert!(!app.dirty && !app.history.can_undo());
    }

    #[test]
    fn selection_cycles_visible_hits_and_respects_layer_restrictions() {
        let mut p = Project::new();
        for layer in ["Bottom", "Middle", "Top"] {
            p.add_layer(layer, "IntGrid", 16).unwrap();
        }
        for index in 0..3 {
            p.paint_int_grid(K, index, 4, 4, 1).unwrap();
        }
        let middle = p.layer(K, 1).unwrap();
        let iid = middle["iid"].as_str().unwrap().to_owned();
        let uid = middle["layerDefUid"].as_i64().unwrap();
        let (mut app, ctx) = level_canvas(p);
        let point = egui::pos2(344., 244.);
        let cycle = |app: &mut EditorApp| {
            let alt = egui::Modifiers::ALT;
            for pressed in [true, false] {
                frame(
                    app,
                    &ctx,
                    vec![button(point, egui::PointerButton::Primary, pressed, alt)],
                    alt,
                );
            }
        };
        click(&mut app, &ctx, point);
        assert_eq!(app.layer, 0);
        for index in [1, 2, 0] {
            cycle(&mut app);
            assert_eq!(app.layer, index);
        }
        app.locked_layers.insert(iid);
        let left = egui::PointerButton::Primary;
        frame(
            &mut app,
            &ctx,
            vec![
                button(point, left, true, egui::Modifiers::ALT),
                button(point, left, false, egui::Modifiers::NONE),
            ],
            egui::Modifiers::NONE,
        );
        assert_eq!(app.layer, 2);
        app.locked_layers.clear();
        app.hidden.insert(uid);
        cycle(&mut app);
        cycle(&mut app);
        assert_eq!(app.layer, 2);
        app.single_layer = true;
        cycle(&mut app);
        assert_eq!(app.layer, 2);
        assert!(!app.dirty && !app.history.can_undo());
    }

    #[test]
    fn selection_prefers_the_active_layer_and_cycles_back_to_it() {
        let mut p = Project::new();
        let bottom = p.add_layer("Bottom", "IntGrid", 16).unwrap();
        p.update_layer_properties(bottom, &json!({"canSelectWhenInactive":false}))
            .unwrap();
        p.add_layer("Middle", "IntGrid", 16).unwrap();
        p.add_layer("Top", "IntGrid", 16).unwrap();
        for layer in 0..3 {
            for x in [4, 5] {
                p.paint_int_grid(K, layer, x, 4, 1).unwrap();
            }
        }
        let (mut app, ctx) = level_canvas(p);
        app.switch_layer(2);
        let pos = egui::pos2(344., 244.);
        assert_eq!(app.generic_element_at([72., 72.], false).unwrap().0, 2);
        click(&mut app, &ctx, pos);
        assert_eq!(app.layer, 2);
        let cycle = |app: &mut EditorApp, pos| {
            let left = egui::PointerButton::Primary;
            let alt = egui::Modifiers::ALT;
            frame(
                app,
                &ctx,
                vec![
                    egui::Event::PointerMoved(pos),
                    button(pos, left, true, alt),
                    button(pos, left, false, alt),
                ],
                alt,
            );
        };
        for expected in [0, 1, 2, 0] {
            cycle(&mut app, pos);
            assert_eq!(app.layer, expected);
        }
        // The initial layer is only eligible at the original spot.
        for _ in 0..4 {
            cycle(&mut app, pos + egui::vec2(16., 0.));
            assert_ne!(app.layer, 2);
        }
        // Switching layers keeps the old selection, but a new click must
        // reach an overlapping element on the newly activated layer.
        click(&mut app, &ctx, pos);
        assert_ne!(app.layer, 2);
        app.switch_layer(2);
        click(&mut app, &ctx, pos);
        assert_eq!(
            app.selection_group.as_ref().unwrap()["layers"][0]["layerDefUid"],
            bottom
        );
        app.clear_canvas_target();
        cycle(&mut app, pos);
        assert_eq!(app.layer, 2);
        cycle(&mut app, pos);
        app.hidden.insert(bottom);
        for _ in 0..3 {
            cycle(&mut app, pos);
            assert_ne!(app.layer, 2);
        }
        assert!(!app.dirty && !app.history.can_undo());
    }

    fn canvas_key(app: &mut EditorApp, ctx: &egui::Context, key: Key) {
        let none = egui::Modifiers::NONE;
        for pressed in [true, false] {
            frame(
                app,
                ctx,
                vec![egui::Event::Key {
                    key,
                    physical_key: Some(key),
                    pressed,
                    repeat: false,
                    modifiers: none,
                }],
                none,
            );
        }
    }

    fn grid_cell(app: &EditorApp, index: usize, x: usize) -> i64 {
        let layer = app.project.as_ref().unwrap().layer(K, index).unwrap();
        layer["intGridCsv"][4 * layer["__cWid"].as_u64().unwrap() as usize + x]
            .as_i64()
            .unwrap()
    }

    #[test]
    fn marquee_release_before_entering_sidebar_replaces_the_old_delete_target() {
        let mut p = Project::new();
        p.add_layer("Ground", "IntGrid", 16).unwrap();
        for x in [4, 7] {
            p.paint_int_grid(K, 0, x, 4, 1).unwrap();
        }
        let (mut app, ctx) = level_canvas(p);
        let none = egui::Modifiers::NONE;
        let left = egui::PointerButton::Primary;
        let start = egui::pos2(328., 228.);
        let end = egui::pos2(360., 260.);
        let outside = egui::pos2(805., 260.);
        click(&mut app, &ctx, egui::pos2(392., 244.));
        // The reverse path belongs to the sidebar and must not select anything.
        let before = app.selection_group.clone();
        frame(
            &mut app,
            &ctx,
            vec![
                egui::Event::PointerMoved(outside),
                button(outside, left, true, none),
                egui::Event::PointerMoved(end),
                button(end, left, false, none),
            ],
            none,
        );
        assert_eq!(app.selection_group, before);
        frame(
            &mut app,
            &ctx,
            vec![
                egui::Event::PointerMoved(start),
                button(start, left, true, none),
                egui::Event::PointerMoved(end),
                button(end, left, false, none),
                egui::Event::PointerMoved(outside),
            ],
            none,
        );
        canvas_key(&mut app, &ctx, Key::Delete);
        assert_eq!([grid_cell(&app, 0, 4), grid_cell(&app, 0, 7)], [0, 1]);
        app.undo_action(false);
        assert_eq!([grid_cell(&app, 0, 4), grid_cell(&app, 0, 7)], [1, 1]);
    }

    #[test]
    fn single_layer_switch_drops_the_old_drag_and_delete_target() {
        let mut p = Project::new();
        p.add_layer("Empty", "IntGrid", 16).unwrap();
        p.add_layer("Ground", "IntGrid", 16).unwrap();
        p.paint_int_grid(K, 0, 4, 4, 1).unwrap();
        let (mut app, ctx) = level_canvas(p);
        app.set_single_layer_mode(true);
        app.settings.value["emptySpaceSelection"] = true.into();
        let start = egui::pos2(344., 244.);
        let end = start + egui::vec2(32., 0.);
        click(&mut app, &ctx, start);
        assert!(app.selection_group.is_some());
        canvas_key(&mut app, &ctx, Key::F2);
        assert_eq!(app.layer, 1);
        assert!(app.selection_group.is_none() && app.selection.is_none());
        let none = egui::Modifiers::NONE;
        let left = egui::PointerButton::Primary;
        for event in [
            button(start, left, true, none),
            egui::Event::PointerMoved(end),
            button(end, left, false, none),
        ] {
            frame(&mut app, &ctx, vec![event], none);
        }
        assert_eq!(app.selection_group.as_ref().unwrap()["elementCount"], 0);
        let status = app.status.clone();
        canvas_key(&mut app, &ctx, Key::Delete);
        assert_eq!(app.status, status);
        assert!(app.selection_group.is_none());
        assert_eq!([grid_cell(&app, 0, 4), grid_cell(&app, 0, 6)], [1, 0]);
        assert!(!app.history.can_undo());
    }

    #[test]
    fn cutting_an_actor_never_retargets_delete_to_its_neighbor() {
        let mut p = Project::new();
        p.add_layer("Actors", "Entities", 16).unwrap();
        let actor = p.add_entity_def("Actor", 16, 16).unwrap();
        for x in [72, 136] {
            p.add_entity(K, 0, actor, x, 72).unwrap();
        }
        let (mut app, ctx) = level_canvas(p);
        click(&mut app, &ctx, egui::pos2(344., 244.));
        assert_eq!(app.entity_index, Some(0));
        let neighbor =
            app.project.as_ref().unwrap().layer(K, 0).unwrap()["entityInstances"][1].clone();
        frame(
            &mut app,
            &ctx,
            vec![egui::Event::Cut],
            egui::Modifiers::NONE,
        );
        assert!(app.pending_cut().is_some());
        canvas_key(&mut app, &ctx, Key::Delete);
        let layer = app.project.as_ref().unwrap().layer(K, 0).unwrap();
        assert_eq!(layer["entityInstances"].as_array().unwrap().len(), 1);
        assert_eq!(layer["entityInstances"][0], neighbor);
        assert!(app.entity_index.is_none() && app.panel != Some(Panel::Entity));
        app.undo_action(false);
        assert!(!app.history.can_undo());
    }

    #[test]
    fn switching_layers_only_retains_a_visible_selection() {
        for opacity in [0., 0.5] {
            let mut p = Project::new();
            p.add_layer("Empty", "IntGrid", 16).unwrap();
            let ground = p.add_layer("Ground", "IntGrid", 16).unwrap();
            p.update_layer_properties(ground, &json!({"inactiveOpacity":opacity}))
                .unwrap();
            p.paint_int_grid(K, 0, 4, 4, 1).unwrap();
            let (mut app, ctx) = level_canvas(p);
            click(&mut app, &ctx, egui::pos2(344., 244.));
            assert!(app.selection_group.is_some());
            canvas_key(&mut app, &ctx, Key::F2);
            assert_eq!(app.layer, 1);
            let retained = app.can_drag_selection_at([72., 72.]);
            canvas_key(&mut app, &ctx, Key::Delete);
            assert_eq!(grid_cell(&app, 0, 4), i64::from(opacity == 0.));
            assert_eq!(retained, opacity > 0.);
        }
    }

    #[test]
    fn mixed_selection_clears_as_a_unit_only_when_selected_contents_disappear() {
        for (opacity, filled) in [(0., true), (0., false), (0.5, true)] {
            let mut p = Project::new();
            p.add_layer("Other", "IntGrid", 16).unwrap();
            let ground = p.add_layer("Ground", "IntGrid", 16).unwrap();
            p.update_layer_properties(ground, &json!({"inactiveOpacity":opacity}))
                .unwrap();
            if filled {
                p.paint_int_grid(K, 0, 4, 4, 1).unwrap();
            }
            p.paint_int_grid(K, 1, 5, 4, 1).unwrap();
            let (mut app, ctx) = level_canvas(p);
            app.capture_selection_rectangle([3, 3, 4, 3], false);
            assert_eq!(
                app.selection_group.as_ref().unwrap()["elementCount"],
                1 + usize::from(filled)
            );
            canvas_key(&mut app, &ctx, Key::F2);
            let cleared = filled && opacity == 0.;
            assert_eq!(app.selection_group.is_none(), cleared);
            assert_eq!(app.selection.is_none(), cleared);
            assert!(!app.history.can_undo());
            canvas_key(&mut app, &ctx, Key::Delete);
            assert_eq!(
                [grid_cell(&app, 0, 4), grid_cell(&app, 1, 5)],
                if cleared { [1, 1] } else { [0, 0] }
            );
            assert_eq!(app.history.can_undo(), !cleared);
        }
    }

    #[test]
    fn hidden_entity_is_no_longer_a_delete_target() {
        for solo in [false, true] {
            let mut p = Project::new();
            p.add_layer("Ground", "IntGrid", 16).unwrap();
            p.add_layer("Actors", "Entities", 16).unwrap();
            let actor = p.add_entity_def("Actor", 16, 16).unwrap();
            p.add_entity(K, 0, actor, 72, 72).unwrap();
            let (mut app, ctx) = level_canvas(p);
            click(&mut app, &ctx, egui::pos2(344., 244.));
            assert_eq!(app.entity_index, Some(0));
            app.toggle_layer_visibility(K, usize::from(solo), solo);
            assert!(!app.layer_visible(K, 0));
            canvas_key(&mut app, &ctx, Key::Delete);
            let layer = app.project.as_ref().unwrap().layer(K, 0).unwrap();
            assert_eq!(layer["entityInstances"].as_array().unwrap().len(), 1);
            assert!(app.entity_index.is_none() && app.panel != Some(Panel::Entity));
            app.undo_action(false);
            assert!(app.layer_visible(K, 0));
        }
    }

    #[test]
    fn transparent_layers_are_excluded_from_marquee_and_clicks() {
        for property in ["inactiveOpacity", "displayOpacity"] {
            let mut p = Project::new();
            let uid = p.add_layer("Other", "IntGrid", 16).unwrap();
            p.update_layer_properties(uid, &json!({(property):0.}))
                .unwrap();
            p.add_layer("Ground", "IntGrid", 16).unwrap();
            for layer in [0, 1] {
                p.paint_int_grid(K, layer, 4, 4, 1).unwrap();
            }
            let (mut app, ctx) = level_canvas(p);
            assert_eq!(app.pick_layers(K, false), vec![0]);
            app.capture_selection_rectangle([3, 3, 3, 3], false);
            canvas_key(&mut app, &ctx, Key::Delete);
            assert_eq!([grid_cell(&app, 0, 4), grid_cell(&app, 1, 4)], [0, 1]);
            app.switch_layer(1);
            assert_eq!(
                app.generic_element_at([72., 72.], false).is_some(),
                property == "inactiveOpacity"
            );
        }
    }

    #[test]
    fn quick_drag_of_selection_replays_only_motion_while_pressed() {
        let mut p = Project::new();
        p.add_layer("Ground", "IntGrid", 16).unwrap();
        p.paint_int_grid(K, 0, 4, 4, 1).unwrap();
        let none = egui::Modifiers::NONE;
        let left = egui::PointerButton::Primary;
        let start = egui::pos2(344., 244.);
        let end = start + egui::vec2(32., 0.);
        let away = start + egui::vec2(80., 0.);
        for (split, motion) in [(false, true), (true, true), (false, false)] {
            let (mut app, ctx) = level_canvas(p.clone());
            click(&mut app, &ctx, start);
            let mut events = vec![
                egui::Event::PointerMoved(away),
                egui::Event::PointerMoved(start),
                button(start, left, true, none),
            ];
            if motion {
                events.push(egui::Event::PointerMoved(end));
            }
            if split {
                frame(&mut app, &ctx, std::mem::take(&mut events), none);
            }
            events.extend([
                button(end, left, false, none),
                egui::Event::PointerMoved(away),
            ]);
            frame(&mut app, &ctx, events, none);
            let cells = [grid_cell(&app, 0, 4), grid_cell(&app, 0, 6)];
            assert_eq!(cells, if motion { [0, 1] } else { [1, 0] });
            assert_eq!(app.history.can_undo(), motion);
            assert!(app.gesture.is_none() && !app.stroke);
            if motion {
                app.undo_action(false);
                assert_eq!([grid_cell(&app, 0, 4), grid_cell(&app, 0, 6)], [1, 0]);
                assert!(!app.history.can_undo());
            }
        }
    }

    #[test]
    fn selection_box_uses_release_position_even_in_one_frame() {
        let mut p = Project::new();
        p.add_layer("Ground", "IntGrid", 16).unwrap();
        for x in [3, 4, 7] {
            p.paint_int_grid(K, 0, x, 4, 1).unwrap();
        }
        for (modifiers, expected) in [(egui::Modifiers::NONE, 2), (egui::Modifiers::SHIFT, 3)] {
            let (mut app, ctx) = level_canvas(p.clone());
            let start = egui::pos2(312., 228.);
            let end = egui::pos2(344., 244.);
            let other = egui::pos2(392., 244.);
            click(&mut app, &ctx, other);
            let left = egui::PointerButton::Primary;
            frame(
                &mut app,
                &ctx,
                vec![
                    egui::Event::PointerMoved(start),
                    button(start, left, true, modifiers),
                    egui::Event::PointerMoved(end),
                    button(end, left, false, modifiers),
                    egui::Event::PointerMoved(other),
                ],
                egui::Modifiers::NONE,
            );
            assert_eq!(
                app.selection_group.as_ref().unwrap()["elementCount"],
                expected
            );
            assert!(!app.dirty && !app.history.can_undo() && app.gesture.is_none());
        }
    }

    #[test]
    fn releasing_space_first_stops_navigation_without_starting_a_stroke() {
        for (tool, mouse_button) in [
            (EditTool::Select, egui::PointerButton::Primary),
            (EditTool::Brush, egui::PointerButton::Primary),
            (EditTool::Brush, egui::PointerButton::Secondary),
        ] {
            let mut p = Project::new();
            p.add_layer("Ground", "IntGrid", 16).unwrap();
            let (mut app, ctx) = level_canvas(p);
            app.set_edit_tool(tool);
            let none = egui::Modifiers::NONE;
            let space = |pressed| egui::Event::Key {
                key: Key::Space,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: none,
            };
            let start = egui::pos2(312., 228.);
            let end = egui::pos2(344., 244.);
            frame(&mut app, &ctx, vec![egui::Event::PointerMoved(start)], none);
            let mouse = |pos, pressed| button(pos, mouse_button, pressed, none);
            frame(&mut app, &ctx, vec![space(true), mouse(start, true)], none);
            assert!(app.camera_drag.is_some());
            let out = frame(
                &mut app,
                &ctx,
                vec![space(false), egui::Event::PointerMoved(end)],
                none,
            );
            assert_eq!(out.platform_output.cursor_icon, egui::CursorIcon::Default);
            assert!(app.camera_drag.is_none());
            frame(&mut app, &ctx, vec![mouse(end, false)], none);
            assert_eq!(app.viewport.center, [128.; 2]);
            assert_eq!(app.viewport.zoom, 1.);
            assert!(!app.dirty && !app.history.can_undo() && !app.world_context.menu_open());
            assert!(!app.camera_motion.is_active());
        }
    }

    #[test]
    fn selection_drags_empty_space_to_box_select_and_shift_adds() {
        let mut p = Project::new();
        p.add_layer("Ground", "IntGrid", 16).unwrap();
        for x in [3, 4, 7] {
            p.paint_int_grid(K, 0, x, 4, 1).unwrap();
        }
        let (mut app, ctx) = level_canvas(p);
        let none = egui::Modifiers::NONE;
        let shift = egui::Modifiers::SHIFT;
        let start = egui::pos2(312., 228.);
        let end = egui::pos2(344., 244.);
        let extra = egui::pos2(392., 244.);
        let left = |pos, pressed, m| button(pos, egui::PointerButton::Primary, pressed, m);
        click(&mut app, &ctx, extra);
        frame(
            &mut app,
            &ctx,
            vec![egui::Event::PointerMoved(start), left(start, true, none)],
            none,
        );
        frame(
            &mut app,
            &ctx,
            vec![egui::Event::PointerMoved(end), left(end, false, none)],
            none,
        );
        assert_eq!(app.selection_group.as_ref().unwrap()["elementCount"], 2);
        frame(
            &mut app,
            &ctx,
            vec![egui::Event::PointerMoved(extra), left(extra, true, shift)],
            shift,
        );
        frame(&mut app, &ctx, vec![left(extra, false, shift)], shift);
        assert_eq!(app.selection_group.as_ref().unwrap()["elementCount"], 3);
        assert!(!app.dirty && !app.history.can_undo());
    }

    #[test]
    fn space_changes_cursor_without_mouse_motion_in_both_tools_and_world() {
        for (world, tool) in [
            (false, EditTool::Select),
            (false, EditTool::Brush),
            (true, EditTool::Select),
        ] {
            let mut p = Project::new();
            p.add_layer("Terrain", "IntGrid", 16).unwrap();
            let (mut app, ctx) = level_canvas(p);
            app.set_edit_tool(tool);
            app.world = world;
            let pos = egui::pos2(344., 244.);
            let none = egui::Modifiers::NONE;
            let space = |pressed| egui::Event::Key {
                key: Key::Space,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: none,
            };
            let mouse = |pressed| button(pos, egui::PointerButton::Primary, pressed, none);
            frame(&mut app, &ctx, vec![egui::Event::PointerMoved(pos)], none);
            let baseline = frame(&mut app, &ctx, vec![], none)
                .platform_output
                .cursor_icon;
            for (event, expected) in [
                (space(true), egui::CursorIcon::Grab),
                (mouse(true), egui::CursorIcon::Grabbing),
                (mouse(false), egui::CursorIcon::Grab),
                (space(false), baseline),
            ] {
                let out = frame(&mut app, &ctx, vec![event], none);
                assert_eq!(
                    out.platform_output.cursor_icon, expected,
                    "{tool:?}, world={world}"
                );
            }
            assert!(!app.dirty && !app.camera_motion.is_active());
        }
    }

    #[test]
    fn canvas_menu_dismissal_never_paints_and_plain_secondary_still_erases() {
        let mut p = Project::new();
        p.add_layer("Terrain", "IntGrid", 16).unwrap();
        p.paint_int_grid(K, 0, 4, 4, 1).unwrap();
        let (mut a, ctx) = level_canvas(p);
        a.edit_tool = EditTool::Brush;
        locale::set(&ctx, locale::Language::SimplifiedChinese);
        let before = a.project.as_ref().unwrap().json.clone();
        let pos = egui::pos2(344., 244.);
        let out = alt_right(&mut a, &ctx, pos);
        label_center(&out, "清除当前格");
        let coords = submenu(&mut a, &ctx, &out, "复制坐标");
        label_center(&coords, "4, 4");
        click(&mut a, &ctx, egui::pos2(300., 200.));
        assert!(!a.world_context.menu_open());
        assert_eq!(a.project.as_ref().unwrap().json, before);
        assert!(!a.history.can_undo());
        right_click(&mut a, &ctx, pos);
        assert!(!a.world_context.menu_open());
        assert_eq!(
            a.project.as_ref().unwrap().layer(K, 0).unwrap()["intGridCsv"][68],
            0
        );
        a.undo_action(false);
        assert_eq!(
            a.project.as_ref().unwrap().layer(K, 0).unwrap()["intGridCsv"][68],
            1
        );
    }

    #[test]
    fn canvas_menu_uses_press_coordinates_and_modifiers_even_after_motion_and_alt_release() {
        let mut p = Project::new();
        p.add_layer("Ground", "IntGrid", 16).unwrap();
        p.paint_int_grid(K, 0, 4, 4, 1).unwrap();
        p.paint_int_grid(K, 0, 7, 4, 1).unwrap();
        let (mut a, ctx) = level_canvas(p);
        let pos = egui::pos2(344., 244.);
        let moved = egui::pos2(392., 244.);
        let none = egui::Modifiers::NONE;
        frame(&mut a, &ctx, vec![egui::Event::PointerMoved(pos)], none);
        frame(
            &mut a,
            &ctx,
            vec![
                button(
                    pos,
                    egui::PointerButton::Secondary,
                    true,
                    egui::Modifiers::ALT,
                ),
                egui::Event::PointerMoved(moved),
                button(moved, egui::PointerButton::Secondary, false, none),
            ],
            none,
        );
        assert_eq!(a.world_context.menu.unwrap().screen, pos);
        assert!(!a.dirty && !a.stroke);
        let out = frame(&mut a, &ctx, vec![], none);
        click(&mut a, &ctx, label_center(&out, "CLEAR CELL"));
        let grid = &a.project.as_ref().unwrap().layer(K, 0).unwrap()["intGridCsv"];
        assert_eq!(grid[68], 0);
        assert_eq!(grid[71], 1);
    }

    #[test]
    fn canvas_menu_refreshes_in_place_when_single_layer_mode_changes() {
        let mut p = Project::new();
        p.add_layer("Ground", "IntGrid", 16).unwrap();
        p.add_layer("Actors", "Entities", 16).unwrap();
        p.paint_int_grid(K, 1, 4, 4, 1).unwrap();
        let (mut a, ctx) = level_canvas(p);
        let pos = egui::pos2(344., 244.);
        let out = alt_right(&mut a, &ctx, pos);
        label_center(&out, "SELECT OBJECT HERE");
        let shift = egui::Modifiers::SHIFT;
        frame(
            &mut a,
            &ctx,
            vec![egui::Event::Key {
                key: Key::A,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: shift,
            }],
            shift,
        );
        let out = frame(&mut a, &ctx, vec![], egui::Modifiers::NONE);
        assert!(a.single_layer && !a.dirty);
        assert_eq!(a.world_context.menu.unwrap().screen, pos);
        assert!(!out.shapes.iter().any(
            |s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.job.text=="SELECT OBJECT HERE")
        ));
        label_center(&out, "LEVEL PROPERTIES");
    }

    #[test]
    fn canvas_menu_other_layer_requires_an_explicit_pick_before_clear() {
        let mut p = Project::new();
        p.add_layer("Terrain", "IntGrid", 16).unwrap();
        p.add_layer("Actors", "Entities", 16).unwrap();
        p.paint_int_grid(K, 1, 4, 4, 1).unwrap();
        let (mut a, ctx) = level_canvas(p);
        let pos = egui::pos2(344., 244.);
        let menu = a.canvas_menu(&ctx, K, [72., 72.]);
        a.run_canvas_action(&ctx, &menu, canvas_context::Command::Clear);
        assert!(!a.dirty && !a.history.can_undo());
        let out = alt_right(&mut a, &ctx, pos);
        assert!(
            !out.shapes.iter().any(
                |s| matches!(&s.shape,egui::Shape::Text(t) if t.galley.job.text=="CLEAR CELL")
            )
        );
        let pick = submenu(&mut a, &ctx, &out, "SELECT OBJECT HERE");
        click(&mut a, &ctx, label_center(&pick, "Terrain · 4, 4"));
        assert_eq!(a.layer, 1);
        assert!(!a.dirty);
        let out = alt_right(&mut a, &ctx, pos);
        click(&mut a, &ctx, label_center(&out, "CLEAR CELL"));
        assert_eq!(
            a.project.as_ref().unwrap().layer(K, 1).unwrap()["intGridCsv"][68],
            0
        );
    }

    fn named_actor() -> Project {
        let mut p = Project::new();
        p.add_layer("Actors", "Entities", 16).unwrap();
        let uid = p.add_entity_def("Npc", 16, 16).unwrap();
        p.update_entity_definition(uid, &json!({"pivotX":0.,"pivotY":0.}))
            .unwrap();
        let gid = p
            .add_field_definition(Some(uid), "gid", "String", false)
            .unwrap();
        p.add_entity(K, 0, uid, 64, 64).unwrap();
        let iid = p.layer(K, 0).unwrap()["entityInstances"][0]["iid"]
            .as_str()
            .unwrap()
            .to_owned();
        p.set_field_editor_value(K, Some(&iid), gid, json!("eve"))
            .unwrap();
        p
    }

    #[test]
    fn canvas_menu_shortcuts_use_only_the_enabled_clicked_target() {
        for (key, modifiers) in [
            (Key::C, egui::Modifiers::COMMAND),
            (Key::X, egui::Modifiers::COMMAND),
            (Key::Delete, egui::Modifiers::NONE),
        ] {
            let (mut a, ctx) = level_canvas(named_actor());
            let event = egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers,
            };
            alt_right(&mut a, &ctx, egui::pos2(460., 350.));
            let release = egui::Event::Key {
                key,
                physical_key: None,
                pressed: false,
                repeat: false,
                modifiers,
            };
            frame(&mut a, &ctx, vec![event.clone(), release], modifiers);
            assert!(a.world_context.menu_open() && !a.dirty && a.clipboard.is_none());
            alt_right(&mut a, &ctx, egui::pos2(344., 244.));
            let mut events = vec![event];
            if key == Key::C {
                events.push(egui::Event::Copy);
            }
            if key == Key::X {
                events.push(egui::Event::Cut);
            }
            frame(&mut a, &ctx, events, modifiers);
            assert!(!a.world_context.menu_open(), "{key:?}");
            assert_eq!(a.clipboard.is_some(), key != Key::Delete);
            assert_eq!(a.pending_cut().is_some(), key == Key::X);
            assert_eq!(
                a.project.as_ref().unwrap().layer(K, 0).unwrap()["entityInstances"]
                    .as_array()
                    .unwrap()
                    .len(),
                usize::from(key == Key::C)
            );
        }
    }

    #[test]
    fn canvas_menu_copy_preserves_fields_and_cut_reuses_identity_once() {
        for cut in [false, true] {
            let (mut a, ctx) = level_canvas(named_actor());
            let original =
                a.project.as_ref().unwrap().layer(K, 0).unwrap()["entityInstances"][0].clone();
            let out = alt_right(&mut a, &ctx, egui::pos2(344., 244.));
            click(
                &mut a,
                &ctx,
                label_center(&out, if cut { "CUT" } else { "COPY" }),
            );
            let clipboard = a.clipboard.as_ref().unwrap();
            assert_eq!(
                clipboard["layers"][0]["clipboard"]["entityInstances"][0]["fieldInstances"],
                original["fieldInstances"]
            );
            let os = clipboard.to_string();
            let out = alt_right(&mut a, &ctx, egui::pos2(408., 244.));
            click(&mut a, &ctx, label_center(&out, "PASTE HERE"));
            frame(
                &mut a,
                &ctx,
                vec![egui::Event::Paste(os)],
                egui::Modifiers::NONE,
            );
            a.paste_at([10, 4]);
            let instances = canvas::values(
                &a.project.as_ref().unwrap().layer(K, 0).unwrap()["entityInstances"],
            );
            assert_eq!(instances.len(), if cut { 2 } else { 3 });
            assert_eq!(instances[0]["iid"], original["iid"]);
            assert_eq!(instances[0]["px"][0], if cut { 128 } else { 64 });
            assert_eq!(instances[0]["fieldInstances"][0]["__value"], "eve");
            for e in &instances[1..] {
                assert_ne!(e["iid"], original["iid"]);
                assert_eq!(e["fieldInstances"], original["fieldInstances"]);
            }
        }
    }

    #[test]
    fn cut_retries_after_invalid_placement_and_an_unrelated_undo() {
        let (mut a, ctx) = level_canvas(named_actor());
        a.select_all();
        a.copy_selection(&ctx, true);
        a.toggle_layer_visibility(K, 0, false);
        a.undo_action(false);
        let before = a.project.as_ref().unwrap().json.clone();
        a.paste_at([29, 8]);
        assert_eq!(a.project.as_ref().unwrap().json, before);
        assert!(a.pending_cut().is_some());
        a.paste_at([3, 6]);
        let layer = a.project.as_ref().unwrap().layer(K, 0).unwrap();
        assert_eq!(
            layer["entityInstances"][0]["fieldInstances"][0]["__value"],
            "eve"
        );
        assert!(a.pending_cut().is_none());
    }

    #[test]
    fn cut_into_another_level_does_not_allow_undo_to_clone_the_original() {
        let mut p = named_actor();
        let dst = p.add_level(None, "Next", 256, 256).unwrap();
        let (mut a, ctx) = level_canvas(p);
        a.select_all();
        a.copy_selection(&ctx, true);
        let os = a.clipboard.as_ref().unwrap().to_string();
        a.navigate_level(dst, false);
        frame(
            &mut a,
            &ctx,
            vec![egui::Event::Paste(os)],
            egui::Modifiers::NONE,
        );
        a.paste_at([3, 6]);
        a.navigate_level(K, false);
        a.undo_action(false);
        assert_eq!(
            a.quick_notification.as_ref().unwrap().0,
            "Undo the paste in the destination level first."
        );
        let p = a.project.as_mut().unwrap();
        assert_eq!(
            p.layer(dst, 0).unwrap()["entityInstances"][0]["fieldInstances"][0]["__value"],
            "eve"
        );
        assert_eq!(p.iter_entities().count(), 1);
        assert!(a.history.undo_level(p, dst));
        assert!(a.history.undo_level(p, K));
        assert!(!a.history.redo_level(p, dst));
        assert_eq!(p.iter_entities().count(), 1);
        assert!(a.history.redo_level(p, K));
        assert!(a.history.redo_level(p, dst));
        assert_eq!(p.iter_entities().count(), 1);
    }

    #[test]
    fn canvas_menu_undo_cut_then_paste_creates_copy_with_new_iid() {
        let (mut a, ctx) = level_canvas(named_actor());
        a.select_all();
        a.copy_selection(&ctx, true);
        a.undo_action(false);
        a.paste_at([1, 0]);
        let entities =
            canvas::values(&a.project.as_ref().unwrap().layer(K, 0).unwrap()["entityInstances"]);
        assert_eq!(entities.len(), 2);
        assert_ne!(entities[0]["iid"], entities[1]["iid"]);
        assert_eq!(entities[0]["fieldInstances"][0]["__value"], "eve");
        assert_eq!(entities[1]["fieldInstances"], entities[0]["fieldInstances"]);
    }

    #[test]
    fn duplicate_picker_snaps_to_gridvania_and_inserts_in_linear_layouts() {
        let mut a = editor();
        let p = a.project.as_mut().unwrap();
        p.json["worldLayout"] = json!("GridVania");
        p.json["worldGridWidth"] = json!(128);
        p.json["worldGridHeight"] = json!(64);
        a.grid = false;
        a.start_duplicate_level_picker(K);
        assert!(!a.create_level_at([315., 128.]));
        assert!(a.create_level_at([328., 180.]));
        let level = a
            .project
            .as_ref()
            .unwrap()
            .level(a.selected.unwrap())
            .unwrap();
        assert_eq!(level["worldX"], 256);
        assert_eq!(level["worldY"], 64);
        for (layout, point, axis) in [
            ("LinearHorizontal", [290., 0.], 0),
            ("LinearVertical", [0., 290.], 1),
        ] {
            let mut a = editor();
            let p = a.project.as_mut().unwrap();
            p.add_level(None, "Second", 128, 128).unwrap();
            p.json["worldLayout"] = json!(layout);
            a.start_duplicate_level_picker(K);
            assert!(a.create_level_at(point));
            let key = a.selected.unwrap();
            let p = a.project.as_ref().unwrap();
            assert_eq!(key.level, 1);
            assert_eq!(p.level(key).unwrap()["pxWid"], 256);
            assert_eq!(canvas::placements(p, key)[2].1[axis], 608.);
        }
    }

    #[test]
    fn duplicate_preview_uses_source_size_and_checks_snapped_bounds_on_same_depth() {
        let mut p = named_actor();
        let key = p.add_level(None, "Side", 112, 80).unwrap();
        p.move_level(key, 264, 0, 0).unwrap();
        let below = p.add_level(None, "Lower", 256, 256).unwrap();
        p.move_level(below, 0, 256, 1).unwrap();
        let (mut a, _) = level_canvas(p);
        a.world = true;
        a.grid = true;
        a.start_duplicate_level_picker(K);
        let before = a.project.as_ref().unwrap().json.clone();
        let spot = a.level_insert_spot([504., 128.]).unwrap();
        assert_eq!(spot.size, [256, 256]);
        assert!(!spot.overlaps);
        assert!(a.level_insert_spot([499., 128.]).unwrap().overlaps);
        assert!(!a.create_level_at([499., 128.]));
        assert_eq!(a.project.as_ref().unwrap().json, before);
        assert!(a.create_level_at([128., 384.]));
        let p = a.project.as_ref().unwrap();
        let new = a.selected.unwrap();
        let l = p.level(new).unwrap();
        assert_eq!(l["worldY"], 256);
        assert_eq!(l["worldDepth"], 0);
        let src = &p.layer(K, 0).unwrap()["entityInstances"][0];
        let dst = &p.layer(new, 0).unwrap()["entityInstances"][0];
        assert_ne!(src["iid"], dst["iid"]);
        assert_eq!(src["fieldInstances"][0]["__value"], "eve");
        assert_eq!(dst["fieldInstances"], src["fieldInstances"]);
    }

    #[test]
    fn canvas_menu_selects_an_enclosing_zone_without_changing_direct_picks() {
        let mut p = Project::new();
        p.add_layer("Actors", "Entities", 16).unwrap();
        let zone = p.add_entity_def("LightZone", 96, 96).unwrap();
        p.update_entity_definition(zone, &json!({"hollow":true,"pivotX":0.,"pivotY":0.}))
            .unwrap();
        p.add_entity(K, 0, zone, 32, 32).unwrap();
        let actor = p.add_entity_def("Actor", 16, 16).unwrap();
        p.update_entity_definition(actor, &json!({"pivotX":0.,"pivotY":0.}))
            .unwrap();
        p.add_entity(K, 0, actor, 64, 64).unwrap();
        let (mut a, ctx) = level_canvas(p);
        assert!(a.generic_element_at([56., 56.], false).is_none());
        let pos = egui::pos2(344., 244.);
        let out = alt_right(&mut a, &ctx, pos);
        label_center(&out, "Actor");
        let sub = submenu(&mut a, &ctx, &out, "SELECT OBJECT HERE");
        let zone = label_center(&sub, "LightZone (Entity)");
        let over = frame(
            &mut a,
            &ctx,
            vec![egui::Event::PointerMoved(zone)],
            egui::Modifiers::NONE,
        );
        assert!(over.shapes.iter().any(|s| matches!(&s.shape,egui::Shape::Rect(r) if r.stroke.color==theme::ACCENT && r.rect.size()==egui::vec2(96.,96.))));
        click(&mut a, &ctx, zone);
        assert_eq!(a.entity_index, Some(0));
        assert_eq!(a.panel, Some(Panel::Entity));
        // The click-through shortcut follows the same object list on a single layer.
        let alt = egui::Modifiers::ALT;
        for expected in [1, 0] {
            for pressed in [true, false] {
                frame(
                    &mut a,
                    &ctx,
                    vec![
                        egui::Event::PointerMoved(pos),
                        button(pos, egui::PointerButton::Primary, pressed, alt),
                    ],
                    alt,
                );
            }
            assert_eq!(a.entity_index, Some(expected));
        }
        assert!(!a.world_context.menu_open() && !a.dirty);
    }

    #[test]
    fn canvas_menu_places_at_the_original_click_and_tracks_recent_entities() {
        let mut p = Project::new();
        p.add_layer("Actors", "Entities", 16).unwrap();
        let actor = p.add_entity_def("Actor", 16, 16).unwrap();
        p.update_entity_definition(actor, &json!({"pivotX":0.,"pivotY":0.}))
            .unwrap();
        let (mut a, ctx) = level_canvas(p);
        let out = alt_right(&mut a, &ctx, egui::pos2(344., 244.));
        let sub = submenu(&mut a, &ctx, &out, "PLACE ENTITY");
        click(&mut a, &ctx, label_center(&sub, "Actor"));
        assert_eq!(
            a.project.as_ref().unwrap().layer(K, 0).unwrap()["entityInstances"][0]["px"],
            json!([64, 64])
        );
        assert_eq!(a.recent_entities, vec![actor]);
        a.undo_action(false);
        assert_eq!(
            a.project.as_ref().unwrap().layer(K, 0).unwrap()["entityInstances"],
            json!([])
        );
    }

    #[test]
    fn canvas_menu_grid_selection_preserves_holes_disconnected_cells_and_undo() {
        let mut p = Project::new();
        p.add_layer("Terrain", "IntGrid", 16).unwrap();
        for (x, y) in [(4, 4), (5, 4), (4, 5), (8, 4)] {
            p.paint_int_grid(K, 0, x, y, 1).unwrap();
        }
        let (mut a, ctx) = level_canvas(p);
        let pos = egui::pos2(344., 244.);
        let out = alt_right(&mut a, &ctx, pos);
        click(&mut a, &ctx, label_center(&out, "SELECT CONTIGUOUS AREA"));
        assert_eq!(a.selection_group.as_ref().unwrap()["elementCount"], 3);
        assert!(!a.selection_contains_world([88., 88.]));
        let out = alt_right(&mut a, &ctx, pos);
        click(&mut a, &ctx, label_center(&out, "DELETE"));
        let csv = &a.project.as_ref().unwrap().layer(K, 0).unwrap()["intGridCsv"];
        assert_eq!(csv[68], 0);
        assert_eq!(csv[72], 1);
        a.undo_action(false);
        let out = alt_right(&mut a, &ctx, pos);
        click(&mut a, &ctx, label_center(&out, "SELECT MATCHING CELLS"));
        assert_eq!(a.selection_group.as_ref().unwrap()["elementCount"], 4);
    }

    #[test]
    fn canvas_menu_duplicate_keeps_fields_and_clipboard_but_not_instance_ids() {
        let mut p = Project::new();
        p.add_layer("Actors", "Entities", 16).unwrap();
        let uid = p.add_entity_def("Actor", 16, 16).unwrap();
        p.update_entity_definition(uid, &json!({"pivotX":0.,"pivotY":0.}))
            .unwrap();
        let gid = p
            .add_field_definition(Some(uid), "gid", "String", false)
            .unwrap();
        let kind = p
            .add_field_definition(Some(uid), "Kind", "String", false)
            .unwrap();
        p.add_entity(K, 0, uid, 64, 64).unwrap();
        let iid = p.layer(K, 0).unwrap()["entityInstances"][0]["iid"]
            .as_str()
            .unwrap()
            .to_string();
        p.set_field_editor_value(K, Some(&iid), gid, json!("eve"))
            .unwrap();
        p.set_field_editor_value(K, Some(&iid), kind, json!("scientist"))
            .unwrap();
        let (mut a, ctx) = level_canvas(p);
        let saved = json!({"previous":true});
        a.clipboard = Some(saved.clone());
        let out = alt_right(&mut a, &ctx, egui::pos2(344., 244.));
        click(&mut a, &ctx, label_center(&out, "DUPLICATE SELECTION"));
        assert!(a.stamp.is_some() && !a.dirty);
        click(&mut a, &ctx, egui::pos2(408., 244.));
        let instances = &a.project.as_ref().unwrap().layer(K, 0).unwrap()["entityInstances"];
        assert_eq!(instances.as_array().unwrap().len(), 2);
        let field = |i: usize, uid: i64| {
            instances[i]["fieldInstances"]
                .as_array()
                .unwrap()
                .iter()
                .find(|field| field["defUid"] == uid)
                .unwrap()["__value"]
                .clone()
        };
        assert_eq!(instances[0]["iid"], iid);
        assert_ne!(instances[1]["iid"], iid);
        assert_eq!(field(0, gid), "eve");
        assert_eq!(
            instances[1]["fieldInstances"],
            instances[0]["fieldInstances"]
        );
        assert_eq!(field(1, kind), "scientist");
        assert_eq!(a.clipboard, Some(saved));
        a.undo_action(false);
        assert_eq!(
            a.project.as_ref().unwrap().layer(K, 0).unwrap()["entityInstances"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
    }

    #[test]
    fn canvas_menu_selects_whole_tile_stacks_using_the_same_match_as_bucket_fill() {
        let mut p = Project::new();
        let layer = p.add_layer("Tiles", "Tiles", 16).unwrap();
        let atlas = p
            .add_tileset(std::path::Path::new("atlas.png"), 16, 32, 32)
            .unwrap();
        p.assign_tileset(layer, atlas).unwrap();
        for (x, t) in [(4, 0), (4, 1), (5, 1), (5, 0), (6, 0), (7, 1)] {
            p.paint_tile_stacked(K, 0, x, 4, t, [t * 16, 0], 0, false, true)
                .unwrap();
        }
        let (mut a, ctx) = level_canvas(p);
        let pos = egui::pos2(344., 244.);
        let out = alt_right(&mut a, &ctx, pos);
        label_center(&out, "SHOW IN TILESET");
        click(&mut a, &ctx, label_center(&out, "SELECT CONTIGUOUS AREA"));
        let out = alt_right(&mut a, &ctx, pos);
        click(&mut a, &ctx, label_center(&out, "DELETE"));
        let tiles = a.project.as_ref().unwrap().layer(K, 0).unwrap()["gridTiles"]
            .as_array()
            .unwrap();
        assert_eq!(tiles.len(), 2);
        assert_eq!(tiles[0]["px"], json!([96, 64]));
        assert_eq!(tiles[1]["px"], json!([112, 64]));
    }

    #[test]
    fn canvas_menu_fill_clear_and_paste_have_independent_undo_steps() {
        let mut p = Project::new();
        p.add_layer("Terrain", "IntGrid", 16).unwrap();
        for y in 0..16 {
            p.paint_int_grid(K, 0, 5, y, 1).unwrap();
        }
        let (mut a, ctx) = level_canvas(p);
        a.int_value = 1;
        let pos = egui::pos2(344., 244.);
        let at = |a: &EditorApp, x: usize| {
            a.project.as_ref().unwrap().layer(K, 0).unwrap()["intGridCsv"][64 + x]
                .as_i64()
                .unwrap()
        };
        let out = alt_right(&mut a, &ctx, pos);
        let preview = submenu(&mut a, &ctx, &out, "FILL CONTIGUOUS AREA");
        label_center(&preview, "80 cells to fill");
        assert!(!a.dirty && !a.history.can_undo());
        assert_eq!((at(&a, 0), at(&a, 4), at(&a, 6)), (0, 0, 0));
        click(&mut a, &ctx, label_center(&out, "FILL CONTIGUOUS AREA"));
        assert_eq!((at(&a, 0), at(&a, 4), at(&a, 6)), (1, 1, 0));
        assert!(a.fill_preview_cells([4, 4]).is_empty());
        let out = alt_right(&mut a, &ctx, pos);
        click(&mut a, &ctx, label_center(&out, "CLEAR CELL"));
        assert_eq!((at(&a, 0), at(&a, 4)), (1, 0));
        a.undo_action(false);
        assert_eq!((at(&a, 0), at(&a, 4)), (1, 1));
        a.undo_action(false);
        assert_eq!((at(&a, 0), at(&a, 4), at(&a, 5)), (0, 0, 1));
        let out = alt_right(&mut a, &ctx, egui::pos2(360., 244.));
        click(&mut a, &ctx, label_center(&out, "SELECT CONTIGUOUS AREA"));
        let out = alt_right(&mut a, &ctx, egui::pos2(360., 244.));
        click(&mut a, &ctx, label_center(&out, "CUT"));
        assert_eq!(at(&a, 5), 0);
        let out = alt_right(&mut a, &ctx, egui::pos2(344., 180.));
        click(&mut a, &ctx, label_center(&out, "PASTE HERE"));
        assert_eq!((at(&a, 4), at(&a, 5)), (1, 0));
        a.undo_action(false);
        assert_eq!((at(&a, 4), at(&a, 5)), (0, 0));
        a.undo_action(false);
        assert_eq!((at(&a, 4), at(&a, 5)), (0, 1));
    }

    fn zone_project() -> (Project, i64) {
        let mut p = Project::new();
        p.add_layer("Zones", "Entities", 16).unwrap();
        let uid = p.add_entity_def("LightZone", 16, 16).unwrap();
        p.update_entity_definition(
            uid,
            &json!({"resizableX":true,"resizableY":true,"pivotX":0.5,"pivotY":1.0,"hollow":true}),
        )
        .unwrap();
        (p, uid)
    }

    #[test]
    fn canvas_menu_empty_marquee_creates_exact_area_and_undo_redo_keep_iid() {
        let (p, uid) = zone_project();
        let (mut a, ctx) = level_canvas(p);
        let start = egui::pos2(380., 284.);
        let end = egui::pos2(344., 244.);
        let mods = egui::Modifiers::ALT | egui::Modifiers::SHIFT;
        frame(&mut a, &ctx, vec![egui::Event::PointerMoved(start)], mods);
        frame(
            &mut a,
            &ctx,
            vec![button(start, egui::PointerButton::Primary, true, mods)],
            mods,
        );
        frame(&mut a, &ctx, vec![egui::Event::PointerMoved(end)], mods);
        frame(
            &mut a,
            &ctx,
            vec![button(end, egui::PointerButton::Primary, false, mods)],
            mods,
        );
        assert!(a.selection_contains_world([72., 72.]));
        let out = alt_right(&mut a, &ctx, end);
        let areas = submenu(&mut a, &ctx, &out, "CREATE AREA FROM SELECTION");
        label_center(&areas, "Zones · 48 × 64 px");
        assert!(!a.dirty);
        click(&mut a, &ctx, label_center(&areas, "LightZone"));
        assert_eq!(a.panel, Some(Panel::Entity));
        assert_eq!(a.entity_index, Some(0));
        assert_eq!(a.entity_uid, Some(uid));
        let e = &a.project.as_ref().unwrap().layer(K, 0).unwrap()["entityInstances"][0];
        assert_eq!(e["px"], json!([88, 128]));
        assert_eq!(e["width"], 48);
        assert_eq!(e["height"], 64);
        let iid = e["iid"].clone();
        assert!(iid.is_string());
        a.undo_action(false);
        assert_eq!(
            a.project.as_ref().unwrap().layer(K, 0).unwrap()["entityInstances"],
            json!([])
        );
        a.undo_action(true);
        assert_eq!(
            a.project.as_ref().unwrap().layer(K, 0).unwrap()["entityInstances"][0]["iid"],
            iid
        );
    }

    #[test]
    fn canvas_menu_area_keeps_terrain_and_respects_layer_offsets_and_limits() {
        let (mut p, uid) = zone_project();
        let zone_layer = p.layer(K, 0).unwrap()["layerDefUid"].as_i64().unwrap();
        p.update_layer_properties(zone_layer, &json!({"pxOffsetX":4,"pxOffsetY":8}))
            .unwrap();
        p.update_entity_definition(uid, &json!({"maxCount":1,"limitBehavior":"MoveLastOne"}))
            .unwrap();
        p.add_layer("Grid", "IntGrid", 8).unwrap();
        p.paint_int_grid(K, 0, 8, 8, 1).unwrap();
        let (mut a, ctx) = level_canvas(p);
        a.capture_selection_rectangle([8, 8, 6, 4], true);
        let out = alt_right(&mut a, &ctx, egui::pos2(344., 244.));
        let areas = submenu(&mut a, &ctx, &out, "CREATE AREA FROM SELECTION");
        click(&mut a, &ctx, label_center(&areas, "LightZone"));
        let p = a.project.as_ref().unwrap();
        let e = &p.layer(K, 1).unwrap()["entityInstances"][0];
        assert_eq!(e["px"], json!([84, 88]));
        assert_eq!(e["width"], 48);
        assert_eq!(e["height"], 32);
        assert_eq!(p.layer(K, 0).unwrap()["intGridCsv"][264], 1);
        let before = p.json.clone();
        a.capture_selection([9, 9, 4, 3]);
        let menu = a.canvas_menu(&ctx, K, [152., 152.]);
        a.run_canvas_action(&ctx, &menu, canvas_context::Command::CreateArea(1, uid));
        assert_eq!(a.project.as_ref().unwrap().json, before);
    }

    #[test]
    fn canvas_menu_find_similar_filters_exact_enums_and_follows_across_levels() {
        let mut p = Project::new();
        p.add_layer("Actors", "Entities", 16).unwrap();
        let mob = p.add_entity_def("Mob", 16, 16).unwrap();
        let boss = p.add_entity_def("Boss", 16, 16).unwrap();
        p.update_entity_definition(mob, &json!({"pivotX":0.,"pivotY":0.}))
            .unwrap();
        let cave = p.add_level(None, "Cave", 256, 256).unwrap();
        for (key, uid, x, value) in [
            (K, mob, 64, "BAT"),
            (K, mob, 96, "BATTLE"),
            (K, boss, 128, "BAT"),
            (cave, mob, 112, "BAT"),
        ] {
            p.add_entity(key, 0, uid, x, 64).unwrap();
            let e = p.layer_mut(key, 0).unwrap()["entityInstances"]
                .as_array_mut()
                .unwrap()
                .last_mut()
                .unwrap();
            e["fieldInstances"] = json!([
                {"__identifier":"Species","__type":"LocalEnum.Kind","defUid":75,"__value":value},
                {"__identifier":"type","__type":"LocalEnum.Mood","defUid":77,"__value":"HAPPY"},
                {"__identifier":"gid","__type":"String","defUid":76,"__value":"BAT"}
            ]);
        }
        let (mut a, ctx) = level_canvas(p);
        a.search = "previous query".into();
        let before = a.project.as_ref().unwrap().json.clone();
        let pos = egui::pos2(344., 244.);
        let out = alt_right(&mut a, &ctx, pos);
        label_center(&out, "Mob · BAT");
        let menu = submenu(&mut a, &ctx, &out, "FIND SIMILAR");
        label_center(&menu, "All Mob instances");
        click(&mut a, &ctx, label_center(&menu, "Species = BAT"));
        assert!(a.command_palette && !a.world_context.menu_open());
        let none = egui::Modifiers::NONE;
        let out = frame(&mut a, &ctx, vec![], none);
        label_center(&out, "Find similar · Mob · Species = BAT  (2)");
        let filtered = frame(&mut a, &ctx, vec![egui::Event::Text("Cave".into())], none);
        label_center(&filtered, "Find similar · Mob · Species = BAT  (1 / 2)");
        frame(
            &mut a,
            &ctx,
            vec![egui::Event::Key {
                key: Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: none,
            }],
            none,
        );
        assert_eq!(a.selected, Some(cave));
        assert_eq!(a.entity_index, Some(0));
        assert_eq!(a.panel, Some(Panel::Entity));
        assert_eq!(a.search, "previous query");
        assert!(!a.command_palette && !a.dirty && !a.history.can_undo());
        assert_eq!(a.project.as_ref().unwrap().json, before);
    }

    #[test]
    fn locked_entity_menu_is_inspectable_but_never_creates_an_editable_selection() {
        let (mut a, ctx) = level_canvas(named_actor());
        let before = a.project.as_ref().unwrap().json.clone();
        a.run_layer_action(&ctx, K, 0, visibility::LayerAction::Lock);
        let out = alt_right(&mut a, &ctx, egui::pos2(344., 244.));
        for label in ["Npc", "VIEW PROPERTIES", "FIND SIMILAR", "COPY IDENTIFIER"] {
            label_center(&out, label);
        }
        let none = egui::Modifiers::NONE;
        let key = egui::Event::Key {
            key: Key::Delete,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: none,
        };
        frame(&mut a, &ctx, vec![key, egui::Event::Cut], none);
        assert!(a.world_context.menu_open());
        click(&mut a, &ctx, label_center(&out, "VIEW PROPERTIES"));
        assert_eq!(a.panel, Some(Panel::Entity));
        assert_eq!(a.entity_index, Some(0));
        assert!(a.selection_group.is_none());
        a.delete_selection();
        assert!(!a.dirty && !a.history.can_undo() && a.clipboard.is_none());
        assert_eq!(a.project.as_ref().unwrap().json, before);
    }

    #[test]
    fn canvas_menu_layer_lock_stops_paint_and_erase_without_editing_the_map() {
        let mut p = Project::new();
        p.add_layer("Terrain", "IntGrid", 16).unwrap();
        let next = p.add_level(None, "Cave", 256, 256).unwrap();
        p.paint_int_grid(K, 0, 4, 4, 1).unwrap();
        let (mut a, ctx) = level_canvas(p);
        a.edit_tool = EditTool::Brush;
        locale::set(&ctx, locale::Language::SimplifiedChinese);
        let before = a.project.as_ref().unwrap().json.clone();
        let pos = egui::pos2(344., 244.);
        let out = alt_right(&mut a, &ctx, pos);
        let menu = submenu(&mut a, &ctx, &out, "图层 Terrain");
        click(&mut a, &ctx, label_center(&menu, "锁定图层"));
        assert!(a.layer_visible(K, 0) && a.layer_locked(K, 0));
        assert!(!a.layer_locked(next, 0));
        right_click(&mut a, &ctx, pos);
        click(&mut a, &ctx, egui::pos2(360., 244.));
        assert!(!a.stroke && !a.dirty && !a.history.can_undo());
        assert_eq!(a.project.as_ref().unwrap().json, before);
        let out = alt_right(&mut a, &ctx, pos);
        let menu = submenu(&mut a, &ctx, &out, "图层 Terrain");
        click(&mut a, &ctx, label_center(&menu, "解锁图层"));
        assert!(!a.layer_locked(K, 0));
        right_click(&mut a, &ctx, pos);
        assert_eq!(
            a.project.as_ref().unwrap().layer(K, 0).unwrap()["intGridCsv"][68],
            0
        );
        a.run_layer_action(&ctx, K, 0, visibility::LayerAction::Lock);
        a.set_project(Project::new());
        assert!(a.locked_layers.is_empty());
    }

    #[test]
    fn canvas_menu_layer_lock_protects_bulk_selections_and_mixed_paste() {
        let mut p = Project::new();
        p.add_layer("Ground", "IntGrid", 16).unwrap();
        p.add_layer("Front", "IntGrid", 16).unwrap();
        for i in [0, 1] {
            p.paint_int_grid(K, i, 4, 4, 1).unwrap();
        }
        let (mut a, ctx) = level_canvas(p);
        a.single_layer = false;
        a.select_all();
        assert_eq!(a.selection_group.as_ref().unwrap()["elementCount"], 2);
        a.copy_selection(&ctx, false);
        let before = a.project.as_ref().unwrap().json.clone();
        a.run_layer_action(&ctx, K, 1, visibility::LayerAction::Lock);
        assert!(a.selection_group.is_none());
        a.start_paste();
        assert!(a.stamp.is_none());
        a.paste_at([7, 7]);
        assert_eq!(a.project.as_ref().unwrap().json, before);
        assert!(!a.dirty && !a.history.can_undo());
        a.capture_selection([4, 4, 1, 1]);
        assert_eq!(a.selection_group.as_ref().unwrap()["elementCount"], 1);
        a.select_all();
        assert_eq!(a.selection_group.as_ref().unwrap()["elementCount"], 1);
        a.delete_selection();
        let p = a.project.as_ref().unwrap();
        assert_eq!(p.layer(K, 0).unwrap()["intGridCsv"][68], 0);
        assert_eq!(p.layer(K, 1).unwrap()["intGridCsv"][68], 1);
    }

    #[test]
    fn canvas_menu_cross_layer_paste_names_the_destination_and_skips_empty_layers() {
        let mut p = Project::new();
        p.add_layer("Ground", "IntGrid", 16).unwrap();
        p.add_layer("Front", "IntGrid", 16).unwrap();
        p.paint_int_grid(K, 0, 1, 1, 1).unwrap();
        p.paint_int_grid(K, 1, 4, 4, 1).unwrap();
        let (mut a, ctx) = level_canvas(p);
        a.single_layer = false;
        a.settings.value["emptySpaceSelection"] = true.into();
        a.capture_selection([1, 1, 2, 2]);
        a.copy_selection(&ctx, false);
        a.switch_layer(1);
        let out = alt_right(&mut a, &ctx, egui::pos2(344., 244.));
        let menu = submenu(&mut a, &ctx, &out, "PASTE HERE");
        assert!(!a.dirty);
        click(&mut a, &ctx, label_center(&menu, "Front"));
        let p = a.project.as_ref().unwrap();
        assert_eq!(p.layer(K, 0).unwrap()["intGridCsv"][68], 1);
        assert_eq!(p.layer(K, 1).unwrap()["intGridCsv"][68], 1);
    }

    #[test]
    fn canvas_menu_empty_space_paste_keeps_locked_destination_intact() {
        let mut p = Project::new();
        p.add_layer("Ground", "IntGrid", 16).unwrap();
        p.add_layer("Front", "IntGrid", 16).unwrap();
        p.paint_int_grid(K, 0, 1, 1, 1).unwrap();
        p.paint_int_grid(K, 1, 4, 4, 1).unwrap();
        let (mut a, ctx) = level_canvas(p);
        a.single_layer = false;
        a.settings.value["emptySpaceSelection"] = true.into();
        a.capture_selection([1, 1, 2, 2]);
        a.copy_selection(&ctx, false);
        let group = a.clipboard.as_ref().unwrap();
        assert_eq!(group["emptySpace"], true);
        assert_eq!(group["layers"].as_array().unwrap().len(), 2);
        let locked = a.project.as_ref().unwrap().layer(K, 1).unwrap().clone();
        a.run_layer_action(&ctx, K, 1, visibility::LayerAction::Lock);
        a.start_paste();
        assert!(a.stamp.is_some());
        a.paste_at([4, 4]);
        let p = a.project.as_ref().unwrap();
        assert_eq!(p.layer(K, 0).unwrap()["intGridCsv"][68], 1);
        assert_eq!(p.layer(K, 1).unwrap(), &locked);
    }

    #[test]
    fn canvas_menu_find_all_navigates_to_locked_instances_without_selecting_them() {
        let mut p = Project::new();
        p.add_layer("Actors", "Entities", 16).unwrap();
        let uid = p.add_entity_def("Mob", 16, 16).unwrap();
        p.update_entity_definition(uid, &json!({"pivotX":0.,"pivotY":0.}))
            .unwrap();
        let cave = p.add_level(None, "Cave", 256, 256).unwrap();
        for (key, x) in [(K, 64), (cave, 160)] {
            p.add_entity(key, 0, uid, x, 64).unwrap();
        }
        let (mut a, ctx) = level_canvas(p);
        a.run_layer_action(&ctx, cave, 0, visibility::LayerAction::Lock);
        let out = alt_right(&mut a, &ctx, egui::pos2(344., 244.));
        let menu = submenu(&mut a, &ctx, &out, "FIND SIMILAR");
        click(&mut a, &ctx, label_center(&menu, "All Mob instances"));
        let none = egui::Modifiers::NONE;
        let out = frame(&mut a, &ctx, vec![], none);
        label_center(&out, "Find similar · Mob  (2)");
        click(&mut a, &ctx, label_center(&out, "Cave"));
        assert_eq!(a.selected, Some(cave));
        assert_eq!(a.viewport.center, [160., 64.]);
        assert!(a.entity_index.is_none() && a.selection_group.is_none());
        assert_ne!(a.panel, Some(Panel::Entity));
        a.delete_selection();
        assert!(!a.dirty && !a.history.can_undo());
    }

    #[test]
    fn canvas_menu_cross_level_links_follow_both_ways_without_editing() {
        let mut p = Project::new();
        p.add_layer("Actors", "Entities", 16).unwrap();
        let uid = p.add_entity_def("Door", 16, 16).unwrap();
        p.update_entity_definition(uid, &json!({"pivotX":0.,"pivotY":0.}))
            .unwrap();
        let field = p
            .add_field_definition(Some(uid), "destination", "EntityRef", false)
            .unwrap();
        let other = p.add_level(None, "Laboratory", 256, 256).unwrap();
        p.add_entity(K, 0, uid, 64, 64).unwrap();
        p.add_entity(other, 0, uid, 112, 128).unwrap();
        let id = |key| {
            p.layer(key, 0).unwrap()["entityInstances"][0]["iid"]
                .as_str()
                .unwrap()
                .to_owned()
        };
        let source = id(K);
        let target = id(other);
        p.set_field_value(K, Some(&source), field, json!({"entityIid":target}))
            .unwrap();
        let (mut a, ctx) = level_canvas(p);
        locale::set(&ctx, locale::Language::SimplifiedChinese);
        let before = a.project.as_ref().unwrap().json.clone();
        for (pos, label, destination) in [
            (egui::pos2(344., 244.), "引用目标 · destination", other),
            (egui::pos2(408., 308.), "引用来源 · destination", K),
        ] {
            let out = alt_right(&mut a, &ctx, pos);
            let links = submenu(&mut a, &ctx, &out, "实体引用");
            click(&mut a, &ctx, label_center(&links, label));
            assert_eq!(a.selected, Some(destination));
            assert_eq!(a.entity_index, Some(0));
            assert_eq!(a.panel, Some(Panel::Entity));
            assert!(!a.dirty && !a.history.can_undo());
        }
        assert_eq!(a.project.as_ref().unwrap().json, before);
    }

    #[test]
    fn canvas_menu_array_links_preserve_slots_and_ignore_string_ids() {
        let mut p = Project::new();
        p.add_layer("Actors", "Entities", 16).unwrap();
        let uid = p.add_entity_def("Switch", 16, 16).unwrap();
        p.update_entity_definition(uid, &json!({"pivotX":0.,"pivotY":0.}))
            .unwrap();
        p.add_entity(K, 0, uid, 64, 64).unwrap();
        p.add_entity(K, 0, uid, 144, 64).unwrap();
        let entities = &mut p.layer_mut(K, 0).unwrap()["entityInstances"];
        let id = entities[1]["iid"].clone();
        entities[0]["fieldInstances"] = json!([
            {"__type":"String","__identifier":"gid","__value":id},
            {"__type":"Array<EntityRef>","__identifier":"targets","__value":[null,{"entityIid":"missing"},id]}
        ]);
        let (mut a, ctx) = level_canvas(p);
        let out = alt_right(&mut a, &ctx, egui::pos2(344., 244.));
        let links = submenu(&mut a, &ctx, &out, "ENTITY REFERENCES");
        let missing = label_center(&links, "Missing target · missing");
        click(&mut a, &ctx, missing);
        assert!(a.world_context.menu_open());
        let active = label_center(&links, "References · targets[2]");
        let hover = frame(
            &mut a,
            &ctx,
            vec![egui::Event::PointerMoved(active)],
            egui::Modifiers::NONE,
        );
        assert!(hover.shapes.iter().any(|s| matches!(&s.shape,egui::Shape::Rect(r) if r.stroke.color==theme::ACCENT && r.rect.min==egui::pos2(416.,236.))));
        click(&mut a, &ctx, active);
        assert_eq!(a.entity_index, Some(1));
        assert!(!a.dirty);
    }

    #[test]
    fn canvas_menu_level_reference_navigates_to_its_properties() {
        let mut p = Project::new();
        p.add_layer("Actors", "Entities", 16).unwrap();
        let uid = p.add_entity_def("Target", 16, 16).unwrap();
        let field = p
            .add_field_definition(None, "LevelTarget", "EntityRef", false)
            .unwrap();
        p.add_entity(K, 0, uid, 64, 64).unwrap();
        let id = p.layer(K, 0).unwrap()["entityInstances"][0]["iid"].clone();
        let other = p.add_level(None, "Source", 256, 256).unwrap();
        p.set_field_value(other, None, field, json!({"entityIid":id}))
            .unwrap();
        let (mut a, ctx) = level_canvas(p);
        let out = alt_right(&mut a, &ctx, egui::pos2(336., 236.));
        let links = submenu(&mut a, &ctx, &out, "ENTITY REFERENCES");
        click(
            &mut a,
            &ctx,
            label_center(&links, "Referenced by · LevelTarget"),
        );
        assert_eq!(a.selected, Some(other));
        assert_eq!(a.panel, Some(Panel::Level));
        assert!(!a.dirty);
    }

    #[test]
    fn canvas_menu_rejects_incompatible_sizes_and_disjoint_rectangles() {
        let (mut p, uid) = zone_project();
        p.update_entity_definition(uid, &json!({"minWidth":64}))
            .unwrap();
        let (mut a, ctx) = level_canvas(p);
        a.capture_selection_rectangle([4, 4, 3, 4], true);
        let out = alt_right(&mut a, &ctx, egui::pos2(344., 244.));
        let areas = submenu(&mut a, &ctx, &out, "CREATE AREA FROM SELECTION");
        click(
            &mut a,
            &ctx,
            label_center(&areas, "Selection does not fit this area"),
        );
        assert!(!a.dirty && !a.history.can_undo());
        a.cancel_world_context();
        a.selection_group.as_mut().unwrap()["originalRects"] = json!([
            {"leftPx":64,"topPx":64,"rightPx":127,"bottomPx":127},
            {"leftPx":144,"topPx":144,"rightPx":207,"bottomPx":207}
        ]);
        let menu = a.canvas_menu(&ctx, K, [72., 72.]);
        a.run_canvas_action(&ctx, &menu, canvas_context::Command::CreateArea(0, uid));
        assert!(!a.dirty && !a.history.can_undo());
    }

    #[test]
    fn setting_default_point_from_both_menus_is_undoable_and_does_not_paint() {
        if MAC_APP_STORE {
            return;
        }
        for world in [false, true] {
            let mut app = editor();
            let project = app.project.as_mut().unwrap();
            project.add_layer("Ground", "IntGrid", 16).unwrap();
            let level = project.level_mut(K).unwrap();
            level["worldX"] = json!(-400);
            level["worldY"] = json!(320);
            let before = level.clone();
            app.world = world;
            app.viewport.zoom = 2.;
            app.viewport.center = if world { [-272., 448.] } else { [128., 128.] };
            let ctx = egui::Context::default();
            theme::configure(&ctx);
            let pos = egui::pos2(440., 340.);
            let output = if world {
                right_click(&mut app, &ctx, pos)
            } else {
                alt_right(&mut app, &ctx, pos)
            };
            click(
                &mut app,
                &ctx,
                label_center(&output, "SET DEFAULT PLAYTEST POSITION"),
            );
            let level = app.project.as_ref().unwrap().level(K).unwrap();
            assert_eq!(Project::playtest_position(level), Some([148, 148]));
            assert_eq!(level["layerInstances"], before["layerInstances"]);
            assert!(app.dirty && app.history.can_undo());
            app.undo_action(false);
            assert_eq!(app.project.as_ref().unwrap().level(K).unwrap(), &before);
            app.undo_action(true);
            assert_eq!(
                Project::playtest_position(app.project.as_ref().unwrap().level(K).unwrap()),
                Some([148, 148])
            );
        }
    }

    #[test]
    fn play_from_here_uses_level_pixels_in_both_views_without_painting() {
        if MAC_APP_STORE {
            return;
        }
        for world in [false, true] {
            let mut app = editor();
            let dir = tempfile::tempdir().unwrap();
            let project = app.project.as_mut().unwrap();
            project.add_layer("Terrain", "IntGrid", 16).unwrap();
            let level = project.level_mut(K).unwrap();
            level["worldX"] = json!(-400);
            level["worldY"] = json!(320);
            project.save(dir.path().join("Local.ldtk")).unwrap();
            let before = project.json.clone();
            app.world = world;
            app.viewport.zoom = 2.;
            app.viewport.center = if world { [-272., 448.] } else { [128., 128.] };
            let ctx = egui::Context::default();
            theme::configure(&ctx);
            let pos = egui::pos2(440., 340.);
            let mods = if world {
                egui::Modifiers::NONE
            } else {
                egui::Modifiers::ALT
            };
            frame(&mut app, &ctx, vec![egui::Event::PointerMoved(pos)], mods);
            for pressed in [true, false] {
                frame(
                    &mut app,
                    &ctx,
                    vec![button(pos, egui::PointerButton::Secondary, pressed, mods)],
                    mods,
                );
                assert!(!app.stroke);
            }
            let output = frame(&mut app, &ctx, vec![], egui::Modifiers::NONE);
            let entry = label_center(&output, "PLAY FROM HERE");
            click(&mut app, &ctx, entry);
            assert_eq!(app.playtest.pending_point(), Some([148, 148]));
            assert_eq!(app.project.as_ref().unwrap().json, before);
            assert!(!app.dirty);
        }
    }

    #[test]
    fn world_context_menu_uses_source_rows_and_escape_keeps_the_world_view() {
        let mut app = editor();
        app.project.as_mut().unwrap().add_world("Away").unwrap();
        app.navigate_world(Some(0));
        app.viewport.center = [128., 128.];
        let ctx = egui::Context::default();
        theme::configure(&ctx);
        let anchor = egui::pos2(740., 550.);
        let output = right_click(&mut app, &ctx, anchor);
        let create = label_center(&output, "NEW LEVEL");
        let title = label_center(&output, "Go to world:");
        let destination = label_center(&output, "Away");
        assert!(create.y < title.y && title.y < destination.y && destination.y < anchor.y - 10.);
        label_center(&output, "0 level(s)");
        frame(
            &mut app,
            &ctx,
            vec![egui::Event::Key {
                key: Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            egui::Modifiers::NONE,
        );
        assert!(app.world_context.menu.is_none());
        assert!(app.world);
        assert_eq!(app.panel, Some(Panel::World));
    }

    #[test]
    fn save_shortcut_writes_the_project_while_the_world_context_menu_is_open() {
        for world in [false, true] {
            let directory = tempfile::tempdir().unwrap();
            let path = directory.path().join("World.ldtk");
            let mut project = Project::new();
            project.json["backupOnSave"] = json!(false);
            project.save(&path).unwrap();
            let mut app = EditorApp::empty();
            app.set_project(project);
            app.world = world;
            app.fit = false;
            app.viewport.center = [128.; 2];
            app.project.as_mut().unwrap().json["bgColor"] = json!("#334455");
            app.dirty = true;
            let ctx = egui::Context::default();
            theme::configure(&ctx);
            right_click(&mut app, &ctx, egui::pos2(740., 550.));
            assert!(app.world_context.menu_open());

            let modifiers = egui::Modifiers::COMMAND;
            frame(
                &mut app,
                &ctx,
                vec![egui::Event::Key {
                    key: Key::S,
                    physical_key: Some(Key::S),
                    pressed: true,
                    repeat: false,
                    modifiers,
                }],
                modifiers,
            );
            assert!(
                app.world_context.menu_open(),
                "saving keeps the menu visible"
            );
            app.saving
                .take()
                .expect("save with the context menu open")
                .recv_timeout(std::time::Duration::from_secs(5))
                .unwrap()
                .unwrap();
            assert_eq!(Project::load(&path).unwrap().json["bgColor"], "#334455");
            assert_eq!(app.world, world);
        }
    }

    #[test]
    fn canvas_display_shortcuts_work_without_dismissing_the_context_menu() {
        let mut app = editor();
        app.world = false;
        app.viewport.center = [128.; 2];
        let ctx = egui::Context::default();
        theme::configure(&ctx);
        right_click(&mut app, &ctx, egui::pos2(740., 550.));
        assert!(app.world_context.menu_open());

        let state = |app: &EditorApp| {
            [
                app.grid,
                app.render_auto,
                app.settings.bool("emptySpaceSelection"),
                app.tile_stacking,
                app.single_layer,
                app.details,
            ]
        };
        let before = state(&app);
        let details = if cfg!(target_os = "macos") {
            egui::Modifiers::SHIFT
        } else {
            egui::Modifiers::CTRL | egui::Modifiers::COMMAND
        };
        for (index, (key, modifiers)) in [
            (Key::G, egui::Modifiers::NONE),
            (Key::R, egui::Modifiers::SHIFT),
            (Key::E, egui::Modifiers::SHIFT),
            (Key::T, egui::Modifiers::SHIFT),
            (Key::A, egui::Modifiers::SHIFT),
            (Key::H, details),
        ]
        .into_iter()
        .enumerate()
        {
            frame(
                &mut app,
                &ctx,
                vec![egui::Event::Key {
                    key,
                    physical_key: Some(key),
                    pressed: true,
                    repeat: false,
                    modifiers,
                }],
                modifiers,
            );
            assert_ne!(state(&app)[index], before[index], "{key:?}");
            assert!(app.world_context.menu_open());
        }
        assert!(!app.dirty);
    }

    #[test]
    fn editor_panel_shortcuts_replace_the_world_context_menu() {
        for (key, modifiers, panel) in [
            (Key::H, egui::Modifiers::NONE, Panel::Help),
            (Key::P, egui::Modifiers::NONE, Panel::Project),
            (Key::C, egui::Modifiers::NONE, Panel::Level),
            (Key::L, egui::Modifiers::NONE, Panel::Layers),
            (Key::E, egui::Modifiers::NONE, Panel::Entities),
            (Key::U, egui::Modifiers::NONE, Panel::Enums),
            (Key::T, egui::Modifiers::NONE, Panel::Tilesets),
            (Key::W, egui::Modifiers::SHIFT, Panel::World),
        ] {
            let mut app = editor();
            app.world = false;
            app.viewport.center = [128.; 2];
            let project = app.project.as_ref().unwrap().json.clone();
            let ctx = egui::Context::default();
            theme::configure(&ctx);
            right_click(&mut app, &ctx, egui::pos2(740., 550.));
            assert!(app.world_context.menu_open());
            frame(
                &mut app,
                &ctx,
                vec![egui::Event::Key {
                    key,
                    physical_key: Some(key),
                    pressed: true,
                    repeat: false,
                    modifiers,
                }],
                modifiers,
            );
            assert_eq!(app.panel, Some(panel), "{key:?}");
            assert!(!app.world_context.menu_open());
            assert_eq!(app.world, panel == Panel::World);
            assert_eq!(app.project.as_ref().unwrap().json, project);
        }
    }

    #[test]
    fn exit_shortcuts_dismiss_the_context_menu_before_leaving_or_prompting() {
        for key in [Key::W, Key::Q] {
            for (world, dirty) in [(false, false), (false, true), (true, false), (true, true)] {
                let mut app = editor();
                app.world = false;
                if world {
                    app.show_panel(Some(Panel::World));
                }
                app.fit = false;
                app.viewport.center = [128.; 2];
                app.dirty = dirty;
                let project = app.project.as_ref().unwrap().json.clone();
                let ctx = egui::Context::default();
                theme::configure(&ctx);
                right_click(&mut app, &ctx, egui::pos2(740., 550.));
                assert!(app.world_context.menu_open());

                let modifiers = egui::Modifiers::COMMAND;
                let output = frame(
                    &mut app,
                    &ctx,
                    vec![egui::Event::Key {
                        key,
                        physical_key: Some(key),
                        pressed: true,
                        repeat: false,
                        modifiers,
                    }],
                    modifiers,
                );
                assert!(!app.world_context.menu_open());
                assert!(!app.world && app.panel.is_none());
                let quit = key == Key::Q;
                let window_closed = output.viewport_output[&egui::ViewportId::ROOT]
                    .commands
                    .iter()
                    .any(|cmd| matches!(cmd, egui::ViewportCommand::Close));
                assert_eq!(window_closed, quit && !dirty);
                assert_eq!(app.allow_close, quit && !dirty);
                if dirty {
                    if quit {
                        assert!(matches!(app.pending, Some(Action::Quit)));
                    } else {
                        assert!(matches!(app.pending, Some(Action::Close)));
                    }
                    assert_eq!(app.project.as_ref().unwrap().json, project);
                    assert!(app.dirty);
                } else {
                    assert_eq!(app.project.is_none(), !quit);
                    assert!(app.pending.is_none());
                }
            }
        }
    }

    #[test]
    fn search_opens_above_the_context_menu_and_escape_closes_one_at_a_time() {
        let mut app = editor();
        app.world = false;
        app.viewport.center = [128.; 2];
        app.project
            .as_mut()
            .unwrap()
            .add_entity_def("Actor", 16, 16)
            .unwrap();
        let ctx = egui::Context::default();
        theme::configure(&ctx);
        let anchor = egui::pos2(740., 550.);
        right_click(&mut app, &ctx, anchor);
        assert!(app.world_context.menu_open());
        let keys = |key, modifiers| {
            [true, false]
                .into_iter()
                .map(|pressed| egui::Event::Key {
                    key,
                    physical_key: Some(key),
                    pressed,
                    repeat: false,
                    modifiers,
                })
                .collect()
        };
        let command = egui::Modifiers::COMMAND;
        frame(&mut app, &ctx, keys(Key::P, command), command);
        assert!(app.command_palette);
        let output = frame(
            &mut app,
            &ctx,
            vec![egui::Event::Text("Actor".to_owned())],
            egui::Modifiers::NONE,
        );
        assert_eq!(app.search, "Actor");
        label_center(&output, "Actor");
        let menu_row = label_center(&output, "NEW LEVEL");
        assert_eq!(
            ctx.layer_id_at(menu_row).unwrap().id,
            egui::Id::new("command-palette")
        );

        for menu_remains in [true, false] {
            frame(
                &mut app,
                &ctx,
                keys(Key::Escape, egui::Modifiers::NONE),
                egui::Modifiers::NONE,
            );
            assert!(!app.command_palette);
            assert_eq!(app.world_context.menu_open(), menu_remains);
        }
    }
    #[test]
    fn empty_space_new_level_opens_picker_and_cancel_preserves_project() {
        let mut a = editor();
        a.world = false;
        a.viewport.center = [128., 128.];
        a.project
            .as_mut()
            .unwrap()
            .move_level(K, 512, 256, 0)
            .unwrap();
        let ctx = egui::Context::default();
        theme::configure(&ctx);
        let point = egui::pos2(760., 560.);
        let output = right_click(&mut a, &ctx, point);
        click(&mut a, &ctx, label_center(&output, "NEW LEVEL"));
        assert!(a.world_context.picking);
        assert!(a.world);
        let output = frame(&mut a, &ctx, vec![], egui::Modifiers::NONE);
        // Area does one sizing pass before its interactive position stabilizes.
        let _ = output;
        let output = frame(&mut a, &ctx, vec![], egui::Modifiers::NONE);
        click(&mut a, &ctx, label_center(&output, "CANCEL"));
        assert!(!a.world_context.picking);
        assert!(a.world);
        assert_eq!(a.project.as_ref().unwrap().level_keys().len(), 1);
    }
    #[test]
    fn moving_from_linear_to_free_preserves_effective_world_position() {
        let mut a = editor();
        let p = a.project.as_mut().unwrap();
        p.add_level(None, "Second", 128, 128).unwrap();
        p.set_world_layout(None, "LinearHorizontal", 256, 256)
            .unwrap();
        p.add_world("Other").unwrap();
        a.active_world = Some(0);
        a.selected = Some(LevelKey {
            world: Some(0),
            level: 1,
        });
        a.move_context_level(a.selected.unwrap(), 1);
        let level = a
            .project
            .as_ref()
            .unwrap()
            .level(a.selected.unwrap())
            .unwrap();
        assert_eq!(level["worldX"], 304);
        assert_eq!(level["worldY"], 0);
    }
}
