use super::*;
use crate::app::chrome::ActionTooltip as _;
use std::collections::BTreeMap;

pub(in crate::app) fn definition_list_add(ui: &mut egui::Ui, size: [f32; 2]) -> egui::Response {
    source_controls::colored_button(
        ui,
        size,
        egui::Button::image(
            egui::Image::new(egui::include_image!("../../assets/icons/add.svg"))
                .fit_to_exact_size(Vec2::splat(20.)),
        )
        .corner_radius(2.),
        SOURCE_ORANGE,
    )
}

pub(in crate::app) fn definition_list_search(
    ui: &mut egui::Ui,
    key: impl std::hash::Hash,
) -> String {
    let filter_id = ui.make_persistent_id(("source-definition-search", key));
    source_controls::SearchBox::List(filter_id).show(ui, ui.available_width())
}

pub(in crate::app) fn definition_list_frame() -> egui::Frame {
    egui::Frame::new()
        .fill(theme::DARK)
        .stroke(Stroke::new(1_f32, theme::LIGHT))
        .inner_margin(4)
}

pub(super) fn enum_definition_row(
    ui: &mut egui::Ui,
    caption: &definition_names::Caption,
    selected: bool,
) -> egui::Response {
    let width = ui.available_width() - MENU_BUTTON_WIDTH - ui.spacing().item_spacing.x;
    let (rect, row) = ui.allocate_exact_size(egui::vec2(width.max(20.), 33.), Sense::click());
    let cut = caption.paint(
        ui,
        rect.with_min_x(rect.left() + 4.),
        FontId::proportional(14.),
        if selected {
            Color32::BLACK
        } else {
            Color32::WHITE
        },
        if selected {
            theme::ACCENT
        } else {
            theme::MEDIUM
        },
    );
    caption.tooltip(&row, cut);
    row
}

pub(in crate::app) fn compact_definition_grip(
    ui: &mut egui::Ui,
    row_height: f32,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(16., row_height), Sense::drag());
    egui::Image::new(egui::include_image!("../../assets/icons/dragAlpha.svg"))
        .paint_at(ui, Rect::from_center_size(rect.center(), Vec2::splat(18.)));
    response
}

pub(in crate::app) fn compact_definition_body(
    ui: &mut egui::Ui,
    row_height: f32,
    menu_width: f32,
) -> (Rect, egui::Response) {
    ui.allocate_exact_size(
        egui::vec2(
            (ui.available_width() - menu_width - 8.).max(32.),
            row_height,
        ),
        Sense::click(),
    )
}

// Row controls can edit the project. Snapshot the display data without copying rules or atlas caches.
struct DefinitionRow {
    uid: i64,
    caption: definition_names::Caption,
    color: Color32,
    layer_color: Option<Color32>,
    layer_type: String,
    tile: Value,
    embedded: bool,
}

impl DefinitionRow {
    fn from_definition(def: &Value, kind: &str) -> Self {
        let identifier = text(def, "identifier", "Definition");
        let caption = if kind == "entities" {
            definition_names::Caption::entity(def, identifier)
        } else if let Some(display) = definition_names::display_name(def) {
            definition_names::Caption::new(identifier, Some(display), text(def, "doc", ""))
        } else {
            definition_names::Caption::new(identifier, None, "")
        };
        let color_key = if kind == "layers" { "uiColor" } else { "color" };
        let tile = if number(&def["uiTileRect"], "w", 0.) > 0. {
            &def["uiTileRect"]
        } else {
            &def["tileRect"]
        };
        Self {
            uid: def["uid"].as_i64().unwrap_or(-1),
            caption,
            color: theme::color(text(def, color_key, "#687487")),
            layer_color: def["uiColor"].as_str().map(theme::color),
            layer_type: text(def, "type", "").to_owned(),
            tile: tile.clone(),
            embedded: !def["embedAtlas"].is_null(),
        }
    }
}

impl EditorApp {
    pub(super) fn source_sidebar(
        &mut self,
        ui: &mut egui::Ui,
        panel: Panel,
        width: f32,
        height: f32,
    ) {
        let width = width.min(ui.available_width());
        ui.set_width(width);
        ui.set_max_width(width);
        ui.spacing_mut().item_spacing = egui::vec2(4., 4.);
        if panel == Panel::Rules {
            self.rule_list(ui, height);
            return;
        }
        if let Some(kind) = panel_kind(panel) {
            let tilesets = panel == Panel::Tilesets;
            let compact = matches!(panel, Panel::Layers | Panel::Tilesets);
            ui.add_space(if compact { 3. } else { 2. });
            ui.horizontal(|ui| {
                let entity_add_width = 165.;
                ui.spacing_mut().item_spacing.x = 2.;
                let size = match panel {
                    Panel::Entities => [entity_add_width, 41.],
                    Panel::Enums => [ui.available_width() - 72., 43.],
                    _ => [ui.available_width(), 41.],
                };
                let create = definition_list_add(ui, size);
                if create
                    .action_tooltip(locale::tr(ui, "Create definition"))
                    .clicked()
                {
                    if panel == Panel::Layers {
                        ui.ctx().data_mut(|d| {
                            d.insert_temp(egui::Id::new("source-layer-type-picker"), true)
                        });
                    } else {
                        self.source_create_definition(kind, None);
                    }
                }
                if panel == Panel::Entities {
                    let preset_width = width - entity_add_width - ui.spacing().item_spacing.x;
                    let button = orange(ui, "PRESETS", egui::vec2(preset_width, 41.));
                    egui::Popup::menu(&button)
                        .frame(source_controls::context_menu_frame(ui.style()))
                        .show(|ui| {
                            for (label, circle) in
                                [("Rectangle region", false), ("Circle region", true)]
                            {
                                if source_controls::context_menu_item(ui, label).clicked() {
                                    self.source_create_definition("entities", Some(circle));
                                    ui.close();
                                }
                            }
                        });
                } else if panel == Panel::Enums {
                    ui.scope(|ui| {
                        ui.spacing_mut().button_padding.x = 8.;
                        let button = orange(ui, "IMPORT", egui::vec2(70., 43.));
                        self.import_enum_menu(ui, &button);
                    });
                }
            });
            let filter = definition_list_search(ui, kind);
            let filtering = !filter.is_empty();
            let matches_filter = |def: &Value| {
                !filtering
                    || definition_names::matches(def, &filter)
                    || kind == "enums"
                        && canvas::values(&def["values"])
                            .iter()
                            .any(|value| definition_names::matches(value, &filter))
            };
            let definitions = self
                .project
                .as_ref()
                .and_then(|p| p.json["defs"][kind].as_array())
                .map(Vec::as_slice)
                .unwrap_or_default();
            let no_tilesets = tilesets && definitions.is_empty() && !filtering;
            let groups = source_controls::group_by_tags(definitions);
            // Searching hides the headers, but keeps the original group frames.
            let multiple_groups = groups.len() > 1;
            let groups = groups
                .into_iter()
                .filter_map(|(tag, defs)| {
                    let rows: Vec<_> = defs
                        .into_iter()
                        .filter(|def| matches_filter(def))
                        .map(|def| DefinitionRow::from_definition(def, kind))
                        .collect();
                    (!rows.is_empty()).then(|| (tag.map(str::to_owned), rows))
                })
                .collect::<Vec<_>>();
            let list_height = (height - if compact { 100. } else { 98. }).max(40.);
            definition_list_frame().show(ui, |ui| {
                ui.set_width((width - 10.).max(1.));
                if no_tilesets {
                    let rect = Rect::from_min_size(
                        ui.next_widget_position(),
                        egui::vec2(ui.available_width(), list_height),
                    )
                    .expand(4.);
                    egui::Image::new(egui::include_image!("../../assets/img/stripes.png"))
                        .texture_options(egui::TextureOptions::NEAREST_REPEAT)
                        .uv(Rect::from_min_size(egui::Pos2::ZERO, rect.size() / 8.))
                        .paint_at(ui, rect);
                }
                egui::ScrollArea::vertical()
                    .id_salt(("source-definition-list", kind))
                    .max_height(list_height)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        if compact {
                            ui.set_min_height(list_height);
                        }
                        if no_tilesets {
                            ui.add_space(26.);
                            ui.vertical_centered(|ui| {
                                ui.label(
                                    RichText::new(locale::tr(ui, "No tileset"))
                                        .font(FontId::new(
                                            17.,
                                            egui::FontFamily::Name("panel-title".into()),
                                        ))
                                        .color(theme::LIGHT)
                                        .italics(),
                                );
                            });
                        }
                        let mut has_matches = !groups.is_empty();
                        for (tag, definitions) in groups {
                            let grouped = if panel == Panel::Layers {
                                tag.is_some()
                            } else {
                                multiple_groups
                            };
                            self.source_definition_group(
                                ui,
                                kind,
                                tag.as_deref(),
                                &definitions,
                                grouped,
                                filtering,
                            );
                        }
                        if panel == Panel::Enums {
                            let external = self
                                .project
                                .as_ref()
                                .and_then(|p| p.json["defs"]["externalEnums"].as_array())
                                .into_iter()
                                .flatten();
                            let mut sources = BTreeMap::<String, Vec<Value>>::new();
                            for def in external {
                                if matches_filter(def) {
                                    sources
                                        .entry(
                                            text(def, "externalRelPath", "External enums")
                                                .to_owned(),
                                        )
                                        .or_default()
                                        .push(def.clone());
                                }
                            }
                            has_matches |= !sources.is_empty();
                            for (path, defs) in sources {
                                self.source_external_enum_group(ui, &path, &defs, filtering);
                            }
                        }
                        if filtering && !has_matches {
                            source_controls::no_search_matches(ui, ui.available_width());
                        }
                        self.definition_list_paste_menu(
                            ui,
                            ClipTarget::Definition {
                                kind: kind.to_owned(),
                                uid: None,
                            },
                        );
                    })
            });
        } else if panel == Panel::Fields {
            self.source_field_list(ui, self.field_owner, height);
        } else {
            for (label, target) in [
                ("Project settings", Panel::Project),
                ("Worlds", Panel::World),
                ("Levels", Panel::Level),
                ("Layers", Panel::Layers),
                ("Entities", Panel::Entities),
                ("Enums", Panel::Enums),
                ("Tilesets", Panel::Tilesets),
                ("Auto-layer rules", Panel::Rules),
                ("Export", Panel::Export),
            ] {
                if source_controls::add_sized_button(
                    ui,
                    [ui.available_width(), 36.],
                    egui::Button::new(locale::tr(ui, label)).selected(panel == target),
                )
                .clicked()
                {
                    self.show_panel(Some(target));
                }
            }
            if panel == Panel::Level || panel == Panel::World {
                let levels = self
                    .project
                    .as_ref()
                    .map(|p| {
                        p.level_keys()
                            .into_iter()
                            .filter_map(|key| {
                                p.level_summary(key).map(|l| {
                                    (key, definition_names::choice(l, "Level").into_owned())
                                })
                            })
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default();
                ui.separator();
                for (key, name) in levels {
                    if ui
                        .selectable_label(
                            self.selected == Some(key),
                            definition_names::choice_text(ui, &name),
                        )
                        .clicked()
                    {
                        self.navigate_level(key, true);
                    }
                }
            }
        }
    }
    fn source_definition_group(
        &mut self,
        ui: &mut egui::Ui,
        kind: &str,
        tag: Option<&str>,
        definitions: &[DefinitionRow],
        grouped: bool,
        filtering: bool,
    ) {
        ui.set_width(ui.available_width());
        let enums = kind == "enums";
        let layers = kind == "layers";
        let tilesets = kind == "tilesets";
        let compact = layers || tilesets;
        let show_header = grouped && !filtering;
        let framed = grouped && !layers;
        let row_height = if tilesets { 27. } else { 28. };
        let menu_width = if tilesets { 18. } else { 26. };
        let mut hovered = false;
        let frame = egui::Frame::new()
            .stroke(if framed {
                Stroke::new(1_f32, theme::LIGHT)
            } else {
                Stroke::NONE
            })
            .show(ui, |ui| {
                let mut open = true;
                if show_header {
                    let source_kind = match kind {
                        "entities" => "entity",
                        "tilesets" => "tileset",
                        "enums" => "enum",
                        _ => kind,
                    };
                    let key = settings::tag_group_state_key(
                        self.project
                            .as_ref()
                            .map(|p| text(&p.json, "iid", ""))
                            .unwrap_or(""),
                        source_kind,
                        tag,
                    );
                    let style = if tilesets {
                        ui.add_space(2.);
                        source_controls::ListGroup::Tileset
                    } else {
                        source_controls::ListGroup::Definition
                    };
                    let heading = tag.unwrap_or_else(|| locale::tr(ui, "UNTAGGED"));
                    (open, hovered) = style.header(ui, &mut self.settings, &key, heading);
                }
                if open {
                    let margin = if framed {
                        egui::Margin {
                            left: 12,
                            right: 12,
                            top: if show_header { 9 } else { 12 },
                            bottom: 12,
                        }
                    } else {
                        egui::Margin::same(if layers { 0 } else { 4 })
                    };
                    egui::Frame::new().inner_margin(margin).show(ui, |ui| {
                        if compact {
                            ui.spacing_mut().item_spacing = egui::vec2(8., 1.);
                        }
                        let drag_group = if tilesets {
                            tag.map(str::to_owned)
                        } else {
                            None
                        };
                        for def in definitions {
                            let uid = def.uid;
                            let selected = self.definition_uid == Some(uid);
                            let color = def.color;
                            let layer_color = def.layer_color;
                            let fill = if layers {
                                match (selected, layer_color) {
                                    (true, Some(color)) => color,
                                    (false, Some(color)) => tint(theme::DARK, color, 0.5),
                                    (true, None) => theme::ACCENT,
                                    (false, None) => theme::MEDIUM,
                                }
                            } else if enums || tilesets {
                                if selected {
                                    theme::ACCENT
                                } else {
                                    theme::MEDIUM
                                }
                            } else if selected {
                                tint(color, Color32::WHITE, 0.65)
                            } else {
                                tint(theme::MEDIUM, color, 0.22)
                            };
                            let item = egui::Frame::new()
                                .fill(fill)
                                .inner_margin(egui::Margin::symmetric(
                                    4,
                                    if compact { 3 } else { 0 },
                                ))
                                .show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        let grip =
                                            egui::Label::new(RichText::new("≡").color(theme::TEXT))
                                                .sense(Sense::drag());
                                        let handle = if compact {
                                            compact_definition_grip(ui, row_height)
                                        } else if enums {
                                            ui.add_sized([19., 33.], grip)
                                        } else {
                                            ui.add(grip)
                                        };
                                        handle.dnd_set_drag_payload((
                                            kind.to_owned(),
                                            uid,
                                            drag_group.clone(),
                                        ));
                                        let label = def.caption.name.as_str();
                                        let response = if compact {
                                            let (rect, response) =
                                                compact_definition_body(ui, row_height, menu_width);
                                            let label_offset = if layers {
                                                self.source_definition_thumbnail(
                                                    ui,
                                                    def,
                                                    kind,
                                                    Rect::from_center_size(
                                                        rect.left_center() + egui::vec2(12., 0.),
                                                        Vec2::splat(24.),
                                                    ),
                                                    color,
                                                );
                                                32.
                                            } else if def.embedded {
                                                let icon = egui::Image::new(egui::include_image!(
                                                    "../../assets/icons/embed.svg"
                                                ));
                                                let icon = if selected {
                                                    icon.tint(Color32::BLACK)
                                                } else {
                                                    icon
                                                };
                                                icon.paint_at(
                                                    ui,
                                                    Rect::from_center_size(
                                                        rect.left_center() + egui::vec2(8., 0.),
                                                        Vec2::splat(16.),
                                                    ),
                                                );
                                                20.
                                            } else {
                                                0.
                                            };
                                            let ink = if selected {
                                                Color32::BLACK
                                            } else if let Some(color) = layer_color {
                                                tint(color, Color32::WHITE, 0.3)
                                            } else {
                                                theme::TEXT
                                            };
                                            let elided = def.caption.paint(
                                                ui,
                                                rect.with_min_x(rect.left() + label_offset),
                                                FontId::proportional(14.),
                                                ink,
                                                fill,
                                            );
                                            if response.hovered() {
                                                def.caption.tooltip(&response, elided);
                                            }
                                            response.widget_info(|| {
                                                egui::WidgetInfo::selected(
                                                    egui::WidgetType::SelectableLabel,
                                                    true,
                                                    selected,
                                                    label,
                                                )
                                            });
                                            response
                                        } else if enums {
                                            enum_definition_row(ui, &def.caption, selected)
                                        } else {
                                            let (rect, _) = ui.allocate_exact_size(
                                                Vec2::splat(32.),
                                                Sense::hover(),
                                            );
                                            self.source_definition_thumbnail(
                                                ui, def, kind, rect, color,
                                            );
                                            let available = (ui.available_width()
                                                - MENU_BUTTON_WIDTH
                                                - ui.spacing().item_spacing.x)
                                                .max(20.);
                                            if def.caption.identifier.is_some() {
                                                let (rect, response) = ui.allocate_exact_size(
                                                    egui::vec2(available, 32.),
                                                    Sense::click(),
                                                );
                                                let ink = if selected {
                                                    Color32::BLACK
                                                } else {
                                                    tint(color, Color32::WHITE, 0.4)
                                                };
                                                let elided = def.caption.paint(
                                                    ui,
                                                    rect,
                                                    FontId::proportional(14.),
                                                    ink,
                                                    fill,
                                                );
                                                if response.hovered() {
                                                    def.caption.tooltip(&response, elided);
                                                }
                                                response.widget_info(|| {
                                                    egui::WidgetInfo::selected(
                                                        egui::WidgetType::SelectableLabel,
                                                        true,
                                                        selected,
                                                        label,
                                                    )
                                                });
                                                response
                                            } else {
                                                source_controls::add_sized_button(
                                                    ui,
                                                    [available, 32.],
                                                    egui::Button::new(
                                                        RichText::new(label).size(14.).color(
                                                            if selected {
                                                                Color32::BLACK
                                                            } else {
                                                                tint(color, Color32::WHITE, 0.4)
                                                            },
                                                        ),
                                                    )
                                                    .truncate()
                                                    .frame(false),
                                                )
                                            }
                                        };
                                        if response.clicked() {
                                            self.clipboard_focus(
                                                ui.ctx(),
                                                ClipTarget::Definition {
                                                    kind: kind.to_owned(),
                                                    uid: Some(uid),
                                                },
                                            );
                                            if kind == "layers" {
                                                self.select_layer_definition(Some(uid));
                                            } else {
                                                self.definition_uid = Some(uid);
                                            }
                                            if kind == "entities" {
                                                self.entity_uid = Some(uid);
                                                self.field_owner = Some(uid);
                                                self.field_uid = None;
                                            }
                                        }
                                        source_definition_menu(
                                            ui,
                                            compact.then_some(egui::vec2(menu_width, row_height)),
                                            &response,
                                            |ui| {
                                                self.clipboard_menu(
                                                    ui,
                                                    ClipTarget::Definition {
                                                        kind: kind.to_owned(),
                                                        uid: Some(uid),
                                                    },
                                                )
                                            },
                                        );
                                    });
                                });
                            if compact {
                                let rect = item.response.rect;
                                if let Some(color) = layer_color {
                                    ui.painter().rect_filled(
                                        Rect::from_min_max(
                                            egui::pos2(rect.right() - 4., rect.top()),
                                            rect.max,
                                        ),
                                        0.,
                                        if selected { Color32::WHITE } else { color },
                                    );
                                }
                                if !selected && item.response.contains_pointer() {
                                    ui.painter().rect_stroke(
                                        rect,
                                        0.,
                                        Stroke::new(2_f32, Color32::from_white_alpha(166)),
                                        StrokeKind::Inside,
                                    );
                                }
                            }
                            if let Some(payload) = item
                                .response
                                .dnd_hover_payload::<(String, i64, Option<String>)>()
                                && payload.0 == kind
                                && payload.1 != uid
                                && payload.2 == drag_group
                            {
                                ui.painter().hline(
                                    item.response.rect.x_range(),
                                    item.response.rect.top(),
                                    Stroke::new(2_f32, theme::ACCENT),
                                );
                            }
                            if let Some(payload) = item
                                .response
                                .dnd_release_payload::<(String, i64, Option<String>)>()
                                && payload.0 == kind
                                && payload.1 != uid
                                && payload.2 == drag_group
                            {
                                self.source_reorder_definition(
                                    ui.ctx(),
                                    kind,
                                    payload.1,
                                    self.definition_index(kind, uid),
                                );
                            }
                            if !compact {
                                ui.add_space(3.);
                            }
                        }
                    });
                }
            });
        if hovered {
            ui.painter().rect_stroke(
                frame.response.rect,
                0.,
                Stroke::new(1_f32, theme::ACCENT),
                egui::StrokeKind::Inside,
            );
        }
        if framed && show_header {
            ui.add_space(3.);
        } else if !framed && !tilesets {
            ui.add_space(8.);
        }
    }
    pub(super) fn source_reorder_definition(
        &mut self,
        ctx: &egui::Context,
        kind: &str,
        uid: i64,
        index: usize,
    ) {
        let reordered = self.edit("Definition reordered", |p| {
            p.reorder_definition(kind, uid, index)
        });
        if reordered.is_some() && matches!(kind, "layers" | "tilesets") {
            if kind == "layers" {
                self.select_layer_definition(Some(uid));
            } else {
                self.definition_uid = Some(uid);
            }
            self.clipboard_focus(
                ctx,
                ClipTarget::Definition {
                    kind: kind.to_owned(),
                    uid: Some(uid),
                },
            );
        }
    }
    fn source_definition_thumbnail(
        &mut self,
        ui: &mut egui::Ui,
        def: &DefinitionRow,
        kind: &str,
        rect: Rect,
        color: Color32,
    ) {
        if kind == "layers" {
            egui::Image::new(layer_settings::layer_type_icon(&def.layer_type))
                .paint_at(ui, Rect::from_center_size(rect.center(), Vec2::splat(24.)));
            return;
        }
        let tile = &def.tile;
        let atlas = tile["tilesetUid"]
            .as_i64()
            .and_then(|uid| self.project.as_ref()?.tileset(uid));
        if let Some(atlas) = atlas {
            let texture = if atlas["embedAtlas"].is_null() {
                atlas["relPath"].as_str().and_then(|rel| {
                    self.assets.texture(
                        ui.ctx(),
                        &canvas::asset_path(self.project.as_ref().unwrap(), rel),
                    )
                })
            } else {
                self.assets.embedded(ui.ctx())
            };
            if let Some(texture) = texture {
                let size = texture.size_vec2();
                let uv = Rect::from_min_max(
                    egui::pos2(
                        number(tile, "x", 0.) / size.x,
                        number(tile, "y", 0.) / size.y,
                    ),
                    egui::pos2(
                        (number(tile, "x", 0.) + number(tile, "w", 16.)) / size.x,
                        (number(tile, "y", 0.) + number(tile, "h", 16.)) / size.y,
                    ),
                );
                ui.painter().image(texture.id(), rect, uv, Color32::WHITE);
                ui.painter().rect_stroke(
                    rect,
                    0.,
                    Stroke::new(1_f32, color.gamma_multiply(0.6)),
                    StrokeKind::Inside,
                );
                return;
            }
        }
        ui.painter().rect_filled(
            rect.shrink(2.),
            0.,
            color.gamma_multiply(if kind == "entities" { 0.5 } else { 0.8 }),
        );
        ui.painter().rect_stroke(
            rect.shrink(2.),
            0.,
            Stroke::new(2_f32, color),
            StrokeKind::Inside,
        );
    }
    pub(super) fn source_create_definition(&mut self, kind: &str, preset: Option<bool>) {
        if kind == "tilesets" {
            if let Some(path) = self.pick_project_file(
                "PickImage",
                &["png", "jpg", "jpeg", "gif", "ase", "aseprite"],
            ) {
                match ldtk_core::exports::load_image_rgba(&path) {
                    Ok(image) => {
                        let grid = self.new_grid;
                        if let Some(uid) = self.edit("Tileset imported", |p| {
                            p.add_tileset(&path, grid, image.width() as i32, image.height() as i32)
                        }) {
                            self.definition_uid = Some(uid);
                        }
                    }
                    Err(error) => {
                        self.status = error.to_string();
                        self.status_error = true;
                    }
                }
            }
            return;
        }
        let Some(project) = self.project.as_ref() else {
            return;
        };
        let base = match (kind, preset) {
            ("entities", Some(true)) => "CircleRegion",
            ("entities", Some(false)) => "RectRegion",
            ("entities", None) => "Entity",
            ("layers", _) => "Layer",
            _ => "Enum",
        };
        let name = new_definition_name(project, kind, base);
        let used = project.json["defs"][if kind == "entities" {
            "entities"
        } else {
            "enums"
        }]
        .as_array()
        .cloned()
        .unwrap_or_default();
        let color = self.suggested_color(&used);
        let result=match kind{"entities"=>self.edit("Entity created",|p|{let uid=p.add_entity_def(&name,number(&p.json,"defaultEntityWidth",16.)as i32,number(&p.json,"defaultEntityHeight",16.)as i32)?;p.update_entity_definition(uid,&json!({"color":format!("#{color:06X}")}))?;if let Some(circle)=preset{p.update_entity_definition(uid,&json!({"hollow":true,"resizableX":true,"resizableY":true,"keepAspectRatio":circle,"pivotX":if circle{0.5}else{0.},"pivotY":if circle{0.5}else{0.},"renderMode":if circle{"Ellipse"}else{"Rectangle"},"tags":["region"]}))?;}Ok(uid)}),"layers"=>{let kind=self.new_kind.clone();let grid=self.new_grid;self.edit("Layer created",|p|p.add_layer(&name,&kind,grid))},_=>self.edit("Enum created",|p|p.add_enum_definition(&name,&[]))};
        if let Some(uid) = result {
            if kind == "layers" {
                self.select_layer_definition(Some(uid));
            } else {
                self.definition_uid = Some(uid);
            }
            if kind == "entities" {
                self.entity_uid = Some(uid);
                self.field_owner = Some(uid);
                self.field_uid = None;
            }
        }
    }
}

impl EditorApp {
    pub(super) fn source_layer_type_picker(&mut self, ctx: &egui::Context) {
        let id = egui::Id::new("source-layer-type-picker");
        let mut open = ctx.data_mut(|d| d.get_temp::<bool>(id)).unwrap_or(false);
        if !open {
            return;
        }
        let mut chosen = None;
        let modal = project_dialogs::show_dialog(ctx, id, "Create a layer", 500., |ui| {
            egui::ScrollArea::vertical()
                .max_height((ctx.content_rect().height() - 140.).max(80.))
                .show(ui, |ui| {
                    for (kind, description) in [
                        (
                            "IntGrid",
                            "Integer grids for collisions, game data and automatic tiles.",
                        ),
                        (
                            "Entities",
                            "Instances of gameplay objects, such as the player or items.",
                        ),
                        ("Tiles", "Image tiles picked from a tileset."),
                        (
                            "AutoLayer",
                            "Tiles rendered automatically using rules and a source IntGrid layer.",
                        ),
                    ] {
                        if project_dialogs::button(ui, kind, egui::vec2(140., 34.), true, 13.333)
                            .clicked()
                        {
                            chosen = Some(kind);
                        }
                        ui.label(locale::tr(ui, description));
                        ui.add_space(8.);
                    }
                });
            project_dialogs::action(ui, "Cancel", false).clicked()
        });
        open = !(modal.inner || modal.should_close());
        if let Some(kind) = chosen {
            self.new_kind = kind.into();
            self.source_create_definition("layers", None);
            open = false;
        }
        ctx.data_mut(|d| d.insert_temp(id, open));
    }
}
