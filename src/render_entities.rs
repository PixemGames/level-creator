use super::{RenderOptions, Scene, Transform, geometry, lighten, number, pair, text, values};
use crate::{assets::Assets, theme, viewport::Viewport};
use eframe::egui::{self, Color32, Mesh, Painter, Pos2, Rect, Stroke, StrokeKind, vec2};
use ldtk_core::{LevelKey, Project};
use serde_json::{Value, json};
use std::collections::HashSet;

pub(super) fn entity_bounds(entity: &Value, def: &Value) -> Rect {
    let size = vec2(
        number(entity, "width", number(def, "width", 16.)),
        number(entity, "height", number(def, "height", 16.)),
    );
    let pivot = pair(
        &entity["__pivot"],
        [number(def, "pivotX", 0.), number(def, "pivotY", 0.)],
    );
    let pos = pair(&entity["px"], [0.; 2]);
    Rect::from_min_size(Pos2::from(pos) - size * vec2(pivot[0], pivot[1]), size)
}
pub(super) fn point_origin(entity: &Value, def: &Value, grid: f32) -> [f32; 2] {
    let pivot = pair(&entity["px"], [0.; 2]);
    let bounds = entity_bounds(entity, def);
    std::array::from_fn(|axis| {
        let (resizable, pivot_key, center) = if axis == 0 {
            ("resizableX", "pivotX", bounds.center().x)
        } else {
            ("resizableY", "pivotY", bounds.center().y)
        };
        if def[resizable] == true {
            center
        } else {
            ((pivot[axis]
                - if number(def, pivot_key, 0.) == 1. {
                    1.
                } else {
                    0.
                })
                / grid)
                .trunc()
                * grid
                + grid * 0.5
        }
    })
}

pub(crate) fn entity_smart_color(
    project: &Project,
    entity: &Value,
    def: &Value,
    bright: bool,
) -> Color32 {
    smart_color_with(project, entity, def, bright)
}

fn smart_color_with(
    enums: &impl super::fields::EnumAppearance,
    entity: &Value,
    def: &Value,
    bright: bool,
) -> Color32 {
    for fd in values(&def["fieldDefs"]) {
        if fd["useForSmartColor"] != true {
            continue;
        }
        let value = super::fields::field_value(entity, fd);
        let items = if fd["isArray"] == true {
            values(&value)
        } else {
            std::slice::from_ref(value.as_ref())
        };
        let color_field = super::fields::field_kind(fd) == "Color";
        for value in items {
            if value.is_null() {
                continue;
            }
            let color = if color_field {
                value
            } else if let Some(ev) = super::fields::enum_value(enums, fd, value) {
                &ev["color"]
            } else {
                continue;
            };
            if let Some(color) = color.as_str() {
                return theme::color(color);
            }
            if let Some(rgb) = color.as_i64() {
                return Color32::from_rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8);
            }
        }
    }
    let c = theme::color(text(def, "color", text(entity, "__smartColor", "#ffcc00")));
    if bright { lighten(c, 0.5) } else { c }
}
pub(crate) fn entity_field_tile(project: &Project, entity: &Value, def: &Value) -> Option<Value> {
    field_tile_with(project, entity, def)
}

fn field_tile_with(
    enums: &impl super::fields::EnumAppearance,
    entity: &Value,
    def: &Value,
) -> Option<Value> {
    for fd in values(&def["fieldDefs"]) {
        if fd["editorDisplayMode"] == "EntityTile" {
            let value = super::fields::field_value(entity, fd);
            let first = if fd["isArray"] == true {
                &value[0]
            } else {
                &value
            };
            if let Some(tile) = super::fields::value_icon(enums, fd, first) {
                return Some(tile);
            }
        }
    }
    None
}

impl<'a> Scene<'_, 'a> {
    pub(super) fn smart_tile(&self, entity: &Value, def: &Value) -> Option<Value> {
        if let Some(tile) = field_tile_with(&self.scene_index.field_enums, entity, def) {
            return Some(tile);
        }
        if !def["tileRect"].is_null() {
            Some(def["tileRect"].clone())
        } else if !entity["__tile"].is_null() {
            Some(entity["__tile"].clone())
        } else {
            None
        }
    }
    pub(super) fn smart_color(&self, entity: &Value, def: &Value) -> Color32 {
        self.smart_color_bright(entity, def, false)
    }
    pub(super) fn smart_color_bright(&self, entity: &Value, def: &Value, bright: bool) -> Color32 {
        smart_color_with(&self.scene_index.field_enums, entity, def, bright)
    }
    #[allow(clippy::too_many_arguments)]
    pub(super) fn entity(
        &mut self,
        painter: &Painter,
        entity: &Value,
        layer_def: &Value,
        transform: Transform,
        layer_alpha: f32,
        active: bool,
        key: LevelKey,
    ) {
        if let Some((def, color)) =
            self.entity_body(painter, entity, layer_def, transform, layer_alpha, active)
        {
            let mut titles = super::fields::RegionTitles::default();
            self.entity_fields(
                painter,
                &mut titles,
                entity,
                def,
                layer_def,
                transform,
                color,
                key,
                layer_alpha,
                active,
            );
            titles.finish(painter, self.options.ui_scale);
        }
    }

    pub(super) fn entity_body(
        &mut self,
        painter: &Painter,
        entity: &Value,
        layer_def: &Value,
        transform: Transform,
        layer_alpha: f32,
        active: bool,
    ) -> Option<(&'a Value, Color32)> {
        let def = self.scene_index.definition(entity).unwrap_or(&Value::Null);
        let bounds = entity_bounds(entity, def);
        let rect = self.screen(transform.rect(bounds));
        let visible = rect
            .expand(300. * self.options.ui_scale)
            .intersects(self.canvas);
        if !visible
            && !values(&def["fieldDefs"]).iter().any(|field| {
                (def["tileRenderMode"] == "FullSizeUncropped"
                    && field["__type"] == "FilePath"
                    && field["isArray"] != true
                    && field["editorDisplayMode"] == "EntityTile")
                    || matches!(
                        text(field, "editorDisplayMode", ""),
                        "RadiusPx"
                            | "RadiusGrid"
                            | "RefLinkBetweenCenters"
                            | "RefLinkBetweenPivots"
                            | "Points"
                            | "PointStar"
                            | "PointPath"
                            | "PointPathLoop"
                    )
            })
        {
            return None;
        }
        let image_tile = values(&def["fieldDefs"]).iter().find_map(|field| {
            if field["__type"] != "FilePath"
                || field["isArray"] == true
                || field["editorDisplayMode"] != "EntityTile"
            {
                return None;
            }
            let value = super::fields::field_value(entity, field);
            let path = crate::canvas::asset_path(self.project, value.as_str()?);
            let ext = path.extension()?.to_str()?.to_ascii_lowercase();
            if !matches!(
                ext.as_str(),
                "png" | "jpg" | "jpeg" | "gif" | "ase" | "aseprite"
            ) || !path.is_file()
            {
                return None;
            }
            self.assets.texture(self.ctx, &path)
        });
        let color = self.smart_color(entity, def);
        // Entities can overhang their layer; only the viewport clips them.
        let core_alpha = layer_alpha
            * if active {
                1.
            } else {
                number(layer_def, "inactiveOpacity", 1.)
            };
        let tile = self.smart_tile(entity, def);
        let fill = if def["hollow"] == true {
            Color32::TRANSPARENT
        } else {
            color.gamma_multiply(number(def, "fillOpacity", 1.) * core_alpha)
        };
        let stroke = Stroke::new(
            1.0_f32,
            lighten(color, 0.3).gamma_multiply(number(def, "lineOpacity", 1.) * core_alpha),
        );
        let visible = rect.intersects(self.canvas);
        let mode = text(def, "renderMode", "Rectangle");
        if visible {
            if tile.is_some() || image_tile.is_some() || mode == "Rectangle" {
                painter.rect(rect, 0., fill, stroke, StrokeKind::Middle);
            } else if mode == "Ellipse" {
                let segments = if bounds.width() <= 16. || bounds.height() <= 16. {
                    16
                } else {
                    64
                };
                let points = (0..segments)
                    .map(|i| {
                        let a = i as f32 / segments as f32 * std::f32::consts::TAU;
                        rect.center()
                            + vec2(a.cos() * rect.width() * 0.5, a.sin() * rect.height() * 0.5)
                    })
                    .collect();
                painter.add(egui::Shape::convex_polygon(points, fill, stroke));
            } else if mode == "Cross" {
                let stroke = Stroke::new(
                    5.0_f32,
                    color.gamma_multiply(number(def, "lineOpacity", 1.) * core_alpha),
                );
                painter.line_segment([rect.left_top(), rect.right_bottom()], stroke);
                painter.line_segment([rect.right_top(), rect.left_bottom()], stroke);
            }
        }
        let tile_texture = if let Some(texture) = image_tile {
            let source = Rect::from_min_size(Pos2::ZERO, texture.size_vec2());
            Some((texture, source))
        } else {
            tile.as_ref().and_then(|tile| {
                let atlas = tile["tilesetUid"]
                    .as_i64()
                    .and_then(|uid| self.project.tileset(uid))?;
                let texture = self.texture(atlas)?;
                let source = Rect::from_min_size(
                    [number(tile, "x", 0.), number(tile, "y", 0.)].into(),
                    vec2(number(tile, "w", 16.), number(tile, "h", 16.)),
                );
                Some((texture, source))
            })
        };
        if visible {
            if tile_texture.is_none() && (tile.is_some() || mode == "Tile") {
                missing_tile(painter, rect);
            }
            // The pivot is part of the base drawing beneath the tile texture.
            let pivot = self.point(transform.point(pair(&entity["px"], [0.; 2])));
            let pixel = self.view.zoom * transform.scale;
            painter.rect_filled(
                Rect::from_min_size(pivot - vec2(pixel, pixel), vec2(pixel * 3., pixel * 3.)),
                0.,
                Color32::BLACK.gamma_multiply(core_alpha * 0.4),
            );
            painter.rect_filled(
                Rect::from_min_size(pivot, vec2(pixel, pixel)),
                0.,
                color.gamma_multiply(core_alpha),
            );
        }
        if let Some((texture, source)) = tile_texture {
            let pivot = pair(
                &entity["__pivot"],
                [number(def, "pivotX", 0.), number(def, "pivotY", 0.)],
            );
            let borders = [
                number_at(&def["nineSliceBorders"], 0),
                number_at(&def["nineSliceBorders"], 1),
                number_at(&def["nineSliceBorders"], 2),
                number_at(&def["nineSliceBorders"], 3),
            ];
            let a = self.view.to_world(
                self.canvas.min.into(),
                self.canvas.min.into(),
                self.canvas.size().into(),
            );
            let b = self.view.to_world(
                self.canvas.max.into(),
                self.canvas.min.into(),
                self.canvas.size().into(),
            );
            let clip = Rect::from_min_max(
                [
                    (a[0] - transform.origin[0]) / transform.scale,
                    (a[1] - transform.origin[1]) / transform.scale,
                ]
                .into(),
                [
                    (b[0] - transform.origin[0]) / transform.scale,
                    (b[1] - transform.origin[1]) / transform.scale,
                ]
                .into(),
            );
            let quads = geometry::entity_tiles_clipped(
                bounds,
                source,
                pivot,
                text(def, "tileRenderMode", "FitInside"),
                borders,
                clip,
            );
            let mut mesh = Mesh::with_texture(texture.id());
            let size = texture.size_vec2();
            for q in quads {
                mesh.add_rect_with_uv(
                    self.screen(transform.rect(q.dst)),
                    Rect::from_min_max(
                        (q.src.min.to_vec2() / size).to_pos2(),
                        (q.src.max.to_vec2() / size).to_pos2(),
                    ),
                    Color32::WHITE.gamma_multiply(core_alpha * number(def, "tileOpacity", 1.)),
                );
            }
            painter.add(egui::Shape::mesh(mesh));
        }
        (self.options.details && (active || layer_def["hideFieldsWhenInactive"] != true))
            .then_some((def, color))
    }
}
fn number_at(v: &Value, index: usize) -> f32 {
    v[index].as_f64().unwrap_or(0.) as f32
}
fn missing_tile(painter: &Painter, rect: Rect) {
    let rect = rect.shrink(2.);
    let line = Stroke::new(3.0_f32, Color32::RED);
    painter.line_segment([rect.left_top(), rect.right_bottom()], line);
    painter.line_segment([rect.right_top(), rect.left_bottom()], line);
}
pub(crate) fn preview(
    ctx: &egui::Context,
    painter: &Painter,
    rect: Rect,
    scene_index: &super::SceneIndex,
    def: &Value,
    assets: &mut Assets,
) {
    let project = scene_index.project;
    let w = number(def, "width", 16.);
    let h = number(def, "height", 16.);
    let pivot = [number(def, "pivotX", 0.), number(def, "pivotY", 0.)];
    let entity = json!({"defUid":def["uid"],"width":w,"height":h,"px":[w*pivot[0],h*pivot[1]],"__pivot":pivot,"fieldInstances":values(&def["fieldDefs"]).iter().filter_map(|fd|project.make_field_instance(fd).ok()).collect::<Vec<_>>()});
    let mut view = Viewport {
        center: [w * 0.5, h * 0.5],
        zoom: ((rect.width() - 4.) / w.max(1.))
            .min((rect.height() - 4.) / h.max(1.))
            .max(0.01),
    };
    view.zoom = view.zoom.min(4.);
    let hidden = HashSet::new();
    let key = project.iter_level_keys().next().unwrap_or_default();
    let options = RenderOptions {
        selected: key,
        active_layer: 0,
        world: false,
        world_multi_selection: false,
        world_hover: None,
        grid: false,
        details: false,
        single_layer: false,
        hidden: &hidden,
        modified_levels: None,
        render_auto: true,
        tile_tags: false,
        ui_scale: 1.,
        single_layer_intensity: 0.75,
        fields_table: false,
        world_depth: None,
        nearby_dist: 0.,
        parallax: false,
        rulers: false,
        guides: false,
        async_paint: None,
        tile_animation: None,
        tile_groups: None,
    };
    let mut scene = Scene {
        ctx,
        project,
        view: &view,
        canvas: rect,
        projection_origin: rect.min.into(),
        options: &options,
        assets,
        scene_index,
        file_states: Default::default(),
        next_tile_change_ms: None,
    };
    scene.entity(
        &painter.with_clip_rect(rect),
        &entity,
        &Value::Null,
        Transform {
            origin: [0.; 2],
            scale: 1.,
        },
        1.,
        true,
        key,
    );
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pivot_bounds_preserve_instance_dimensions() {
        let entity = json!({"width":40,"height":20,"px":[80,70],"__pivot":[0.5,1]});
        assert_eq!(
            entity_bounds(&entity, &Value::Null),
            Rect::from_min_max([60., 50.].into(), [100., 70.].into())
        );
    }
}
