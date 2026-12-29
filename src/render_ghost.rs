use super::*;
use std::{cell::OnceCell, collections::HashMap};

fn array_index(point: &Value) -> usize {
    point["arrayIndex"].as_u64().unwrap_or(0) as usize
}

#[derive(Default)]
struct PointOwner<'a> {
    source: Option<&'a Value>,
    moved: Option<Value>,
    points: Vec<&'a Value>,
    selected: OnceCell<HashSet<(&'a Value, usize)>>,
}

impl PointOwner<'_> {
    fn contains(&self, field_uid: &Value, index: usize) -> bool {
        if let [p] = self.points.as_slice() {
            return &p["fieldDefUid"] == field_uid && array_index(p) == index;
        }
        self.selected
            .get_or_init(|| {
                self.points
                    .iter()
                    .map(|p| (&p["fieldDefUid"], array_index(p)))
                    .collect()
            })
            .contains(&(field_uid, index))
    }
}

/// Keep draw order separate from owner lookup. Interleaved paths can overlap,
/// and a clipboard may contain points without their owning entities.
pub(super) struct GhostPoints<'a> {
    points: &'a [Value],
    owners: HashMap<&'a Value, PointOwner<'a>>,
}

impl<'a> GhostPoints<'a> {
    pub(super) fn new(layer: &'a Value, points: &'a [Value]) -> Self {
        let mut owners = HashMap::<_, PointOwner>::new();
        for p in points {
            owners.entry(&p["entityIid"]).or_default().points.push(p);
        }
        let mut missing = owners.len();
        let entities = values(&layer["entityInstances"]);
        if missing == 1 {
            let (iid, owner) = owners.iter_mut().next().unwrap();
            owner.source = entities.iter().find(|entity| entity["iid"] == **iid);
        } else if missing > 1 {
            for entity in entities {
                if let Some(owner) = owners.get_mut(&entity["iid"])
                    && owner.source.is_none()
                {
                    owner.source = Some(entity);
                    missing -= 1;
                    if missing == 0 {
                        break;
                    }
                }
            }
        }
        Self { points, owners }
    }

    pub(super) fn remap_entity(&self, entity: &mut Value, remap: impl Fn(&Value) -> Value) {
        let Some(owner) = self.owners.get(&entity["iid"]) else {
            return;
        };
        let Some(fields) = entity
            .get_mut("fieldInstances")
            .and_then(Value::as_array_mut)
        else {
            return;
        };
        for point in &owner.points {
            let Some(field) = fields
                .iter_mut()
                .find(|f| f["defUid"] == point["fieldDefUid"])
            else {
                continue;
            };
            if field["__type"] == "Array<Point>" {
                if let Some(value) = field["__value"].get_mut(array_index(point)) {
                    *value = remap(&point["value"]);
                }
            } else {
                field["__value"] = remap(&point["value"]);
            }
        }
    }

    pub(super) fn remember_moved(&mut self, entity: Value) {
        if !self.points.is_empty()
            && entity["iid"].is_string()
            && let Some(owner) = self.owners.get_mut(&entity["iid"])
        {
            owner.moved = Some(entity);
        }
    }

    pub(super) fn draw(
        &self,
        scene: &Scene<'_, '_>,
        painter: &Painter,
        transform: Transform,
        grid: f32,
        mode: GhostMode,
        remap: impl Fn(&Value) -> Value,
    ) {
        for point in self.points {
            let owner = &self.owners[&point["entityIid"]];
            let Some(entity) = owner.source else { continue };
            let Some(def) = scene.scene_index.definition(entity) else {
                continue;
            };
            let Some(field) = values(&def["fieldDefs"])
                .iter()
                .find(|f| f["uid"] == point["fieldDefUid"])
            else {
                continue;
            };
            scene.ghost_point(
                painter, entity, def, field, point, owner, transform, grid, mode, &remap,
            );
        }
    }
}

impl Scene<'_, '_> {
    pub(super) fn hovered_entity_cursor(
        &mut self,
        painter: &Painter,
        entity: &Value,
        transform: Transform,
        ui_scale: f32,
    ) {
        let Some(def) = self.scene_index.definition(entity) else {
            return;
        };
        let bounds = entities::entity_bounds(entity, def);
        let rect = self.screen(transform.rect(bounds));
        let scale = self.view.zoom * transform.scale;
        let bevel = 3. * scale;
        let outer = rect.expand(bevel);
        let points = match text(def, "renderMode", "Rectangle") {
            "Ellipse" | "Cross" => {
                let segments = if bounds.width() <= 32. && bounds.height() <= 32. {
                    24
                } else {
                    // Heaps uses ceil(radiusY * 3.14 / 2) for automatic segments.
                    ((bounds.height() * 0.5 + 3.) * 1.57).ceil().min(4096.) as usize
                };
                let radius = outer.size() * 0.5;
                (0..segments)
                    .map(|i| {
                        let angle = i as f32 * std::f32::consts::TAU / segments as f32;
                        outer.center() + egui::vec2(angle.cos(), angle.sin()) * radius
                    })
                    .collect()
            }
            _ => {
                let b = egui::vec2(bevel, 0.);
                let v = egui::vec2(0., bevel);
                vec![
                    outer.left_top() + b,
                    outer.right_top() - b,
                    outer.right_top() + v,
                    outer.right_bottom() - v,
                    outer.right_bottom() - b,
                    outer.left_bottom() + b,
                    outer.left_bottom() - v,
                    outer.left_top() + v,
                ]
            }
        };
        let mut path = egui::epaint::tessellator::Path::default();
        path.add_line_loop(&points);
        let mut outline = Mesh::default();
        // The source cursor uses a hard-edged world-pixel stroke.
        path.stroke_closed(0., &Stroke::new(scale, theme::ACCENT).into(), &mut outline);
        painter.add(egui::Shape::mesh(outline));

        let label = crate::app::definition_names::label(def, "");
        let color = self.smart_color(entity, def);
        hover_label(
            painter,
            rect.center_top() - egui::vec2(0., bevel + 2.),
            label,
            color,
            ui_scale,
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn ghost_tiles(
        &mut self,
        painter: &Painter,
        layer: &Value,
        def: &Value,
        tiles: &[Value],
        transform: Transform,
        grid: f32,
        mode: GhostMode,
        flip_mask: i64,
        remap_axis: impl Fn(usize, f32) -> f32,
    ) {
        let Some(atlas) = layer["__tilesetDefUid"]
            .as_i64()
            .and_then(|uid| self.project.tileset(uid))
        else {
            return;
        };
        let Some(texture) = self.texture(atlas) else {
            return;
        };
        let tile_size = number(atlas, "tileGridSize", grid);
        let brush = mode == GhostMode::Brush;
        let size = if brush {
            tile_size * transform.scale
        } else {
            tile_size
        };
        let adjustment = if brush {
            let step = grid * (tile_size / grid).round().max(1.) * transform.scale;
            ["tilePivotX", "tilePivotY"].map(|key| {
                let pivot = number(def, key, 0.);
                [-pivot * size, step - (1. - pivot) * size]
            })
        } else {
            [[0., grid * transform.scale - size]; 2]
        };
        let screen_size: [f32; 2] = self.canvas.size().into();
        let center: [f32; 2] =
            std::array::from_fn(|axis| self.projection_origin[axis] + screen_size[axis] * 0.5);
        let edges = |axis: usize, px: &[Value], flips: i64| {
            let flipped = flips & (1 << axis) != 0;
            let pixel = px.get(axis).and_then(Value::as_f64).unwrap_or(0.) as f32;
            let local = remap_axis(axis, pixel);
            // The previous JSON round trip represented non-finite coordinates as null.
            let local = if local.is_finite() { local } else { 0. };
            let mut anchor = transform.origin[axis] + local * transform.scale;
            if brush || flipped {
                anchor += adjustment[axis][usize::from(flipped)];
            }
            [anchor, anchor + size]
                .map(|value| center[axis] + (value - self.view.center[axis]) * self.view.zoom)
        };
        let clip = painter.clip_rect();
        let image_size = texture.size_vec2();
        let mut mesh = Mesh::with_texture(texture.id());
        for tile in tiles {
            let flips = tile["f"].as_i64().unwrap_or(0) ^ flip_mask;
            let px = values(tile_anchor(tile));
            let [left, right] = edges(0, px, flips);
            if !(left <= clip.right() && clip.left() <= right) {
                continue;
            }
            let [top, bottom] = edges(1, px, flips);
            if !(top <= clip.bottom() && clip.top() <= bottom) {
                continue;
            }
            let dst = Rect::from_min_max(egui::pos2(left, top), egui::pos2(right, bottom));
            let uv = tile_uv(
                pair(&tile["src"], [0.; 2]),
                [tile_size; 2],
                image_size.into(),
                flips,
            );
            mesh.add_rect_with_uv(
                dst,
                Rect::from_min_max(uv[0].into(), uv[1].into()),
                Color32::WHITE,
            );
        }
        painter.add(egui::Shape::mesh(mesh));
    }
    pub(super) fn ghost_entity_links(
        &self,
        painter: &Painter,
        entity: &Value,
        def: &Value,
        origin_transform: Transform,
        transform: Transform,
        grid: f32,
    ) {
        let origin = self.point(origin_transform.point(entities::point_origin(entity, def, grid)));
        let color = lighten(self.smart_color(entity, def), 0.5);
        for field in values(&def["fieldDefs"]) {
            let mode = text(field, "editorDisplayMode", "");
            if !matches!(mode, "PointStar" | "PointPath" | "PointPathLoop") {
                continue;
            }
            let value = fields::field_value(entity, field);
            let items = if field["isArray"] == true {
                values(&value)
            } else {
                std::slice::from_ref(value.as_ref())
            };
            let count = if mode == "PointPath" { 1 } else { items.len() };
            for point in items.iter().take(count) {
                if point.is_null() {
                    continue;
                }
                let target = self.point(transform.point([
                    (number(point, "cx", 0.) + 0.5) * grid,
                    (number(point, "cy", 0.) + 0.5) * grid,
                ]));
                painter.line_segment([origin, target], Stroke::new(self.view.zoom, color));
            }
        }
    }
    #[allow(clippy::too_many_arguments)]
    fn ghost_point(
        &self,
        painter: &Painter,
        entity: &Value,
        entity_def: &Value,
        field: &Value,
        point: &Value,
        owner: &PointOwner<'_>,
        transform: Transform,
        grid: f32,
        mode: GhostMode,
        remap: impl Fn(&Value) -> Value,
    ) {
        let mapped = remap(&point["value"]);
        let position = |v: &Value| {
            self.point(transform.point([
                (number(v, "cx", 0.) + 0.5) * grid,
                (number(v, "cy", 0.) + 0.5) * grid,
            ]))
        };
        let target = position(&mapped);
        let color = self.smart_color(entity, entity_def);
        let radius = grid * transform.scale * self.view.zoom;
        painter.circle_stroke(target, radius * 0.5, Stroke::new(self.view.zoom, color));
        painter.circle_filled(target, radius * 0.3, color);
        if mode != GhostMode::Move {
            return;
        }
        let bright = lighten(color, 0.5);
        let stroke = Stroke::new(self.view.zoom, bright);
        let index = array_index(point);
        let display = text(field, "editorDisplayMode", "");
        if display == "PointStar" || index == 0 {
            let owner = owner.moved.as_ref().unwrap_or(entity);
            painter.line_segment(
                [
                    target,
                    self.point(transform.point(entities::point_origin(owner, entity_def, grid))),
                ],
                stroke,
            );
        }
        if display == "PointPath" {
            let value = fields::field_value(entity, field);
            let items = values(&value);
            for adjacent in [index.checked_sub(1), index.checked_add(1)]
                .into_iter()
                .flatten()
            {
                let Some(neighbor) = items.get(adjacent).filter(|v| !v.is_null()) else {
                    continue;
                };
                let selected = owner.contains(&field["uid"], adjacent);
                let mut end = if selected {
                    position(&remap(neighbor))
                } else {
                    position(neighbor)
                };
                if selected {
                    // Original GenericLevelElementGroup uses pxParallaxX for
                    // selected adjacent points' Y component in PointPath links.
                    end.y += (transform.origin[0] - transform.origin[1]) * self.view.zoom;
                }
                painter.line_segment([target, end], stroke);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn interleaved_points_stay_with_their_owner_field_and_array_slot() {
        let layer = json!({"entityInstances":[
            {"iid":"a","fieldInstances":[
                {"defUid":1,"__type":"Array<Point>","__value":[null,null]},
                {"defUid":2,"__type":"Point","__value":null}
            ]},
            {"iid":"b"},
            {"iid":"a","duplicate":true}
        ]});
        let points = json!([
            {"entityIid":"a","fieldDefUid":1,"arrayIndex":1,"value":{"cx":1}},
            {"entityIid":"b","fieldDefUid":1,"arrayIndex":0,"value":{"cx":2}},
            {"entityIid":"a","fieldDefUid":2,"value":{"cx":3}},
            {"entityIid":"absent","fieldDefUid":1,"value":{"cx":4}},
            {"entityIid":"a","fieldDefUid":1,"arrayIndex":1,"value":{"cx":5}}
        ]);
        let mut selection = GhostPoints::new(&layer, values(&points));
        let a = &selection.owners[&json!("a")];
        assert_eq!(a.source, Some(&layer["entityInstances"][0]));
        assert!(a.contains(&json!(1), 1) && a.contains(&json!(2), 0));
        assert!(!a.contains(&json!(1), 0));
        assert!(selection.owners[&json!("b")].contains(&json!(1), 0));
        assert!(selection.owners[&json!("absent")].source.is_none());
        let mut moved = a.source.unwrap().clone();
        selection.remap_entity(&mut moved, |p| json!({"cx": p["cx"].as_i64().unwrap()+1}));
        assert_eq!(
            moved["fieldInstances"][0]["__value"],
            json!([null,{"cx":6}])
        );
        assert_eq!(moved["fieldInstances"][1]["__value"], json!({"cx":4}));
        selection.remember_moved(moved);
        assert!(selection.owners[&json!("a")].moved.is_some());
        assert!(selection.owners[&json!("b")].moved.is_none());
        assert_eq!(
            layer["entityInstances"][0]["fieldInstances"][0]["__value"],
            json!([null, null])
        );
    }
}
