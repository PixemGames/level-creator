//! Only a real, single marquee describes an area. Bounding boxes of sparse,
//! disjoint or point selections are not interchangeable with that rectangle.
use super::*;
use ldtk_core::EntityPlacement;

impl EditorApp {
    fn selected_bounds(&self, project: &Project, key: LevelKey) -> Option<([i32; 2], [i32; 2])> {
        let group = self.selection_group.as_ref()?;
        let [rect] = group["originalRects"].as_array()?.as_slice() else {
            return None;
        };
        let level = project.level(key)?;
        if group["levelIid"] != level["iid"] || group["emptySpace"] != true {
            return None;
        }
        let left = number(rect, "leftPx", 0.).max(0.) as i32;
        let top = number(rect, "topPx", 0.).max(0.) as i32;
        let right = (number(rect, "rightPx", -1.) + 1.).min(number(level, "pxWid", 0.)) as i32;
        let bottom = (number(rect, "bottomPx", -1.) + 1.).min(number(level, "pxHei", 0.)) as i32;
        (left < right && top < bottom).then_some(([left, top], [right, bottom]))
    }

    fn area_rect(
        &self,
        project: &Project,
        key: LevelKey,
        index: usize,
        bounds: ([i32; 2], [i32; 2]),
    ) -> [i32; 4] {
        let local = |pos: [i32; 2]| {
            canvas::pointer_to_layer(project, key, index, &self.viewport, pos.map(|v| v as f32))
                .map(|v| v as i32)
        };
        let [x, y] = local(bounds.0);
        let [right, bottom] = local(bounds.1);
        [x, y, right - x, bottom - y]
    }

    pub(super) fn area_menu(
        &self,
        ctx: &egui::Context,
        project: &Project,
        key: LevelKey,
        layers: &[usize],
    ) -> Option<Row<Command>> {
        let bounds = self.selected_bounds(project, key)?;
        let mut options = Vec::new();
        for &index in layers {
            let layer = project.layer(key, index)?;
            if layer["__type"] != "Entities" {
                continue;
            }
            let [_, _, w, h] = self.area_rect(project, key, index, bounds);
            for def in canvas::values(&project.json["defs"]["entities"]) {
                let Some(size) = ldtk_core::constrained_area_size(def, [w, h]) else {
                    continue;
                };
                if !project.layer_accepts_entity(layer, def) {
                    continue;
                }
                let Some(uid) = def["uid"].as_i64() else {
                    continue;
                };
                let mut option = Row::new(
                    definition_names::choice(def, "").into_owned(),
                    Command::CreateArea(index, uid),
                );
                option.enabled = size == [w, h];
                option.detail = Some(if option.enabled {
                    format!("{} · {w} × {h} px", definition_names::layer(project, layer))
                } else {
                    locale::tr_ctx(ctx, "Selection does not fit this area").into()
                });
                options.push(option);
            }
        }
        (!options.is_empty()).then(|| {
            Row::submenu(label(ctx, "Create area from selection"), options)
                .icon(egui::include_image!("../../assets/icons/add.svg"))
        })
    }

    pub(super) fn create_selected_area(
        &mut self,
        ctx: &egui::Context,
        key: LevelKey,
        layer: usize,
        uid: i64,
    ) {
        let Some(project) = self.project.as_ref() else {
            return;
        };
        let Some(bounds) = self.selected_bounds(project, key) else {
            return;
        };
        if !self.details || !self.pick_layers(key, self.single_layer).contains(&layer) {
            return;
        }
        let rect = self.area_rect(project, key, layer, bounds);
        let result = self.edit_level_marked(
            locale::tr_ctx(ctx, "Area created"),
            key,
            |project, history| {
                let outcome = project.place_area_entity(key, layer, uid, bounds.0, rect)?;
                if matches!(outcome, EntityPlacement::Placed)
                    && let Some(entity) = project
                        .layer(key, layer)
                        .and_then(|l| l["entityInstances"].as_array())
                        .and_then(|entities| entities.last())
                {
                    history.mark_entity_change(project, key, layer, entity);
                }
                Ok(outcome)
            },
        );
        match result {
            Some(EntityPlacement::Placed) => {
                self.clear_canvas_target();
                self.switch_layer(layer);
                Self::remember_entity(&mut self.recent_entities, uid);
                let instances =
                    &self.project.as_ref().unwrap().layer(key, layer).unwrap()["entityInstances"];
                let index = canvas::values(instances).len() - 1;
                self.context_pick(
                    key,
                    Hit {
                        layer,
                        cell: [0; 2],
                        element: Element::Entity(index),
                    },
                    true,
                );
            }
            Some(EntityPlacement::LimitReached {
                maximum,
                identifier,
            }) => self.report_entity_limit(maximum, identifier),
            _ => {}
        }
    }
}
