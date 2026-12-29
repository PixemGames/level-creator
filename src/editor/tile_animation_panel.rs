use super::chrome::ActionTooltip as _;
use super::panels::source_controls;
use super::*;
use ldtk_core::{AnimationFrame, Direction, StartMode, TileAnimation};

#[path = "tile_animation_panel/atlas.rs"]
mod atlas;
#[path = "tile_animation_panel/frames.rs"]
mod frames;
#[path = "tile_animation_panel/sidebar.rs"]
mod sidebar;
use atlas::Sheet;

#[derive(Default)]
pub(super) struct TileAnimationEditor {
    tileset: Option<i64>,
    base: Option<i64>,
    draft: bool,
    picking_base: bool,
    tiled: bool,
    selected_frame: usize,
    playing_since: Option<f64>,
    paused_ms: Option<f64>,
    atlas_press: Option<atlas::AtlasPress>,
}

impl TileAnimationEditor {
    fn active_base(&self) -> Option<i64> {
        self.base.filter(|_| !self.picking_base)
    }

    fn select(&mut self, base: Option<i64>, draft: bool) {
        self.base = base;
        self.draft = draft;
        self.picking_base = false;
        self.atlas_press = None;
        self.select_frame(0);
    }

    fn select_frame(&mut self, frame: usize) {
        self.selected_frame = frame;
        self.playing_since = None;
        self.paused_ms = None;
    }
}

enum Edit {
    Set(TileAnimation),
    Remove(i64, i64),
    Reorder(i64, i64, usize),
}

fn child(ui: &mut egui::Ui, key: impl std::hash::Hash, rect: Rect) -> egui::Ui {
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .id_salt(key)
            .max_rect(rect)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    child.set_clip_rect(rect.intersect(ui.clip_rect()));
    child.spacing_mut().item_spacing = egui::vec2(6., 6.);
    child
}

fn title(ui: &mut egui::Ui, key: &str) {
    ui.label(
        RichText::new(locale::tr(ui, key))
            .font(theme::TextRole::SectionTitle.font())
            .color(theme::ACCENT),
    );
}

fn backdrop(ui: &egui::Ui, rect: Rect) {
    ui.painter().rect(
        rect,
        0.,
        theme::DARK,
        Stroke::new(1_f32, theme::LIGHT),
        StrokeKind::Inside,
    );
}

fn picker(
    ui: &mut egui::Ui,
    id: &'static str,
    index: usize,
    options: &[(&str, Option<&str>)],
    max_width: f32,
) -> Option<usize> {
    ui.set_max_width(ui.available_width().min(max_width));
    source_controls::form_select(
        ui,
        id,
        30.,
        options,
        Some(index),
        options[index].0,
        source_controls::FormSelectAppearance::Normal,
    )
}

fn frame_count(ui: &egui::Ui, count: usize) -> String {
    if count == 1 {
        locale::tr(ui, "1 frame").to_owned()
    } else {
        locale::format(ui, "{count} frames", &[("count", &count.to_string())])
    }
}

fn new_animation(uid: i64, base: i64) -> TileAnimation {
    TileAnimation {
        display_name: None,
        tileset_uid: uid,
        base_tile_id: base,
        frames: vec![],
        start_mode: StartMode::Sync,
    }
}

fn diagnostics(ui: &mut egui::Ui, data: &ldtk_core::TileAnimations, p: &Project, uid: Option<i64>) {
    let mut problems = data
        .diagnostics
        .iter()
        .filter(|problem| {
            problem
                .tileset_uid
                .is_none_or(|id| Some(id) == uid || p.tileset(id).is_none())
        })
        .peekable();
    if problems.peek().is_none() {
        return;
    }
    egui::ScrollArea::vertical()
        .id_salt("animation diagnostics")
        .max_height(110.)
        .show(ui, |ui| {
            for problem in problems {
                let reason = &problem.reason;
                let label =
                    if let Some((record, detail)) = reason.split_once(": Invalid LDtk data: ") {
                        format!("{record} · {}", locale::tr(ui, detail))
                    } else if let Some(version) =
                        reason.strip_prefix("unsupported levelEditor version ")
                    {
                        locale::format(
                            ui,
                            "Unsupported animation data version {version}",
                            &[("version", version)],
                        )
                    } else {
                        locale::tr(ui, reason).to_owned()
                    };
                ui.colored_label(theme::ACCENT, &label)
                    .detail_tooltip(&label);
            }
        });
}

impl EditorApp {
    pub(super) fn tile_animation_panel(&mut self, ui: &mut egui::Ui) {
        let Some(project) = &self.project else { return };
        let atlases: Vec<_> = project.json["defs"]["tilesets"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|a| Some((a["uid"].as_i64()?, definition_names::choice(a, ""))))
            .collect();
        let records = project.tile_animations();
        if atlases.is_empty() {
            diagnostics(ui, &records, project, None);
            ui.label(locale::tr(
                ui,
                "Add an atlas in Tilesets to create animations.",
            ));
            return;
        }
        let state = &mut self.tile_animation_editor;
        let rect = ui
            .allocate_exact_size(ui.available_size(), Sense::hover())
            .0;
        let side_width = (rect.width() * 0.235).clamp(150., 226.);
        let left = Rect::from_min_size(rect.min, egui::vec2(side_width, rect.height()));
        let right = rect.with_min_x(left.right() + 16.);
        let title_width = ui
            .painter()
            .layout_no_wrap(
                locale::tr(ui, "Tile preview").to_owned(),
                theme::TextRole::SectionTitle.font(),
                theme::TEXT,
            )
            .size()
            .x;
        let toggle_width = frames::tiling_width(ui);
        let frame_width = (right.width() * 0.265)
            .clamp(184., 192.)
            .max(title_width + toggle_width + 8.);
        let column_right = right.left() + frame_width;
        let atlas_left = column_right + 12.;
        let header = Rect::from_min_size(right.min, egui::vec2(right.width(), 34.));
        let atlas_width = right.right() - atlas_left;
        let label_width = source_controls::property_label_intrinsic_width(
            ui,
            "Project atlas",
            "tileAnimationAtlas",
        )
        .ceil();
        let picker_width = (atlas_width - 56. - label_width - 8.).clamp(68., 238.);
        let selector =
            header.with_min_x((header.right() - picker_width - label_width - 8.).max(atlas_left));
        let mut picker_ui = child(ui, "atlas selector", selector);
        let current = atlases
            .iter()
            .position(|(id, _)| Some(*id) == state.tileset)
            .unwrap_or(0);
        let choice = source_controls::form_grid_row(
            &mut picker_ui,
            "Project atlas",
            "tileAnimationAtlas",
            egui::vec2(label_width, 30.),
            |ui| {
                let options: Vec<_> = atlases
                    .iter()
                    .map(|(_, name)| (name.as_ref(), None))
                    .collect();
                picker(ui, "animation-atlas", current, &options, 238.)
            },
        )
        .unwrap_or(current);
        let uid = atlases[choice].0;
        let definitions: Vec<_> = records
            .animations
            .iter()
            .filter(|a| a.tileset_uid == uid)
            .collect();
        if state.tileset != Some(uid) {
            *state = TileAnimationEditor {
                tileset: Some(uid),
                ..Default::default()
            };
        }
        if !state.picking_base
            && !state.draft
            && !definitions
                .iter()
                .any(|a| Some(a.base_tile_id) == state.base)
            && state.base != definitions.first().map(|a| a.base_tile_id)
        {
            state.select(definitions.first().map(|a| a.base_tile_id), false);
        }
        let tileset = project.tileset(uid).unwrap();
        let embedded = !tileset["embedAtlas"].is_null();
        let editable = ui.is_enabled() && !records.read_only && !embedded && !project.is_backup();
        let texture = if let Some(file) = tileset["relPath"].as_str() {
            self.assets
                .texture(ui.ctx(), &canvas::asset_path(project, file))
        } else if embedded {
            self.assets.embedded(ui.ctx())
        } else {
            None
        };
        let sheet = Sheet::new(tileset, texture);
        let mut side = child(ui, ("animation list", uid), left);
        let mut edits = Vec::new();
        diagnostics(&mut side, &records, project, Some(uid));
        // An outside click can close the sidebar menu before the atlas sees it.
        let atlas_editable = editable && !egui::Popup::is_any_open(ui.ctx());
        sidebar::show(&mut side, state, &definitions, &sheet, editable, &mut edits);
        let preview_size = if right.height() < 680. { 72. } else { 96. };
        let preview_box = Rect::from_min_size(
            egui::pos2(right.left(), header.bottom() + 6.),
            egui::vec2(frame_width, preview_size + 56.),
        );
        let toolbar = Rect::from_min_size(
            preview_box.left_bottom() + egui::vec2(0., 6.),
            egui::vec2(frame_width, 34.),
        );
        let footer_top = (right.bottom() - 164.).max(toolbar.bottom() + 90.);
        let frames_area = Rect::from_min_max(
            egui::pos2(right.left(), toolbar.bottom() + 8.),
            egui::pos2(column_right, footer_top - 12.),
        );
        let grid = Rect::from_min_max(
            egui::pos2(atlas_left, preview_box.top()),
            egui::pos2(right.right(), footer_top - 12.),
        );
        let controls = right.with_min_y(footer_top);
        let header_painter = ui.painter().with_clip_rect(
            header
                .with_min_x(atlas_left)
                .with_max_x(selector.left() - 4.)
                .intersect(ui.clip_rect()),
        );
        header_painter.text(
            egui::pos2(atlas_left, header.center().y),
            Align2::LEFT_CENTER,
            locale::tr(ui, "Atlas"),
            theme::TextRole::SectionTitle.font(),
            theme::ACCENT,
        );
        let mut animation = state.active_base().map(|base| {
            definitions
                .iter()
                .copied()
                .find(|a| a.base_tile_id == base)
                .cloned()
                .unwrap_or_else(|| new_animation(uid, base))
        });
        if let Some(selection) =
            atlas::show(ui, grid, &sheet, state, animation.as_ref(), atlas_editable)
        {
            match selection {
                atlas::Action::Base(id) => {
                    let found = definitions.iter().copied().find(|a| a.base_tile_id == id);
                    let damaged = records
                        .diagnostics
                        .iter()
                        .any(|d| d.tileset_uid == Some(uid) && d.base_tile_id == Some(id));
                    if !damaged {
                        state.select(Some(id), found.is_none());
                        animation = Some(found.cloned().unwrap_or_else(|| new_animation(uid, id)));
                    }
                }
                atlas::Action::Frames(gesture) => {
                    if let Some(a) = &mut animation {
                        frames::apply(a, state, gesture);
                    }
                }
            }
        }
        if let Some(a) = &animation {
            state.selected_frame = state.selected_frame.min(a.frames.len().saturating_sub(1));
        }
        frames::preview(
            ui,
            header.with_max_x(column_right),
            preview_box,
            toolbar,
            preview_size,
            &sheet,
            state,
            animation.as_ref(),
        );
        frames::show(ui, frames_area, &sheet, state, animation.as_mut(), editable);
        backdrop(ui, controls);
        let mut form = child(ui, "animation settings", controls.shrink(10.));
        form.horizontal(|ui| {
            title(ui, "Animation settings");
            if let Some(a) = &mut animation {
                ui.add_enabled_ui(editable && !a.frames.is_empty(), |ui| {
                    if let Some(name) = definition_names::name_input(
                        ui,
                        (uid, a.base_tile_id),
                        a.display_name.as_deref().unwrap_or_default(),
                        "Display name",
                        ui.available_width().min(240.),
                    ) {
                        let name = name.trim();
                        a.display_name = (!name.is_empty()).then(|| name.to_owned());
                    }
                });
            }
        });
        if let Some(a) = &mut animation {
            form.push_id((uid, a.base_tile_id), |ui| {
                ui.add_enabled_ui(editable && !a.frames.is_empty(), |ui| {
                    settings(ui, &mut a.start_mode)
                })
            });
        }
        if let Some(a) = animation
            && editable
        {
            let previous = definitions
                .iter()
                .copied()
                .find(|old| old.base_tile_id == a.base_tile_id);
            if previous.map_or(!a.frames.is_empty(), |old| *old != a) {
                state.draft = false;
                if a.frames.is_empty() {
                    state.select(None, false);
                }
                edits.push(Edit::Set(a));
            }
        }
        if !edits.is_empty() {
            ui.ctx().request_repaint();
        }
        for edit in edits {
            self.edit("Edit tile animation", |p| match edit {
                Edit::Set(a) => p.set_tile_animation(&a),
                Edit::Remove(uid, base) => p.remove_tile_animation(uid, base),
                Edit::Reorder(uid, base, index) => p.reorder_tile_animation(uid, base, index),
            });
        }
    }
}

fn settings(ui: &mut egui::Ui, mode: &mut StartMode) {
    let label_width = ["Start mode", "Direction", "Cells per cycle"]
        .into_iter()
        .zip([
            "tileAnimationMode",
            "tileAnimationDirection",
            "tileAnimationCells",
        ])
        .map(|(label, key)| source_controls::property_label_intrinsic_width(ui, label, key))
        .fold(98., f32::max);
    let size = egui::vec2(label_width, 30.);
    source_controls::form_grid_row(ui, "Start mode", "tileAnimationMode", size, |ui| {
        let options = ["Synchronized", "Random start", "Directional offset"]
            .map(|name| (locale::tr(ui, name), None));
        let index = match mode {
            StartMode::Sync => 0,
            StartMode::RandomStart => 1,
            StartMode::Directional { .. } => 2,
        };
        if let Some(chosen) = picker(ui, "animation-mode", index, &options, 180.)
            && chosen != index
        {
            *mode = match chosen {
                0 => StartMode::Sync,
                1 => StartMode::RandomStart,
                _ => StartMode::Directional {
                    direction: Direction::Down,
                    cells_per_cycle: 4,
                },
            };
        }
    });
    if let StartMode::Directional {
        direction,
        cells_per_cycle,
    } = mode
    {
        source_controls::form_grid_row(ui, "Direction", "tileAnimationDirection", size, |ui| {
            let options = ["Down", "Up", "Left", "Right"].map(|name| (locale::tr(ui, name), None));
            let directions = [
                Direction::Down,
                Direction::Up,
                Direction::Left,
                Direction::Right,
            ];
            let index = directions.iter().position(|v| v == direction).unwrap();
            if let Some(chosen) = picker(ui, "animation-direction", index, &options, 180.) {
                *direction = directions[chosen];
            }
        });
        source_controls::form_grid_row(ui, "Cells per cycle", "tileAnimationCells", size, |ui| {
            if let Some(value) = source_controls::number_input(
                ui,
                "cells",
                &cells_per_cycle.to_string(),
                source_controls::NumberStyle::Plain { placeholder: None },
            ) && let Ok(parsed) = value.parse::<u32>()
                && parsed >= 2
            {
                *cells_per_cycle = parsed;
            }
            ui.label(
                RichText::new(locale::tr(ui, "cells")).font(theme::TextRole::FormValue.font()),
            );
        });
    }
}

#[cfg(test)]
#[path = "tile_animation_panel/tests.rs"]
mod tests;
