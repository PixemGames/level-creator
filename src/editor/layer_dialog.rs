use super::*;
use source_controls::TilesetChoice;

pub(in crate::app) struct RemapOptions {
    pub(super) mode: ldtk_core::TilesetRemap,
    pub(super) allow_loss: bool,
    pub(super) clear_overrides: bool,
}

impl RemapOptions {
    pub(super) fn new(mode: ldtk_core::TilesetRemap) -> Self {
        Self {
            mode,
            allow_loss: false,
            clear_overrides: false,
        }
    }

    pub(super) fn show(&mut self, ui: &mut egui::Ui, overrides: bool) {
        let id = ui.make_persistent_id("tileset-remapping");
        use ldtk_core::TilesetRemap::{AtlasCoordinates, Clear, TileIds};
        let labels = [
            "Keep tile numbers",
            "Keep image positions",
            "Clear affected tiles",
        ];
        let choices = labels.map(|label| (locale::tr(ui, label), None));
        let current = match self.mode {
            TileIds => 0,
            AtlasCoordinates => 1,
            Clear => 2,
        };
        if let Some(index) = source_controls::form_select(
            ui,
            id.with("mode"),
            30.,
            &choices,
            Some(current),
            choices[current].0,
            source_controls::FormSelectAppearance::Normal,
        ) {
            self.mode = [TileIds, AtlasCoordinates, Clear][index];
        }
        source_controls::checkbox(
            ui,
            &mut self.allow_loss,
            "Allow removal of references that no longer fit",
        );
        if overrides {
            source_controls::checkbox(
                ui,
                &mut self.clear_overrides,
                "Reset tileset overrides in all levels",
            );
        }
    }
}

pub(in crate::app) enum LayerDialog {
    Assign {
        uid: i64,
        atlas: TilesetChoice,
        options: RemapOptions,
    },
    Recut {
        uid: i64,
        patch: Value,
        options: RemapOptions,
    },
    Instance {
        key: LevelKey,
        index: usize,
        uid: i64,
        draft: Value,
        options: RemapOptions,
    },
}

impl EditorApp {
    pub(in crate::app) fn open_layer_instance(&mut self, index: usize) {
        let Some(key) = self.selected else { return };
        let Some(li) = self.project.as_ref().and_then(|p| p.layer(key, index)) else {
            return;
        };
        let Some(uid) = li["layerDefUid"].as_i64() else {
            return;
        };
        let draft = ["seed", "pxOffsetX", "pxOffsetY", "overrideTilesetUid"]
            .into_iter()
            .map(|field| (field.to_owned(), li[field].clone()))
            .collect();
        self.layer_dialog = Some(LayerDialog::Instance {
            key,
            index,
            uid,
            draft,
            options: RemapOptions::new(ldtk_core::TilesetRemap::TileIds),
        });
    }

    pub(in crate::app) fn show_layer_dialog(&mut self, ctx: &egui::Context) -> bool {
        let Some(mut dialog) = self.layer_dialog.take() else {
            return false;
        };
        let Some(project) = self.project.as_ref() else {
            return false;
        };
        let (title, name) = match &dialog {
            LayerDialog::Instance {
                key, index, uid, ..
            } => {
                if self.selected != Some(*key)
                    || !project
                        .layer(*key, *index)
                        .is_some_and(|l| l["layerDefUid"] == *uid)
                {
                    return false;
                }
                ("Current level instance", project.layer_def(*uid))
            }
            LayerDialog::Assign { uid, .. } => {
                ("Existing tile references", project.layer_def(*uid))
            }
            LayerDialog::Recut { uid, .. } => ("Existing tile references", project.tileset(*uid)),
        };
        let Some(def) = name else { return false };
        let modal = project_dialogs::show_dialog(
            ctx,
            egui::Id::new(("layer-dialog", title, def["uid"].as_i64())),
            title,
            480.,
            |ui| {
                ui.label(definition_names::choice_job(
                    ui,
                    &definition_names::choice(def, ""),
                    theme::TextRole::StrongBody.font(),
                    ui.visuals().text_color(),
                    theme::MEDIUM,
                ));
                match &mut dialog {
                    LayerDialog::Assign { options, .. } => options.show(ui, true),
                    LayerDialog::Recut { options, .. } => options.show(ui, false),
                    LayerDialog::Instance {
                        key,
                        index,
                        draft,
                        options,
                        ..
                    } => {
                        let patch = form(
                            ui,
                            draft,
                            &[
                                P("seed", "Random seed", W::Int(0, 9_999_999)),
                                P("pxOffsetX", "Horizontal offset", W::Int(-65536, 65536)),
                                P("pxOffsetY", "Vertical offset", W::Int(-65536, 65536)),
                            ],
                        );
                        apply_patch(draft, &patch);
                        if def["type"] != "Entities" {
                            let mut atlas = draft["overrideTilesetUid"].as_i64().unwrap_or(-1);
                            self.tileset_choice(ui, "Tileset override (this level)", &mut atlas);
                            draft["overrideTilesetUid"] = json!((atlas >= 0).then_some(atlas));
                            if draft["overrideTilesetUid"]
                                != project.layer(*key, *index).unwrap()["overrideTilesetUid"]
                            {
                                options.show(ui, false);
                            }
                        }
                    }
                }
                ui.horizontal(|ui| {
                    (
                        project_dialogs::action(ui, "CONFIRM", true).clicked(),
                        project_dialogs::action(ui, "CANCEL", false).clicked(),
                    )
                })
                .inner
            },
        );
        if modal.inner.1 || modal.should_close() {
            return true;
        }
        if !modal.inner.0 {
            self.layer_dialog = Some(dialog);
            return true;
        }
        match dialog {
            LayerDialog::Assign { atlas, options, .. } => {
                self.apply_layer_tileset(&def.clone(), atlas, options)
            }
            LayerDialog::Recut { patch, options, .. } => {
                self.apply_tileset_form_patch(ctx, &def.clone(), patch, options)
            }
            LayerDialog::Instance {
                key,
                index,
                mut draft,
                options,
                ..
            } => {
                let li = project.layer(key, index).unwrap();
                draft
                    .as_object_mut()
                    .unwrap()
                    .retain(|field, value| li[field] != *value);
                if changed(&draft) {
                    self.edit_level("Layer instance changed", key, |p| {
                        let atlas = draft.as_object_mut().unwrap().remove("overrideTilesetUid");
                        apply_patch(p.layer_mut(key, index).unwrap(), &draft);
                        if let Some(atlas) = atlas {
                            p.set_layer_tileset_override(
                                key,
                                index,
                                atlas.as_i64(),
                                options.mode,
                                options.allow_loss,
                            )?;
                            Ok(())
                        } else {
                            p.refresh_derived_data()?;
                            p.rebuild_auto_layers(key)
                        }
                    });
                }
            }
        }
        true
    }
}
