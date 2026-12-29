use super::*;
use crate::app::chrome::ActionTooltip as _;

const SOURCE_ICON_SIZE: Vec2 = Vec2::new(23., 24.);
const MISSING_BACKGROUND: Color32 = Color32::from_rgb(0x79, 0x11, 0x05);

#[derive(Clone, Copy, PartialEq)]
enum FileStatus {
    Current,
    Modified,
    Missing,
}

fn file_status(
    ui: &egui::Ui,
    project: &Project,
    path: &std::path::Path,
    checksum: &str,
) -> FileStatus {
    const INTERVAL: std::time::Duration = std::time::Duration::from_secs(1);
    let id = ui.make_persistent_id(("enum-source-file-status", path));
    if let Some((checked, known_checksum, status)) = ui
        .ctx()
        .data(|data| data.get_temp::<(Instant, String, FileStatus)>(id))
        && known_checksum == checksum
        && let Some(remaining) = INTERVAL.checked_sub(checked.elapsed())
    {
        ui.ctx().request_repaint_after(remaining);
        return status;
    }
    // The panel renders every frame. Only hash a source at the status refresh interval.
    let status = match project.external_enum_source_changed(path) {
        Ok(false) => FileStatus::Current,
        Ok(true) => FileStatus::Modified,
        Err(_) => FileStatus::Missing,
    };
    ui.ctx()
        .data_mut(|data| data.insert_temp(id, (Instant::now(), checksum.to_owned(), status)));
    ui.ctx().request_repaint_after(INTERVAL);
    status
}

impl EditorApp {
    pub(super) fn source_external_enum_group(
        &mut self,
        ui: &mut egui::Ui,
        source: &str,
        definitions: &[Value],
        filtering: bool,
    ) {
        let project = self.project.as_ref().unwrap();
        let Ok(path) = project.make_absolute_file_path(source) else {
            return;
        };
        let status = file_status(
            ui,
            project,
            &path,
            text(&definitions[0], "externalFileChecksum", ""),
        );
        let key = format!(
            "{}_externalEnums_tag_{source}",
            text(&project.json, "iid", "")
        );
        let mut open = filtering || self.settings.ui_state_int(&key, None, 1) != 0;
        let name = source.rsplit(['/', '\\']).next().unwrap_or(source);
        let missing = status == FileStatus::Missing;
        ui.push_id(source, |ui| {
            egui::Frame::new()
                .fill(theme::DARK)
                .stroke(Stroke::new(1_f32, theme::LIGHT))
                .show(ui, |ui| {
                    egui::Frame::new()
                        .fill(if missing {
                            MISSING_BACKGROUND
                        } else {
                            GROUP_BAR
                        })
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 1.;
                                let button_count = if missing { 2. } else { 3. };
                                let row_width = (ui.available_width()
                                    - button_count
                                        * (SOURCE_ICON_SIZE.x + ui.spacing().item_spacing.x))
                                    .max(12.);
                                let (name_rect, name_response) = ui.allocate_exact_size(
                                    egui::vec2(row_width, SOURCE_ICON_SIZE.y),
                                    if filtering {
                                        Sense::hover()
                                    } else {
                                        Sense::click()
                                    },
                                );
                                if !filtering {
                                    if name_response.clicked() {
                                        open = !open;
                                        self.settings.set_ui_state_int(&key, None, i64::from(open));
                                    }
                                    source_controls::disclosure_icon(open).paint_at(
                                        ui,
                                        Rect::from_center_size(
                                            name_rect.left_center() + egui::vec2(12., 0.),
                                            Vec2::splat(20.),
                                        ),
                                    );
                                }
                                if source_controls::single_line_text(
                                    ui,
                                    name_rect.with_min_x(
                                        name_rect.left() + if filtering { 6. } else { 25. },
                                    ),
                                    Align2::LEFT_CENTER,
                                    name,
                                    FontId::new(
                                        13.333,
                                        egui::FontFamily::Name("panel-title".into()),
                                    ),
                                    Color32::WHITE,
                                ) {
                                    name_response.clone().detail_tooltip(source);
                                }
                                if source_controls::icon_button(
                                    ui,
                                    egui::include_image!("../../assets/icons/refresh.svg"),
                                    "Reload and synchronize Enums",
                                    SOURCE_ICON_SIZE,
                                    theme::MEDIUM,
                                )
                                .clicked()
                                {
                                    if missing {
                                        self.retry_resource(ui.ctx(), &path);
                                    } else {
                                        self.begin_enum_sync(ui.ctx(), path.clone());
                                    }
                                }
                                if !missing
                                    && source_controls::icon_button(
                                        ui,
                                        egui::include_image!("../../assets/icons/locate.svg"),
                                        "Locate file",
                                        SOURCE_ICON_SIZE,
                                        theme::MEDIUM,
                                    )
                                    .clicked()
                                {
                                    self.locate_project_path(path.clone(), true);
                                }
                                if source_controls::icon_button(
                                    ui,
                                    egui::include_image!("../../assets/icons/delete.svg"),
                                    "Remove this external Enum source",
                                    SOURCE_ICON_SIZE,
                                    Color32::from_rgb(113, 20, 5),
                                )
                                .clicked()
                                {
                                    self.pending_enum_removal = Some(source.to_owned());
                                }
                            });
                            let warning = match status {
                                FileStatus::Current => None,
                                FileStatus::Modified => Some("FILE WAS MODIFIED, PLEASE USE SYNC."),
                                FileStatus::Missing => Some("FILE NOT FOUND!"),
                            };
                            if let Some(warning) = warning {
                                egui::Frame::new()
                                    .outer_margin(egui::Margin {
                                        left: 24,
                                        right: 1,
                                        top: 0,
                                        bottom: 1,
                                    })
                                    .fill(SOURCE_ORANGE)
                                    .stroke(Stroke::new(1_f32, Color32::WHITE.gamma_multiply(0.60)))
                                    .corner_radius(3.)
                                    .inner_margin(8)
                                    .show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        ui.label(
                                            RichText::new(locale::tr(ui, warning))
                                                .size(12.)
                                                .color(Color32::WHITE),
                                        );
                                    });
                            }
                        });
                    if open {
                        egui::Frame::new().inner_margin(12).show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = 1.;
                            for def in definitions {
                                let uid = def["uid"].as_i64().unwrap();
                                let selected = self.definition_uid == Some(uid);
                                egui::Frame::new()
                                    .fill(if selected {
                                        theme::ACCENT
                                    } else if missing {
                                        MISSING_BACKGROUND
                                    } else {
                                        theme::MEDIUM
                                    })
                                    .show(ui, |ui| {
                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = 1.;
                                            let row = definition_sidebar::enum_definition_row(
                                                ui,
                                                &definition_names::Caption::entity(def, "Enum"),
                                                selected,
                                            );
                                            if row.clicked() {
                                                self.definition_uid = Some(uid);
                                                self.clipboard_focus(
                                                    ui.ctx(),
                                                    ClipTarget::Definition {
                                                        kind: "externalEnums".into(),
                                                        uid: Some(uid),
                                                    },
                                                );
                                            }
                                            let remove = |app: &mut Self, ui: &mut egui::Ui| {
                                                if source_controls::context_menu_item(
                                                    ui,
                                                    "Remove extern source",
                                                )
                                                .clicked()
                                                {
                                                    app.pending_enum_removal =
                                                        Some(source.to_owned());
                                                    ui.close();
                                                }
                                            };
                                            egui::Popup::context_menu(&row)
                                                .frame(source_controls::context_menu_frame(
                                                    ui.style(),
                                                ))
                                                .show(|ui| remove(self, ui));
                                            source_menu(ui, |ui| remove(self, ui));
                                        });
                                    });
                            }
                        });
                    }
                });
        });
    }

    pub(super) fn source_enum_form(&mut self, ui: &mut egui::Ui) {
        let Some(uid) = self.definition_uid else {
            let has_external_enums = self
                .project
                .as_ref()
                .and_then(|p| p.json["defs"]["externalEnums"].as_array())
                .is_some_and(|defs| !defs.is_empty());
            let message = if has_external_enums {
                "Select an enum from the list to see its values."
            } else {
                "Enumerations (Enums) are list of values. Examples: your enemy types, items, states etc."
            };
            source_controls::centered_help_card(ui, ui.available_width(), 56., message);
            return;
        };
        let project = self.project.as_ref().unwrap();
        let Some(def) = project.json["defs"]["externalEnums"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|def| def["uid"] == uid)
            .cloned()
        else {
            self.properties(ui, Panel::Enums);
            return;
        };
        let source = text(&def, "externalRelPath", "");
        let path = project.make_absolute_file_path(source).ok();
        source_controls::form_row(ui, "Source file", "Source file", 110., |ui| {
            let width =
                (ui.available_width() - SOURCE_ICON_SIZE.x - ui.spacing().item_spacing.x).max(20.);
            egui::Frame::new()
                .stroke(Stroke::new(1_f32, theme::LIGHT))
                .inner_margin(4)
                .show(ui, |ui| {
                    ui.set_width((width - 10.).max(10.));
                    ui.label(
                        RichText::new(source)
                            .strong()
                            .size(14.)
                            .color(Color32::WHITE),
                    );
                });
            if source_controls::icon_button(
                ui,
                egui::include_image!("../../assets/icons/locate.svg"),
                "Locate file",
                SOURCE_ICON_SIZE,
                theme::MEDIUM,
            )
            .clicked()
                && let Some(path) = path
            {
                self.locate_project_path(path, true);
            }
        });
        ui.add_space(6.);
        source_controls::form_row(ui, "Enum identifier", "identifier", 110., |ui| {
            let mut name = text(&def, "identifier", "");
            ui.add_sized(
                [ui.available_width(), 30.],
                source_controls::form_text_box(&mut name).text_color(GROUP_BAR),
            );
        });
        if let Some(name) =
            source_controls::form_row(ui, "Display name", "displayName", 110., |ui| {
                definition_names::input(ui, uid, &def, ui.available_width())
            })
        {
            self.edit("External enum appearance changed", |p| {
                definition_names::set_display_name(p, "externalEnums", uid, &name)
            });
        }
        self.source_external_enum_values(ui, def);
    }
}
