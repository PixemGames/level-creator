use super::*;
use ldtk_core::{AnimationRemapRisk, TilesetRemap};

pub(in crate::app) const UNKNOWN_ANIMATION_WARNING: &str =
    "Continuing may invalidate the preserved animation references.";
pub(in crate::app) const PARTIAL_ANIMATION_COPY: &str =
    "The copy includes only recognized tile animations.";

pub(in crate::app) struct TilesetUpdate {
    pub uid: i64,
    pub patch: Value,
    pub mode: TilesetRemap,
    pub allow_loss: bool,
    pub external: bool,
    pub reload: Option<PathBuf>,
}

enum RemapAction {
    Update { edit: TilesetUpdate, before: Value },
    Relocate { old: PathBuf, new: PathBuf },
}

pub(in crate::app) struct PendingAtlasRemap {
    warning: AnimationRemapRisk,
    action: RemapAction,
}
impl PendingAtlasRemap {
    pub(super) fn external_update_for(&self, uid: i64) -> bool {
        matches!(&self.action, RemapAction::Update{edit,..} if edit.external && uid==edit.uid)
    }
}

impl EditorApp {
    pub(in crate::app) fn request_tileset_remap(
        &mut self,
        ctx: &egui::Context,
        edit: TilesetUpdate,
    ) -> bool {
        let Some(p) = self.project.as_ref().filter(|p| !p.is_backup()) else {
            return false;
        };
        match p.animation_remap_risk(edit.uid, &edit.patch, edit.mode) {
            Ok(Some(warning))
                if !edit.allow_loss || warning == AnimationRemapRisk::UnknownReferences =>
            {
                let Some(before) = p.tileset(edit.uid).cloned() else {
                    return false;
                };
                self.atlas_remaps.push_back(PendingAtlasRemap {
                    warning,
                    action: RemapAction::Update { edit, before },
                });
                false
            }
            Ok(_) => self.apply_tileset_remap(ctx, edit, false),
            Err(e) => {
                self.status = e.to_string();
                self.status_error = true;
                false
            }
        }
    }
    fn apply_tileset_remap(
        &mut self,
        ctx: &egui::Context,
        edit: TilesetUpdate,
        confirmed: bool,
    ) -> bool {
        // An externally replaced PNG can be temporary. Never infer permission
        // to discard painted tiles or rule references from a file notification.
        let operation = |p: &mut Project| {
            if confirmed && !edit.allow_loss {
                p.update_tileset_after_animation_confirmation(edit.uid, &edit.patch, edit.mode)
            } else {
                p.update_tileset_definition_with_policy(
                    edit.uid,
                    &edit.patch,
                    edit.mode,
                    edit.allow_loss,
                )
            }
        };
        let result = if edit.external {
            self.edit("Atlas changed; tile coordinates remapped", operation)
        } else {
            self.edit_recoverable("Tileset image, grid or tags changed", operation)
        };
        if let Some(count) = result {
            if count > 0 {
                self.status = format!("Tileset changed; removed {count} references");
            }
            if let Some(path) = edit.reload {
                self.retry_resource(ctx, &path);
            }
        }
        result.is_some()
    }
    pub(super) fn queue_relocation_remap(
        &mut self,
        warning: AnimationRemapRisk,
        old: PathBuf,
        new: PathBuf,
    ) {
        self.atlas_remaps.push_back(PendingAtlasRemap {
            warning,
            action: RemapAction::Relocate { old, new },
        });
    }
    pub(in crate::app) fn resolve_atlas_remap(&mut self, ctx: &egui::Context, confirmed: bool) {
        let Some(pending) = self.atlas_remaps.pop_front() else {
            return;
        };
        match pending.action {
            RemapAction::Update { edit, before } => {
                let external_path = match (&self.project, before["relPath"].as_str()) {
                    (Some(project), Some(path)) if edit.external => {
                        Some(clean(&canvas::asset_path(project, path)))
                    }
                    _ => None,
                };
                // The source can be restored while the dialog is open, before
                // the next file poll. A different crop needs its own decision.
                if confirmed
                    && let Some(path) = &external_path
                    && let Some(snapshot) = &self.file_snapshot
                    && !snapshot
                        .changed_resource_files_matching(|p| p == path)
                        .is_empty()
                {
                    self.retry_resource(ctx, path);
                    return;
                }
                if confirmed
                    && self.project.as_ref().and_then(|p| p.tileset(edit.uid)) == Some(&before)
                    && self.apply_tileset_remap(ctx, edit, true)
                {
                    return;
                }
                // The watcher has acknowledged the new dimensions already.
                // A later save must not silently accept a cancelled crop.
                if let Some(path) = external_path {
                    self.rejected_atlases.insert(path);
                }
            }
            RemapAction::Relocate { old, new } => {
                if confirmed {
                    self.relocate_resource_confirmed(ctx, &old, &new, true);
                }
            }
        }
    }
    pub(super) fn atlas_remap_dialog(&mut self, ctx: &egui::Context) -> bool {
        let Some(pending) = self.atlas_remaps.front() else {
            return false;
        };
        let message = match pending.warning {
            AnimationRemapRisk::UnknownReferences => UNKNOWN_ANIMATION_WARNING,
            AnimationRemapRisk::LostReferences => {
                "This change will discard tile animation references."
            }
        };
        let source = match &pending.action {
            RemapAction::Update { edit, .. } => self
                .project
                .as_ref()
                .and_then(|p| p.tileset(edit.uid))
                .map(|a| crate::app::definition_names::choice(a, "").into_owned())
                .unwrap_or_default(),
            RemapAction::Relocate { new, .. } => new.display().to_string(),
        };
        let modal = project_dialogs::show_dialog(
            ctx,
            egui::Id::new("tile-animation-remap"),
            "Update tileset",
            420.,
            |ui| {
                let font = theme::TextRole::StrongBody.font();
                match &pending.action {
                    RemapAction::Update { .. } => {
                        ui.label(crate::app::definition_names::choice_job(
                            ui,
                            &source,
                            font,
                            ui.visuals().text_color(),
                            theme::MEDIUM,
                        ))
                    }
                    RemapAction::Relocate { .. } => ui.label(RichText::new(source).font(font)),
                };
                ui.label(locale::tr(ui, message));
                ui.horizontal(|ui| {
                    (
                        project_dialogs::action(ui, "CONFIRM", true).clicked(),
                        project_dialogs::action(ui, "CANCEL", false).clicked(),
                    )
                })
                .inner
            },
        );
        let cancel = modal.inner.1 || modal.should_close();
        let confirm = modal.inner.0
            || modal.is_top_modal
                && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Enter));
        if cancel || confirm {
            self.resolve_atlas_remap(ctx, confirm && !cancel);
        }
        true
    }
}
