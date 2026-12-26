//! External project checks use a local command, never a command supplied by the project.
//! The child owns no UI. A private, single-use result file avoids stale reports.
use super::*;
use ldtk_core::WorldLayer;
use std::io;
use std::sync::Arc;

const MAX_BYTES: usize = 2 * 1024 * 1024;

fn fields(item: &Value) -> Value {
    item["fieldInstances"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|f| Some((f["__identifier"].as_str()?.to_owned(), f["__value"].clone())))
        .collect::<serde_json::Map<_, _>>()
        .into()
}

// Hash authored visual values in drawing order. Keep the change report small
// and ignore auto-generated tiles and editor-only cell metadata.
fn artwork_fingerprint(level: &Value, packed: &[WorldLayer]) -> String {
    use sha2::{Digest, Sha256};
    let mut art = Sha256::new();
    serde_json::to_writer(
        &mut art,
        &(
            &level["bgRelPath"],
            &level["bgColor"],
            &level["bgPos"],
            &level["bgPivotX"],
            &level["bgPivotY"],
        ),
    )
    .expect("hash background");
    for (index, layer) in level["layerInstances"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
    {
        if layer["__type"] != "Tiles" && layer["__tilesetDefUid"].is_null() {
            continue;
        }
        serde_json::to_writer(
            &mut art,
            &(
                &layer["iid"],
                &layer["__identifier"],
                &layer["__tilesetDefUid"],
                &layer["__tilesetRelPath"],
                &layer["overrideTilesetUid"],
                &layer["__opacity"],
                &layer["pxOffsetX"],
                &layer["pxOffsetY"],
            ),
        )
        .expect("hash tile layer");
        let manual = packed
            .get(index)
            .filter(|p| !p.manual.is_empty())
            .map(WorldLayer::authored_tiles);
        let tiles = manual.as_ref().unwrap_or(&layer["gridTiles"]);
        for tile in tiles.as_array().into_iter().flatten() {
            serde_json::to_writer(&mut art, &(&tile["px"], &tile["t"], &tile["f"], &tile["a"]))
                .expect("hash tile");
        }
    }
    format!("{:x}", art.finalize())
}

// Keep the same i64 byte stream for packed and editable levels. Feed the
// digest in blocks without allocating a second buffer the size of the map.
fn hash_cells<T>(grid: &mut sha2::Sha256, cells: &[T], value: impl Fn(&T) -> i64) {
    use sha2::Digest;
    let mut block = [[0; 8]; 128];
    for chunk in cells.chunks(block.len()) {
        for (bytes, cell) in block.iter_mut().zip(chunk) {
            *bytes = value(cell).to_le_bytes();
        }
        grid.update(block[..chunk.len()].as_flattened());
    }
}

fn snapshot_layers<'a>(levels: impl IntoIterator<Item = (&'a Value, &'a [WorldLayer])>) -> Value {
    use sha2::{Digest, Sha256};
    let mut result = serde_json::Map::new();
    for (level, packed) in levels {
        let Some(id) = level["iid"].as_str() else {
            continue;
        };
        let mut entities = serde_json::Map::new();
        let mut grid = Sha256::new();
        for (index, layer) in level["layerInstances"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
        {
            // Hash the same values before and after a cold level is edited.
            // Avoid expanding the entire external level into nested JSON.
            if let Some(buffer) = packed.get(index) {
                if !buffer.cells.is_empty() {
                    grid.update(layer["iid"].as_str().unwrap_or_default());
                    hash_cells(&mut grid, &buffer.cells, |&cell| i64::from(cell));
                }
            } else if let Some(cells) = layer["intGridCsv"].as_array().filter(|v| !v.is_empty()) {
                grid.update(layer["iid"].as_str().unwrap_or_default());
                hash_cells(&mut grid, cells, |cell| cell.as_i64().unwrap_or_default());
            }
            for actor in layer["entityInstances"].as_array().into_iter().flatten() {
                let Some(iid) = actor["iid"].as_str() else {
                    continue;
                };
                entities.insert(
                    iid.to_owned(),
                    serde_json::json!({
                        "kind":actor["__identifier"], "px":actor["px"],
                        "size":[actor["width"],actor["height"]], "fields":fields(actor)
                    }),
                );
            }
        }
        result.insert(
            id.to_owned(),
            serde_json::json!({
                "id": level["identifier"],
                "world": [level["worldX"],level["worldY"],level["worldDepth"],level["pxWid"],level["pxHei"]],
                "fields": fields(level),
                "playtestPosition": Project::playtest_position(level),
                "entities": entities,
                "art": artwork_fingerprint(level, packed),
                "grid": format!("{:x}",grid.finalize())
            }),
        );
    }
    Value::Object(result)
}

fn project_snapshot(project: &Project) -> Value {
    snapshot_layers(project.iter_level_keys().filter_map(|key| {
        Some((
            project.level_summary(key)?,
            project.world_layers(key).unwrap_or_default(),
        ))
    }))
}

impl Playtest {
    pub(crate) fn project_saved(&mut self) {
        if let Some(check) = &mut self.validation.running {
            check.superseded = true;
        }
    }

    pub(crate) fn check_baseline(&mut self, project: Option<&Project>) {
        self.validation = Validation {
            baseline: project.map(|p| Arc::new(project_snapshot(p))),
            ..Default::default()
        };
    }
}

struct RunningCheck {
    path: PathBuf,
    rx: Receiver<io::Result<Vec<Issue>>>,
    superseded: bool,
}

#[derive(Default)]
pub(super) struct Validation {
    baseline: Option<Arc<Value>>,
    expanded: bool,
    settings: Option<(PathBuf, Profile, String)>,
    pub(super) after_save: Option<Job>,
    running: Option<RunningCheck>,
    results: Option<(PathBuf, Vec<Issue>)>,
}

impl Validation {
    pub(super) fn modal(&self) -> bool {
        self.settings.is_some() || self.results.is_some()
    }
}

#[derive(Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
enum Severity {
    Error,
    Warning,
    Impact,
}

#[derive(Deserialize)]
struct Issue {
    severity: Severity,
    #[serde(default)]
    group: String,
    message: String,
    #[serde(default)]
    file: String,
    #[serde(default)]
    sheet: String,
    row: Option<u32>,
    #[serde(flatten)]
    location: Location,
}

impl Issue {
    fn error(message: String) -> Self {
        Self {
            severity: Severity::Error,
            group: String::new(),
            message,
            file: String::new(),
            sheet: String::new(),
            row: None,
            location: Location::default(),
        }
    }

    fn cell(&self) -> Option<String> {
        let row = self.row.filter(|r| (1..=1048576).contains(r))?;
        (!self.sheet.is_empty()).then(|| format!("'{}'!A{row}", self.sheet.replace('\'', "''")))
    }
}

#[derive(Deserialize)]
struct Report {
    version: u32,
    issues: Vec<Issue>,
    #[serde(default)]
    impacts: Vec<Issue>,
}

fn read_report(path: &Path) -> io::Result<Vec<Issue>> {
    let mut report: Report = read_client_json(path, MAX_BYTES).map_err(|error| {
        if error.kind() == io::ErrorKind::NotFound {
            io::Error::new(error.kind(), "The checker did not write a report")
        } else {
            error
        }
    })?;
    if report.version != 1
        || report.issues.len() + report.impacts.len() > 4096
        || report
            .issues
            .iter()
            .any(|i| i.severity == Severity::Impact || i.message.trim().is_empty())
        || report.impacts.iter().any(|i| {
            i.severity != Severity::Impact
                || i.group.trim().is_empty()
                || i.message.trim().is_empty()
        })
    {
        return Err(io::Error::other("Invalid report or unsupported version"));
    }
    report.issues.append(&mut report.impacts);
    Ok(report.issues)
}

pub(super) struct Job {
    launch: Launch,
    temp: tempfile::TempDir,
    changes: Option<(Arc<Value>, Value)>,
}

// Stop encoding large worlds at the sidecar limit, before allocating a
// complete second copy of the two snapshots.
#[derive(Default)]
struct ChangeBuffer(Vec<u8>);

impl io::Write for ChangeBuffer {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() > MAX_BYTES - self.0.len() {
            return Err(io::ErrorKind::FileTooLarge.into());
        }
        self.0.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Job {
    fn new(path: &Path, profile: &Profile) -> Result<Self, &'static str> {
        let temp =
            tempfile::tempdir().map_err(|_| "Cannot create a temporary report directory.")?;
        let launch = profile.prepare_check(path, &temp.path().join("report.json"))?;
        Ok(Self {
            launch,
            temp,
            changes: None,
        })
    }

    fn run(mut self) -> io::Result<Vec<Issue>> {
        if let Some((before, after)) = self.changes.take()
            && *before != after
        {
            #[derive(Serialize)]
            struct Changes<'a> {
                version: u32,
                before: &'a Value,
                after: &'a Value,
            }
            let mut bytes = ChangeBuffer::default();
            let result = serde_json::to_writer(
                &mut bytes,
                &Changes {
                    version: 1,
                    before: &before,
                    after: &after,
                },
            );
            let data: &[u8] = match result {
                Ok(()) => &bytes.0,
                Err(e) if e.io_error_kind() == Some(io::ErrorKind::FileTooLarge) => {
                    br#"{"version":1,"tooLarge":true}"#
                }
                Err(e) => return Err(e.into()),
            };
            std::fs::write(self.temp.path().join("report.changes.json"), data)?;
        }
        let mut child = self
            .launch
            .command
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        let start = Instant::now();
        let status = loop {
            if let Some(status) = child.try_wait()? {
                break status;
            }
            if start.elapsed() > Duration::from_secs(120) {
                let _ = child.kill();
                let _ = child.wait();
                return Err(io::ErrorKind::TimedOut.into());
            }
            std::thread::sleep(Duration::from_millis(50));
        };
        let issues = if self.launch.expects_report {
            read_report(&self.temp.path().join("report.json"))?
        } else {
            Vec::new()
        };
        if !status.success() && !issues.iter().any(|i| i.severity == Severity::Error) {
            return Err(io::Error::other(status.to_string()));
        }
        Ok(issues)
    }
}

impl EditorApp {
    pub(crate) fn validation_row(&mut self, ui: &mut egui::Ui) {
        let Some(path) = self.playtest_path() else {
            ui.label(locale::tr(ui, "Save the project before checking."));
            return;
        };
        let profile: Profile = serde_json::from_value(
            self.settings.value["validators"][path.to_string_lossy().as_ref()].clone(),
        )
        .unwrap_or_default();
        let running = self.playtest.validation.running.is_some();
        let label = if running {
            "Checking…"
        } else {
            "Check project"
        };
        let run = ui
            .add_enabled_ui(!running, |ui| {
                project_dialogs::button(
                    ui,
                    label,
                    egui::vec2(140., controls::FORM_ICON_SIZE),
                    false,
                    13.333,
                )
            })
            .inner
            .clicked();
        ui.add_space((ui.available_width() - controls::FORM_ICON_SIZE).max(0.));
        let configure = controls::form_icon_button(
            ui,
            egui::include_image!("../../assets/icons/settings.svg"),
            "Project checker",
            !running,
        )
        .action_tooltip(locale::tr(ui, "Project checker"))
        .clicked();
        if !self.is_busy() && (configure || run) {
            if configure || profile.program.trim().is_empty() {
                let mut profile = profile;
                profile.fill_package_arguments(&path, true);
                self.playtest.validation.settings = Some((path, profile, String::new()));
            } else {
                self.request_validation(ui.ctx(), path, profile);
            }
        }
    }

    fn request_validation(&mut self, ctx: &egui::Context, path: PathBuf, profile: Profile) {
        if MAC_APP_STORE
            || self.is_busy()
            || self.playtest.validation.running.is_some()
            || !self.settle_deferred_auto_paint()
        {
            return;
        }
        let job = match Job::new(&path, &profile) {
            Ok(job) => job,
            Err(e) => {
                self.playtest.validation.settings =
                    Some((path, profile, locale::tr_ctx(ctx, e).to_owned()));
                return;
            }
        };
        self.finish_gesture();
        self.finish_stroke();
        self.playtest.validation.after_save = Some(job);
        if self.dirty {
            self.save(false);
        } else {
            self.launch_saved_validation(ctx);
        }
    }

    pub(super) fn launch_saved_validation(&mut self, ctx: &egui::Context) {
        let Some(mut job) = self.playtest.validation.after_save.take() else {
            return;
        };
        if self.dirty
            || self.pending.is_some()
            || self.playtest_path().as_ref() != Some(&job.launch.path)
        {
            return;
        }
        let conflicts = self.changed_document_files();
        if !conflicts.is_empty() {
            self.external_changes = Some(conflicts);
            return;
        }
        if job.launch.expects_report
            && let (Some(before), Some(project)) =
                (&self.playtest.validation.baseline, &self.project)
        {
            job.changes = Some((before.clone(), project_snapshot(project)));
        }
        let (tx, rx) = mpsc::channel();
        self.playtest.validation.running = Some(RunningCheck {
            path: job.launch.path.clone(),
            rx,
            superseded: false,
        });
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(job.run());
            ctx.request_repaint();
        });
    }

    pub(super) fn poll_validation(&mut self, ctx: &egui::Context) {
        if self.is_busy() || self.external_changes.is_some() {
            return;
        }
        let Some(RunningCheck {
            path,
            rx,
            superseded,
        }) = &self.playtest.validation.running
        else {
            return;
        };
        let result = match rx.try_recv() {
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => Err(io::Error::other("Checker stopped")),
            Ok(result) => result,
        };
        if self.playtest_path().as_ref() == Some(path) {
            let issues = if *superseded
                || self.dirty
                || !path.is_file()
                || !self.changed_document_files().is_empty()
            {
                vec![Issue::error(
                    locale::tr_ctx(
                        ctx,
                        "The project changed during the check. Run the check again.",
                    )
                    .to_owned(),
                )]
            } else {
                result.unwrap_or_else(|error| {
                    vec![Issue::error(locale::format_ctx(
                        ctx,
                        "Project check failed ({error})",
                        &[("error", locale::tr_ctx(ctx, &error.to_string()))],
                    ))]
                })
            };
            self.playtest.validation.expanded = false;
            self.playtest.validation.results = Some((path.clone(), issues));
        }
        self.playtest.validation.running = None;
    }

    pub(super) fn validation_dialog(&mut self, ctx: &egui::Context) -> bool {
        if let Some((path, mut profile, mut error)) = self.playtest.validation.settings.take() {
            if self.playtest_path().as_ref() != Some(&path) {
                return true;
            }
            let modal = project_dialogs::show_dialog(
                ctx,
                egui::Id::new("check-settings"),
                "Project checker",
                620.,
                |ui| {
                    profile.fields(ui, &path, true);
                    if !error.is_empty() {
                        ui.colored_label(theme::ACCENT, &error);
                    }
                    ui.horizontal_wrapped(|ui| {
                        if !profile.program.trim().is_empty()
                            && project_dialogs::action_with_width(ui, "Save and check", true, 156.)
                                .clicked()
                        {
                            return Some(Choice::Run);
                        }
                        if project_dialogs::action(ui, "Save", false).clicked() {
                            return Some(Choice::Save);
                        }
                        if project_dialogs::action(ui, "Cancel", false).clicked() {
                            return Some(Choice::Cancel);
                        }
                        None
                    })
                    .inner
                },
            );
            if modal.should_close() || modal.inner == Some(Choice::Cancel) {
                return true;
            }
            if let Some(choice) = modal.inner {
                let remove = profile.program.trim().is_empty();
                if !remove && let Err(reason) = Job::new(&path, &profile) {
                    error = locale::tr_ctx(ctx, reason).to_owned();
                } else if let Err(e) = self.settings.store_project_setting(
                    "validators",
                    &path.to_string_lossy(),
                    if remove {
                        Value::Null
                    } else {
                        serde_json::json!(profile)
                    },
                ) {
                    error = e.to_string();
                } else {
                    if choice == Choice::Run {
                        self.request_validation(ctx, path, profile);
                    }
                    return true;
                }
            }
            self.playtest.validation.settings = Some((path, profile, error));
            return true;
        }
        let Some((path, issues)) = self.playtest.validation.results.take() else {
            return false;
        };
        if self.playtest_path().as_ref() != Some(&path) {
            return true;
        }
        let count = issues
            .iter()
            .filter(|i| i.severity == Severity::Error)
            .count();
        let mut groups = std::collections::BTreeMap::new();
        let ordinary = issues
            .iter()
            .take_while(|i| i.severity != Severity::Impact)
            .count();
        for i in &issues[ordinary..] {
            *groups.entry(&i.group).or_insert(0usize) += 1;
        }
        let modal = project_dialogs::show_dialog(
            ctx,
            egui::Id::new("check-results"),
            "Project check",
            640.,
            |ui| {
                let title = locale::format(
                    ui,
                    "{errors} errors   ·   {warnings} warnings",
                    &[
                        ("errors", &count.to_string()),
                        ("warnings", &(ordinary - count).to_string()),
                    ],
                );
                if ui
                    .horizontal(|ui| {
                        ui.strong(title);
                        project_dialogs::action(ui, "Close", false).clicked()
                    })
                    .inner
                {
                    return Some(None);
                }
                if ordinary == 0 {
                    ui.colored_label(theme::HELP_TEXT, locale::tr(ui, "Project check passed."));
                }
                if self.dirty {
                    ui.label(locale::tr(ui, "These results describe the saved project."));
                }
                if !groups.is_empty() {
                    ui.separator();
                    ui.strong(locale::tr(ui, "Changes since opening"));
                    ui.horizontal_wrapped(|ui| {
                        for (group, total) in &groups {
                            ui.label(format!("{group} {total}"));
                        }
                        let expanded = &mut self.playtest.validation.expanded;
                        let label = if *expanded {
                            "Hide impacts"
                        } else {
                            "Show impacts"
                        };
                        if project_dialogs::action_with_width(ui, label, false, 134.).clicked() {
                            *expanded = !*expanded;
                        }
                    });
                }
                for (index, issue) in issues.iter().enumerate() {
                    if index >= ordinary && !self.playtest.validation.expanded {
                        break;
                    }
                    ui.separator();
                    let location = &issue.location;
                    let mut label = vec![issue.file.clone(), location.level.clone()];
                    if let Some(point) = location.position {
                        label.push(format!("({}, {}) px", point[0], point[1]));
                    }
                    if !location.entity.is_empty()
                        && (issue.severity != Severity::Impact || location.level.is_empty())
                    {
                        label.push(location.entity.clone());
                    }
                    let cell = issue.cell();
                    if let Some(cell) = &cell {
                        label.push(cell.clone());
                    } else {
                        label.push(issue.sheet.clone());
                    }
                    label.retain(|s| !s.is_empty());
                    let (kind, color) = match issue.severity {
                        Severity::Error => ("Error", Color32::LIGHT_RED),
                        Severity::Warning => ("Warning", theme::ACCENT),
                        Severity::Impact => (issue.group.as_str(), theme::HELP_TEXT),
                    };
                    ui.horizontal_wrapped(|ui| {
                        ui.colored_label(color, locale::tr(ui, kind));
                        ui.add(
                            egui::Label::new(label.join("  ·  "))
                                .selectable(true)
                                .wrap(),
                        );
                    });
                    ui.add(egui::Label::new(&issue.message).wrap().selectable(true));
                    let target = ui
                        .horizontal_wrapped(|ui| {
                            if let Some(cell) = cell
                                && project_dialogs::action_with_width(
                                    ui,
                                    "Copy cell address",
                                    false,
                                    170.,
                                )
                                .clicked()
                            {
                                ui.ctx().copy_text(cell);
                            }
                            if (!location.level.is_empty() || !location.entity.is_empty())
                                && let Some(dest) =
                                    self.project.as_ref().and_then(|p| location.destination(p))
                                && project_dialogs::action(ui, "Locate", true).clicked()
                            {
                                return Some(dest);
                            }
                            None
                        })
                        .inner;
                    if let Some(dest) = target {
                        return Some(Some((index, dest)));
                    }
                }
                None
            },
        );
        if let Some(Some((index, target))) = modal.inner {
            self.show_panel(None);
            self.locate_issue(&issues[index].location, target);
            return true;
        }
        if modal.inner.is_none() && !modal.should_close() {
            self.playtest.validation.results = Some((path, issues));
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot<'a>(levels: impl IntoIterator<Item = &'a Value>) -> Value {
        snapshot_layers(levels.into_iter().map(|level| (level, &[][..])))
    }

    #[test]
    fn saving_again_invalidates_a_pending_success() {
        check_edited_during_validation(true);
    }

    #[test]
    fn unsaved_edits_invalidate_a_pending_success() {
        check_edited_during_validation(false);
    }

    fn check_edited_during_validation(save_again: bool) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("demo.ldtk");
        let mut project = Project::new();
        project.save(&path).unwrap();
        let ctx = egui::Context::default();
        let mut app = EditorApp::empty();
        app.repaint = Some(ctx.clone());
        app.set_project(project);
        let (tx, rx) = mpsc::channel();
        app.playtest.validation.running = Some(RunningCheck {
            path,
            rx,
            superseded: false,
        });
        app.project.as_mut().unwrap().json["levels"][0]["identifier"] = "After".into();
        app.dirty = true;
        if save_again {
            app.save(false);
        }
        let deadline = Instant::now() + Duration::from_secs(10);
        while app.is_busy() {
            assert!(Instant::now() < deadline);
            app.poll_services(&ctx);
            app.poll_hooks(&ctx);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(app.dirty, !save_again);
        tx.send(Ok(Vec::new())).unwrap();
        app.poll_validation(&ctx);
        let (_, issues) = app.playtest.validation.results.as_ref().unwrap();
        assert!(!issues.is_empty());
        assert!(app.playtest.validation.running.is_none());
    }

    #[test]
    fn blank_matched_checker_requires_a_fresh_report_even_on_success() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("map.ldtk");
        let program = dir.path().join("Game.exe");
        std::fs::write(
            path.with_extension("playtest.json"),
            r#"{"version":1,"client":"Game","minRevision":2,"argumentPreset":"godot-playtest-v1"}"#,
        )
        .unwrap();
        std::fs::write(
            program.with_extension("playtest.json"),
            r#"{"version":1,"client":"Game","revision":2}"#,
        )
        .unwrap();
        let profile = Profile {
            program: program.to_string_lossy().into_owned(),
            ..Default::default()
        };
        let job = Job::new(&path, &profile).unwrap();
        assert!(job.launch.expects_report);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::write(&program, "#!/bin/sh\nexit 0\n").unwrap();
            std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o700)).unwrap();
            let error = job.run().err().expect("missing report must fail the check");
            assert_eq!(error.to_string(), "The checker did not write a report");
        }
    }

    #[test]
    fn grid_blocks_preserve_signed_cells_and_partial_tails() {
        use sha2::{Digest, Sha256};
        let cells: Vec<i32> = (-129..=129).collect();
        for len in [0, 1, 127, 128, 129, 256, cells.len()] {
            let mut actual = Sha256::new();
            hash_cells(&mut actual, &cells[..len], |&v| i64::from(v));
            let mut expected = Sha256::new();
            for &cell in &cells[..len] {
                expected.update(i64::from(cell).to_le_bytes());
            }
            assert_eq!(actual.finalize(), expected.finalize(), "{len} cells");
        }
    }

    #[test]
    fn external_validation_snapshot_sees_authored_cells_without_warming_levels() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("map.ldtk");
        let mut project = Project::new();
        project.add_layer("Solid", "IntGrid", 16).unwrap();
        let key = project.add_level(None, "Distant", 256, 256).unwrap();
        project.paint_int_grid(key, 0, 1, 1, 1).unwrap();
        project.set_external_levels(true).unwrap();
        project.save(&path).unwrap();
        let mut project = Project::load(&path).unwrap();
        assert!(project.world_layers(key).is_some());
        let before = project_snapshot(&project);
        assert_eq!(project.external_levels.release_unused(), 0);
        assert_eq!(project.external_levels.release_unused(), 0);
        assert_eq!(before, snapshot(project.external_levels.values()));
        project.paint_int_grid(key, 0, 1, 1, 0).unwrap();
        assert_ne!(before, project_snapshot(&project));
    }

    #[test]
    fn packed_art_matches_expanded_tiles_including_flip_and_opacity() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tiles.ldtk");
        let mut project = Project::new();
        project.add_layer("Tiles", "Tiles", 16).unwrap();
        let key = project.iter_level_keys().next().unwrap();
        project.layer_mut(key, 0).unwrap()["gridTiles"] =
            serde_json::json!([{"px":[16,0],"src":[32,0],"t":2,"f":1,"d":[1],"a":0.25}]);
        let original = project_snapshot(&project);
        project.set_external_levels(true).unwrap();
        project.save(&path).unwrap();
        let mut project = Project::load(&path).unwrap();
        assert_eq!(project.world_layers(key).unwrap()[0].manual.len(), 1);
        assert_eq!(original, project_snapshot(&project));
        project.layer_mut(key, 0).unwrap()["gridTiles"][0]["f"] = 0.into();
        assert_ne!(original, project_snapshot(&project));
    }

    #[test]
    fn check_impact_snapshot_tracks_layout_and_entities_but_ignores_render_data() {
        let mut level = serde_json::json!({
            "iid":"l","identifier":"Cave","worldX":10,"layerInstances":[
                {"entityInstances":[{"iid":"a","__identifier":"Switch","px":[10,12],
                 "fieldInstances":[{"__identifier":"link","__value":{"entityIid":"b"}}]}],
                 "intGridCsv":[0,1],"autoLayerTiles":[{"t":1}]}]});
        let original = snapshot([&level]);
        assert_eq!(
            original["l"]["entities"]["a"]["fields"]["link"]["entityIid"],
            "b"
        );
        level["layerInstances"][0]["autoLayerTiles"] = Value::Null;
        assert_eq!(original, snapshot([&level]));
        level["worldX"] = 33.into();
        let moved = snapshot([&level]);
        assert_ne!(original, moved);
        level["layerInstances"][0]["entityInstances"] = serde_json::json!([]);
        let removed = snapshot([&level]);
        assert_ne!(moved, removed);
        level["layerInstances"][0]["intGridCsv"][0] = 1.into();
        assert_ne!(removed, snapshot([&level]));
    }

    #[test]
    fn impact_tracks_authored_art_without_copying_tiles_or_render_caches() {
        let level = serde_json::json!({
            "iid":"l","identifier":"Camp","bgRelPath":"../art/backgrounds/camp.png",
            "bgColor":null,"bgPos":"Cover","bgPivotX":0.5,"bgPivotY":0.5,
            "layerInstances":[{"iid":"layer","__type":"Tiles","__identifier":"Decorations",
                "pxOffsetX":0,"pxOffsetY":0,
                "__opacity":1,"__tilesetDefUid":3,"overrideTilesetUid":null,
                "gridTiles":[{"px":[0,24],"f":0,"t":3,"a":1,"d":[0]}]}]
        });
        let before = snapshot([&level]);
        assert!(before["l"]["art"].is_string());
        assert!(!before.to_string().contains("gridTiles"));
        for (pointer, value) in [
            ("/bgRelPath", Value::Null),
            ("/bgColor", "#2b3540".into()),
            ("/bgPos", "Contain".into()),
            ("/bgPivotX", 0.25.into()),
            ("/bgPivotY", 0.75.into()),
            ("/layerInstances/0/pxOffsetX", 16.into()),
            ("/layerInstances/0/pxOffsetY", (-4).into()),
            ("/layerInstances/0/__opacity", 0.5.into()),
            ("/layerInstances/0/overrideTilesetUid", 9.into()),
            ("/layerInstances/0/gridTiles/0/px/0", 24.into()),
            ("/layerInstances/0/gridTiles/0/f", 1.into()),
            ("/layerInstances/0/gridTiles/0/t", 5.into()),
            ("/layerInstances/0/gridTiles/0/a", 0.4.into()),
            ("/layerInstances/0/gridTiles", serde_json::json!([])),
        ] {
            let mut next = level.clone();
            *next.pointer_mut(pointer).unwrap() = value;
            let after = snapshot([&next]);
            assert_ne!(before["l"]["art"], after["l"]["art"], "{pointer}");
            assert_eq!(before["l"]["grid"], after["l"]["grid"]);
        }
        let mut cached = level;
        cached["__bgPos"] = serde_json::json!({"topLeftPx":[16,0]});
        cached["layerInstances"][0]["gridTiles"][0]["d"] = serde_json::json!([99]);
        cached["layerInstances"][0]["autoLayerTiles"] = serde_json::json!([{"t":1}]);
        assert_eq!(before, snapshot([&cached]));
    }

    #[test]
    fn check_impacts_keep_locations_and_cannot_mask_errors() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("report.json");
        std::fs::write(&path,r#"{"version":1,"issues":[],"impacts":[{"severity":"impact","group":"Links","message":"Inspect","level":"Cave","entity":"a"}]}"#).unwrap();
        let rows = read_report(&path).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].group, "Links");
        assert_eq!(rows[0].location.entity, "a");
        for invalid in [
            r#"{"version":1,"issues":[],"impacts":[{"severity":"error","group":"Links","message":"bad"}]}"#,
            r#"{"version":1,"issues":[{"severity":"impact","message":"bad"}]}"#,
        ] {
            std::fs::write(&path, invalid).unwrap();
            assert!(read_report(&path).is_err());
        }
    }

    #[test]
    fn check_report_rejects_missing_unsupported_and_unreadable_results() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("report.json");
        assert!(read_report(&path).is_err());
        for invalid in [
            r#"{"version":2,"issues":[]}"#,
            r#"{"version":1,"issues":[{"severity":"unknown","message":"problem"}]}"#,
            r#"{"version":1,"issues":[{"severity":"error","message":""}]}"#,
            r#"{"version":1}"#,
        ] {
            std::fs::write(&path, invalid).unwrap();
            assert!(read_report(&path).is_err());
        }
        std::fs::write(&path,r#"{"version":1,"issues":[{"severity":"error","message":"bad reference","file":"data/book.xlsx","sheet":"Joe's sheet","row":5},{"severity":"warning","message":"blocked","level":"Cave","entity":"a1","position":[3,6]}]}"#).unwrap();
        let issues = read_report(&path).unwrap();
        assert_eq!(issues[0].cell().as_deref(), Some("'Joe''s sheet'!A5"));
        assert_eq!(issues[1].location.position, Some([3, 6]));
        assert_eq!(issues[1].location.entity, "a1");
    }

    #[cfg(unix)]
    #[test]
    fn check_snapshot_is_temporary_and_only_written_for_logical_changes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("map.ldtk");
        std::fs::write(
            dir.path().join("check.sh"),
            r#"set -e
sidecar="${1%.json}.changes.json"
if [ "$2" = oversized ]; then
    test "$(cat "$sidecar")" = '{"version":1,"tooLarge":true}'
elif [ "$2" = changed ]; then
    grep -q '"before":{"a"' "$sidecar"
    grep -q '"after":{}' "$sidecar"
else
    test ! -e "$sidecar"
fi
echo '{"version":1,"issues":[]}' > "$1""#,
        )
        .unwrap();
        for label in ["unchanged", "changed", "oversized"] {
            let profile = Profile {
                program: "/bin/sh".into(),
                arguments: format!("check.sh {{report}} {label}"),
                ..Default::default()
            };
            let mut job = Job::new(&path, &profile).unwrap();
            let before = serde_json::json!({"a":{"id":"Cave"}});
            let after = match label {
                "changed" => serde_json::json!({}),
                "oversized" => serde_json::json!({"blob":"x".repeat(MAX_BYTES)}),
                _ => before.clone(),
            };
            job.changes = Some((Arc::new(before), after));
            let temp = job.temp.path().to_owned();
            assert!(job.run().unwrap().is_empty());
            assert!(!temp.exists());
        }
    }

    #[cfg(unix)]
    #[test]
    fn check_child_uses_exit_code_or_a_fresh_report() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("map.ldtk");
        let run = |program: &str, arguments: &str| {
            Job::new(
                &path,
                &Profile {
                    program: program.into(),
                    arguments: arguments.into(),
                    ..Default::default()
                },
            )
            .unwrap()
            .run()
        };
        // Use POSIX shell builtins; macOS and Linux install true/false in different directories.
        assert!(run("/bin/sh", "-c true {project}").unwrap().is_empty());
        assert!(run("/bin/sh", "-c false").is_err());
        assert!(run("/bin/sh", "-c true {report}").is_err());
        std::fs::write(
            dir.path().join("check.sh"),
            r#"echo '{"version":1,"issues":[{"severity":"error","message":"bad"}]}' > "$1"
exit 1"#,
        )
        .unwrap();
        assert_eq!(
            run("/bin/sh", "check.sh {report}").unwrap()[0].message,
            "bad"
        );
    }
}
