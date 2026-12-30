use super::*;
use crate::app::chrome::ActionTooltip as _;

fn source_field_number(raw: &str, kind: &str) -> Value {
    raw.trim()
        .parse::<f64>()
        .ok()
        .filter(|value| value.is_finite())
        .map_or(Value::Null, |value| {
            if kind == "Int" {
                json!(value.trunc() as i32)
            } else {
                json!(value)
            }
        })
}
pub(super) fn source_file_types(raw: &str) -> Value {
    let tokens = raw
        .split(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '_' | '-' | '.'))
        .filter(|token| !token.is_empty())
        .collect::<Vec<_>>();
    if tokens.is_empty() {
        return Value::Null;
    }
    let mut values = Vec::<String>::new();
    for token in tokens {
        let extension = token
            .strip_prefix('.')
            .unwrap_or(token)
            .to_ascii_lowercase();
        if !extension.is_empty()
            && !extension.contains("..")
            && extension.bytes().any(|c| c.is_ascii_alphanumeric())
        {
            let value = format!(".{extension}");
            if !values.contains(&value) {
                values.push(value);
            }
        }
    }
    json!(values)
}

const FIELD_BADGE_WIDTH: f32 = 32.;
const FIELD_SELECT_HEIGHT: f32 = 32.;

fn field_type_caption(kind: &str, array: bool) -> String {
    let name = kind
        .strip_prefix("LocalEnum.")
        .or_else(|| kind.strip_prefix("ExternEnum."));
    let caption = name.map_or_else(|| kind.to_owned(), |name| format!("Enum.{name}"));
    if array {
        format!("Array<{caption}>")
    } else {
        caption
    }
}

// Order, family colors and examples follow the source field type palette.
const FIELD_TYPES: &[(&str, &str, &str)] = &[
    ("Int", "Integer", "123"),
    ("Float", "Float", "1.0"),
    ("Bool", "Boolean", ""),
    ("String", "String", r#""Ab""#),
    ("Multilines", "Multilines", r#""Ab\n""#),
    ("Color", "Color", "Col"),
    ("Enum", "Enum", "Enu"),
    ("FilePath", "File path", "*.*"),
    ("Tile", "Tile", "Tile"),
    ("EntityRef", "Entity ref", "Ent"),
    ("Point", "Point", "X,Y"),
];

fn field_type_color(kind: &str) -> Color32 {
    theme::color(match kind {
        "Int" | "Float" => "#50b3cb",
        "Bool" => "#cd88dd",
        "String" | "Multilines" => "#bd5f32",
        "Color" | "Tile" => "#99d367",
        "Point" | "FilePath" | "EntityRef" => "#7779c9",
        _ => "#ff4b4b",
    })
}

fn field_type_badge(ui: &mut egui::Ui, kind: &str, array: bool) {
    let badge = match kind {
        "Int" | "Float" => "123",
        "String" | "Multilines" => "Abc",
        "Color" => "#",
        "Tile" => "Tile",
        "Point" => "XY",
        "FilePath" => "File",
        "EntityRef" => "Ref",
        _ => "Enu",
    };
    let (rect, _) = ui.allocate_exact_size(egui::vec2(FIELD_BADGE_WIDTH, 22.), Sense::hover());
    let edge = field_type_color(kind);
    let ink = tint(edge, Color32::WHITE, 0.5);
    let painter = ui.painter();
    painter.add(
        egui::Shadow {
            color: Color32::from_black_alpha(128),
            blur: 4,
            ..Default::default()
        }
        .as_shape(rect, 3),
    );
    painter.rect_filled(rect, 3., tint(edge, Color32::BLACK, 0.4));
    if array {
        for x in [rect.left() + 1., rect.right() - 1.] {
            painter.vline(x, rect.y_range(), Stroke::new(2_f32, Color32::WHITE));
        }
    } else {
        painter.rect_stroke(rect, 3., Stroke::new(1_f32, edge), StrokeKind::Inside);
    }
    if kind == "Bool" {
        source_controls::paint_checkmark(
            painter,
            Rect::from_center_size(rect.center(), Vec2::splat(16.)),
            ink,
        );
    } else {
        painter.text(
            rect.center(),
            Align2::CENTER_CENTER,
            badge,
            FontId::new(10.667, theme::TextRole::StrongBody.font().family),
            ink,
        );
    }
}

fn field_type_card(
    ui: &mut egui::Ui,
    kind: &str,
    label: &str,
    example: &str,
    side: f32,
) -> egui::Response {
    let label = locale::tr(ui, label);
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(side), Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label));
    let active = response.hovered() || response.has_focus();
    let ink = if active {
        Color32::BLACK
    } else {
        Color32::WHITE
    };
    let fill = if active {
        SOURCE_ORANGE
    } else {
        tint(field_type_color(kind), Color32::BLACK, 0.38)
    };
    let p = ui.painter().with_clip_rect(ui.clip_rect().intersect(rect));
    p.rect_filled(rect, 0., fill);
    p.hline(
        rect.x_range(),
        rect.bottom() - 1.,
        Stroke::new(2_f32, Color32::from_black_alpha(80)),
    );
    let border = rect.shrink(6.);
    p.extend(egui::Shape::dashed_line(
        &[
            border.left_top(),
            border.right_top(),
            border.right_bottom(),
            border.left_bottom(),
            border.left_top(),
        ],
        Stroke::new(1_f32, Color32::WHITE),
        3.,
        2.,
    ));
    let center = rect.center();
    let mut font = FontId::new(16., theme::TextRole::StrongBody.font().family);
    let label_width = p.layout_no_wrap(label.into(), font.clone(), ink).size().x;
    font.size *= ((side - 14.) / label_width).min(1.);
    p.text(
        center - egui::vec2(0., 15.),
        Align2::CENTER_CENTER,
        label,
        font,
        ink,
    );
    let sample = center + egui::vec2(0., 13.);
    let muted = tint(fill, ink, 0.55);
    if kind == "Bool" {
        source_controls::paint_checkmark(
            &p,
            Rect::from_center_size(sample, Vec2::splat(25.)),
            muted,
        );
    } else {
        p.text(
            sample,
            Align2::CENTER_CENTER,
            example,
            FontId::proportional(27.),
            muted,
        );
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

enum FieldTypeChoice {
    Type(String),
    OpenEnums,
}

fn field_enum_menu(ui: &mut egui::Ui, defs: &Value) -> Option<FieldTypeChoice> {
    let mut choice = None;
    egui::ScrollArea::vertical()
        .max_height(ui.ctx().content_rect().height() * 0.6)
        .show(ui, |ui| {
            let mut empty = true;
            for (group, prefix) in [("enums", "LocalEnum"), ("externalEnums", "ExternEnum")] {
                for def in defs[group].as_array().into_iter().flatten() {
                    empty = false;
                    let name = text(def, "identifier", "Enum");
                    if source_controls::literal_menu_item(ui, &definition_names::choice(def, name))
                        .clicked()
                    {
                        choice = Some(FieldTypeChoice::Type(format!("{prefix}.{name}")));
                    }
                }
            }
            if empty {
                egui::Frame::new().inner_margin(8).show(ui, |ui| {
                    ui.label(locale::tr(ui, "Create an enum in the Enum panel first."));
                    if project_dialogs::action(ui, "Open enum panel", false).clicked() {
                        choice = Some(FieldTypeChoice::OpenEnums);
                    }
                });
            }
        });
    if choice.is_some() {
        ui.close();
    }
    choice
}

impl EditorApp {
    pub(super) fn source_field_list(&mut self, ui: &mut egui::Ui, owner: Option<i64>, height: f32) {
        let fields = self
            .project
            .as_ref()
            .map(|p| {
                owner
                    .and_then(|uid| {
                        p.json["defs"]["entities"]
                            .as_array()?
                            .iter()
                            .find(|e| e["uid"] == uid)
                    })
                    .map(|e| &e["fieldDefs"])
                    .unwrap_or(&p.json["defs"]["levelFields"])
            })
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        if !fields.iter().any(|f| f["uid"].as_i64() == self.field_uid) {
            self.field_uid = fields.first().and_then(|f| f["uid"].as_i64());
        }
        ui.spacing_mut().item_spacing.y = FIELD_LIST_GAP;
        let button_row_height = 40.;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.;
            ui.spacing_mut().button_padding.x = 4.;
            for (array, label) in [(false, "+ SINGLE VALUE"), (true, "+ ARRAY")] {
                let button = orange(
                    ui,
                    label,
                    egui::vec2(
                        if array {
                            70.
                        } else {
                            (ui.available_width() - 74.).max(90.)
                        },
                        button_row_height,
                    ),
                );
                if button.clicked() {
                    self.field_type_picker = Some(FieldTypePicker {
                        anchor: button.rect,
                        owner,
                        array,
                        convert: None,
                        chosen: None,
                    });
                }
            }
        });
        egui::Frame::new()
            .fill(theme::DARK)
            .stroke(Stroke::new(1_f32, theme::LIGHT))
            .inner_margin(4)
            .show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt(("source-field-list", owner))
                    .max_height((height - button_row_height - FIELD_LIST_GAP - 10.).max(40.))
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 0.;
                        for (index, field) in fields.iter().enumerate() {
                            let uid = field["uid"].as_i64().unwrap_or(-1);
                            let selected = self.field_uid == Some(uid);
                            let kind = text(field, "__type", "Int")
                                .trim_start_matches("Array<")
                                .trim_end_matches('>');
                            let item = egui::Frame::new()
                                .fill(if selected {
                                    theme::ACCENT
                                } else {
                                    theme::MEDIUM
                                })
                                .inner_margin(egui::Margin::symmetric(5, 4))
                                .show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        let menu_size = egui::vec2(18., 30.);
                                        ui.add(
                                            egui::Label::new(RichText::new("≡").color(
                                                if selected {
                                                    Color32::BLACK
                                                } else {
                                                    theme::TEXT
                                                },
                                            ))
                                            .sense(Sense::drag()),
                                        )
                                        .dnd_set_drag_payload((owner, uid));
                                        let name_width = ui.available_width()
                                            - FIELD_BADGE_WIDTH
                                            - menu_size.x
                                            - 2. * ui.spacing().item_spacing.x;
                                        let (rect, response) = ui.allocate_exact_size(
                                            egui::vec2(name_width.max(25.), 30.),
                                            Sense::click(),
                                        );
                                        let name = definition_names::label(field, "Field");
                                        let ink = if selected {
                                            Color32::BLACK
                                        } else {
                                            Color32::WHITE
                                        };
                                        let caption =
                                            definition_names::Caption::entity(field, "Field");
                                        let elided = caption.paint(
                                            ui,
                                            rect.with_min_x(rect.left() + 8.),
                                            FontId::proportional(14.),
                                            ink,
                                            if selected { theme::ACCENT } else { theme::DARK },
                                        );
                                        caption.tooltip(&response, elided);
                                        response.widget_info(|| {
                                            egui::WidgetInfo::selected(
                                                egui::WidgetType::SelectableLabel,
                                                true,
                                                selected,
                                                name,
                                            )
                                        });
                                        if response.clicked() {
                                            self.select_field_definition(ui.ctx(), owner, uid);
                                        }
                                        field_type_badge(ui, kind, field["isArray"] == true);
                                        source_definition_menu(
                                            ui,
                                            Some(menu_size),
                                            &response,
                                            |ui| {
                                                self.clipboard_menu(
                                                    ui,
                                                    ClipTarget::Field {
                                                        owner,
                                                        uid: Some(uid),
                                                    },
                                                );
                                            },
                                        );
                                    });
                                });
                            if let Some(payload) =
                                item.response.dnd_hover_payload::<(Option<i64>, i64)>()
                                && payload.0 == owner
                                && payload.1 != uid
                            {
                                ui.painter().hline(
                                    item.response.rect.x_range(),
                                    item.response.rect.top(),
                                    Stroke::new(2_f32, theme::ACCENT),
                                );
                            }
                            if let Some(payload) =
                                item.response.dnd_release_payload::<(Option<i64>, i64)>()
                                && payload.0 == owner
                                && payload.1 != uid
                            {
                                self.edit("Field reordered", |p| {
                                    p.reorder_field_definition(payload.1, index)
                                });
                            }
                            ui.add_space(2.);
                        }
                        self.definition_list_paste_menu(ui, ClipTarget::Field { owner, uid: None });
                    });
            });
    }
}

fn field_display_select<'a>(
    ui: &mut egui::Ui,
    id: &str,
    width: f32,
    value: &mut &'a str,
    options: impl Iterator<Item = (&'a str, &'a str)> + Clone,
) {
    if let Some(next) = ui
        .allocate_ui_with_layout(
            egui::vec2(width, FIELD_SELECT_HEIGHT),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.set_max_width(width);
                source_controls::form_choice(ui, id, FIELD_SELECT_HEIGHT, value, options)
            },
        )
        .inner
    {
        *value = next;
    }
}

impl EditorApp {
    pub(in crate::app::panels) fn source_field_properties(
        &mut self,
        ui: &mut egui::Ui,
        def: &Value,
    ) {
        let previous_spacing = ui.spacing().item_spacing.y;
        ui.spacing_mut().item_spacing.y = 10.;
        source_controls::form_heading_line(ui, "General settings");
        let uid = def["uid"].as_i64().unwrap();
        let public = text(def, "__type", "Int");
        let kind = public.trim_start_matches("Array<").trim_end_matches('>');
        let array = def["isArray"] == true;
        source_controls::form_row(ui, "Type", "Type", FIELD_LABEL_WIDTH, |ui| {
            ui.spacing_mut().item_spacing.x = 0.;
            ui.spacing_mut().button_padding.x = 4.;
            let type_width = (ui.available_width() - 73.).max(40.);
            let (rect, _) = ui.allocate_exact_size(egui::vec2(type_width, 33.), Sense::hover());
            let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
            painter.rect_stroke(
                rect,
                0.,
                Stroke::new(1_f32, theme::LIGHT),
                StrokeKind::Inside,
            );
            let caption = self
                .project
                .as_ref()
                .and_then(|p| p.field_enum_definition(def, kind))
                .filter(|d| definition_names::display_name(d).is_some())
                .map_or_else(
                    || field_type_caption(kind, array),
                    |d| {
                        field_type_caption(
                            &format!("LocalEnum.{}", definition_names::choice(d, kind)),
                            array,
                        )
                    },
                );
            let ink = theme::TEXT.gamma_multiply(0.6);
            let text = painter.layout_job(definition_names::choice_job(
                ui,
                &caption,
                FontId::monospace(14.),
                ink,
                theme::MEDIUM,
            ));
            painter.galley(
                rect.left_center()
                    + egui::vec2(source_controls::FORM_TEXT_INSET.into(), -text.size().y / 2.),
                text,
                ink,
            );
            let convert = orange(ui, "CONVERT", egui::vec2(73., 33.));
            if convert.clicked() {
                self.field_type_picker = Some(FieldTypePicker {
                    anchor: convert.rect,
                    owner: self.field_owner,
                    array,
                    convert: Some(uid),
                    chosen: None,
                });
            }
        });
        let mut patch = form_with_label_width(
            ui,
            def,
            &[P("identifier", "Field identifier", W::Text)],
            FIELD_LABEL_WIDTH,
        );
        let display =
            source_controls::form_row(ui, "Display name", "displayName", FIELD_LABEL_WIDTH, |ui| {
                definition_names::input(ui, uid, def, ui.available_width())
            });
        let docs = form_with_label_width(
            ui,
            def,
            &[P("doc", "Documentation", W::Text)],
            FIELD_LABEL_WIDTH,
        );
        patch
            .as_object_mut()
            .unwrap()
            .extend(docs.as_object().unwrap().clone());
        if let Some(owner) = self.field_owner {
            let can_export = self.project.as_ref().is_some_and(|project| {
                project.json["defs"]["entities"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|def| def["uid"] == owner && def["exportToToc"] == true)
            });
            source_controls::form_row(
                ui,
                "Export to ToC",
                "exportToToc",
                FIELD_LABEL_WIDTH,
                |ui| {
                    let mut checked = def["exportToToc"] == true;
                    if ui
                        .add_enabled_ui(can_export, |ui| source_checkbox(ui, &mut checked, ""))
                        .inner
                        .changed()
                    {
                        patch["exportToToc"] = json!(checked);
                    }
                },
            );
        }
        if matches!(kind, "String" | "Multilines") || kind.contains("Enum.") {
            let searchable = form_with_label_width(
                ui,
                def,
                &[P("searchable", "Searchable", W::Bool)],
                FIELD_LABEL_WIDTH,
            );
            if let Some(value) = searchable.get("searchable") {
                patch["searchable"] = value.clone();
            }
        }
        source_controls::form_heading_line(ui, "Value specifications");
        if !matches!(kind, "Point" | "EntityRef" | "Tile" | "FilePath")
            && let Ok(value) = self.project.as_ref().unwrap().field_default_value(def)
        {
            let label = match kind {
                "Bool" => "Default state",
                "Color" => "Default color",
                _ => "Default value",
            };
            if let Some(value) =
                source_controls::form_row(ui, label, label, FIELD_LABEL_WIDTH, |ui| {
                    if matches!(kind, "Int" | "Float") {
                        let current = def["defaultOverride"]["params"][0]
                            .as_number()
                            .map(ToString::to_string);
                        let hint = if value.is_null() {
                            locale::tr(ui, "(null)").to_owned()
                        } else {
                            value.to_string()
                        };
                        let width = ui.available_width();
                        source_controls::edit_text(
                            ui,
                            ("field-numeric-default", uid),
                            current.as_deref().unwrap_or(""),
                            |ui, draft, id| {
                                ui.add_sized(
                                    [width, 33.],
                                    source_controls::form_text_box(draft).id(id).hint_text(hint),
                                )
                            },
                        )
                        .map(|raw| source_field_number(&raw, kind))
                    } else {
                        ui.vertical(|ui| {
                            scalar_editor(ui, self.project.as_ref().unwrap(), kind, &value, def)
                        })
                        .inner
                    }
                })
            {
                self.edit("Field default changed", |p| p.set_field_default(uid, value));
            }
        }
        if matches!(kind, "Int" | "Float") {
            source_controls::form_row(ui, "Limits", "Limits", FIELD_LABEL_WIDTH, |ui| {
                ui.spacing_mut().item_spacing.x = 4.;
                let width = ((ui.available_width() - 24.) / 2.).max(40.);
                for (key, hint) in [("min", "Min"), ("max", "Max")] {
                    if key == "max" {
                        ui.label(locale::tr(ui, "to"));
                    }
                    let current = def[key].as_f64().map(|value| value.to_string());
                    if let Some(raw) = source_controls::edit_text(
                        ui,
                        key,
                        current.as_deref().unwrap_or(""),
                        |ui, draft, id| {
                            let edit = source_controls::form_text_box(draft)
                                .id(id)
                                .hint_text(locale::tr(ui, hint))
                                .desired_width(width);
                            source_controls::input_help(ui.add_sized([width, 33.], edit), key)
                        },
                    ) {
                        patch[key] = source_field_number(&raw, kind);
                    }
                }
            });
        }
        let mut properties = Vec::new();
        if !matches!(kind, "Bool" | "Tile") {
            properties.push(P(
                "canBeNull",
                if array {
                    "Can contain nulls"
                } else if matches!(kind, "FilePath" | "Point" | "EntityRef") {
                    "Is optional"
                } else {
                    "Can be null"
                },
                W::Bool,
            ));
        }
        if kind == "FilePath" {
            properties.push(P("acceptFileTypes", "File extensions", W::Text));
        }
        if kind == "String" {
            let mut identifier_only = def["levelEditor"]["identifierOnly"] == true;
            if source_controls::checkbox(ui, &mut identifier_only, "Require an English identifier")
                .changed()
            {
                let mut meta = def.get("levelEditor").cloned().unwrap_or_else(|| json!({}));
                if identifier_only {
                    meta["identifierOnly"] = json!(true);
                } else if let Some(obj) = meta.as_object_mut() {
                    obj.remove("identifierOnly");
                }
                patch["levelEditor"] = meta;
            }
            if !identifier_only {
                properties.push(P("regex", "Regex check", W::Text));
            }
        }
        if kind == "Multilines" {
            let current = text(def, "textLanguageMode", "");
            source_controls::form_row(
                ui,
                "Syntax highlighting",
                "textLanguageMode",
                FIELD_LABEL_WIDTH,
                |ui| {
                    if let Some(mode) = source_controls::form_choice(
                        ui,
                        ("field-language", uid),
                        FIELD_SELECT_HEIGHT,
                        current,
                        [
                            ("", "Plain text"),
                            ("LangJson", "JSON"),
                            ("LangXml", "XML/HTML"),
                            ("LangMarkdown", "Markdown"),
                            ("LangRuby", "Ruby"),
                            ("LangPython", "Python"),
                            ("LangHaxe", "Haxe"),
                            ("LangJS", "Javascript"),
                            ("LangLua", "Lua"),
                            ("LangC", "C/C++/C#"),
                            ("LangLog", "Log file"),
                        ]
                        .into_iter(),
                    ) {
                        patch["textLanguageMode"] = json!((!mode.is_empty()).then_some(mode));
                    }
                },
            );
        }
        let mut specs = def.clone();
        if kind == "FilePath" {
            specs["acceptFileTypes"] = json!(
                def["acceptFileTypes"]
                    .as_array()
                    .map(|values| values
                        .iter()
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>()
                        .join("  "))
                    .unwrap_or_default()
            );
        }
        if let Some(obj) =
            form_with_label_width(ui, &specs, &properties, FIELD_LABEL_WIDTH).as_object()
        {
            patch.as_object_mut().unwrap().extend(obj.clone());
        }
        if kind == "FilePath"
            && let Some(raw) = patch["acceptFileTypes"].as_str()
        {
            patch["acceptFileTypes"] = source_file_types(raw);
        }
        let mut tile_default_edit = None;
        if kind == "Tile" {
            let project = self.project.as_ref().unwrap();
            let atlas = def["tilesetUid"].as_i64();
            let bound = atlas.is_some_and(|atlas| project.tileset(atlas).is_some());
            let tile = if bound {
                project.field_default_value(def).unwrap_or(Value::Null)
            } else {
                Value::Null
            };
            let optional_label = if array {
                "Can contain nulls"
            } else {
                "Is optional"
            };
            source_controls::form_row(ui, optional_label, "canBeNull", FIELD_LABEL_WIDTH, |ui| {
                let mut optional = def["canBeNull"] == true;
                if ui
                    .add_enabled_ui(tile.is_null(), |ui| source_checkbox(ui, &mut optional, ""))
                    .inner
                    .changed()
                {
                    patch["canBeNull"] = json!(optional);
                }
            });
            source_controls::form_row(ui, "Tileset", "tilesetUid", FIELD_LABEL_WIDTH, |ui| {
                let placeholder = locale::tr(ui, "-- Pick a tileset --");
                let mut candidates = Vec::new();
                if atlas.is_none() {
                    candidates.push((None, std::borrow::Cow::Borrowed(placeholder)));
                }
                candidates.extend(
                    self.project.as_ref().unwrap().json["defs"]["tilesets"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|tileset| {
                            Some((
                                Some(tileset["uid"].as_i64()?),
                                definition_names::choice(tileset, "Tileset"),
                            ))
                        }),
                );
                let options: Vec<_> = candidates
                    .iter()
                    .map(|(_, label)| (label.as_ref(), None))
                    .collect();
                let current = candidates.iter().position(|(id, _)| *id == atlas);
                let title = current.map_or("", |index| options[index].0);
                let appearance = if atlas.is_none() {
                    source_controls::FormSelectAppearance::Required
                } else {
                    source_controls::FormSelectAppearance::Normal
                };
                let width = if bound {
                    ui.available_width() * 0.5
                } else {
                    ui.available_width()
                };
                let selected = ui
                    .allocate_ui_with_layout(
                        egui::vec2(width, 29.),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            source_controls::form_select(
                                ui,
                                ("field-tile-atlas", uid),
                                29.,
                                &options,
                                current,
                                title,
                                appearance,
                            )
                        },
                    )
                    .inner;
                if let Some(index) = selected.filter(|i| Some(*i) != current) {
                    patch["tilesetUid"] = json!(candidates[index].0);
                }
                if bound {
                    ui.weak(locale::tr(ui, "Default:"));
                    tile_default_edit = ui
                        .push_id(("field-default-tile", uid), |ui| {
                            self.value_tile_thumbnail(ui, atlas, &tile, true, false)
                        })
                        .inner;
                    if !tile.is_null()
                        && source_controls::icon_button(
                            ui,
                            egui::include_image!("../../assets/icons/clear.svg"),
                            "Clear default value",
                            [42., 35.],
                            theme::LIGHT,
                        )
                        .clicked()
                    {
                        tile_default_edit = Some(Value::Null);
                    }
                }
            });
        }
        if kind == "EntityRef" {
            let policy = text(def, "allowedRefs", "OnlySame");
            source_controls::form_row(
                ui,
                "Reference options",
                "Reference options",
                FIELD_LABEL_WIDTH,
                |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 16.;
                        ui.style_mut()
                            .text_styles
                            .insert(egui::TextStyle::Button, theme::TextRole::FormValue.font());
                        for (key, label) in [
                            ("symmetricalRef", "Symmetrical"),
                            ("allowOutOfLevelRef", "In any level"),
                            ("autoChainRef", "Auto-chain"),
                        ] {
                            if key == "autoChainRef" {
                                ui.end_row();
                            }
                            let mut checked = def[key] == true;
                            if ui
                                .add_enabled_ui(
                                    key != "symmetricalRef" || policy == "OnlySame",
                                    |ui| source_checkbox(ui, &mut checked, label),
                                )
                                .inner
                                .changed()
                            {
                                patch[key] = json!(checked);
                            }
                        }
                    });
                },
            );
            source_controls::form_row(
                ui,
                "Allowed references",
                "allowedRefs",
                FIELD_LABEL_WIDTH,
                |ui| {
                    ui.vertical(|ui| {
                        use source_controls::searchable_select;
                        let project = self.project.as_ref().unwrap();
                        let entities = project.json["defs"]["entities"].as_array().unwrap();
                        let owner_name = entities
                            .iter()
                            .find(|entity| entity["uid"].as_i64() == self.field_owner)
                            .map_or("", |entity| definition_names::label(entity, ""));
                        let same =
                            locale::format(ui, "Only another '{name}'s", &[("name", owner_name)]);
                        let policies = ["Any", "OnlySame", "OnlyTags", "OnlySpecificEntity"];
                        let options = [
                            locale::tr(ui, "Any entity"),
                            same.as_str(),
                            locale::tr(ui, "Any entity with one of the specified tags"),
                            locale::tr(ui, "Only a specific Entity"),
                        ];
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 4.;
                            let current = policies
                                .iter()
                                .position(|value| *value == policy)
                                .unwrap_or(1);
                            let width = ui.available_width();
                            let width = if policy == "OnlySpecificEntity" {
                                (width - ui.spacing().item_spacing.x) / 2.
                            } else {
                                width
                            };
                            if let Some((index, _)) = searchable_select(
                                ui,
                                ("field-reference-policy", uid),
                                width,
                                options[current],
                                current,
                                &options,
                            )
                            .filter(|(index, _)| *index != current)
                            {
                                let next = policies[index];
                                patch["allowedRefs"] = json!(next);
                                if matches!(next, "Any" | "OnlyTags") {
                                    patch["symmetricalRef"] = json!(false);
                                }
                                if next == "OnlySpecificEntity" {
                                    patch["allowedRefsEntityUid"] = json!(self.field_owner);
                                }
                            }
                            if policy == "OnlySpecificEntity" {
                                let names: Vec<_> = entities
                                    .iter()
                                    .map(|entity| definition_names::choice(entity, "Entity"))
                                    .collect();
                                let options: Vec<_> =
                                    names.iter().map(|name| name.as_ref()).collect();
                                let current = entities.iter().position(|entity| {
                                    entity["uid"] == def["allowedRefsEntityUid"]
                                });
                                let title = current.map_or_else(
                                    || locale::tr(ui, "Choose entity"),
                                    |index| options[index],
                                );
                                if let Some((index, _)) = searchable_select(
                                    ui,
                                    ("field-reference-type", uid),
                                    ui.available_width(),
                                    title,
                                    current.unwrap_or(0),
                                    &options,
                                )
                                .filter(|(index, _)| Some(*index) != current)
                                {
                                    patch["allowedRefsEntityUid"] = entities[index]["uid"].clone();
                                }
                            }
                        });
                        if policy == "OnlyTags"
                            && let Some(tag_editor::Change::Set(tags)) = tag_editor::show(
                                ui,
                                project,
                                tag_editor::Field::ReferenceTargets,
                                uid,
                                &def["allowedRefTags"],
                            )
                        {
                            patch["allowedRefTags"] = tags;
                        }
                    });
                },
            );
        }
        if array {
            use source_controls::{NumberStyle, number_input_sized};
            source_controls::form_row(
                ui,
                "Array length",
                "arrayMinLength",
                FIELD_LABEL_WIDTH,
                |ui| {
                    ui.spacing_mut().item_spacing.x = 4.;
                    let width = ((ui.available_width() - 24.) / 2.).max(40.);
                    for (key, opposite, placeholder, minimum) in [
                        ("arrayMinLength", "arrayMaxLength", "min length", true),
                        ("arrayMaxLength", "arrayMinLength", "max length", false),
                    ] {
                        if !minimum {
                            ui.label(locale::tr(ui, "to"));
                        }
                        let current = def[key].as_i64().map(|n| n.to_string());
                        if let Some(raw) = number_input_sized(
                            ui,
                            key,
                            current.as_deref().unwrap_or(""),
                            NumberStyle::Plain {
                                placeholder: Some(placeholder),
                            },
                            width,
                        ) {
                            let length = raw.trim().parse::<i64>().unwrap_or(0).clamp(0, 99_999);
                            patch[key] = if length == 0 {
                                Value::Null
                            } else {
                                json!(length)
                            };
                            if length > 0
                                && def[opposite].as_i64().is_some_and(|bound| {
                                    if minimum {
                                        bound < length
                                    } else {
                                        bound > length
                                    }
                                })
                            {
                                patch[opposite] = json!(length);
                            }
                        }
                    }
                },
            );
        }
        source_controls::form_heading_line(ui, "Display");
        ui.push_id(uid, |ui| {
            self.source_field_display(ui, def, kind, array, &mut patch)
        });
        ui.spacing_mut().item_spacing.y = previous_spacing;
        let owner = self.field_owner;
        if changed(&patch) || tile_default_edit.is_some() || display.is_some() {
            self.edit("Field definition changed", |p| {
                if changed(&patch) {
                    p.update_field_definition(uid, &patch)?;
                }
                if let Some(name) = display {
                    let defs = &mut p.json["defs"];
                    let fields = if let Some(owner) = owner {
                        let entity = defs["entities"]
                            .as_array_mut()
                            .and_then(|list| list.iter_mut().find(|d| d["uid"] == owner))
                            .ok_or_else(|| {
                                ldtk_core::Error::Invalid("Missing field owner".into())
                            })?;
                        &mut entity["fieldDefs"]
                    } else {
                        &mut defs["levelFields"]
                    };
                    let field = fields
                        .as_array_mut()
                        .and_then(|list| list.iter_mut().find(|d| d["uid"] == uid))
                        .ok_or_else(|| ldtk_core::Error::Invalid("Missing field".into()))?;
                    definition_names::set_name(field, &name)?;
                }
                if let Some(tile) = tile_default_edit {
                    p.set_field_default(uid, tile)?;
                }
                Ok(())
            });
        }
    }
    fn source_field_display(
        &self,
        ui: &mut egui::Ui,
        def: &Value,
        kind: &str,
        array: bool,
        patch: &mut Value,
    ) {
        let entity = self.field_owner.is_some();
        let point = kind == "Point";
        let reference = kind == "EntityRef";
        let number = matches!(kind, "Int" | "Float");
        let enumeration = kind.contains("Enum.");
        let tile = kind == "Tile" || enumeration;
        let path = kind == "FilePath";
        let identifier = definition_names::label(def, "Field");
        let name_and_value = if array {
            locale::format(
                ui,
                r#"Show "{identifier}=[...values...]""#,
                &[("identifier", identifier)],
            )
        } else {
            locale::format(
                ui,
                r#"Show "{identifier}=...""#,
                &[("identifier", identifier)],
            )
        };
        let value_only = if array {
            "Show values only"
        } else {
            "Show value only"
        };
        let isolated_point = if array {
            "Show isolated points"
        } else {
            "Show isolated point"
        };
        let connected_point = if array {
            "Show star of points"
        } else {
            "Show connected point"
        };
        let entity_tile = if path {
            "Replace entity tile (image file only)"
        } else {
            "Replace entity tile"
        };
        let options = [
            ("Hidden", "Do not show", true),
            ("ValueOnly", value_only, !point),
            ("NameAndValue", &name_and_value, true),
            (
                "EntityTile",
                entity_tile,
                entity && (tile || path && !array),
            ),
            (
                "LevelTile",
                "Replace level render in world view",
                !entity && tile,
            ),
            ("Points", isolated_point, entity && point),
            ("PointStar", connected_point, entity && point),
            ("PointPath", "Show path of points", entity && point && array),
            (
                "PointPathLoop",
                "Show path of points (looping)",
                entity && point && array,
            ),
            ("RadiusPx", "As a radius (px)", entity && number && !array),
            (
                "RadiusGrid",
                "As a radius (grid-based)",
                entity && number && !array,
            ),
            ("ArrayCountWithLabel", "Show array length with label", array),
            ("ArrayCountNoLabel", "Show array length only", array),
            (
                "RefLinkBetweenPivots",
                "Reference link (using pivot coord)",
                reference,
            ),
            (
                "RefLinkBetweenCenters",
                "Reference link (using center coord)",
                reference,
            ),
        ];
        let current = text(def, "editorDisplayMode", "Hidden");
        let mut mode = current;
        let text_mode = matches!(
            current,
            "ValueOnly" | "NameAndValue" | "ArrayCountWithLabel" | "ArrayCountNoLabel"
        );
        let link = matches!(
            current,
            "PointStar"
                | "PointPath"
                | "PointPathLoop"
                | "RefLinkBetweenPivots"
                | "RefLinkBetweenCenters"
        );
        let color = !matches!(current, "Hidden" | "EntityTile" | "LevelTile");
        source_controls::form_row_sized(
            ui,
            "Display in editor",
            "editorDisplayMode",
            egui::vec2(FIELD_LABEL_WIDTH, FIELD_SELECT_HEIGHT),
            |ui| {
                ui.spacing_mut().item_spacing.x = 4.;
                ui.horizontal_wrapped(|ui| {
                    let position_width = if entity && text_mode { 114. } else { 0. };
                    let link_width = if link { 137. } else { 0. };
                    let world_width = if entity { 0. } else { 185. };
                    let scale_width = if text_mode { 62. } else { 0. };
                    let color_width = if color { 70. } else { 0. };
                    let accessory_width =
                        position_width + link_width + world_width + scale_width + color_width;
                    let mode_width = (ui.available_width() - accessory_width).max(64.);
                    field_display_select(
                        ui,
                        "field-display-mode",
                        mode_width,
                        &mut mode,
                        options
                            .into_iter()
                            .filter_map(|(key, label, allowed)| allowed.then_some((key, label))),
                    );
                    if entity && text_mode {
                        let original = text(def, "editorDisplayPos", "Above");
                        let mut position = original;
                        field_display_select(
                            ui,
                            "field-display-position",
                            position_width - 4.,
                            &mut position,
                            ["Above", "Center", "Beneath"]
                                .into_iter()
                                .map(|option| (option, option)),
                        );
                        if position != original {
                            patch["editorDisplayPos"] = json!(position);
                        }
                    }
                    if link {
                        let original = text(def, "editorLinkStyle", "ZigZag");
                        let mut style = original;
                        field_display_select(
                            ui,
                            "field-link-style",
                            link_width - 4.,
                            &mut style,
                            [
                                ("ZigZag", "Zig-zag"),
                                ("StraightArrow", "Straight arrow"),
                                ("CurvedArrow", "Curved arrow"),
                                ("ArrowsLine", "Line of arrows"),
                                ("DashedLine", "Dashed line"),
                            ]
                            .into_iter(),
                        );
                        if style != original {
                            patch["editorLinkStyle"] = json!(style);
                        }
                    }
                    if !entity {
                        let mut world_view = def["editorShowInWorld"].as_bool().unwrap_or(true);
                        let checkbox = ui.allocate_ui_with_layout(
                            egui::vec2(world_width - 4., 32.),
                            egui::Layout::left_to_right(egui::Align::Center),
                            |ui| {
                                source_controls::checkbox_with_help(
                                    ui,
                                    &mut world_view,
                                    "Show in world view",
                                    "editorShowInWorld",
                                )
                            },
                        );
                        if checkbox.inner.changed() {
                            patch["editorShowInWorld"] = json!(world_view);
                        }
                    }
                    if text_mode {
                        let before =
                            (def["editorDisplayScale"].as_f64().unwrap_or(1.) * 100.).round();
                        let mut percent = before;
                        let response = ui_commit::sized_drag_value(
                            ui,
                            [scale_width - 4., 32.],
                            egui::DragValue::new(&mut percent)
                                .speed(1.)
                                .range(10. ..=3_276_700.)
                                .clamp_existing_to_range(false)
                                .max_decimals(0)
                                .update_while_editing(false)
                                .custom_parser(|raw| {
                                    Some(
                                        raw.trim()
                                            .trim_end_matches('%')
                                            .trim_end()
                                            .parse::<f64>()
                                            .ok()
                                            .filter(|value| value.is_finite())
                                            .unwrap_or(100.)
                                            .round(),
                                    )
                                }),
                        );
                        response.action_tooltip(locale::tr(ui, "Display scale (%)"));
                        if percent != before {
                            patch["editorDisplayScale"] = json!(percent.round() / 100.);
                        }
                    }
                    if color {
                        let project = self.project.as_ref().unwrap();
                        let inherited = if let Some(owner) = self.field_owner {
                            let entity = &project.json["defs"]["entities"];
                            let entity = entity
                                .as_array()
                                .into_iter()
                                .flatten()
                                .find(|def| def["uid"] == owner);
                            entity
                                .and_then(|def| def["color"].as_str())
                                .map_or(theme::TEXT, theme::color)
                        } else {
                            let background = self
                                .selected
                                .and_then(|key| project.level(key))
                                .map_or_else(
                                    || {
                                        theme::color(text(
                                            &project.json,
                                            "defaultLevelBgColor",
                                            "#696A79",
                                        ))
                                    },
                                    |level| canvas::level_smart_color(project, level),
                                );
                            background.lerp_to_gamma(Color32::WHITE, 0.45)
                        };
                        let mut value = def["editorDisplayColor"]
                            .as_str()
                            .map(theme::color)
                            .map(|c| [c.r(), c.g(), c.b()]);
                        if source_colors::inherited_color_editor(ui, &mut value, inherited)
                            .changed()
                        {
                            patch["editorDisplayColor"] = value.map_or(Value::Null, |[r, g, b]| {
                                json!(format!("#{r:02X}{g:02X}{b:02X}"))
                            });
                        }
                    }
                });
            },
        );
        if mode != current {
            patch["editorDisplayMode"] = json!(mode);
        }
        if number {
            source_controls::form_row(
                ui,
                "Prefix/suffix",
                "editorTextPrefix",
                FIELD_LABEL_WIDTH,
                |ui| {
                    ui.spacing_mut().item_spacing.x = 4.;
                    let width = ((ui.available_width() - 39.) / 2.).max(30.);
                    let affix_size = egui::vec2(width, 33.);
                    for (key, prefix) in [("editorTextPrefix", true), ("editorTextSuffix", false)] {
                        if !prefix {
                            ui.label("1234");
                        }
                        if let Some(value) =
                            ui_fields::buffered_text_sized(ui, key, text(def, key, ""), affix_size)
                        {
                            let value = if prefix {
                                value.trim_start()
                            } else {
                                value.trim_end()
                            };
                            patch[key] = if value.is_empty() {
                                Value::Null
                            } else {
                                json!(value)
                            };
                        }
                    }
                },
            );
        }
        let color_label = if entity {
            "Override entity color"
        } else {
            "Override level color"
        };
        for (key, label, visible, enabled) in [
            ("editorAlwaysShow", "Always show", true, mode != "Hidden"),
            (
                "editorCutLongValues",
                "Only show an excerpt in editor",
                matches!(kind, "String" | "Multilines"),
                true,
            ),
            (
                "useForSmartColor",
                color_label,
                kind == "Color" || enumeration,
                true,
            ),
        ] {
            if visible {
                source_controls::form_row(ui, label, key, FIELD_LABEL_WIDTH, |ui| {
                    let mut checked = def[key].as_bool().unwrap_or(false);
                    if ui
                        .add_enabled_ui(enabled, |ui| source_checkbox(ui, &mut checked, ""))
                        .inner
                        .changed()
                    {
                        patch[key] = json!(checked);
                    }
                });
            }
        }
    }

    pub(super) fn source_field_type_picker(&mut self, ctx: &egui::Context) {
        let Some(mut picker) = self.field_type_picker.take() else {
            return;
        };
        let id = egui::Id::new("source-field-type-picker");
        let FieldTypePicker {
            anchor,
            owner,
            array,
            convert,
            ..
        } = picker;
        let mut apply = None;
        let mut open;
        if let Some(kind) = &picker.chosen {
            let modal = project_dialogs::show_dialog(
                ctx,
                id.with("confirm"),
                "Convert field type",
                440.,
                |ui| {
                    ui.colored_label(theme::ACCENT, locale::tr(ui, "Converting changes existing values and defaults. Values incompatible with the chosen type will be cleared."));
                    let caption = field_type_caption(kind, array);
                    ui.label(locale::format(
                        ui,
                        "Convert to {kind}",
                        &[("kind", locale::tr(ui, &caption))],
                    ));
                    ui.horizontal(|ui| {
                        if project_dialogs::action(ui, "Convert all values", true).clicked() {
                            apply = Some(kind.clone());
                        }
                        project_dialogs::action(ui, "Cancel", false).clicked()
                    })
                    .inner
                },
            );
            open = !(modal.inner || modal.should_close());
        } else {
            let viewport = ctx.content_rect();
            let types = if owner.is_some() {
                FIELD_TYPES
            } else {
                &FIELD_TYPES[..9]
            };
            let cols = (((viewport.width() - 8.) / 99.).floor() as usize).clamp(1, 5);
            let side = (viewport.width() - 10.).clamp(32., 97.);
            let width = cols as f32 * (side + 2.) - 2.;
            let height = types.len().div_ceil(cols) as f32 * (side + 2.) + 8.;
            let below = viewport.bottom() - anchor.bottom();
            let above = anchor.top() - viewport.top();
            let flip = below < height && above > below;
            let y = if flip {
                anchor.top() - height.min(above)
            } else {
                anchor.bottom()
            };
            let area = egui::Area::new(id)
                .kind(egui::UiKind::Modal)
                .order(egui::Order::Foreground)
                .sense(Sense::hover())
                .default_width(width + 10.)
                .fixed_pos(egui::pos2(
                    anchor.left().clamp(
                        viewport.left(),
                        (viewport.right() - width - 10.).max(viewport.left()),
                    ),
                    y,
                ));
            let mut choice = None;
            let modal = egui::Modal::new(id)
                .area(area)
                .frame(
                    project_dialogs::dialog_frame(4)
                        .corner_radius(0)
                        .stroke(Stroke::new(1_f32, theme::LIGHT)),
                )
                .show(ctx, |ui| {
                    ui.set_width(width);
                    egui::ScrollArea::vertical()
                        .max_height((above.max(below) - 10.).max(side))
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing = Vec2::splat(2.);
                            for row in types.chunks(cols) {
                                ui.horizontal(|ui| {
                                    for &(kind, label, example) in row {
                                        let card = field_type_card(ui, kind, label, example, side);
                                        if kind == "Enum" {
                                            let defs = &self.project.as_ref().unwrap().json["defs"];
                                            let popup = egui::Popup::menu(&card).frame(
                                                source_controls::context_menu_frame(ui.style()),
                                            );
                                            if let Some(menu) =
                                                popup.show(|ui| field_enum_menu(ui, defs))
                                            {
                                                choice = menu.inner;
                                            }
                                        } else if card.clicked() {
                                            choice = Some(FieldTypeChoice::Type(kind.into()));
                                        }
                                    }
                                });
                            }
                        });
                });
            open = !modal.should_close();
            match choice {
                Some(FieldTypeChoice::OpenEnums) => {
                    self.show_panel(Some(Panel::Enums));
                    open = false;
                }
                Some(FieldTypeChoice::Type(kind)) if convert.is_some() => {
                    picker.chosen = Some(kind)
                }
                Some(FieldTypeChoice::Type(kind)) => apply = Some(kind),
                None => {}
            }
        }
        if let Some(kind) = apply {
            if let Some(uid) = convert {
                if self
                    .edit_recoverable("Field type converted", |p| {
                        p.convert_field_type(uid, &kind, array, true)
                    })
                    .is_some()
                {
                    open = false;
                }
            } else {
                let fields = self.project.as_ref().unwrap();
                let fields = owner
                    .and_then(|uid| {
                        fields.json["defs"]["entities"]
                            .as_array()
                            .and_then(|a| a.iter().find(|d| d["uid"] == uid))
                    })
                    .map(|d| &d["fieldDefs"])
                    .unwrap_or(&fields.json["defs"]["levelFields"]);
                let base = kind.split('.').next_back().unwrap_or(&kind);
                let name = unique_name(
                    base,
                    fields
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(|d| text(d, "identifier", "")),
                );
                if let Some(uid) = self.edit("Field created", |p| {
                    p.add_field_definition(owner, &name, &kind, array)
                }) {
                    self.select_field_definition(ctx, owner, uid);
                    open = false;
                }
            }
        }
        if open {
            self.field_type_picker = Some(picker);
        }
    }
}
