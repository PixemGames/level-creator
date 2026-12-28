use super::*;
use serde_json::json;

// Marquees contain records for empty layers too. Only actual contents
// identify destination layers, including for the blank cells around them.
pub(super) fn group_writes_layer(group: &Value, layer: &Value) -> bool {
    canvas::values(&group["layers"])
        .iter()
        .any(|entry| entry["layerDefUid"] == layer["layerDefUid"] && entry_has_contents(entry))
}

// Selection groups record the occupied IntGrid cells in cellMask. Checking
// its length avoids scanning every empty cell on each drag preview frame.
fn entry_has_contents(entry: &Value) -> bool {
    [
        &entry["cellMask"],
        &entry["points"],
        &entry["clipboard"]["gridTiles"],
        &entry["clipboard"]["entityInstances"],
    ]
    .into_iter()
    .any(|items| !canvas::values(items).is_empty())
}

fn selected_entity_hit(project: &Project, layer: &Value, entry: &Value, point: [f32; 2]) -> bool {
    let selected = canvas::values(&entry["clipboard"]["entityInstances"]);
    if selected.is_empty() {
        return false;
    }
    let entities = canvas::values(&layer["entityInstances"]);
    let hit = |entity| selection_click::entity_is_over(project, entity, point);

    // Keep small selections and early hits allocation-free.
    let (first, rest) = selected.split_at(selected.len().min(4));
    if first.iter().any(|item| {
        let id = &item["iid"];
        entities.iter().find(|e| &e["iid"] == id).is_some_and(hit)
    }) {
        return true;
    }
    if rest.is_empty() {
        return false;
    }

    // Scan the layer once for the remaining selection. Removing each ID on
    // sight preserves the first-match rule even for duplicate live IDs.
    let mut pending: HashSet<_> = rest.iter().map(|e| &e["iid"]).collect();
    for entity in entities {
        if pending.remove(&entity["iid"]) {
            if hit(entity) {
                return true;
            }
            if pending.is_empty() {
                break;
            }
        }
    }
    false
}

pub(super) fn selection_drag_started(ctx: &egui::Context, press: egui::Pos2) -> bool {
    let page = |point: egui::Pos2| egui::pos2(point.x.trunc(), point.y.trunc());
    let press = page(press);
    ctx.input(|input| {
        // Ignore hover motion both before a batched press and after release.
        let mut down = !input.pointer.primary_pressed();
        for event in &input.events {
            match event {
                egui::Event::PointerButton {
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    ..
                } => down = true,
                egui::Event::PointerButton {
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    ..
                } => break,
                egui::Event::PointerMoved(point) if down && press.distance(page(*point)) >= 10. => {
                    return true;
                }
                _ => {}
            }
        }
        false
    })
}

impl EditorApp {
    pub(super) fn selection_geometries(&self, key: LevelKey) -> Value {
        let Some(project) = &self.project else {
            return json!([]);
        };
        json!(project.level(key).and_then(|l|l["layerInstances"].as_array()).into_iter().flatten().enumerate().map(|(index,layer)|{
            let origin=canvas::layer_to_world(project,key,index,&self.viewport,[0.0,0.0]);let unit=canvas::layer_to_world(project,key,index,&self.viewport,[1.0,0.0]);
            let visible=self.layer_editable(key,index)&&(!self.single_layer||index==self.layer);
            json!({"layerDefUid":layer["layerDefUid"],"origin":origin,"scale":unit[0]-origin[0],"visible":visible})
        }).collect::<Vec<_>>())
    }

    pub(super) fn destination_geometries(&self, key: LevelKey, group: &Value) -> Value {
        let mut geometries = self.selection_geometries(key);
        if group["emptySpace"] == true {
            for geo in geometries.as_array_mut().into_iter().flatten() {
                if !group_writes_layer(group, geo) {
                    geo["visible"] = false.into();
                }
            }
        }
        geometries
    }

    fn selection_smart_layer(&self) -> Option<(LevelKey, usize, f32, f32)> {
        let key = self.selected?;
        let project = self.project.as_ref()?;
        let group = self.selection_group.as_ref()?;
        group["layers"]
            .as_array()?
            .iter()
            .filter(|entry| entry_has_contents(entry))
            .filter_map(|entry| {
                let index = project.level(key)?["layerInstances"]
                    .as_array()?
                    .iter()
                    .position(|l| l["layerDefUid"] == entry["layerDefUid"])?;
                let grid = number(project.layer(key, index)?, "__gridSize", 16.0);
                let a = canvas::layer_to_world(project, key, index, &self.viewport, [0.0; 2]);
                let b = canvas::layer_to_world(project, key, index, &self.viewport, [1.0, 0.0]);
                Some((key, index, grid, b[0] - a[0]))
            })
            .reduce(|best, item| {
                if item.2 * item.3 > best.2 * best.3 {
                    item
                } else {
                    best
                }
            })
    }
    pub(super) fn selection_world_delta(&self, start: [f32; 2], end: [f32; 2]) -> [f64; 2] {
        if !self.grid
            && self
                .selection_group
                .as_ref()
                .is_some_and(ldtk_core::selection_group_is_entity_only)
        {
            return std::array::from_fn(|axis| f64::from((end[axis] - start[axis]).trunc()));
        }
        let Some((key, index, grid, scale)) = self.selection_smart_layer() else {
            return [0.0; 2];
        };
        let project = self.project.as_ref().unwrap();
        let a = canvas::world_to_layer(project, key, index, &self.viewport, start);
        let b = canvas::world_to_layer(project, key, index, &self.viewport, end);
        std::array::from_fn(|axis| {
            f64::from(((b[axis] / grid).floor() - (a[axis] / grid).floor()) * grid * scale)
        })
    }
    pub(super) fn selection_arrow_origin(&self, point: [f32; 2]) -> [f32; 2] {
        if !self.grid
            && self
                .selection_group
                .as_ref()
                .is_some_and(ldtk_core::selection_group_is_entity_only)
        {
            return point;
        }
        let Some((key, index, grid, _)) = self.selection_smart_layer() else {
            return point;
        };
        let project = self.project.as_ref().unwrap();
        let p = canvas::world_to_layer(project, key, index, &self.viewport, point);
        canvas::layer_to_world(
            project,
            key,
            index,
            &self.viewport,
            p.map(|v| ((v / grid).floor() + 0.5) * grid),
        )
    }

    // Only the outgoing layer can fade out when the active layer changes.
    // Ignore empty layer records so a marquee over blank cells stays usable.
    pub(super) fn selection_fades_on_layer_switch(&self) -> bool {
        let (Some(project), Some(key)) = (&self.project, self.selected) else {
            return false;
        };
        let Some(layer) = project.layer_summary(key, self.layer) else {
            return false;
        };
        if self.entity_index.is_none()
            && !self
                .selection_group
                .as_ref()
                .is_some_and(|group| group_writes_layer(group, layer))
        {
            return false;
        }
        layer["layerDefUid"]
            .as_i64()
            .and_then(|uid| project.layer_def(uid))
            .is_some_and(|def| canvas::layer_opacity(layer, def, false) <= 0.)
    }

    pub(super) fn can_drag_selection_at(&self, world: [f32; 2]) -> bool {
        if !self.selection_contains_world(world) {
            return false;
        }
        // A layer switch retains the previous pick. Let a fresh hit on the
        // active layer win over that single pick, but keep group drags intact.
        if self.active_tool() == EditTool::Select
            && let Some(group) = &self.selection_group
            && group["elementCount"] == 1
            && let Some(layer) = self
                .selected
                .and_then(|k| self.project.as_ref()?.layer(k, self.layer))
            && !group_writes_layer(group, layer)
        {
            return self.generic_element_at(world, true).is_none();
        }
        true
    }

    pub(super) fn selection_contains_world(&self, world: [f32; 2]) -> bool {
        let (Some(project), Some(key)) = (&self.project, self.selected) else {
            return false;
        };
        let Some(group) = &self.selection_group else {
            return self.selection.is_some_and(|r| {
                let grid = project
                    .layer(key, self.layer)
                    .map(|l| number(l, "__gridSize", 16.0))
                    .unwrap_or(16.0);
                let p = canvas::world_to_layer(project, key, self.layer, &self.viewport, world);
                p[0] >= r[0] as f32 * grid
                    && p[1] >= r[1] as f32 * grid
                    && p[0] < (r[0] + r[2]) as f32 * grid
                    && p[1] < (r[1] + r[3]) as f32 * grid
            });
        };
        if group["emptySpace"] == true
            && group["originalRects"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|r| {
                    world[0] >= number(r, "leftPx", 0.0)
                        && world[0] <= number(r, "rightPx", 0.0)
                        && world[1] >= number(r, "topPx", 0.0)
                        && world[1] <= number(r, "bottomPx", 0.0)
                })
        {
            return true;
        }
        group["layers"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|entry| {
                let Some(index) = project
                    .level(key)
                    .and_then(|l| l["layerInstances"].as_array())
                    .and_then(|layers| {
                        layers
                            .iter()
                            .position(|l| l["layerDefUid"] == entry["layerDefUid"])
                    })
                else {
                    return false;
                };
                let layer = project.layer(key, index).unwrap();
                if selection_click::clipped_at(project, key, layer, world) {
                    return false;
                }
                let grid = number(layer, "__gridSize", 16.0);
                let p = canvas::world_to_layer(project, key, index, &self.viewport, world);
                let cell = p.map(|v| (v / grid).floor() as i64);
                let left = entry["rect"][0].as_i64().unwrap_or(0);
                let top = entry["rect"][1].as_i64().unwrap_or(0);
                let width = entry["clipboard"]["width"].as_i64().unwrap_or(0);
                let i = (cell[1] - top) * width + cell[0] - left;
                if cell[0] >= left
                    && cell[0] < left + width
                    && entry["cellMask"]
                        .as_array()
                        .is_some_and(|mask| mask.iter().any(|v| v.as_i64() == Some(i)))
                {
                    return true;
                }
                if entry["clipboard"]["gridTiles"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|t| {
                        (t["px"][0].as_f64().unwrap_or(0.0) as f32 / grid).floor() as i64 + left
                            == cell[0]
                            && (t["px"][1].as_f64().unwrap_or(0.0) as f32 / grid).floor() as i64
                                + top
                                == cell[1]
                    })
                {
                    return true;
                }
                if entry["points"].as_array().into_iter().flatten().any(|pt| {
                    pt["value"]["cx"].as_i64() == Some(cell[0])
                        && pt["value"]["cy"].as_i64() == Some(cell[1])
                }) {
                    return true;
                }
                selected_entity_hit(project, layer, entry, p)
            })
    }
    // Paste maps source layers to destination instances by definition UID.
    // Reject the whole operation so a mixed clipboard never pastes partially.
    pub(super) fn group_touches_locked_layer(&self, key: LevelKey, group: &Value) -> bool {
        if self.locked_layers.is_empty() {
            return false;
        }
        let Some(level) = self.project.as_ref().and_then(|p| p.level(key)) else {
            return false;
        };
        canvas::values(&level["layerInstances"])
            .iter()
            .any(|layer| {
                layer["iid"]
                    .as_str()
                    .is_some_and(|iid| self.locked_layers.contains(iid))
                    && group_writes_layer(group, layer)
            })
    }

    fn replace_selection_group(&mut self, group: Value) {
        if let Some(project) = &mut self.project {
            project.selected_cells.get_mut().clear();
        }
        self.selection_group = Some(group);
    }

    pub(super) fn set_selection_group(&mut self, group: Value) {
        self.pick_cycle = None;
        if self
            .selected
            .is_some_and(|key| self.group_touches_locked_layer(key, &group))
        {
            self.clear_canvas_target();
            return;
        }
        if group["elementCount"].as_u64().is_some_and(|n| n > 1) {
            self.entity_index = None;
            if self.panel == Some(Panel::Entity) {
                self.panel = None;
            }
        }
        if group["elementCount"].as_u64() == Some(0) {
            self.selection = None;
            self.selection_group = None;
            return;
        }
        if let Some(layer) = self
            .selected
            .and_then(|k| self.project.as_ref()?.layer(k, self.layer))
        {
            let grid = number(layer, "__gridSize", 16.0);
            if group["geometryAware"] == true {
                let project = self.project.as_ref().unwrap();
                let key = self.selected.unwrap();
                let origin = [
                    group["origin"][0].as_f64().unwrap_or(0.0) as f32,
                    group["origin"][1].as_f64().unwrap_or(0.0) as f32,
                ];
                let a = canvas::world_to_layer(project, key, self.layer, &self.viewport, origin);
                let b = canvas::world_to_layer(
                    project,
                    key,
                    self.layer,
                    &self.viewport,
                    [
                        origin[0] + group["size"][0].as_f64().unwrap_or(0.0) as f32,
                        origin[1] + group["size"][1].as_f64().unwrap_or(0.0) as f32,
                    ],
                );
                self.selection = Some([
                    (a[0] / grid).floor() as i32,
                    (a[1] / grid).floor() as i32,
                    ((b[0] - a[0]) / grid).ceil() as i32,
                    ((b[1] - a[1]) / grid).ceil() as i32,
                ]);
                self.replace_selection_group(group);
                return;
            }
            self.selection = Some([
                ((group["origin"][0].as_f64().unwrap_or(0.0) as f32
                    - number(layer, "__pxTotalOffsetX", 0.0))
                    / grid)
                    .floor() as i32,
                ((group["origin"][1].as_f64().unwrap_or(0.0) as f32
                    - number(layer, "__pxTotalOffsetY", 0.0))
                    / grid)
                    .floor() as i32,
                (group["size"][0].as_f64().unwrap_or(0.0) as f32 / grid).ceil() as i32,
                (group["size"][1].as_f64().unwrap_or(0.0) as f32 / grid).ceil() as i32,
            ]);
        }
        self.replace_selection_group(group);
    }
    fn selectable_layers(&self) -> Vec<usize> {
        let Some(project) = &self.project else {
            return vec![];
        };
        let Some(key) = self.selected else {
            return vec![];
        };
        let Some(level) = project.level(key) else {
            return vec![];
        };
        level["layerInstances"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
            .filter(|(i, l)| {
                let d = l["layerDefUid"]
                    .as_i64()
                    .and_then(|uid| project.layer_def(uid));
                (*i == self.layer
                    || (!self.single_layer
                        && d.is_some_and(|d| d["canSelectWhenInactive"] != false)))
                    && l["__type"] != "AutoLayer"
                    && !self.layer_locked(key, *i)
            })
            .map(|(i, _)| i)
            .collect()
    }

    pub(super) fn capture_selection(&mut self, region: [i32; 4]) {
        self.capture_selection_rectangle(region, false);
    }

    pub(super) fn capture_selection_rectangle(&mut self, region: [i32; 4], append: bool) {
        let Some(key) = self.selected else {
            return;
        };
        let Some(project) = &self.project else {
            return;
        };
        let Some(layer) = project.layer(key, self.layer) else {
            return;
        };
        let grid = number(layer, "__gridSize", 16.0);
        let a = canvas::layer_to_pointer_world(
            project,
            key,
            self.layer,
            &self.viewport,
            [region[0] as f32 * grid, region[1] as f32 * grid],
        );
        let b = canvas::layer_to_pointer_world(
            project,
            key,
            self.layer,
            &self.viewport,
            [
                (region[0] + region[2]) as f32 * grid,
                (region[1] + region[3]) as f32 * grid,
            ],
        );
        let a = a.map(f32::trunc);
        let b = b.map(|v| (v - 1.).trunc());
        let bounds = [
            a[0] as i32,
            a[1] as i32,
            (b[0] - a[0]) as i32 + 1,
            (b[1] - a[1]) as i32 + 1,
        ];
        let geometries = self.selection_geometries(key);
        let regions = json!(
            self.pick_layers(key, self.single_layer)
                .into_iter()
                .filter_map(|index| {
                    let layer = project.layer(key, index)?;
                    if layer["__type"] == "AutoLayer" {
                        return None;
                    }
                    let grid = number(layer, "__gridSize", 16.0);
                    let left = canvas::pointer_to_layer(project, key, index, &self.viewport, a);
                    let right = canvas::pointer_to_layer(project, key, index, &self.viewport, b);
                    let [x,y,end_x,end_y] = canvas::clip_cell_region(project, key, layer, &self.viewport, [
                        (left[0] / grid) as i32,
                        (left[1] / grid) as i32,
                        (right[0] / grid) as i32 + 1,
                        (right[1] / grid) as i32 + 1,
                    ])?;
                    Some(json!({"layerIndex":index,"rect":[x,y,end_x-x,end_y-y],"geometry":geometries[index]}))
                })
                .collect::<Vec<_>>()
        );
        let result = project.copy_selection_group_from_regions(key, &regions, bounds)
            .and_then(|mut group| {
                group["emptySpace"] = self.settings.bool("emptySpaceSelection").into();
                if group["emptySpace"] == false {
                    group["originalRects"] = json!([]);
                }
                // An empty marquee still supplies the bounds for "Create area".
                // Keep it out of the clipboard and out of element selections.
                if group["elementCount"] == 0 && group["emptySpace"] == true {
                    let level = project.level(key).unwrap();
                    group["originalRects"] = json!([{
                        "leftPx": bounds[0].max(0),
                        "rightPx": (bounds[0] + bounds[2] - 1).min(number(level, "pxWid", 0.) as i32 - 1),
                        "topPx": bounds[1].max(0),
                        "bottomPx": (bounds[1] + bounds[3] - 1).min(number(level, "pxHei", 0.) as i32 - 1)
                    }]);
                }
                if append
                    && let Some(previous) = self.selection_group.as_ref()
                    && previous["elementCount"].as_u64().is_some_and(|n| n > 0)
                {
                    if group["elementCount"] == 0 && group["emptySpace"] == false {
                        return Ok(previous.clone());
                    }
                    return project.append_selection_group(key, previous, group, &geometries);
                }
                Ok(group)
            });
        match result {
            Ok(group) => {
                if append && !(group["elementCount"] == 0 && group["emptySpace"] == true) {
                    self.apply_single_marquee_pick(key, &group);
                    self.set_selection_group(group);
                    return;
                }
                if group["elementCount"].as_u64().is_some_and(|n| n > 1) {
                    self.entity_index = None;
                    if self.panel == Some(Panel::Entity) {
                        self.panel = None;
                    }
                }
                self.replace_selection_group(group);
                self.selection = Some(region);
            }
            Err(e) => {
                self.status = e.to_string();
                self.status_error = true;
            }
        }
    }

    pub(super) fn select_all(&mut self) {
        if self.world {
            return;
        }
        let Some(key) = self.selected else {
            return;
        };
        let Some(project) = &self.project else {
            return;
        };
        let level = project.level(key).unwrap();
        let width = number(level, "pxWid", 1.0) as i32;
        let height = number(level, "pxHei", 1.0) as i32;
        let geometries = self.selection_geometries(key);
        let regions=json!(self.selectable_layers().into_iter().map(|index|{
            let layer=project.layer(key,index).unwrap();
            json!({"layerIndex":index,"rect":[0,0,layer["__cWid"],layer["__cHei"]],"geometry":geometries[index],"all":true})
        }).collect::<Vec<_>>());
        match project.copy_selection_group_from_regions(key, &regions, [0, 0, width, height]) {
            Ok(mut group) => {
                if self.selection_group.is_some() && self.panel == Some(Panel::Entity) {
                    self.panel = None;
                    self.entity_index = None;
                }
                let any = group["elementCount"]
                    .as_u64()
                    .is_some_and(|count| count > 0);
                group["emptySpace"] = self.settings.bool("emptySpaceSelection").into();
                group["originalRects"] = if any && group["emptySpace"] == true {
                    json!([{"leftPx":0,"topPx":0,"rightPx":width,"bottomPx":height}])
                } else {
                    json!([])
                };
                self.set_selection_group(group);
                if any {
                    let label = if self.single_layer {
                        "Selected all in layer"
                    } else {
                        "Selected all"
                    };
                    let message = self
                        .repaint
                        .as_ref()
                        .map_or(label, |ctx| locale::tr_ctx(ctx, label));
                    self.notify_quick(message.into());
                } else {
                    self.report_empty_selection();
                }
            }
            Err(e) => {
                self.status = e.to_string();
                self.status_error = true;
            }
        }
    }

    pub(super) fn copy_selection(&mut self, ctx: &egui::Context, cut: bool) {
        let Some(key) = self.selected else {
            return;
        };
        if self.selection_group.is_none()
            && let Some(region) = self.selection
        {
            self.capture_selection(region);
        }
        let Some(group) = self.selection_group.clone() else {
            return;
        };
        if group["elementCount"] == 0 || self.group_touches_locked_layer(key, &group) {
            return;
        }
        let geometries = self.selection_geometries(key);
        let result = if cut {
            self.edit_level_marked("Selection cut", key, |p, history| {
                let value = p.refresh_selection_group_geometry(key, &group, &geometries)?;
                bleep::mark_group(history, p, key, &value, true);
                let links = p.cut_group_for_paste(key, &value)?;
                Ok((value, Some(links)))
            })
        } else {
            self.project.as_ref().and_then(|p| {
                p.refresh_selection_group_geometry(key, &group, &geometries)
                    .map_err(|e| {
                        self.status = e.to_string();
                    })
                    .ok()
                    .map(|value| (value, None))
            })
        };
        if let Some((value, links)) = result {
            self.cut = links.and_then(|links| {
                let movable = canvas::values(&value["layers"]).iter().any(|entry| {
                    !canvas::values(&entry["clipboard"]["entityInstances"]).is_empty()
                        || !canvas::values(&entry["points"]).is_empty()
                });
                movable.then_some(LocalCut {
                    action: self.history.latest_action_id(false)?,
                    pending: true,
                    links: Arc::new(links),
                })
            });
            ctx.copy_text(value.to_string());
            self.clipboard = Some(value);
            if cut {
                // Removing an instance can shift its neighbor into the same index.
                self.clear_canvas_target();
            }
        }
    }

    pub(super) fn start_paste(&mut self) {
        if let (Some(key), Some(value)) = (self.selected, &self.clipboard)
            && (self.layer_locked(key, self.layer) || self.group_touches_locked_layer(key, value))
        {
            self.stamp = None;
            self.report_locked_layer();
            return;
        }
        self.stamp = self.clipboard.clone();
    }

    pub(super) fn pending_cut(&self) -> Option<&Arc<ldtk_core::CutLinks>> {
        self.cut
            .as_ref()
            .filter(|cut| cut.pending)
            .map(|cut| &cut.links)
    }

    pub(super) fn paste_at(&mut self, cell: [i32; 2]) {
        let Some(key) = self.selected else {
            return;
        };
        let Some(value) = self.stamp.clone().or_else(|| self.clipboard.clone()) else {
            return;
        };
        if self.layer_locked(key, self.layer) || self.group_touches_locked_layer(key, &value) {
            self.report_locked_layer();
            return;
        }
        // Never trust a cut flag from the OS clipboard. Only the first successful
        // paste of the editor's current cut may reuse instance identities and path slots.
        let cut = self
            .pending_cut()
            .filter(|_| self.clipboard.as_ref() == Some(&value))
            .cloned();
        let index = self.layer;
        let flips = self.flips;
        let stack = self.tile_stacking;
        let Some(layer) = self.project.as_ref().and_then(|p| p.layer(key, index)) else {
            return;
        };
        let grid = number(layer, "__gridSize", 16.0) as i32;
        let project = self.project.as_ref().unwrap();
        let origin = canvas::layer_to_world(
            project,
            key,
            index,
            &self.viewport,
            [cell[0] as f32 * grid as f32, cell[1] as f32 * grid as f32],
        )
        .map(f64::from);
        let geometries = self.destination_geometries(key, &value);
        let result = self.edit_level_marked("Selection pasted", key, |p, history| {
            if value["type"] == "SelectionGroup" {
                let group = if let Some(links) = &cut {
                    links.paste(p, key, &value, origin, &geometries, stack)?
                } else {
                    p.paste_selection_group_with_geometry(
                        key,
                        &value,
                        origin,
                        &geometries,
                        false,
                        false,
                        stack,
                    )?
                };
                bleep::mark_group(history, p, key, &group, true);
                Ok(Some(group))
            } else {
                p.paste_region(
                    key,
                    index,
                    &value,
                    cell[0],
                    cell[1],
                    flips & 1 != 0,
                    flips & 2 != 0,
                    stack,
                )?;
                p.rebuild_auto_layers(key)?;
                Ok(None)
            }
        });
        if let Some(Some(group)) = result {
            if cut.is_some() {
                self.cut = None;
            }
            self.set_selection_group(group);
        }
    }

    pub(super) fn delete_selection(&mut self) {
        let Some(key) = self.selected else {
            return;
        };
        if self.selection_group.is_none()
            && let Some(region) = self.selection
        {
            self.capture_selection(region);
        }
        let clear_selection = if let Some(group) = self.selection_group.clone() {
            if self.group_touches_locked_layer(key, &group) {
                return;
            }
            // An empty marquee only needs deselecting. Avoid a document edit
            // and a misleading deletion notice when no contents were picked.
            group["elementCount"] == 0
                || self
                    .edit_level_marked("Selection deleted", key, |p, history| {
                        bleep::mark_group(history, p, key, &group, true);
                        p.delete_selection_group(key, &group)
                    })
                    .is_some()
        } else if let Some(index) = self.entity_index {
            let layer = self.layer;
            if !self.layer_editable(key, layer) {
                return;
            }
            self.edit_level_marked("Entity deleted", key, |p, history| {
                if let Some(entity) = p
                    .layer(key, layer)
                    .and_then(|l| l["entityInstances"].get(index))
                {
                    history.mark_entity_change(p, key, layer, entity);
                }
                p.remove_entity_with_references(key, layer, index)
            }) == Some(true)
        } else {
            false
        };
        if clear_selection {
            self.pick_cycle = None;
            self.selection = None;
            self.selection_group = None;
            self.entity_index = None;
            if self.panel == Some(Panel::Entity) {
                self.panel = None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn select_actors(count: usize) -> (EditorApp, LevelKey) {
        let mut project = Project::new();
        let key = project.level_keys()[0];
        project.resize_level(key, 2048, 1280, 0, 0).unwrap();
        project.add_layer("Actors", "Entities", 16).unwrap();
        let def = project.add_entity_def("Actor", 16, 16).unwrap();
        project.json["defs"]["entities"][0]["pivotX"] = json!(0.5);
        project.json["defs"]["entities"][0]["pivotY"] = json!(0.5);
        project.add_entity(key, 0, def, 16, 16).unwrap();
        let actors = project.layer_mut(key, 0).unwrap()["entityInstances"]
            .as_array_mut()
            .unwrap();
        for i in 1..count {
            let mut actor = actors[0].clone();
            actor["iid"] = json!(format!("actor-{i}"));
            actor["px"] = json!([i % 64 * 32 + 16, i / 64 * 32 + 16]);
            actors.push(actor);
        }
        project.refresh_derived_data().unwrap();
        let mut app = EditorApp::empty();
        app.set_project(project);
        app.settings.value["emptySpaceSelection"] = json!(false);
        app.select_all();
        assert_eq!(app.selection_group.as_ref().unwrap()["elementCount"], count);
        (app, key)
    }

    #[test]
    fn cut_path_without_its_owner_can_retry_and_undo_as_one_edit() {
        let ctx = egui::Context::default();
        let mut p = Project::new();
        let key = p.level_keys()[0];
        p.resize_level(key, 128, 64, 0, 0).unwrap();
        p.add_layer("Actors", "Entities", 16).unwrap();
        let actor = p.add_entity_def("Actor", 16, 16).unwrap();
        let path = p
            .add_field_definition(Some(actor), "Path", "Point", true)
            .unwrap();
        p.add_entity(key, 0, actor, 80, 48).unwrap();
        let owner = p.layer(key, 0).unwrap()["entityInstances"][0]["iid"]
            .as_str()
            .unwrap()
            .to_owned();
        p.set_field_value(
            key,
            Some(&owner),
            path,
            json!([{"cx":0,"cy":0},{"cx":1,"cy":0}]),
        )
        .unwrap();
        let mut app = EditorApp::empty();
        app.set_project(p);
        app.world = false;
        app.capture_selection([0, 0, 2, 1]);
        app.copy_selection(&ctx, true);
        let cut = app.project.as_ref().unwrap().json.clone();
        app.toggle_layer_visibility(key, 0, false);
        app.undo_action(false);
        assert!(app.pending_cut().is_some());
        app.undo_action(false);
        assert!(app.pending_cut().is_none());
        app.undo_action(true);
        assert!(app.pending_cut().is_some());
        app.paste_at([7, 0]);
        assert!(app.pending_cut().is_some());
        assert_eq!(app.project.as_ref().unwrap().json, cut);
        app.paste_at([2, 0]);
        assert!(app.pending_cut().is_none());
        assert_eq!(app.selection_group.as_ref().unwrap()["elementCount"], 2);
        assert_eq!(
            app.project.as_ref().unwrap().layer(key, 0).unwrap()["entityInstances"][0]["fieldInstances"]
                [0]["__value"],
            json!([{"cx":2,"cy":0},{"cx":3,"cy":0}])
        );
        app.undo_action(false);
        assert_eq!(app.project.as_ref().unwrap().json, cut);
        app.undo_action(false);
        // Replaying an already completed cut must not re-arm it.
        app.undo_action(true);
        assert!(app.pending_cut().is_none());
        app.undo_action(false);
        app.capture_selection([0, 0, 2, 1]);
        app.copy_selection(&ctx, true);
        app.undo_action(false);
        assert!(app.pending_cut().is_none());
        app.paste_at([2, 0]);
        assert_eq!(
            app.selection_group.as_ref().unwrap()["layers"][0]["points"][1]["arrayIndex"],
            2
        );
    }

    #[test]
    fn redo_mixed_cut_restores_repeated_point_slots_and_linked_entity_ids_once() {
        let ctx = egui::Context::default();
        let mut p = Project::new();
        let key = p.level_keys()[0];
        p.add_layer("Actors", "Entities", 16).unwrap();
        let actor = p.add_entity_def("Actor", 16, 16).unwrap();
        let path = p
            .add_field_definition(Some(actor), "Path", "Point", true)
            .unwrap();
        let link = p
            .add_field_definition(Some(actor), "Link", "EntityRef", false)
            .unwrap();
        for x in [120, 8, 24] {
            p.add_entity(key, 0, actor, x, 8).unwrap();
        }
        let ids: Vec<_> = p
            .iter_entities()
            .map(|e| e.entity["iid"].as_str().unwrap().to_owned())
            .collect();
        let points = |xs: [i32; 5]| json!(xs.map(|cx| json!({"cx":cx,"cy":0})));
        p.set_field_value(key, Some(&ids[0]), path, points([7, 0, 0, 5, 6]))
            .unwrap();
        p.set_field_value(key, Some(&ids[1]), link, json!(ids[2]))
            .unwrap();
        // The path owner stays outside the marquee and points into the selection.
        p.set_field_value(key, Some(&ids[0]), link, json!(ids[1]))
            .unwrap();
        let mut app = EditorApp::empty();
        app.set_project(p);
        app.world = false;
        app.capture_selection([0, 0, 2, 1]);
        app.copy_selection(&ctx, true);
        app.undo_action(false);
        app.undo_action(true);
        app.paste_at([2, 0]);
        let layer = app.project.as_ref().unwrap().layer(key, 0).unwrap();
        let entities = canvas::values(&layer["entityInstances"]);
        assert_eq!(
            entities[0]["fieldInstances"][0]["__value"],
            points([7, 2, 2, 5, 6])
        );
        assert_eq!(entities[1]["iid"], ids[1]);
        assert_eq!(entities[2]["iid"], ids[2]);
        assert_eq!(
            entities[0]["fieldInstances"][1]["__value"]["entityIid"],
            ids[1]
        );
        assert_eq!(
            entities[1]["fieldInstances"][1]["__value"]["entityIid"],
            ids[2]
        );
        app.paste_at([4, 0]);
        let layer = app.project.as_ref().unwrap().layer(key, 0).unwrap();
        let entities = canvas::values(&layer["entityInstances"]);
        assert_ne!(entities[3]["iid"], ids[1]);
        assert_ne!(entities[4]["iid"], ids[2]);
        assert_eq!(
            entities[0]["fieldInstances"][1]["__value"]["entityIid"],
            ids[1]
        );
        assert_eq!(
            entities[3]["fieldInstances"][1]["__value"]["entityIid"],
            entities[4]["iid"]
        );
    }

    #[test]
    fn selection_hit_resolves_the_first_live_instance_after_reordering() {
        let (mut app, key) = select_actors(10);
        let project = app.project.as_mut().unwrap();
        let layer = project.layer_mut(key, 0).unwrap();
        layer["visible"] = json!(false);
        let actors = layer["entityInstances"].as_array_mut().unwrap();
        // A later duplicate at the old position must not shadow the first match.
        actors.push(actors[7].clone());
        actors[7]["px"] = json!([240, 80]);
        actors.swap(7, 1);
        actors[8]["iid"] = json!("not-selected");
        assert!(app.can_drag_selection_at([240., 80.]));
        assert!(!app.can_drag_selection_at([240., 16.]));
        assert!(!app.can_drag_selection_at([272., 16.]));
        app.project.as_mut().unwrap().json["defs"]["entities"][0]["hollow"] = json!(true);
        assert!(!app.can_drag_selection_at([240., 80.]));
        assert!(app.can_drag_selection_at([248., 80.]));
    }

    #[test]
    #[ignore = "large selection hover and drag hit-test benchmark"]
    fn benchmark_multi_entity_selection_hits() {
        use std::time::{Duration, Instant};
        let (app, _) = select_actors(2_000);
        for (label, point, hit) in [
            ("first", [16., 16.], true),
            ("last", [496., 1008.], true),
            ("empty", [16., 1200.], false),
        ] {
            let mut times = [Duration::ZERO; 5];
            for sample in &mut times {
                let start = Instant::now();
                assert_eq!(app.can_drag_selection_at(std::hint::black_box(point)), hit);
                *sample = start.elapsed();
            }
            times.sort_unstable();
            eprintln!(
                "Selection hit {label}: median {:?}; samples {times:?}",
                times[2]
            );
        }
    }

    #[test]
    fn select_all_includes_hidden_layers_except_inactive_protected_layers() {
        let mut project = Project::new();
        let key = project.level_keys()[0];
        project.add_layer("Ground", "IntGrid", 16).unwrap();
        let actor_layer = project.add_layer("Actors", "Entities", 16).unwrap();
        let actor = project.add_entity_def("Actor", 16, 16).unwrap();
        project.add_entity(key, 0, actor, 24, 24).unwrap();
        project.paint_int_grid(key, 1, 1, 1, 1).unwrap();
        project.layer_mut(key, 0).unwrap()["visible"] = false.into();
        let mut app = EditorApp::empty();
        app.set_project(project);
        app.layer = 1;

        app.select_all();
        assert_eq!(app.selection_group.as_ref().unwrap()["elementCount"], 2);
        assert_eq!(app.quick_notification.as_ref().unwrap().0, "Selected all");

        app.details = false;
        app.select_all();
        assert_eq!(app.selection_group.as_ref().unwrap()["elementCount"], 2);

        app.single_layer = true;
        app.select_all();
        assert_eq!(app.selection_group.as_ref().unwrap()["elementCount"], 1);
        assert_eq!(
            app.quick_notification.as_ref().unwrap().0,
            "Selected all in layer"
        );
        app.single_layer = false;

        let project = app.project.as_mut().unwrap();
        let definition = project.json["defs"]["layers"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|definition| definition["uid"] == actor_layer)
            .unwrap();
        definition["canSelectWhenInactive"] = false.into();
        app.select_all();
        assert_eq!(app.selection_group.as_ref().unwrap()["elementCount"], 1);
    }

    #[test]
    fn select_all_reports_an_empty_level_without_creating_an_empty_space_selection() {
        let mut project = Project::new();
        project.add_layer("Ground", "IntGrid", 16).unwrap();
        let mut app = EditorApp::empty();
        app.set_project(project);
        app.settings.value["emptySpaceSelection"] = true.into();

        app.world = true;
        app.select_all();
        assert!(app.canvas_notices.is_empty());
        app.world = false;

        app.select_all();
        assert!(app.selection.is_none());
        assert!(app.selection_group.is_none());
        assert!(matches!(
            app.canvas_notices.last().map(|entry| &entry.notice),
            Some(notifications::CanvasNotice::NothingToSelect)
        ));
    }

    #[test]
    fn select_all_uses_full_level_extent_and_respects_empty_space_selection() {
        let mut project = Project::new();
        project.add_layer("Actors", "Entities", 16).unwrap();
        let uid = project.add_entity_def("Actor", 16, 16).unwrap();
        let key = project.level_keys()[0];
        project.add_entity(key, 0, uid, 32, 32).unwrap();
        let level = project.level(key).unwrap();
        let expected = json!([{
            "leftPx":0,"topPx":0,"rightPx":level["pxWid"],"bottomPx":level["pxHei"]
        }]);
        let mut app = EditorApp::empty();
        app.set_project(project);
        app.settings.value["emptySpaceSelection"] = true.into();
        app.select_all();
        assert_eq!(
            app.selection_group.as_ref().unwrap()["originalRects"],
            expected
        );

        app.settings.value["emptySpaceSelection"] = false.into();
        app.select_all();
        let group = app.selection_group.as_ref().unwrap();
        assert_eq!(group["originalRects"], json!([]));
        assert_eq!(group["elementCount"], 1);
        app.capture_selection([0, 0, 6, 6]);
        assert_eq!(
            app.selection_group.as_ref().unwrap()["originalRects"],
            json!([])
        );
    }

    #[test]
    fn preview_154_entity_only_selection_moves_freely_when_grid_is_hidden() {
        let mut p = Project::new();
        p.add_layer("Actors12", "Entities", 12).unwrap();
        p.add_layer("Actors16", "Entities", 16).unwrap();
        let def = p.add_entity_def("Actor", 16, 16).unwrap();
        let key = p.level_keys()[0];
        p.add_entity(key, 0, def, 32, 32).unwrap();
        p.add_entity(key, 1, def, 32, 32).unwrap();
        let mut app = EditorApp::empty();
        app.set_project(p);
        app.grid = false;
        app.capture_selection([0, 0, 6, 6]);
        assert_eq!(app.selection_group.as_ref().unwrap()["elementCount"], 2);
        assert_eq!(app.selection_world_delta([32., 32.], [51., 35.]), [19., 3.]);
        app.gesture = Some(tools::Gesture::SelectionMove {
            pick_on_click: false,
            region: [0, 0, 6, 6],
            press: egui::Pos2::ZERO,
            start: [0, 0],
            end: [0, 0],
            copy: false,
            world_start: [32., 32.],
            world_end: [51., 35.],
            moved: true,
        });
        app.finish_gesture();
        for layer in 0..2 {
            assert_eq!(
                app.project.as_ref().unwrap().layer(key, layer).unwrap()["entityInstances"][0]["px"],
                json!([51, 35])
            );
        }
        app.undo_action(false);
        for layer in 0..2 {
            assert_eq!(
                app.project.as_ref().unwrap().layer(key, layer).unwrap()["entityInstances"][0]["px"],
                json!([32, 32])
            );
        }
    }

    #[test]
    fn preview_154_mixed_entity_and_grid_selection_still_snaps_when_grid_is_hidden() {
        let mut p = Project::new();
        let grid = p.add_layer("Ground", "IntGrid", 16).unwrap();
        p.add_layer("Actors", "Entities", 16).unwrap();
        let def = p.add_entity_def("Actor", 16, 16).unwrap();
        let key = p.level_keys()[0];
        p.add_entity(key, 0, def, 32, 32).unwrap();
        let grid_index = p.level(key).unwrap()["layerInstances"]
            .as_array()
            .unwrap()
            .iter()
            .position(|l| l["layerDefUid"] == grid)
            .unwrap();
        p.paint_int_grid(key, grid_index, 2, 2, 1).unwrap();
        let mut app = EditorApp::empty();
        app.set_project(p);
        app.grid = false;
        app.capture_selection([0, 0, 6, 6]);
        assert!(!ldtk_core::selection_group_is_entity_only(
            app.selection_group.as_ref().unwrap()
        ));
        assert_eq!(app.selection_world_delta([32., 32.], [51., 35.]), [16., 0.]);
    }

    #[test]
    fn empty_larger_grid_layer_never_changes_selection_movement_grid() {
        let mut p = Project::new();
        p.add_layer("EmptyLarge", "IntGrid", 64).unwrap();
        let fine = p.add_layer("Fine", "IntGrid", 16).unwrap();
        let key = p.level_keys()[0];
        let index = p.level(key).unwrap()["layerInstances"]
            .as_array()
            .unwrap()
            .iter()
            .position(|l| l["layerDefUid"] == fine)
            .unwrap();
        p.paint_int_grid(key, index, 0, 0, 1).unwrap();
        let mut app = EditorApp::empty();
        app.set_project(p);
        app.layer = index;
        app.capture_selection([0, 0, 4, 1]);
        assert_eq!(
            app.selection_world_delta([1.0, 1.0], [17.0, 1.0]),
            [16.0, 0.0]
        );
    }
}
