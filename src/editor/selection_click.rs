//! Source single-element picking and selection, shared by Alt-click and tiny rectangles.
use super::*;
use serde_json::json;

pub(super) fn entity_is_over(project: &Project, entity: &Value, local: [f32; 2]) -> bool {
    entity_hit(project, entity, local) == EntityHit::Direct
}

#[derive(PartialEq)]
enum EntityHit {
    Outside,
    Interior,
    Direct,
}

fn entity_hit(project: &Project, entity: &Value, local: [f32; 2]) -> EntityHit {
    let Some(def) = project.json["defs"]["entities"]
        .as_array()
        .and_then(|defs| defs.iter().find(|d| d["uid"] == entity["defUid"]))
    else {
        return EntityHit::Outside;
    };
    let local = local.map(f32::trunc);
    let w = number(entity, "width", 16.);
    let h = number(entity, "height", 16.);
    let x = entity["px"][0].as_f64().unwrap_or(0.) as f32;
    let y = entity["px"][1].as_f64().unwrap_or(0.) as f32;
    if (local[0] - x).abs() > w + 8. || (local[1] - y).abs() > h + 8. {
        return EntityHit::Outside;
    }
    let pivot = [number(def, "pivotX", 0.), number(def, "pivotY", 0.)];
    let left = (x - w * pivot[0] + 0.5).floor();
    let top = (y - h * pivot[1] + 0.5).floor();
    let hollow = def["hollow"] == true;
    let classify = |inside: &dyn Fn(f32) -> bool| {
        if hollow && inside(-4.) {
            EntityHit::Interior
        } else if inside(if hollow { 4. } else { 3. }) {
            EntityHit::Direct
        } else {
            EntityHit::Outside
        }
    };
    if def["renderMode"] == "Ellipse" {
        let dx2 = (local[0] - (x + (0.5 - pivot[0]) * w + 0.5).floor()).powi(2);
        let dy2 = (local[1] - (y + (0.5 - pivot[1]) * h + 0.5).floor()).powi(2);
        let inside = |pad: f32| {
            let rx2 = (w * 0.5 + pad).powi(2);
            let ry2 = (h * 0.5 + pad).powi(2);
            dx2 * ry2 + dy2 * rx2 <= rx2 * ry2
        };
        classify(&inside)
    } else {
        let inside = |pad: f32| {
            local[0] >= left - pad
                && local[0] <= left + w + pad
                && local[1] >= top - pad
                && local[1] <= top + h + pad
        };
        classify(&inside)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Element {
    Grid,
    Entity(usize),
    Point {
        entity: usize,
        field: i64,
        index: usize,
    },
}
pub(super) fn tiles_at_cell(layer: &Value, cell: [i32; 2]) -> impl Iterator<Item = &Value> {
    let grid = number(layer, "__gridSize", 16.) as i64;
    let px = cell.map(|axis| i64::from(axis) * grid);
    layer["gridTiles"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(move |tile| {
            tile["px"][0].as_i64() == Some(px[0]) && tile["px"][1].as_i64() == Some(px[1])
        })
}

pub(super) fn tile_stack_label(ctx: &egui::Context, layer: &Value, cell: [i32; 2]) -> String {
    let tiles = tiles_at_cell(layer, cell)
        .filter_map(|tile| tile["t"].as_i64())
        .map(|id| id.to_string())
        .collect::<Vec<_>>();
    let (format, key) = if tiles.len() == 1 {
        ("Tile {id}", "id")
    } else {
        ("Tiles {ids}", "ids")
    };
    locale::format_ctx(ctx, format, &[(key, &tiles.join(", "))])
}

pub(super) fn cell_at(
    project: &Project,
    key: LevelKey,
    index: usize,
    viewport: &Viewport,
    point: [f32; 2],
) -> ([f32; 2], [i32; 2]) {
    let pos = canvas::pointer_to_layer(project, key, index, viewport, point);
    let grid = project
        .layer(key, index)
        .map_or(16., |l| number(l, "__gridSize", 16.).max(1.));
    (pos, pos.map(|p| (p / grid).floor() as i32))
}

pub(super) fn layer_hit(
    project: &Project,
    layer: &Value,
    local: [f32; 2],
    cell: [i32; 2],
) -> Option<Element> {
    let mut top = None;
    visit_hits(project, layer, local, cell, |element, interior| {
        if !interior {
            top = Some(element);
        }
    });
    top
}

// Traverse in paint order. Ordinary picking only keeps the frontmost element.
pub(super) fn visit_hits(
    project: &Project,
    layer: &Value,
    local: [f32; 2],
    cell: [i32; 2],
    mut emit: impl FnMut(Element, bool),
) {
    match text(layer, "__type", "") {
        "IntGrid" => {
            let width = number(layer, "__cWid", 0.) as i32;
            let height = number(layer, "__cHei", 0.) as i32;
            if cell[0] >= 0
                && cell[1] >= 0
                && cell[0] < width
                && cell[1] < height
                && layer["intGridCsv"][(cell[0] + cell[1] * width) as usize]
                    .as_i64()
                    .unwrap_or(0)
                    > 0
            {
                emit(Element::Grid, false);
            }
        }
        "Tiles" => {
            if tiles_at_cell(layer, cell).next().is_some() {
                emit(Element::Grid, false);
            }
        }
        "Entities" => {
            let def = layer["layerDefUid"]
                .as_i64()
                .and_then(|uid| project.layer_def(uid))
                .unwrap_or(&Value::Null);
            for index in canvas::entity_display_order(layer, def) {
                let entity = &layer["entityInstances"][index];
                let hit = entity_hit(project, entity, local);
                if hit != EntityHit::Outside {
                    emit(Element::Entity(index), hit == EntityHit::Interior);
                }
                if hit != EntityHit::Direct {
                    for field in entity["fieldInstances"].as_array().into_iter().flatten() {
                        let values = match field["__type"].as_str() {
                            Some("Point") => std::slice::from_ref(&field["__value"]),
                            Some("Array<Point>") => field["__value"]
                                .as_array()
                                .map(Vec::as_slice)
                                .unwrap_or_default(),
                            _ => continue,
                        };
                        for (point, value) in values.iter().enumerate() {
                            if value["cx"].as_i64() == Some(i64::from(cell[0]))
                                && value["cy"].as_i64() == Some(i64::from(cell[1]))
                                && let Some(uid) = field["defUid"].as_i64()
                            {
                                emit(
                                    Element::Point {
                                        entity: index,
                                        field: uid,
                                        index: point,
                                    },
                                    false,
                                );
                            }
                        }
                    }
                }
            }
        }
        _ => {}
    }
}

impl EditorApp {
    pub(super) fn generic_element_at(
        &self,
        world: [f32; 2],
        active_only: bool,
    ) -> Option<(usize, [i32; 2], Element)> {
        let key = self.selected?;
        let project = self.project.as_ref()?;
        self.pick_layers(key, active_only)
            .into_iter()
            .find_map(|index| {
                let layer = project.layer(key, index)?;
                let (local, cell) =
                    cell_at(project, key, index, &self.viewport, world.map(f32::round));
                layer_hit(project, layer, local, cell).map(|element| (index, cell, element))
            })
    }
    pub(super) fn pick_layers(&self, key: LevelKey, active_only: bool) -> Vec<usize> {
        self.pick_layers_from(key, active_only, self.layer)
    }

    pub(super) fn pick_layers_from(
        &self,
        key: LevelKey,
        active_only: bool,
        origin: usize,
    ) -> Vec<usize> {
        let Some(project) = self.project.as_ref() else {
            return vec![];
        };
        let Some(level) = project.level(key) else {
            return vec![];
        };
        let layers = canvas::values(&level["layerInstances"]);
        let mut order = project.json["defs"]["layers"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|d| layers.iter().position(|l| l["layerDefUid"] == d["uid"]))
            .filter(|index| !active_only || *index == self.layer)
            .collect::<Vec<_>>();
        if (self.single_layer || self.active_tool() == EditTool::Select)
            && let Some(pos) = order.iter().position(|i| *i == origin)
        {
            let active = order.remove(pos);
            order.insert(0, active);
        }
        order.retain(|&index| {
            let layer = &layers[index];
            let Some(uid) = layer["layerDefUid"].as_i64() else {
                return false;
            };
            let Some(def) = project.layer_def(uid) else {
                return false;
            };
            self.layer_editable(key, index)
                && (index == origin || def["canSelectWhenInactive"] != false)
                && canvas::layer_opacity(layer, def, index == self.layer) > 0.
        });
        order
    }

    pub(super) fn element_selection_group(
        &self,
        project: &Project,
        key: LevelKey,
        layer_index: usize,
        cell: [i32; 2],
        element: Element,
    ) -> ldtk_core::Result<Value> {
        let layer = project.layer(key, layer_index).unwrap();
        let grid = number(layer, "__gridSize", 16.);
        let mut capture_cell = cell;
        let mut local_min = [cell[0] as f32 * grid, cell[1] as f32 * grid];
        let mut local_max = [local_min[0] + grid, local_min[1] + grid];
        if let Element::Entity(index) = element {
            let e = &layer["entityInstances"][index];
            let w = number(e, "width", 16.);
            let h = number(e, "height", 16.);
            let px = [
                e["px"][0].as_f64().unwrap_or(0.) as f32,
                e["px"][1].as_f64().unwrap_or(0.) as f32,
            ];
            let pivot = [
                e["__pivot"][0].as_f64().unwrap_or(0.) as f32,
                e["__pivot"][1].as_f64().unwrap_or(0.) as f32,
            ];
            capture_cell = std::array::from_fn(|i| {
                ((px[i] - f32::from(pivot[i] == 1.)) / grid).trunc() as i32
            });
            local_min = [
                (px[0] - w * pivot[0] + 0.5).floor(),
                (px[1] - h * pivot[1] + 0.5).floor(),
            ];
            local_max = [local_min[0] + w, local_min[1] + h];
        }
        let a = canvas::layer_to_world(project, key, layer_index, &self.viewport, local_min);
        let b = canvas::layer_to_world(project, key, layer_index, &self.viewport, local_max);
        let bounds = [
            a[0].floor() as i32,
            a[1].floor() as i32,
            (b[0] - a[0]).ceil().max(1.) as i32,
            (b[1] - a[1]).ceil().max(1.) as i32,
        ];
        let geometries = self.selection_geometries(key);
        let regions = json!([{"layerIndex":layer_index,"rect":[capture_cell[0],capture_cell[1],1,1],"geometry":geometries[layer_index]}]);
        project
            .copy_selection_group_from_regions(key, &regions, bounds)
            .and_then(|mut group| {
                let entry = &mut group["layers"][0];
                match element {
                    Element::Grid => {
                        entry["points"] = json!([]);
                    }
                    Element::Entity(index) => {
                        let mut entity = layer["entityInstances"][index].clone();
                        entity["px"] = json!([
                            entity["px"][0].as_i64().unwrap_or(0)
                                - i64::from(capture_cell[0]) * grid as i64,
                            entity["px"][1].as_i64().unwrap_or(0)
                                - i64::from(capture_cell[1]) * grid as i64
                        ]);
                        entry["clipboard"]["entityInstances"] = json!([entity]);
                        entry["points"] = json!([]);
                    }
                    Element::Point {
                        entity,
                        field,
                        index,
                    } => {
                        let owner = &layer["entityInstances"][entity];
                        entry["clipboard"]["entityInstances"] = json!([]);
                        entry["points"]
                            .as_array_mut()
                            .expect("selection points")
                            .retain(|p| {
                                p["entityIid"] == owner["iid"]
                                    && p["fieldDefUid"] == field
                                    && p["arrayIndex"] == index
                            });
                    }
                }
                group["originalRects"] = json!([]);
                group["emptySpace"] = json!(false);
                project.refresh_selection_group_geometry(key, &group, &geometries)
            })
    }

    pub(super) fn select_element_at(
        &mut self,
        world: [f32; 2],
        copy: bool,
        press: Option<egui::Pos2>,
    ) -> bool {
        self.select_element_with_options(world, copy, press, false)
    }

    pub(super) fn sample_map_brush(&mut self, world: [f32; 2]) -> bool {
        let Some(key) = self.selected else {
            return false;
        };
        let Some((layer, cell, element)) = self.generic_element_at(world, self.single_layer) else {
            return false;
        };
        if !self.apply_element_pick(key, layer, cell, element, false) {
            return false;
        }
        self.set_edit_tool(EditTool::Brush);
        self.bleep_selected_element(key, layer, cell, element);
        true
    }

    pub(super) fn append_element_at(&mut self, world: [f32; 2]) {
        self.select_element_with_options(world, false, None, true);
    }

    fn select_element_with_options(
        &mut self,
        world: [f32; 2],
        copy: bool,
        press: Option<egui::Pos2>,
        append: bool,
    ) -> bool {
        let (Some(key), Some(project)) = (self.selected, &self.project) else {
            return false;
        };
        let Some((layer_index, cell, element)) = self.generic_element_at(
            world,
            self.single_layer && (!append || self.active_tool() == EditTool::Select),
        ) else {
            if append && self.active_tool() == EditTool::Select {
                return false;
            }
            self.selection = None;
            self.selection_group = None;
            self.entity_index = None;
            self.chain_entity = None;
            if self.panel == Some(Panel::Entity) {
                self.panel = None;
            }
            return false;
        };
        let result = self
            .element_selection_group(project, key, layer_index, cell, element)
            .and_then(|group| {
                if append
                    && let Some(previous) = self.selection_group.as_ref()
                    && previous["elementCount"].as_u64().is_some_and(|n| n > 0)
                {
                    return project.append_selection_group(
                        key,
                        previous,
                        group,
                        &self.selection_geometries(key),
                    );
                }
                Ok(group)
            });
        let group = match result {
            Ok(group) => group,
            Err(e) => {
                self.status = e.to_string();
                self.status_error = true;
                return true;
            }
        };
        if group["elementCount"].as_u64().is_some_and(|n| n > 1) {
            self.chain_entity = None;
            self.set_selection_group(group);
            return true;
        }
        self.apply_element_pick(key, layer_index, cell, element, true);
        self.set_selection_group(group);
        if let Some(press) = press {
            let region = self.selection.unwrap_or([cell[0], cell[1], 1, 1]);
            self.begin_selection_move(key, region, cell, world, press, copy);
        }
        self.bleep_selected_element(key, layer_index, cell, element);
        true
    }

    pub(super) fn first_selected_element(
        &self,
        key: LevelKey,
        group: &Value,
    ) -> Option<(usize, [i32; 2], Element)> {
        self.project.as_ref().and_then(|project| {
            let layers = project.level(key)?["layerInstances"].as_array()?;
            group["layers"].as_array()?.iter().find_map(|entry| {
                let index = layers
                    .iter()
                    .position(|layer| layer["layerDefUid"] == entry["layerDefUid"])?;
                let rect = &entry["rect"];
                let clip = &entry["clipboard"];
                let [x, y] = [rect[0].as_i64()? as i32, rect[1].as_i64()? as i32];
                let entity_index = |iid: &Value| {
                    layers[index]["entityInstances"]
                        .as_array()?
                        .iter()
                        .position(|entity| entity["iid"] == *iid)
                };
                if let Some(i) = entry["cellMask"][0].as_i64() {
                    let width = clip["width"].as_i64()?;
                    return Some((
                        index,
                        [x + (i % width) as i32, y + (i / width) as i32],
                        Element::Grid,
                    ));
                }
                if let Some(px) = clip["gridTiles"][0]["px"].as_array() {
                    let grid = clip["gridSize"].as_i64()?;
                    return Some((
                        index,
                        [
                            x + (px[0].as_i64()? / grid) as i32,
                            y + (px[1].as_i64()? / grid) as i32,
                        ],
                        Element::Grid,
                    ));
                }
                if let Some(entity) = entity_index(&clip["entityInstances"][0]["iid"]) {
                    return Some((index, [x, y], Element::Entity(entity)));
                }
                let p = &entry["points"][0];
                let value = &p["value"];
                let cell = [value["cx"].as_i64()? as i32, value["cy"].as_i64()? as i32];
                let element = Element::Point {
                    entity: entity_index(&p["entityIid"])?,
                    field: p["fieldDefUid"].as_i64()?,
                    index: p["arrayIndex"].as_u64()? as usize,
                };
                Some((index, cell, element))
            })
        })
    }

    pub(super) fn apply_single_marquee_pick(&mut self, key: LevelKey, group: &Value) {
        if group["elementCount"] != 1 {
            return;
        }
        let Some((index, cell, element)) = self.first_selected_element(key, group) else {
            return;
        };
        self.apply_element_pick(key, index, cell, element, true);
        self.bleep_selected_element(key, index, cell, element);
    }

    pub(super) fn apply_element_pick(
        &mut self,
        key: LevelKey,
        layer_index: usize,
        cell: [i32; 2],
        element: Element,
        select_instance: bool,
    ) -> bool {
        let layer = self
            .project
            .as_ref()
            .unwrap()
            .layer(key, layer_index)
            .unwrap();
        if self.layer != layer_index {
            self.quick_notification = Some(notifications::layer_notification(layer));
            self.layer = layer_index;
        }
        self.entity_index = None;
        self.chain_entity = None;
        match element {
            Element::Grid => {
                if layer["__type"] == "IntGrid" {
                    let width = number(layer, "__cWid", 1.) as i32;
                    self.int_value = layer["intGridCsv"][(cell[0] + cell[1] * width) as usize]
                        .as_i64()
                        .unwrap_or(0) as i32;
                } else if let Some(tile) = tiles_at_cell(layer, cell).last() {
                    let uid = layer["__tilesetDefUid"].as_i64().unwrap_or(-1);
                    let id = tile["t"].as_i64().unwrap_or(0) as i32;
                    let flips = tile["f"].as_i64().unwrap_or(0) as i32;
                    let ctx = self.repaint.clone();
                    if let Some(ctx) = &ctx {
                        self.restore_canvas_atlas_memory(ctx, uid);
                    }
                    let current = self.selected_tile_ids_for(uid);
                    let saved =
                        self.project
                            .as_ref()
                            .filter(|_| select_instance)
                            .and_then(|project| {
                                let saved =
                                    library::saved_selection_for(project.tileset(uid)?, id)?;
                                let ids = library::saved_selection_ids(saved);
                                (!ids.iter().any(|id| current.contains(id)))
                                    .then_some((ids, saved["mode"] == "Random"))
                            });
                    let (ids, random) = saved.unwrap_or_else(|| (vec![id], self.random_tiles));
                    if !self.set_atlas_selection(uid, ids) {
                        return false;
                    }
                    self.random_tiles = random;
                    self.flips = flips;
                    if let Some(ctx) = &ctx {
                        self.remember_canvas_atlas_memory(ctx, uid);
                        palette_popout::request_focus(ctx, uid, false);
                    }
                }
                if self.panel == Some(Panel::Entity) {
                    self.panel = None;
                }
            }
            Element::Entity(index) | Element::Point { entity: index, .. } => {
                self.entity_uid = layer["entityInstances"][index]["defUid"].as_i64();
                self.entity_index = select_instance.then_some(index);
                self.panel = select_instance.then_some(Panel::Entity);
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const K: LevelKey = LevelKey {
        world: None,
        level: 0,
    };
    fn app(project: Project) -> EditorApp {
        let mut app = EditorApp::empty();
        app.set_project(project);
        app.fit = false;
        app
    }
    #[test]
    fn copying_an_entity_by_drag_moves_the_inspector_to_the_duplicate() {
        let mut project = Project::new();
        project.add_layer("Actors", "Entities", 16).unwrap();
        let uid = project.add_entity_def("Actor", 16, 16).unwrap();
        let gid = project
            .add_field_definition(Some(uid), "gid", "String", false)
            .unwrap();
        project.add_entity(K, 0, uid, 40, 40).unwrap();
        let iid = project.layer(K, 0).unwrap()["entityInstances"][0]["iid"]
            .as_str()
            .unwrap()
            .to_owned();
        project
            .set_field_editor_value(K, Some(&iid), gid, json!("eve"))
            .unwrap();
        let mut app = app(project);
        app.grid = false;
        assert!(app.select_element_at([40., 40.], true, Some(egui::Pos2::ZERO)));
        let Some(tools::Gesture::SelectionMove {
            world_end, moved, ..
        }) = &mut app.gesture
        else {
            panic!("copy drag did not start");
        };
        *world_end = [72., 56.];
        *moved = true;
        app.finish_gesture();

        let entities = &app.project.as_ref().unwrap().layer(K, 0).unwrap()["entityInstances"];
        assert_eq!(entities[0]["px"], json!([40, 40]));
        assert_eq!(entities[1]["px"], json!([72, 56]));
        assert_ne!(entities[0]["iid"], entities[1]["iid"]);
        assert_eq!(entities[0]["fieldInstances"][0]["__value"], "eve");
        assert_eq!(entities[1]["fieldInstances"], entities[0]["fieldInstances"]);
        assert_eq!(app.panel, Some(Panel::Entity));
        assert_eq!(app.entity_index, Some(1));

        app.delete_selection();
        assert_eq!(app.panel, None);
        assert_eq!(app.entity_index, None);
        let entities = &app.project.as_ref().unwrap().layer(K, 0).unwrap()["entityInstances"];
        assert_eq!(entities.as_array().unwrap().len(), 1);
        assert_eq!(entities[0]["px"], json!([40, 40]));
    }

    #[test]
    fn alt_pick_top_layer_creates_a_group_that_drags_and_deletes() {
        let mut p = Project::new();
        p.add_layer("Bottom", "IntGrid", 16).unwrap();
        p.add_layer("Top", "IntGrid", 16).unwrap();
        p.paint_int_grid(K, 0, 0, 0, 1).unwrap();
        p.paint_int_grid(K, 1, 0, 0, 1).unwrap();
        let mut a = app(p);
        a.set_edit_tool(EditTool::Brush);
        a.layer = 1;
        assert!(a.select_element_at([4., 4.], false, Some(egui::Pos2::ZERO)));
        assert_eq!(a.layer, 0);
        assert_eq!(a.selection_group.as_ref().unwrap()["elementCount"], 1);
        assert_eq!(
            a.selection_group.as_ref().unwrap()["originalRects"],
            json!([])
        );
        assert_eq!(a.int_value, 1);
        if let Some(tools::Gesture::SelectionMove {
            world_end, moved, ..
        }) = &mut a.gesture
        {
            *world_end = [36., 4.];
            *moved = true;
        } else {
            panic!("single pick must immediately start selection movement");
        }
        a.finish_gesture();
        assert_eq!(
            a.project.as_ref().unwrap().layer(K, 0).unwrap()["intGridCsv"][2],
            1
        );
        a.delete_selection();
        assert_eq!(
            a.project.as_ref().unwrap().layer(K, 0).unwrap()["intGridCsv"][2],
            0
        );
        assert_eq!(
            a.project.as_ref().unwrap().layer(K, 1).unwrap()["intGridCsv"][0],
            1
        );
    }
    #[test]
    fn entity_click_selects_only_last_hit_even_when_pivots_share_a_cell() {
        let mut p = Project::new();
        p.add_layer("Entities", "Entities", 16).unwrap();
        let def = p.add_entity_def("Actor", 64, 64).unwrap();
        p.update_entity_definition(def, &json!({"pivotX":0.,"pivotY":0.}))
            .unwrap();
        p.add_entity(K, 0, def, 0, 0).unwrap();
        p.add_entity(K, 0, def, 0, 0).unwrap();
        let expected = p.layer(K, 0).unwrap()["entityInstances"][1]["iid"].clone();
        let mut a = app(p);
        assert!(a.select_element_at([40., 40.], false, None));
        let g = a.selection_group.as_ref().unwrap();
        assert_eq!(g["elementCount"], 1);
        assert_eq!(
            g["layers"][0]["clipboard"]["entityInstances"][0]["iid"],
            expected
        );
        assert_eq!(
            g["layers"][0]["clipboard"]["entityInstances"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        assert!(g["layers"][0]["points"].as_array().unwrap().is_empty());
        assert_eq!(a.entity_index, Some(1));
        assert!(a.panel == Some(Panel::Entity));
        a.delete_selection();
        assert_eq!(
            a.project.as_ref().unwrap().layer(K, 0).unwrap()["entityInstances"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
    }
    #[test]
    fn a_later_owners_point_wins_over_an_earlier_body_and_selects_only_that_point() {
        let mut p = Project::new();
        p.add_layer("Entities", "Entities", 16).unwrap();
        let def = p.add_entity_def("Actor", 32, 32).unwrap();
        p.update_entity_definition(def, &json!({"pivotX":0.,"pivotY":0.}))
            .unwrap();
        let field = p
            .add_field_definition(Some(def), "Target", "Point", false)
            .unwrap();
        p.add_entity(K, 0, def, 0, 0).unwrap();
        p.add_entity(K, 0, def, 80, 80).unwrap();
        let id = p.layer(K, 0).unwrap()["entityInstances"][1]["iid"]
            .as_str()
            .unwrap()
            .to_owned();
        p.set_field_value(K, Some(&id), field, json!({"cx":1,"cy":1}))
            .unwrap();
        let mut a = app(p);
        assert!(a.select_element_at([20., 20.], false, None));
        let g = a.selection_group.as_ref().unwrap();
        assert_eq!(g["elementCount"], 1);
        assert!(
            g["layers"][0]["clipboard"]["entityInstances"]
                .as_array()
                .unwrap()
                .is_empty()
        );
        assert_eq!(g["layers"][0]["points"][0]["entityIid"], id);
        assert_eq!(a.entity_index, Some(1));
        assert!(a.panel == Some(Panel::Entity));
        a.delete_selection();
        let entities = &a.project.as_ref().unwrap().layer(K, 0).unwrap()["entityInstances"];
        assert_eq!(entities.as_array().unwrap().len(), 2);
        assert!(entities[1]["fieldInstances"][0]["__value"].is_null());
    }
    #[test]
    fn picking_from_another_atlas_preserves_the_sample_when_its_palette_opens() {
        let mut project = Project::new();
        let art = project.add_layer("Art", "Tiles", 16).unwrap();
        let other = project.add_layer("Other", "Tiles", 16).unwrap();
        let atlas = project
            .add_tileset(std::path::Path::new("art.png"), 16, 64, 32)
            .unwrap();
        let other_atlas = project
            .add_tileset(std::path::Path::new("other.png"), 16, 64, 32)
            .unwrap();
        project.assign_tileset(art, atlas).unwrap();
        project.assign_tileset(other, other_atlas).unwrap();
        project
            .update_tileset_definition(
                atlas,
                &json!({"savedSelections":[{"ids":[1,2],"mode":"Random"}]}),
            )
            .unwrap();
        let layers = project.level(K).unwrap()["layerInstances"]
            .as_array()
            .unwrap();
        let art_index = layers
            .iter()
            .position(|layer| layer["layerDefUid"] == art)
            .unwrap();
        let other_index = layers
            .iter()
            .position(|layer| layer["layerDefUid"] == other)
            .unwrap();
        project
            .paint_tile(K, art_index, 0, 0, 1, [16, 0], 3, false)
            .unwrap();
        let mut app = app(project);
        let ctx = egui::Context::default();
        app.repaint = Some(ctx.clone());
        app.layer = other_index;
        app.restore_canvas_atlas_memory(&ctx, other_atlas);
        assert!(app.set_atlas_selection(other_atlas, vec![1]));
        app.remember_canvas_atlas_memory(&ctx, other_atlas);
        assert!(app.select_element_at([4., 4.], false, None));
        assert!(matches!(&app.quick_notification, Some((label, Some(_), _)) if label == "Art"));
        assert_eq!(app.layer, art_index);
        app.restore_canvas_atlas_memory(&ctx, atlas);
        assert_eq!(app.selected_tile_ids_for(atlas), [1, 2]);
        assert!(app.random_tiles);
        assert_eq!(app.flips, 3);
        assert_eq!(palette_popout::take_focus(&ctx, atlas), Some(false));
        app.restore_canvas_atlas_memory(&ctx, other_atlas);
        assert_eq!(app.selected_tile_ids_for(other_atlas), [1]);
        app.restore_canvas_atlas_memory(&ctx, atlas);
        assert_eq!(app.selected_tile_ids_for(atlas), [1, 2]);
    }

    #[test]
    fn tile_pick_restores_saved_brush_mode_flips_and_selects_one_stacked_cell() {
        let mut p = Project::new();
        let layer = p.add_layer("Art", "Tiles", 16).unwrap();
        let ts = p
            .add_tileset(std::path::Path::new("art.png"), 16, 64, 32)
            .unwrap();
        p.assign_tileset(layer, ts).unwrap();
        p.json["defs"]["tilesets"][0]["savedSelections"] = json!([{"ids":[1,2],"mode":"Random"}]);
        p.paint_tile(K, 0, 0, 0, 0, [0, 0], 0, false).unwrap();
        p.paint_tile_stacked(K, 0, 0, 0, 1, [16, 0], 3, false, true)
            .unwrap();
        let mut a = app(p);
        a.set_atlas_selection(ts, vec![3]);
        assert!(a.select_element_at([4., 4.], false, None));
        assert_eq!(a.selected_tile_ids_for(ts), vec![1, 2]);
        assert!(a.random_tiles);
        assert_eq!(a.flips, 3);
        let g = a.selection_group.as_ref().unwrap();
        assert_eq!(g["elementCount"], 1);
        assert_eq!(
            g["layers"][0]["clipboard"]["gridTiles"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
        assert!(a.select_element_at([4., 4.], true, Some(egui::Pos2::ZERO)));
        assert_eq!(
            a.selected_tile_ids_for(ts),
            vec![1],
            "source does not recall a saved group which already intersects the brush"
        );
        if let Some(tools::Gesture::SelectionMove {
            world_end,
            moved,
            copy,
            ..
        }) = &mut a.gesture
        {
            assert!(*copy);
            *world_end = [36., 4.];
            *moved = true;
        } else {
            panic!("copy gesture missing");
        }
        a.finish_gesture();
        assert_eq!(
            a.project.as_ref().unwrap().layer(K, 0).unwrap()["gridTiles"]
                .as_array()
                .unwrap()
                .len(),
            4
        );
    }
    #[test]
    fn inactive_filters_and_single_layer_priority_match_source() {
        let mut p = Project::new();
        p.add_layer("Bottom", "IntGrid", 16).unwrap();
        let top = p.add_layer("Top", "IntGrid", 16).unwrap();
        p.paint_int_grid(K, 0, 0, 0, 1).unwrap();
        p.paint_int_grid(K, 1, 0, 0, 1).unwrap();
        let mut a = app(p);
        a.layer = 1;
        a.single_layer = true;
        assert!(a.select_element_at([4., 4.], false, None));
        assert_eq!(a.layer, 1);
        a.project
            .as_mut()
            .unwrap()
            .paint_int_grid(K, 1, 0, 0, 0)
            .unwrap();
        assert!(!a.select_element_at([4., 4.], false, None));
        assert_eq!(
            a.layer, 1,
            "single-layer mode does not fall back to another layer"
        );
        a.single_layer = false;
        assert!(a.select_element_at([4., 4.], false, None));
        assert_eq!(a.layer, 0);
        a.layer = 1;
        a.project.as_mut().unwrap().json["defs"]["layers"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|d| d["uid"] == top)
            .unwrap()["canSelectWhenInactive"] = json!(false);
        assert!(!a.select_element_at([4., 4.], false, None));
        let def = a.project.as_mut().unwrap().json["defs"]["layers"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|d| d["uid"] == top)
            .unwrap();
        def["canSelectWhenInactive"] = json!(true);
        def["inactiveOpacity"] = json!(0.);
        assert!(!a.select_element_at([4., 4.], false, None));
        a.layer = 0;
        a.details = false;
        assert!(!a.select_element_at([4., 4.], false, None));
    }
    fn map_input(app: &mut EditorApp, ctx: &egui::Context, events: Vec<egui::Event>) {
        let rect = Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(512., 512.));
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(rect),
                events,
                ..Default::default()
            },
            |ctx| {
                app.shortcuts(ctx);
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE)
                    .show(ctx, |ui| {
                        let (rect, response) =
                            ui.allocate_exact_size(rect.size(), Sense::click_and_drag());
                        app.canvas_input(ctx, rect, &response);
                    });
            },
        );
    }

    fn tap_key(app: &mut EditorApp, ctx: &egui::Context, key: Key) {
        for pressed in [true, false] {
            map_input(
                app,
                ctx,
                vec![egui::Event::Key {
                    key,
                    physical_key: Some(key),
                    pressed,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }],
            );
        }
    }

    fn map_click(app: &mut EditorApp, ctx: &egui::Context, pos: egui::Pos2) {
        map_input(app, ctx, vec![egui::Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            map_input(
                app,
                ctx,
                vec![egui::Event::PointerButton {
                    pos,
                    pressed,
                    button: egui::PointerButton::Primary,
                    modifiers: egui::Modifiers::NONE,
                }],
            );
        }
    }

    #[test]
    fn map_eyedropper_samples_the_playing_pond_then_paints_its_base_tile() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("examples/original/Animated_Tiles_Molten_Spring.ldtk");
        let mut app = app(Project::load(&path).unwrap());
        let ctx = egui::Context::default();
        app.repaint = Some(ctx.clone());
        app.viewport = Viewport {
            center: [0., 0.],
            zoom: 1.,
        };
        app.switch_layer(0);
        let project = app.project.as_ref().unwrap();
        let atlas = project.layer(K, 0).unwrap()["__tilesetDefUid"]
            .as_i64()
            .unwrap();
        let tileset = project.tileset(atlas).unwrap();
        let image_path = path
            .parent()
            .unwrap()
            .join(tileset["relPath"].as_str().unwrap());
        let pond_tile = 172;
        let lava_tile = 196;
        assert!(app.set_atlas_selection(atlas, vec![lava_tile]));
        let image = image::open(&image_path).unwrap().into_rgba8();
        let width = image.width() as f32;
        let height = image.height() as f32;
        let pond_frame_uv = |frame: u32| egui::pos2((32 + frame * 8) as f32 / width, 112. / height);
        app.assets
            .store_file_image(&ctx, &image_path, image)
            .unwrap();
        let texture = app.assets.texture(&ctx, &image_path).unwrap().id();
        let pond = egui::pos2(276., 324.);
        let adjacent = pond - egui::vec2(8., 0.);
        let water_uv = |app: &mut EditorApp, time, pos: egui::Pos2| {
            let rect = Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(512., 512.));
            let output = ctx.run(
                egui::RawInput {
                    time: Some(time),
                    screen_rect: Some(rect),
                    ..Default::default()
                },
                |ctx| {
                    app.draw_project_canvas(
                        ctx,
                        &ctx.layer_painter(egui::LayerId::background()),
                        rect,
                        K,
                    );
                },
            );
            output
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    egui::Shape::Mesh(mesh) if mesh.texture_id == texture => {
                        Some(mesh.vertices.as_chunks::<4>().0)
                    }
                    _ => None,
                })
                .flatten()
                .rfind(|quad| Rect::from_two_pos(quad[0].pos, quad[3].pos).contains(pos))
                .expect("visible spring tile")[0]
                .uv
        };
        app.set_tile_animation_preview(&ctx, true);
        // Each pond frame lasts 180 ms. Sample while the second tile is visible.
        assert_eq!(water_uv(&mut app, 0.2, pond), pond_frame_uv(1));
        let original = app.project.as_ref().unwrap().layer(K, 0).unwrap()["gridTiles"].clone();
        tap_key(&mut app, &ctx, Key::I);
        map_click(&mut app, &ctx, pond);
        assert_eq!(app.active_tool(), EditTool::Brush);
        assert_eq!(app.selected_tile_ids_for(atlas), [pond_tile]);
        assert_eq!(
            app.project.as_ref().unwrap().layer(K, 0).unwrap()["gridTiles"],
            original
        );
        assert!(!app.dirty && !app.history.can_undo());
        map_click(&mut app, &ctx, adjacent);
        let layer = app.project.as_ref().unwrap().layer(K, 0).unwrap();
        let tile = tiles_at_cell(layer, [1, 8])
            .last()
            .expect("new tile next to pond");
        assert_eq!(
            (&tile["t"], &tile["src"]),
            (&json!(pond_tile), &json!([32, 112]))
        );
        assert!(app.history.can_undo());
        for point in [pond, adjacent] {
            assert_eq!(water_uv(&mut app, 0.5, point), pond_frame_uv(2));
        }
        app.set_tile_animation_preview(&ctx, false);
        for point in [pond, adjacent] {
            assert_eq!(water_uv(&mut app, 0.6, point), pond_frame_uv(0));
        }
    }

    #[test]
    fn map_eyedropper_empty_click_then_escape_preserves_the_current_brush() {
        let mut project = Project::new();
        project.add_layer("Grid", "IntGrid", 16).unwrap();
        let mut app = app(project);
        app.edit_tool = EditTool::Brush;
        let ctx = egui::Context::default();
        app.viewport = Viewport {
            center: [0., 0.],
            zoom: 1.,
        };
        let empty = egui::pos2(280., 280.);
        tap_key(&mut app, &ctx, Key::I);
        map_click(&mut app, &ctx, empty);
        assert!(app.picking_map_brush);
        assert!(!app.dirty && !app.history.can_undo());
        tap_key(&mut app, &ctx, Key::Escape);
        map_click(&mut app, &ctx, empty);
        assert!(app.dirty && app.history.can_undo());
    }

    #[test]
    fn map_eyedropper_respects_panel_and_world_shortcut_scope() {
        let mut project = Project::new();
        project.add_layer("Grid", "IntGrid", 16).unwrap();
        let mut app = app(project);
        let ctx = egui::Context::default();

        tap_key(&mut app, &ctx, Key::I);
        assert!(app.picking_map_brush);
        app.show_panel(Some(Panel::Tilesets));
        tap_key(&mut app, &ctx, Key::I);
        assert!(!app.picking_map_brush);
        app.dismiss_panel();
        app.set_world_view(true);
        tap_key(&mut app, &ctx, Key::I);
        assert!(!app.picking_map_brush);
    }

    #[test]
    fn native_alt_pointer_press_then_drag_moves_the_picked_cell() {
        let mut p = Project::new();
        p.add_layer("Grid", "IntGrid", 16).unwrap();
        p.paint_int_grid(K, 0, 0, 0, 1).unwrap();
        let mut a = app(p);
        a.set_edit_tool(EditTool::Brush);
        a.viewport.center = [0., 0.];
        a.viewport.zoom = 1.;
        let ctx = egui::Context::default();
        let modifiers = egui::Modifiers {
            alt: true,
            ..Default::default()
        };
        let start = egui::pos2(260., 260.);
        let end = egui::pos2(292., 260.);
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            pressed,
            button: egui::PointerButton::Primary,
            modifiers,
        };
        for events in [
            vec![egui::Event::PointerMoved(start)],
            vec![button(start, true)],
            vec![egui::Event::PointerMoved(end)],
            vec![button(end, false)],
        ] {
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(512., 512.),
                    )),
                    events,
                    modifiers,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default()
                        .frame(egui::Frame::NONE)
                        .show(ctx, |ui| {
                            let (rect, response) = ui.allocate_exact_size(
                                egui::vec2(512., 512.),
                                Sense::click_and_drag(),
                            );
                            a.canvas_input(ctx, rect, &response);
                        });
                },
            );
        }
        assert_eq!(
            a.project.as_ref().unwrap().layer(K, 0).unwrap()["intGridCsv"][0],
            0
        );
        assert_eq!(
            a.project.as_ref().unwrap().layer(K, 0).unwrap()["intGridCsv"][2],
            1
        );
        assert!(a.selection_group.is_some());
    }
    #[test]
    fn hollow_and_ellipse_shapes_hit_edges_instead_of_their_bounding_box() {
        let mut p = Project::new();
        p.add_layer("Entities", "Entities", 16).unwrap();
        let def = p.add_entity_def("Ring", 64, 64).unwrap();
        p.update_entity_definition(def, &json!({"pivotX":0.,"pivotY":0.}))
            .unwrap();
        p.add_entity(K, 0, def, 0, 0).unwrap();
        let d = p.json["defs"]["entities"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|d| d["uid"] == def)
            .unwrap();
        d["renderMode"] = json!("Ellipse");
        d["hollow"] = json!(true);
        let entity = &p.layer(K, 0).unwrap()["entityInstances"][0];
        assert!(!entity_is_over(&p, entity, [32., 32.]));
        assert!(!entity_is_over(&p, entity, [0., 0.]));
        assert!(entity_is_over(&p, entity, [-2., 32.]));
    }
}

#[cfg(test)]
mod preview_154_sort_tests {
    use super::*;
    #[test]
    fn entity_depth_order_drives_render_order_and_hit_testing() {
        let mut p = Project::new();
        let layer_uid = p.add_layer("Actors", "Entities", 16).unwrap();
        let actor = p.add_entity_def("Actor", 64, 64).unwrap();
        p.update_entity_definition(actor, &json!({"pivotX":0.,"pivotY":0.}))
            .unwrap();
        let key = p.level_keys()[0];
        p.add_entity(key, 0, actor, 0, 16).unwrap();
        p.add_entity(key, 0, actor, 0, 0).unwrap();
        for (sort, expected) in [("Manual", 1), ("YAscending", 0), ("YDescending", 1)] {
            p.update_layer_properties(layer_uid, &json!({"entityDepthSorting":sort}))
                .unwrap();
            let layer = p.layer(key, 0).unwrap();
            let order = canvas::entity_display_order(layer, p.layer_def(layer_uid).unwrap());
            assert_eq!(order.last().copied(), Some(expected));
            assert_eq!(hit_entity(&p, layer, [32., 32.]).unwrap().0, expected);
            assert!(
                matches!(layer_hit(&p, layer, [32., 32.], [2, 2]), Some(Element::Entity(i)) if i == expected)
            );
        }
    }
}
