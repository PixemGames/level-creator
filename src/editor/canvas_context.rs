//! Level canvas menus. Resolve the click once, before the pointer moves into the popup.
use super::{
    context_menu::{Menu, Outcome, Row},
    selection_click::{Element, cell_at},
    *,
};
use serde_json::json;
#[path = "canvas_areas.rs"]
mod areas;
#[path = "canvas_references.rs"]
mod references;

// Store only the starting layer and cell, never cached hits or entity indices.
pub(super) struct PickCycle {
    layer_iid: String,
    cell: [i32; 2],
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Hit {
    layer: usize,
    cell: [i32; 2],
    element: Element,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Command {
    Play,
    SetPlaytestPoint,
    Select(usize),
    Follow(usize),
    FindSimilar(Option<usize>),
    CreateArea(usize, i64),
    Brush,
    Definition,
    Rules(usize),
    Atlas,
    SelectMatching(bool),
    Fill,
    Clear,
    Copy,
    Cut,
    Duplicate,
    Delete,
    Deselect,
    Paste,
    SelectLayer,
    Layer(usize, visibility::LayerAction),
    Level,
    GridPosition,
    LevelPosition,
    WorldPosition,
    Name,
    Iid,
    Place(usize, i64),
}

pub(super) struct CanvasMenu {
    pub key: LevelKey,
    layer: usize,
    level: [i32; 2],
    world: [i32; 2],
    cell: [i32; 2],
    hits: Vec<Hit>,
    target: Option<Hit>,
    selection: bool,
    menu: Menu<Command>,
    links: Vec<references::Target>,
    hover: Option<Hit>,
    hovering_fill: bool,
    fill_preview: std::cell::OnceCell<FillPreview>,
}

impl CanvasMenu {
    pub fn show(
        &mut self,
        response: &egui::Response,
        anchor: egui::Pos2,
        covered: bool,
        busy: bool,
    ) -> Outcome<Command> {
        self.menu.covered = covered;
        self.menu.busy = busy;
        // A shortcut acts on the same saved click target as the corresponding row.
        // egui-winit may deliver Copy/Cut instead of a key event.
        if !response.ctx.wants_keyboard_input()
            && let Some(chosen) = response.ctx.input(|input| {
                input.events.iter().find_map(|event| {
                    let action = match event {
                        egui::Event::Copy => Command::Copy,
                        egui::Event::Cut => Command::Cut,
                        egui::Event::Key {
                            key,
                            pressed: true,
                            repeat: false,
                            modifiers,
                            ..
                        } => match key {
                            Key::C | Key::X
                                if modifiers.command
                                    && !modifiers.alt
                                    && !modifiers.shift
                                    && !(cfg!(target_os = "macos") && modifiers.ctrl) =>
                            {
                                if *key == Key::C {
                                    Command::Copy
                                } else {
                                    Command::Cut
                                }
                            }
                            Key::Delete | Key::Backspace if modifiers.is_none() => Command::Delete,
                            _ => return None,
                        },
                        _ => return None,
                    };
                    self.menu.allows(action).then_some(action)
                })
            })
        {
            return Outcome {
                chosen: Some(chosen),
                hovered: None,
                open: false,
            };
        }
        let result = self
            .menu
            .popup(response, anchor, egui::Id::new("canvas-context-menu"));
        self.hovering_fill = result.hovered == Some(Command::Fill);
        self.hover = match result.hovered {
            Some(Command::Select(i)) => self.hits.get(i).copied(),
            Some(Command::Follow(i)) => self.links.get(i).and_then(references::Target::preview),
            _ => None,
        };
        result
    }

    pub fn highlight(&self, app: &EditorApp, ui: &egui::Ui, rect: Rect) {
        if self.hovering_fill {
            let preview = self
                .fill_preview
                .get_or_init(|| FillPreview::new(app.fill_preview_cells(self.cell)));
            preview.paint(app, ui, rect, self.key, self.layer);
            return;
        }
        let Some(hit) = self.hover else {
            return;
        };
        let Some(project) = &app.project else { return };
        let Some(layer) = project.layer(self.key, hit.layer) else {
            return;
        };
        let grid = number(layer, "__gridSize", 16.);
        let (min, size) = if let Element::Entity(i) = hit.element {
            let Some(e) = layer["entityInstances"].get(i) else {
                return;
            };
            let size = [number(e, "width", grid), number(e, "height", grid)];
            let min = std::array::from_fn(|a| {
                (e["px"][a].as_f64().unwrap_or_default() as f32
                    - size[a] * e["__pivot"][a].as_f64().unwrap_or_default() as f32)
                    .round()
            });
            (min, size)
        } else {
            (hit.cell.map(|v| v as f32 * grid), [grid; 2])
        };
        let origin = app
            .viewport
            .level_render_canvas_origin(rect, ui.ctx().pixels_per_point());
        let point = |local| {
            app.viewport
                .to_screen(
                    canvas::layer_to_world(project, self.key, hit.layer, &app.viewport, local),
                    origin,
                    rect.size().into(),
                )
                .into()
        };
        let area = Rect::from_min_max(point(min), point([min[0] + size[0], min[1] + size[1]]));
        let painter = ui.painter().with_clip_rect(rect);
        painter.rect_filled(area, 0., theme::ACCENT.gamma_multiply(0.22));
        painter.rect_stroke(
            area,
            0.,
            Stroke::new(2_f32, theme::ACCENT),
            StrokeKind::Middle,
        );
    }
}

// Cache horizontal runs for the lifetime of a popup. A large solid area
// requires one rectangle per visible row, not one per cell on every frame.
struct FillPreview {
    count: usize,
    runs: Vec<[i32; 3]>,
}

impl FillPreview {
    fn new(mut cells: Vec<[i32; 2]>) -> Self {
        let count = cells.len();
        cells.sort_unstable_by_key(|&[x, y]| (y, x));
        let mut runs: Vec<[i32; 3]> = Vec::new();
        for [x, y] in cells {
            if let Some([row, _, right]) = runs.last_mut()
                && *row == y
                && *right == x
            {
                *right += 1;
            } else {
                runs.push([y, x, x + 1]);
            }
        }
        Self { count, runs }
    }

    fn paint(&self, app: &EditorApp, ui: &egui::Ui, rect: Rect, key: LevelKey, index: usize) {
        let Some(p) = &app.project else { return };
        let Some(layer) = p.layer(key, index) else {
            return;
        };
        let Some(transform) = canvas::editing_transform(p, key, index, &app.viewport) else {
            return;
        };
        let grid = number(layer, "__gridSize", 16.);
        let origin = app
            .viewport
            .level_render_canvas_origin(rect, ui.ctx().pixels_per_point());
        let point = |x: i32, y: i32| -> egui::Pos2 {
            app.viewport
                .to_screen(
                    transform.point([x as f32 * grid, y as f32 * grid]),
                    origin,
                    rect.size().into(),
                )
                .into()
        };
        let painter = ui.painter().with_clip_rect(rect);
        let first = self
            .runs
            .partition_point(|&[y, _, _]| point(0, y + 1).y < rect.top());
        for &[y, left, right] in &self.runs[first..] {
            let min = point(left, y);
            if min.y > rect.bottom() {
                break;
            }
            let area = Rect::from_min_max(min, point(right, y + 1));
            if rect.intersects(area) {
                painter.rect_filled(area, 0., theme::ACCENT.gamma_multiply(0.4));
            }
        }
        let label = locale::format_ctx(
            ui.ctx(),
            "{count} cells to fill",
            &[("count", &self.count.to_string())],
        );
        let text = painter.layout_no_wrap(label, theme::TextRole::StrongBody.font(), theme::ACCENT);
        let pos = rect.left_top() + egui::vec2(20., 18.);
        painter.rect_filled(
            Rect::from_min_size(pos, text.size()).expand(7.),
            3.,
            theme::DARK,
        );
        painter.galley(pos, text, theme::ACCENT);
    }
}

fn entity_title(project: &Project, entity: &Value) -> String {
    let mut title = definition_names::entity(project, entity).to_owned();
    let fields = canvas::values(&entity["fieldInstances"]);
    // Prefer the enum used for the instance's icon, regardless of its name.
    let kind = canvas::values(search::entity_field_defs(project, entity))
        .iter()
        .filter(|def| def["editorDisplayMode"] == "EntityTile")
        .find_map(|def| {
            fields
                .iter()
                .find(|f| f["defUid"] == def["uid"])
                .and_then(|field| search::enum_caption(project, entity, field))
        })
        .or_else(|| {
            fields
                .iter()
                .find_map(|field| search::enum_caption(project, entity, field))
        });
    if let Some((_, kind)) = kind
        && title != kind
    {
        title.push_str(&format!(" · {kind}"));
    }
    title
}

fn label(ctx: &egui::Context, text: &str) -> String {
    locale::tr_ctx(ctx, text).to_uppercase()
}

impl EditorApp {
    // Both the context menu and click-through use rendered order within
    // each layer. Keep hollow interiors behind all direct hits.
    fn canvas_hits(
        &self,
        key: LevelKey,
        local: [f32; 2],
        layers: &[usize],
    ) -> (Vec<Hit>, Vec<Hit>) {
        let project = self.project.as_ref().unwrap();
        let mut hits = Vec::new();
        let mut interiors = Vec::new();
        let in_level = entity_tools::placement_in_level(project, key, local);
        let packed = project.world_layers(key).unwrap_or_default();
        for &index in layers {
            let layer = project.layer_summary(key, index).unwrap();
            if !in_level && selection_click::is_parallax_grid(project, layer) {
                continue;
            }
            let (pos, cell) = cell_at(project, key, index, &self.viewport, local);
            let start = hits.len();
            let inner_start = interiors.len();
            selection_click::visit_hits(
                project,
                layer,
                packed.get(index),
                pos,
                cell,
                |element, interior| {
                    let list = if interior { &mut interiors } else { &mut hits };
                    list.push(Hit {
                        layer: index,
                        cell,
                        element,
                    });
                },
            );
            hits[start..].reverse();
            interiors[inner_start..].reverse();
        }
        (hits, interiors)
    }

    pub(super) fn cycle_canvas_pick(&mut self, key: LevelKey, local: [f32; 2]) {
        let Some(project) = self.project.as_ref() else {
            return;
        };
        let local = local.map(f32::round);
        let cell = |index| cell_at(project, key, index, &self.viewport, local).1;
        // The last pick became active. Keep the layer that started this cycle
        // eligible at this spot, even if it forbids new picks while inactive.
        let origin = self
            .pick_cycle
            .as_ref()
            .filter(|_| self.selection_group.is_some() && !self.single_layer)
            .and_then(|cycle| {
                let layers = project.level_summary(key)?["layerInstances"].as_array()?;
                layers
                    .iter()
                    .position(|layer| layer["iid"] == cycle.layer_iid)
                    .filter(|&index| cell(index) == cycle.cell)
            })
            .unwrap_or(self.layer);
        let cycle = project.layer_summary(key, origin).and_then(|layer| {
            Some(PickCycle {
                layer_iid: layer["iid"].as_str()?.to_owned(),
                cell: cell(origin),
            })
        });
        let layers = self.pick_layers_from(key, self.single_layer, origin);
        let (mut hits, interiors) = self.canvas_hits(key, local, &layers);
        hits.extend(interiors);
        if hits.is_empty() {
            self.clear_canvas_target();
            return;
        }
        let current = self
            .selection_group
            .as_ref()
            .and_then(|group| self.first_selected_element(key, group));
        let next = current
            .and_then(|(layer, cell, element)| {
                hits.iter().position(|hit| {
                    hit.layer == layer
                        && hit.element == element
                        && (element != Element::Grid || cell == hit.cell)
                })
            })
            .map_or(0, |i| (i + 1) % hits.len());
        if self.context_pick(key, hits[next], true) {
            self.pick_cycle = cycle;
        }
    }

    pub(super) fn canvas_menu(
        &mut self,
        ctx: &egui::Context,
        key: LevelKey,
        world: [f32; 2],
    ) -> CanvasMenu {
        use Command::*;
        let project = self.project.as_ref().unwrap();
        let origin = navigation::level_world_origin(project, key);
        let local = [world[0] - origin[0], world[1] - origin[1]];
        let level = local.map(|v| v as i32);
        let cell = cell_at(project, key, self.layer, &self.viewport, local).1;
        let locked = self.layer_locked(key, self.layer);
        let mut layers = if locked {
            // Only the active, visible entity layer can be inspected through a lock.
            // Keep normal picking, selection and paint tools locked.
            project
                .layer(key, self.layer)
                .filter(|l| l["__type"] == "Entities" && self.canvas_layer_visible(key, self.layer))
                .map(|_| self.layer)
                .into_iter()
                .collect()
        } else {
            self.pick_layers(key, self.single_layer)
        };
        // Prefer the current layer, then front-to-back display order. Hidden and
        // protected layers stay out of the menu, as they do for Alt-click.
        layers.sort_by_key(|i| *i != self.layer);
        let (mut hits, interiors) = self.canvas_hits(key, local, &layers);
        let in_selection = self.selection_contains_world(local);
        let selection = !locked
            && in_selection
            && self
                .selection_group
                .as_ref()
                .is_none_or(|g| g["elementCount"] != 1 || g["emptySpace"] == true);
        if let Some(index) = self.entity_index
            && let Some(i) = hits
                .iter()
                .position(|hit| hit.layer == self.layer && hit.element == Element::Entity(index))
        {
            hits[..=i].rotate_right(1);
        }
        // A hit on another layer is a candidate for explicit picking, never an
        // implicit edit target, even if the current layer is empty here.
        let target = hits
            .first()
            .copied()
            .filter(|h| !selection && h.layer == self.layer);
        // Hollow zones are discoverable from inside, but never take a click
        // away from their contents or turn empty space into a delete target.
        hits.extend(interiors);
        let layer_title = |layer: &Value| {
            let identifier = text(layer, "__identifier", "");
            layer["layerDefUid"]
                .as_i64()
                .and_then(|uid| project.layer_def(uid))
                .map_or_else(
                    || identifier.to_owned(),
                    |def| definition_names::choice(def, identifier).into_owned(),
                )
        };
        let current = project
            .layer(key, self.layer)
            .map(layer_title)
            .unwrap_or_default();
        let current = current.as_str();
        let destinations = |group: &Value| {
            canvas::values(&project.level(key).unwrap()["layerInstances"])
                .iter()
                .filter(|layer| selection_tools::group_writes_layer(group, layer))
                .map(layer_title)
                .collect::<Vec<_>>()
                .join(" + ")
        };
        let row = |name, action| Row::translated(ctx, name, action);
        let sub = |name, children| Row::submenu(label(ctx, name), children);
        let mut rows = Vec::new();
        let mut links = Vec::new();
        let mut heading = None;
        if hits.len() > 1 || (target.is_none() && !hits.is_empty()) {
            let options = hits
                .iter()
                .enumerate()
                .map(|(i, hit)| {
                    let layer = project.layer(key, hit.layer).unwrap();
                    let name =
                        canvas_status::status_element(ctx, project, layer, hit.cell, hit.element)
                            .map_or_else(|| layer_title(layer), |info| info.0);
                    let mut item = Row::new(name, Select(i));
                    let layer_name = layer_title(layer);
                    item.detail = Some(match hit.element {
                        Element::Entity(index) => {
                            let entity = &layer["entityInstances"][index];
                            let id = text(entity, "iid", "").split('-').next().unwrap_or("");
                            format!("{layer_name} · {id}")
                        }
                        _ => format!("{layer_name} · {}, {}", hit.cell[0], hit.cell[1]),
                    });
                    item
                })
                .collect();
            rows.push(
                sub("Select object here", options)
                    .icon(egui::include_image!("../../assets/icons/search.svg")),
            );
        }
        if let Some(hit) = target {
            let layer = project.layer(key, hit.layer).unwrap();
            match hit.element {
                Element::Entity(index) | Element::Point { entity: index, .. } => {
                    let e = &layer["entityInstances"][index];
                    heading = Some(entity_title(project, e));
                    let mut edit = row(
                        if locked {
                            "View properties"
                        } else {
                            "Edit properties"
                        },
                        Select(0),
                    )
                    .hint(current)
                    .icon(egui::include_image!("../../assets/icons/edit.svg"));
                    if locked {
                        edit.detail = Some(label(ctx, "Layer locked"));
                    }
                    rows.push(edit);
                    rows.push(references::menu(
                        ctx,
                        project,
                        &mut self.reference_index,
                        key,
                        e,
                        &mut links,
                    ));
                    let all = locale::format_ctx(
                        ctx,
                        "All {name} instances",
                        &[("name", definition_names::entity(project, e))],
                    );
                    let mut similar = vec![Row::new(all, FindSimilar(None))];
                    for (i, field) in canvas::values(&e["fieldInstances"]).iter().enumerate() {
                        if let Some((name, value)) = search::enum_caption(project, e, field) {
                            similar
                                .push(Row::new(format!("{name} = {value}"), FindSimilar(Some(i))));
                        }
                    }
                    rows.push(
                        sub("Find similar", similar)
                            .icon(egui::include_image!("../../assets/icons/search.svg")),
                    );
                    if !locked && matches!(hit.element, Element::Entity(_)) {
                        rows.push(
                            row("Use as brush", Brush)
                                .icon(egui::include_image!("../../assets/icons/pick.svg")),
                        );
                    }
                    if !locked {
                        rows.push(row("Edit entity definition", Definition));
                    }
                    let identifiers = vec![row("Entity name", Name), Row::new("IID", Iid)];
                    rows.push(sub("Copy identifier", identifiers));
                }
                Element::Grid => {
                    let mut brush = row("Use as brush", Brush)
                        .icon(egui::include_image!("../../assets/icons/pick.svg"));
                    brush.detail = Some(layer_title(layer));
                    rows.push(brush);
                    rows.push(row("Select contiguous area", SelectMatching(true)));
                    rows.push(row("Select matching cells", SelectMatching(false)));
                    rows.push(row("Fill contiguous area", Fill).hint(current));
                    if layer["__type"] == "Tiles" && layer["__tilesetDefUid"].is_i64() {
                        rows.push(row("Show in tileset", Atlas));
                    }
                    rows.push(row("Clear cell", Clear).hint(current).danger());
                }
            }
        }
        if selection
            && self.details
            && let Some(areas) = self.area_menu(ctx, project, key, &layers)
        {
            rows.push(areas);
        }
        let empty = self
            .selection_group
            .as_ref()
            .is_some_and(|g| g["elementCount"] == 0);
        if !locked
            && ((selection && !empty)
                || target.is_some_and(|hit| in_selection || hit.element != Element::Grid))
        {
            let modifier = chrome::shortcut_label("CTRL", cfg!(target_os = "macos"));
            let names = if selection {
                self.selection_group.as_ref().map(destinations)
            } else {
                Some(current.to_owned())
            };
            let mut cut = row("Cut", Cut)
                .icon(egui::include_image!("../../assets/icons/cut.svg"))
                .hint(&format!("{modifier}+X"));
            cut.detail = names.clone();
            rows.push(cut);
            rows.push(
                row("Copy", Copy)
                    .icon(egui::include_image!("../../assets/icons/copy.svg"))
                    .hint(&format!("{modifier}+C")),
            );
            rows.push(row("Duplicate selection", Duplicate));
            let mut delete = row("Delete", Delete)
                .icon(egui::include_image!("../../assets/icons/delete.svg"))
                .hint("Del")
                .danger();
            delete.detail = names;
            rows.push(delete);
        }
        if in_selection {
            rows.push(row("Deselect", Deselect).hint("Esc"));
        }
        let active = project
            .layer(key, self.layer)
            .filter(|_| self.layer_editable(key, self.layer));
        if !selection && target.is_none() {
            if let Some(layer) = active {
                if matches!(layer["__type"].as_str(), Some("Tiles" | "IntGrid")) {
                    rows.push(row("Fill contiguous area", Fill).hint(current));
                }
                if layer["__type"] != "AutoLayer" {
                    rows.push(row("Select all on current layer", SelectLayer));
                }
            }
            rows.push(
                row("Level properties", Level)
                    .icon(egui::include_image!("../../assets/icons/settings.svg")),
            );
        }
        if !selection && target.is_none_or(|h| h.element == Element::Grid) {
            let index = self.layer;
            if let Some(layer) = project.layer(key, index)
                && let Some(def) = layer["layerDefUid"]
                    .as_i64()
                    .and_then(|uid| project.layer_def(uid))
                && chrome::has_rule_menu(text(layer, "__type", ""), def)
            {
                rows.push(
                    row("Edit rules", Rules(index))
                        .icon(egui::include_image!("../../assets/icons/rule.svg")),
                );
            }
            if self.details && active.is_some_and(|l| l["__type"] == "Entities") {
                self.place_rows(ctx, project, key, &mut rows);
            }
        }
        if active.is_some() && (self.clipboard.is_some() || (target.is_none() && !selection)) {
            let names = self
                .clipboard
                .as_ref()
                .map(destinations)
                .unwrap_or_default();
            let mut paste = if !names.is_empty() && names != current {
                sub("Paste here", vec![Row::new(names, Paste)])
            } else {
                row("Paste here", Paste).hint(current)
            }
            .icon(egui::include_image!("../../assets/icons/paste.svg"));
            paste.enabled = self
                .clipboard
                .as_ref()
                .is_some_and(|group| !self.group_touches_locked_layer(key, group));
            rows.push(paste);
        }
        let mut coordinates = vec![];
        if let Some(layer) = project.layer(key, self.layer) {
            let title = locale::format_ctx(
                ctx,
                "Layer {name}",
                &[("name", definition_names::layer(project, layer))],
            );
            rows.push(
                Row::submenu(
                    title,
                    self.layer_action_rows(ctx, key, self.layer, |action| {
                        Layer(self.layer, action)
                    }),
                )
                .icon(egui::include_image!("../../assets/icons/layer.png")),
            );
        }
        if self.canvas_layer_visible(key, self.layer) {
            coordinates.push(("Grid cell", cell, GridPosition));
        }
        let world = world.map(|p| p as i32);
        coordinates.extend([
            ("Level pixels", level, LevelPosition),
            ("World pixels", world, WorldPosition),
        ]);
        rows.push(sub(
            "Copy coordinates",
            coordinates
                .into_iter()
                .map(|(name, [x, y], cmd)| row(name, cmd).hint(&format!("{x}, {y}")))
                .collect(),
        ));
        if !MAC_APP_STORE {
            let mut play = row("Play from here", Play)
                .icon(egui::include_image!("../../assets/icons/playtest.svg"));
            play.enabled = self.playtest.can_launch();
            rows.push(play);
            rows.push(row("Set default playtest position", SetPlaytestPoint));
        }
        CanvasMenu {
            key,
            layer: self.layer,
            world,
            level,
            cell,
            hits,
            target,
            selection,
            menu: Menu::new(rows).with_heading(0, heading.as_deref()),
            links,
            hover: None,
            hovering_fill: false,
            fill_preview: Default::default(),
        }
    }

    fn place_rows(
        &self,
        ctx: &egui::Context,
        project: &Project,
        key: LevelKey,
        rows: &mut Vec<Row<Command>>,
    ) {
        let index = self.layer;
        let layer = project.layer(key, index).unwrap();
        let Some(def) = layer["layerDefUid"]
            .as_i64()
            .and_then(|uid| project.layer_def(uid))
        else {
            return;
        };
        let mut tags = std::collections::BTreeMap::<&str, Vec<Row<Command>>>::new();
        let mut recent = Vec::new();
        for e in canvas::values(&project.json["defs"]["entities"]) {
            let Some(uid) = e["uid"].as_i64() else {
                continue;
            };
            if !library::entity_allowed(e, def) {
                continue;
            }
            let make = || {
                Row::new(
                    definition_names::choice(e, "").into_owned(),
                    Command::Place(index, uid),
                )
            };
            if let Some(i) = self.recent_entities.iter().position(|v| *v == uid) {
                recent.push((i, make()));
            }
            let names = canvas::values(&e["tags"]);
            if names.is_empty() {
                tags.entry("").or_default().push(make());
            }
            for tag in names.iter().filter_map(Value::as_str) {
                tags.entry(tag).or_default().push(make());
            }
        }
        if !recent.is_empty() {
            recent.sort_by_key(|v| v.0);
            rows.push(Row::submenu(
                label(ctx, "Recent entities"),
                recent.into_iter().map(|v| v.1).collect(),
            ));
        }
        if !tags.is_empty() {
            let options = if tags.len() == 1 && tags.contains_key("") {
                tags.remove("").unwrap()
            } else {
                tags.into_iter()
                    .map(|(tag, items)| {
                        Row::submenu(
                            if tag.is_empty() {
                                locale::tr_ctx(ctx, "UNTAGGED")
                            } else {
                                tag
                            },
                            items,
                        )
                    })
                    .collect()
            };
            rows.push(
                Row::submenu(label(ctx, "Place entity"), options)
                    .icon(egui::include_image!("../../assets/icons/add.svg")),
            );
        }
    }

    pub(super) fn clear_canvas_target(&mut self) {
        self.selection = None;
        self.selection_group = None;
        self.pick_cycle = None;
        self.entity_index = None;
        self.chain_entity = None;
        self.picking_map_brush = false;
        self.stamp = None;
        if self.panel == Some(Panel::Entity) {
            self.panel = None;
        }
    }

    fn context_pick(&mut self, key: LevelKey, hit: Hit, inspect: bool) -> bool {
        let Hit {
            layer,
            cell,
            element,
        } = hit;
        if inspect
            && layer == self.layer
            && self.layer_locked(key, layer)
            && self.canvas_layer_visible(key, layer)
            && let Element::Entity(index) | Element::Point { entity: index, .. } = element
        {
            self.clear_canvas_target();
            self.entity_index = Some(index);
            self.panel = Some(Panel::Entity);
            self.bleep_selected_element(key, layer, cell, element);
            return true;
        }
        if !self.layer_editable(key, layer) || (self.single_layer && layer != self.layer) {
            return false;
        }
        let result =
            self.element_selection_group(self.project.as_ref().unwrap(), key, layer, cell, element);
        let group = match result {
            Ok(group) => group,
            Err(error) => {
                self.status = error.to_string();
                self.status_error = true;
                return false;
            }
        };
        if !group["elementCount"].as_u64().is_some_and(|n| n > 0) {
            return false;
        }
        self.clear_canvas_target();
        if inspect && !self.apply_element_pick(key, layer, cell, element, true) {
            return false;
        }
        self.set_selection_group(group);
        if inspect {
            self.bleep_selected_element(key, layer, cell, element);
        }
        true
    }

    pub(super) fn run_canvas_action(
        &mut self,
        ctx: &egui::Context,
        menu: &CanvasMenu,
        action: Command,
    ) {
        use Command::*;
        let key = menu.key;
        if self.selected != Some(key) || self.layer != menu.layer || self.world || self.is_busy() {
            return;
        }
        let Some(project) = self.project.as_ref() else {
            return;
        };
        if self.layer_locked(key, self.layer)
            && !matches!(
                action,
                Layer(..)
                    | Select(_)
                    | Follow(_)
                    | FindSimilar(_)
                    | Name
                    | Iid
                    | GridPosition
                    | LevelPosition
                    | WorldPosition
                    | Play
                    | SetPlaytestPoint
                    | Deselect
                    | Level
                    | Rules(_)
            )
        {
            self.report_locked_layer();
            return;
        }
        let target = menu
            .target
            .filter(|hit| hit.layer == self.layer && self.canvas_layer_visible(key, hit.layer));
        let copy_xy = |[x, y]: [i32; 2]| ctx.copy_text(format!("{x}, {y}"));
        match action {
            Layer(index, action) => self.run_layer_action(ctx, key, index, action),
            Fill | SelectLayer | Paste if !self.layer_editable(key, self.layer) => return,
            Place(index, _) if index != self.layer || !self.layer_editable(key, index) => return,
            Play => self.request_playtest_at(ctx, Some(menu.level)),
            SetPlaytestPoint => self.set_default_playtest_point(key, Some(menu.level)),
            GridPosition => copy_xy(menu.cell),
            LevelPosition => copy_xy(menu.level),
            WorldPosition => copy_xy(menu.world),
            Select(i) => {
                if let Some(hit) = menu.hits.get(i) {
                    self.context_pick(key, *hit, true);
                }
            }
            Follow(i) => {
                if let Some(link) = menu.links.get(i) {
                    link.follow(self);
                }
            }
            CreateArea(layer, uid) => self.create_selected_area(ctx, key, layer, uid),
            Name | Iid | Definition | FindSimilar(_) => {
                let Some(Hit {
                    layer,
                    element: Element::Entity(index) | Element::Point { entity: index, .. },
                    ..
                }) = target
                else {
                    return;
                };
                let Some(e) = project
                    .layer(key, layer)
                    .and_then(|l| l["entityInstances"].get(index))
                else {
                    return;
                };
                match action {
                    FindSimilar(index) => {
                        let field = index.and_then(|i| e["fieldInstances"].get(i));
                        self.search_entries = Some(search::related_entities(project, e, field));
                        self.open_project_search();
                    }
                    Name => ctx.copy_text(text(e, "__identifier", "").to_owned()),
                    Iid => ctx.copy_text(text(e, "iid", "").to_owned()),
                    _ => {
                        self.definition_uid = e["defUid"].as_i64();
                        self.show_panel(Some(Panel::Entities));
                    }
                }
            }
            Level => self.show_panel(Some(Panel::Level)),
            Rules(index) => {
                let Some(uid) = project
                    .layer(key, index)
                    .and_then(|l| l["layerDefUid"].as_i64())
                else {
                    return;
                };
                self.select_layer_definition(Some(uid));
                self.show_panel(Some(Panel::Rules));
            }
            Atlas | Brush => {
                let Some(hit) = target else { return };
                let uid = project
                    .layer(key, hit.layer)
                    .and_then(|l| l["__tilesetDefUid"].as_i64());
                self.clear_canvas_target();
                if !self.apply_element_pick(key, hit.layer, hit.cell, hit.element, false) {
                    return;
                }
                if action == Atlas {
                    self.definition_uid = uid;
                    self.show_panel(Some(Panel::Tilesets));
                } else if matches!(hit.element, Element::Entity(_)) {
                    if self.context_pick(key, hit, false) {
                        self.preview_duplicate(key);
                    }
                } else {
                    self.set_edit_tool(EditTool::Brush);
                }
            }
            Cut | Copy | Duplicate | Delete | Clear => {
                if !menu.selection && !target.is_some_and(|hit| self.context_pick(key, hit, false))
                {
                    return;
                }
                match action {
                    Cut | Copy => self.copy_selection(ctx, action == Cut),
                    Duplicate => self.preview_duplicate(key),
                    _ => self.delete_selection(),
                }
            }
            Paste => {
                self.clear_canvas_target();
                self.paste_at(menu.cell);
            }
            Deselect => self.clear_canvas_target(),
            SelectLayer => self.select_context_cells(key, self.layer, None),
            SelectMatching(connected) => {
                if let Some(hit) = target {
                    self.select_context_cells(key, hit.layer, Some((hit.cell, connected)));
                }
            }
            Fill => {
                self.history.begin_layer(project, key, self.layer);
                self.clear_canvas_target();
                self.stroke = true;
                self.stroke_was_dirty = self.dirty;
                self.last_chance = None;
                self.fill(menu.cell, false);
                self.finish_stroke();
            }
            Place(layer, uid) => {
                let point = menu.level.map(|v| v as f32);
                let pos = canvas::pointer_to_layer(project, key, layer, &self.viewport, point);
                self.clear_canvas_target();
                self.switch_layer(layer);
                self.entity_uid = Some(uid);
                self.history.begin(self.project.as_ref().unwrap(), key);
                self.stroke = true;
                self.stroke_was_dirty = self.dirty;
                self.last_chance = None;
                self.place_entity(pos, point);
                self.finish_stroke();
                if self.entity_index.is_some() {
                    self.panel = Some(Panel::Entity);
                }
            }
        }
        ctx.request_repaint();
    }

    // Use the normal paste ghost so the destination is explicit, and don't
    // overwrite either clipboard when sampling an instance or duplicating.
    fn preview_duplicate(&mut self, key: LevelKey) {
        if self.selection_group.is_none()
            && let Some(rect) = self.selection
        {
            self.capture_selection(rect);
        }
        let Some(group) = &self.selection_group else {
            return;
        };
        let result = self
            .project
            .as_ref()
            .unwrap()
            .refresh_selection_group_geometry(key, group, &self.selection_geometries(key));
        match result {
            Ok(stamp) => {
                self.clear_canvas_target();
                self.stamp = Some(stamp);
            }
            Err(error) => {
                self.status = error.to_string();
                self.status_error = true;
            }
        }
    }

    fn select_context_cells(
        &mut self,
        key: LevelKey,
        index: usize,
        filter: Option<([i32; 2], bool)>,
    ) {
        let project = self.project.as_ref().unwrap();
        let Some(layer) = project.layer(key, index) else {
            return;
        };
        let geometries = self.selection_geometries(key);
        let width = number(layer, "__cWid", 0.) as i32;
        let height = number(layer, "__cHei", 0.) as i32;
        let grid = number(layer, "__gridSize", 16.) as i32;
        let mut rect = [0, 0, width, height];
        let cells = if let Some((start, connected)) = filter {
            let cells = Self::matching_cells(layer, start, connected);
            if cells.is_empty() {
                return;
            }
            let (mut left, mut top, mut right, mut bottom) = (width, height, 0, 0);
            for &[x, y] in &cells {
                left = left.min(x);
                top = top.min(y);
                right = right.max(x);
                bottom = bottom.max(y);
            }
            rect = [left, top, right - left + 1, bottom - top + 1];
            Some(cells)
        } else {
            None
        };
        let regions = json!([{"layerIndex":index,"rect":rect,"geometry":geometries[index],"all":filter.is_none()}]);
        let result = project
            .copy_selection_group_from_regions(key, &regions, rect.map(|v| v * grid))
            .and_then(|mut group| {
                group["originalRects"] = json!([]);
                if let Some(cells) = cells
                    && let Some(entry) = group["layers"].get_mut(0)
                {
                    // The enclosing rectangle can contain holes and unrelated cells.
                    let [left, top, w, h] = rect;
                    let mut mask = vec![false; (w * h) as usize];
                    for [x, y] in cells {
                        mask[((y - top) * w + x - left) as usize] = true;
                    }
                    if let Some(selected) = entry["cellMask"].as_array_mut() {
                        selected.retain(|i| {
                            i.as_u64()
                                .is_some_and(|i| mask.get(i as usize) == Some(&true))
                        });
                    }
                    if let Some(csv) = entry["clipboard"]["intGridCsv"].as_array_mut() {
                        for (cell, keep) in csv.iter_mut().zip(&mask) {
                            if !keep {
                                *cell = 0.into();
                            }
                        }
                    }
                    if let Some(tiles) = entry["clipboard"]["gridTiles"].as_array_mut() {
                        tiles.retain(|tile| {
                            let x = tile["px"][0].as_i64().unwrap_or(0) as i32 / grid;
                            let y = tile["px"][1].as_i64().unwrap_or(0) as i32 / grid;
                            x >= 0 && x < w && y >= 0 && y < h && mask[(y * w + x) as usize]
                        });
                    }
                    return project.refresh_selection_group_geometry(key, &group, &geometries);
                }
                Ok(group)
            });
        match result {
            Ok(group) => {
                self.clear_canvas_target();
                self.switch_layer(index);
                self.set_selection_group(group);
            }
            Err(error) => {
                self.status = error.to_string();
                self.status_error = true;
            }
        }
    }
}
