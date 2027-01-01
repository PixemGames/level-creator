use super::*;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum LayerAction {
    Visibility,
    Solo,
    Lock,
}

pub(super) struct LayerVisibilityPress {
    key: LevelKey,
    origin: usize,
    paint: Option<bool>,
}

impl EditorApp {
    fn clear_canvas_option_selection(&mut self) {
        self.finish_gesture();
        self.finish_stroke();
        self.selection = None;
        self.selection_group = None;
        self.entity_index = None;
    }

    fn save_canvas_option(&mut self, key: &str, value: bool) {
        self.settings.value[key] = value.into();
        let _ = self.settings.save();
    }

    fn notify_canvas_switch(&mut self, label: &str, value: bool) {
        let state = if value { "ON" } else { "off" };
        let message = self.repaint.as_ref().map_or_else(
            || label.replace("{state}", state),
            |ctx| locale::format_ctx(ctx, label, &[("state", locale::tr_ctx(ctx, state))]),
        );
        self.notify_quick(message);
    }

    pub(super) fn set_grid(&mut self, value: bool) {
        self.grid = value;
        self.save_canvas_option("grid", value);
        self.notify_canvas_switch("Grid: {state}", value);
    }

    pub(super) fn set_single_layer_mode(&mut self, value: bool) {
        self.clear_canvas_option_selection();
        self.single_layer = value;
        self.save_canvas_option("singleLayerMode", value);
        let label = if value {
            "Single layer mode: ON"
        } else {
            "Single layer mode: off"
        };
        let message = self
            .repaint
            .as_ref()
            .map_or(label, |ctx| locale::tr_ctx(ctx, label));
        self.notify_quick(message.into());
    }
    pub(super) fn set_details(&mut self, value: bool) {
        self.clear_canvas_option_selection();
        self.details = value;
        self.save_canvas_option("showDetails", value);
        let label = if value {
            "Showing everything"
        } else {
            "Showing tiles only"
        };
        let message = self
            .repaint
            .as_ref()
            .map_or(label, |ctx| locale::tr_ctx(ctx, label));
        self.notify_quick(message.into());
    }
    pub(super) fn set_empty_selection(&mut self, value: bool) {
        self.clear_canvas_option_selection();
        self.save_canvas_option("emptySpaceSelection", value);
        self.notify_canvas_switch("Select empty spaces: {state}", value);
    }

    pub(super) fn set_tile_stacking(&mut self, value: bool) {
        self.clear_canvas_option_selection();
        self.tile_stacking = value;
        self.save_canvas_option("tileStacking", value);
        self.notify_canvas_switch("Tile stacking: {state}", value);
    }

    pub(super) fn set_tile_enum_overlays(&mut self, value: bool) {
        self.clear_canvas_option_selection();
        self.tile_tags = value;
        self.save_canvas_option("tileEnumOverlays", value);
        self.notify_canvas_switch("Tile enum overlay: {state}", value);
    }

    pub(super) fn set_tile_animation_preview(&mut self, ctx: &egui::Context, enabled: bool) {
        if self.settings.bool("previewTileAnimations") != enabled {
            self.animation_started_at = enabled.then(|| ctx.input(|i| i.time));
            if !enabled {
                self.animation_cache = None;
            }
            self.save_canvas_option("previewTileAnimations", enabled);
            ctx.request_repaint();
        }
    }

    pub(super) fn set_auto_layer_rendering(&mut self, value: bool, notify: bool) {
        self.render_auto = value;
        if notify {
            self.notify_canvas_switch("Auto-layers rendering: {state}", value);
        }
    }
    pub(super) fn layer_is_shown(&self, layer: &Value) -> bool {
        layer["visible"] != false
            && !self
                .hidden
                .contains(&layer["layerDefUid"].as_i64().unwrap_or(-1))
    }

    pub(super) fn layer_visible(&self, key: LevelKey, index: usize) -> bool {
        self.project
            .as_ref()
            .and_then(|p| p.layer_summary(key, index))
            .is_some_and(|layer| self.layer_is_shown(layer))
    }

    pub(super) fn canvas_layer_visible(&self, key: LevelKey, index: usize) -> bool {
        let Some(project) = self.project.as_ref() else {
            return false;
        };
        let Some(layer) = project.layer_summary(key, index) else {
            return false;
        };
        self.layer_is_shown(layer)
            && (self.details || {
                let uid = layer["layerDefUid"].as_i64().unwrap_or(-1);
                let def = project.layer_def(uid).unwrap_or(&Value::Null);
                canvas::layer_visible_in_tiles_only(text(layer, "__type", ""), def)
            })
    }
    pub(super) fn layer_locked(&self, key: LevelKey, index: usize) -> bool {
        !self.locked_layers.is_empty()
            && self
                .project
                .as_ref()
                .and_then(|p| p.layer_summary(key, index))
                .and_then(|l| l["iid"].as_str())
                .is_some_and(|iid| self.locked_layers.contains(iid))
    }

    pub(super) fn layer_editable(&self, key: LevelKey, index: usize) -> bool {
        self.canvas_layer_visible(key, index) && !self.layer_locked(key, index)
    }

    pub(super) fn report_locked_layer(&mut self) {
        let label = "Layer locked";
        let message = self
            .repaint
            .as_ref()
            .map_or(label, |ctx| locale::tr_ctx(ctx, label));
        self.notify_quick(message.into());
    }

    fn other_layers(&self, key: LevelKey, index: usize) -> impl Iterator<Item = usize> + use<> {
        let count = self
            .project
            .as_ref()
            .and_then(|p| p.level_summary(key))
            .and_then(|l| l["layerInstances"].as_array())
            .map_or(0, Vec::len);
        (0..count).filter(move |i| *i != index)
    }

    fn only_visible_layer(&self, key: LevelKey, index: usize) -> bool {
        self.layer_visible(key, index)
            && self
                .other_layers(key, index)
                .all(|i| !self.layer_visible(key, i))
    }

    pub(super) fn layer_visibility_editable(&self) -> bool {
        // Visibility is stored on the layer instance, unlike the editor-only lock.
        self.project.as_ref().is_some_and(|p| !p.is_backup())
    }

    pub(super) fn layer_action_rows<A>(
        &self,
        ctx: &egui::Context,
        key: LevelKey,
        index: usize,
        wrap: impl Fn(LayerAction) -> A,
    ) -> Vec<context_menu::Row<A>> {
        use context_menu::Row;
        let locked = self.layer_locked(key, index);
        let solo = if self.only_visible_layer(key, index) {
            "Show all layers"
        } else {
            "Show only this layer"
        };
        let mut visibility =
            Row::translated(ctx, "Toggle visibility", wrap(LayerAction::Visibility))
                .icon(egui::include_image!("../../assets/icons/visible.png"));
        let mut solo = Row::translated(ctx, solo, wrap(LayerAction::Solo))
            .icon(egui::include_image!("../../assets/icons/singleLayer.svg"));
        visibility.enabled = self.layer_visibility_editable();
        solo.enabled = visibility.enabled;
        vec![
            visibility,
            solo,
            Row::translated(
                ctx,
                if locked { "Unlock layer" } else { "Lock layer" },
                wrap(LayerAction::Lock),
            )
            .icon(if locked {
                egui::include_image!("../../assets/icons/unlock.svg")
            } else {
                egui::include_image!("../../assets/icons/lock.svg")
            }),
        ]
    }

    pub(super) fn run_layer_action(
        &mut self,
        ctx: &egui::Context,
        key: LevelKey,
        index: usize,
        action: LayerAction,
    ) {
        if action != LayerAction::Lock {
            self.toggle_layer_visibility(
                key,
                index,
                action == LayerAction::Solo || ctx.input(|i| i.modifiers.shift),
            );
            return;
        }
        // Instance IIDs survive layer reordering. A lock never changes the project or its history.
        let Some(iid) = self
            .project
            .as_ref()
            .and_then(|p| p.layer_summary(key, index))
            .and_then(|l| l["iid"].as_str())
            .map(str::to_owned)
        else {
            return;
        };
        if !self.locked_layers.remove(&iid) {
            self.finish_gesture();
            self.finish_stroke();
            self.cancel_field_pick();
            self.clear_canvas_target();
            self.locked_layers.insert(iid);
        }
        ctx.request_repaint();
    }

    pub(super) fn toggle_layer_visibility(&mut self, key: LevelKey, index: usize, solo: bool) {
        self.finish_gesture();
        self.finish_stroke();
        self.selection = None;
        self.selection_group = None;
        let visible = self.layer_visible(key, index);
        if !solo {
            self.set_layer_visibility(key, index, !visible);
            return;
        }
        let show_all = self.only_visible_layer(key, index);
        let changes = self
            .other_layers(key, index)
            .map(|i| (i, show_all))
            .chain([(index, true)]);
        self.apply_visibility(key, changes);
    }

    fn set_layer_visibility(&mut self, key: LevelKey, index: usize, visible: bool) {
        self.apply_visibility(key, [(index, visible)]);
    }

    fn apply_visibility(
        &mut self,
        key: LevelKey,
        changes: impl IntoIterator<Item = (usize, bool)>,
    ) {
        if !self.layer_visibility_editable() {
            return;
        }
        let changes: Vec<_> = changes
            .into_iter()
            .filter(|&(i, visible)| self.layer_visible(key, i) != visible)
            .collect();
        if changes.is_empty() {
            return;
        }
        // An inspector can own a deletion target even with no marquee. This
        // also covers soloing another layer and dragging across several eyes.
        if self.selected == Some(key) && changes.contains(&(self.layer, false)) {
            self.cancel_field_pick();
            self.clear_canvas_target();
        }
        let Some(project) = &mut self.project else {
            return;
        };
        self.history
            .begin_layers_visibility(project, key, changes.iter().map(|&(i, _)| i));
        for (index, visible) in changes {
            if let Some(layer) = project.layer_mut(key, index) {
                layer["visible"] = visible.into();
                self.hidden
                    .remove(&layer["layerDefUid"].as_i64().unwrap_or(-1));
            }
        }
        self.history.commit(project);
        self.dirty = true;
        if let Some(ctx) = &self.repaint {
            ctx.request_repaint();
        }
    }

    pub(super) fn handle_layer_visibility(&mut self, ui: &egui::Ui, rows: &[(usize, Rect, Rect)]) {
        let Some(key) = self.selected.filter(|_| ui.is_enabled()) else {
            self.layer_visibility_press = None;
            return;
        };
        let (events, down, focused) = ui.input(|input| {
            let events = input
                .events
                .iter()
                .filter(|event| {
                    matches!(
                        event,
                        egui::Event::PointerMoved(_)
                            | egui::Event::PointerButton {
                                button: egui::PointerButton::Primary,
                                ..
                            }
                            | egui::Event::PointerButton {
                                button: egui::PointerButton::Secondary,
                                pressed: true,
                                ..
                            }
                            | egui::Event::PointerGone
                            | egui::Event::WindowFocused(false)
                    )
                })
                .cloned()
                .collect::<Vec<_>>();
            (events, input.pointer.primary_down(), input.focused)
        });
        if !focused {
            self.layer_visibility_press = None;
            return;
        }
        let hit_row = |pos, eye_only| {
            if ui.ctx().layer_id_at(pos) != Some(ui.layer_id()) {
                return None;
            }
            rows.iter()
                .find(|(_, row, eye)| {
                    let rect = if eye_only { eye } else { row };
                    rect.intersect(ui.clip_rect()).contains(pos)
                })
                .map(|(index, _, _)| *index)
        };
        // Several eyes can receive pointer moves before the next frame.
        for event in events {
            match event {
                egui::Event::PointerButton {
                    pos,
                    pressed: true,
                    button,
                    modifiers,
                    ..
                } => {
                    // The context click also starts on the eye. Never toggle it on press.
                    if button != egui::PointerButton::Primary
                        || cfg!(target_os = "macos") && modifiers.ctrl
                    {
                        self.layer_visibility_press = None;
                        continue;
                    }
                    self.layer_visibility_press = hit_row(pos, true).map(|index| {
                        let paint = (!modifiers.shift).then(|| !self.layer_visible(key, index));
                        self.toggle_layer_visibility(key, index, modifiers.shift);
                        LayerVisibilityPress {
                            key,
                            origin: index,
                            paint,
                        }
                    });
                }
                egui::Event::PointerMoved(pos) => {
                    if let Some(press) = &self.layer_visibility_press
                        && press.key == key
                        && let Some(visible) = press.paint
                        && let Some(index) = hit_row(pos, true)
                    {
                        self.set_layer_visibility(key, index, visible);
                    }
                }
                egui::Event::PointerButton {
                    pos,
                    pressed: false,
                    ..
                } => {
                    if let Some(press) = self.layer_visibility_press.take()
                        && press.key == key
                        && hit_row(pos, false) == Some(press.origin)
                    {
                        self.switch_layer(press.origin);
                        ui.ctx().request_repaint();
                    }
                }
                egui::Event::PointerGone | egui::Event::WindowFocused(false) => {
                    self.layer_visibility_press = None;
                }
                _ => {}
            }
        }
        if !down {
            self.layer_visibility_press = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn map_preview_keeps_its_clock_across_paint_and_rebuilds_definitions_after_edits() {
        let ctx = egui::Context::default();
        let mut app = EditorApp::empty();
        let mut project = Project::new();
        let key = project.level_keys()[0];
        project.add_layer("Paint", "IntGrid", 16).unwrap();
        app.set_project(project);
        assert!(!app.settings.bool("previewTileAnimations"));
        let render = |app: &mut EditorApp, time| {
            let _ = ctx.run(
                egui::RawInput {
                    time: Some(time),
                    ..Default::default()
                },
                |ctx| {
                    let painter = ctx.layer_painter(egui::LayerId::background());
                    app.draw_project_canvas(
                        ctx,
                        &painter,
                        Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800., 600.)),
                        key,
                    );
                },
            );
        };
        render(&mut app, 10.);
        assert!(app.animation_cache.is_none());
        app.set_tile_animation_preview(&ctx, true);
        assert!(!app.dirty);
        render(&mut app, 11.);
        assert_eq!(app.animation_started_at, Some(10.));
        assert!(app.animation_cache.is_some());
        app.edit_level("Paint", key, |p| p.paint_int_grid(key, 0, 1, 1, 1));
        assert!(app.animation_cache.is_some());
        app.edit("Definitions", |p| p.add_layer("Water", "Tiles", 16));
        assert!(app.animation_cache.is_none());
        render(&mut app, 12.);
        assert_eq!(app.animation_started_at, Some(10.));
        app.set_tile_animation_preview(&ctx, false);
        assert!(app.animation_started_at.is_none());
        assert!(app.animation_cache.is_none());
    }

    #[test]
    fn pick_and_paint_on_a_playing_tile_keep_its_base_id_and_flip() {
        let ctx = egui::Context::default();
        let mut app = EditorApp::empty();
        let mut p = Project::new();
        let key = p.level_keys()[0];
        let layer = p.add_layer("Water", "Tiles", 16).unwrap();
        let atlas = p
            .add_tileset(std::path::Path::new("water.png"), 16, 64, 16)
            .unwrap();
        p.assign_tileset(layer, atlas).unwrap();
        p.paint_tile(key, 0, 0, 0, 2, [32, 0], 1, false).unwrap();
        p.json["levelEditor"] = serde_json::json!({"version":1,"tileAnimations":[
            {"tilesetUid":atlas, "baseTileId":2, "startMode":"Sync", "frames":[{"tileId":3,"durationMs":100}]}
        ]});
        app.set_project(p);
        app.set_tile_animation_preview(&ctx, true);
        let path = canvas::asset_path(app.project.as_ref().unwrap(), "water.png");
        app.assets
            .store_file_image(&ctx, &path, image::RgbaImage::new(64, 16))
            .unwrap();
        let _ = ctx.run(Default::default(), |ctx| {
            let painter = ctx.layer_painter(egui::LayerId::background());
            app.draw_project_canvas(
                ctx,
                &painter,
                Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800., 600.)),
                key,
            );
        });
        assert!(app.select_element_at([8., 8.], false, None));
        assert_eq!(app.selected_tile_ids_for(atlas), [2]);
        assert_eq!(app.flips, 1);
        app.paint_cells(&[[1, 0]], false);
        let tiles = app.project.as_ref().unwrap().layer(key, 0).unwrap()["gridTiles"]
            .as_array()
            .unwrap();
        let painted = tiles
            .iter()
            .find(|t| t["px"] == serde_json::json!([16, 0]))
            .unwrap();
        assert_eq!(
            (&painted["t"], &painted["src"], &painted["f"]),
            (
                &serde_json::json!(2),
                &serde_json::json!([32, 0]),
                &serde_json::json!(1)
            )
        );
    }

    #[test]
    fn solo_and_show_all_each_restore_the_exact_visibility_mix_in_one_step() {
        let mut p = Project::new();
        for label in ["Actors", "Terrain", "Background", "Decoration"] {
            p.add_layer(label, "IntGrid", 16).unwrap();
        }
        let key = p.level_keys()[0];
        p.layer_mut(key, 2).unwrap()["visible"] = false.into();
        let mut app = EditorApp::empty();
        app.set_project(p);
        let visible =
            |app: &EditorApp| std::array::from_fn::<_, 4, _>(|i| app.layer_visible(key, i));
        let original = visible(&app);
        app.toggle_layer_visibility(key, 1, true);
        let solo = [false, true, false, false];
        assert_eq!(visible(&app), solo);
        app.toggle_layer_visibility(key, 1, true);
        assert_eq!(visible(&app), [true; 4]);
        for (redo, expected) in [
            (false, solo),
            (false, original),
            (true, solo),
            (true, [true; 4]),
        ] {
            app.undo_action(redo);
            assert_eq!(visible(&app), expected);
        }
    }

    #[test]
    fn backup_visibility_is_read_only_but_editor_locks_still_work() {
        let dir = tempfile::tempdir().unwrap();
        let mut project = Project::new();
        project.add_layer("Ground", "IntGrid", 16).unwrap();
        project.add_layer("Actors", "Entities", 16).unwrap();
        let key = project.level_keys()[0];
        project.path = Some(dir.path().join("backup_2026-11-16_12-00-00/Map.ldtk"));
        assert!(project.is_backup());
        let before = project.level(key).unwrap().clone();
        let mut app = EditorApp::empty();
        app.set_project(project);
        let ctx = egui::Context::default();
        app.toggle_layer_visibility(key, 0, false);
        app.run_layer_action(&ctx, key, 1, LayerAction::Solo);
        app.run_layer_action(&ctx, key, 1, LayerAction::Lock);
        assert_eq!(app.project.as_ref().unwrap().level(key), Some(&before));
        assert!(!app.dirty && !app.history.can_undo());
        assert!(app.layer_locked(key, 1));
        let rows = app.layer_action_rows(&ctx, key, 0, |action| action);
        assert!(!rows[0].enabled && !rows[1].enabled && rows[2].enabled);
        app.request(&ctx, Action::Close);
        assert!(app.pending.is_none() && app.project.is_none());
    }

    #[test]
    fn persisted_hidden_layers_can_be_shown_without_hiding_other_levels() {
        let mut p = Project::new();
        p.add_layer("Ground", "IntGrid", 16).unwrap();
        let first = p.level_keys()[0];
        let second = p.add_level(None, "Other", 256, 256).unwrap();
        p.layer_mut(first, 0).unwrap()["visible"] = false.into();
        let mut app = EditorApp::empty();
        app.set_project(p);
        assert!(!app.layer_visible(first, 0));
        app.toggle_layer_visibility(first, 0, false);
        assert!(app.layer_visible(first, 0));
        app.toggle_layer_visibility(first, 0, false);
        assert!(!app.layer_visible(first, 0));
        assert!(app.layer_visible(second, 0));
        assert!(app.dirty);
    }
}
