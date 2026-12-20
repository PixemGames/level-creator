//! External project checks use a local command, never a command supplied by the project.
//! The child owns no UI. A private, single-use result file avoids stale reports.
use super::*;
use std::io;

#[derive(Default)]
pub(super) struct Validation {
    settings: Option<(PathBuf, Profile, String)>,
    pub(super) after_save: Option<Job>,
    running: Option<(PathBuf, Receiver<io::Result<Vec<Issue>>>)>,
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
}

#[derive(Deserialize)]
struct Issue {
    severity: Severity,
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
}

fn read_report(path: &Path) -> io::Result<Vec<Issue>> {
    let metadata = path.symlink_metadata()?;
    if !metadata.is_file() || metadata.len() > 2 * 1024 * 1024 {
        return Err(io::Error::other("Invalid or oversized report"));
    }
    let report: Report = serde_json::from_slice(&std::fs::read(path)?)?;
    if report.version != 1
        || report.issues.len() > 4096
        || report.issues.iter().any(|i| i.message.trim().is_empty())
    {
        return Err(io::Error::other("Invalid report or unsupported version"));
    }
    Ok(report.issues)
}

pub(super) struct Job {
    launch: Launch,
    temp: tempfile::TempDir,
    structured: bool,
}

impl Job {
    fn new(path: &Path, profile: &Profile) -> Result<Self, &'static str> {
        let temp =
            tempfile::tempdir().map_err(|_| "Cannot create a temporary report directory.")?;
        let launch = profile.prepare_check(path, &temp.path().join("report.json"))?;
        Ok(Self {
            launch,
            temp,
            structured: profile.arguments.contains("{report}"),
        })
    }

    fn run(mut self) -> io::Result<Vec<Issue>> {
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
        let issues = if self.structured {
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
        let Some(job) = self.playtest.validation.after_save.take() else {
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
        let (tx, rx) = mpsc::channel();
        self.playtest.validation.running = Some((job.launch.path.clone(), rx));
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
        let Some((path, rx)) = &self.playtest.validation.running else {
            return;
        };
        let result = match rx.try_recv() {
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => Err(io::Error::other("Checker stopped")),
            Ok(result) => result,
        };
        if self.playtest_path().as_ref() == Some(path) {
            let issues = result.unwrap_or_else(|error| {
                vec![Issue::error(locale::format_ctx(
                    ctx,
                    "Project check failed ({error})",
                    &[("error", &error.to_string())],
                ))]
            });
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
                    controls::help_paragraph(
                        ui,
                        "Use {project} for the saved file and {projectDir} for its folder. Add {report} for a JSON issue list. Otherwise the exit code determines success. Clear the program to remove this local setting.",
                    );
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
                        ("warnings", &(issues.len() - count).to_string()),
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
                if issues.is_empty() {
                    ui.colored_label(theme::HELP_TEXT, locale::tr(ui, "Project check passed."));
                }
                if self.dirty {
                    ui.label(locale::tr(ui, "These results describe the saved project."));
                }
                for (index, issue) in issues.iter().enumerate() {
                    ui.separator();
                    let location = &issue.location;
                    let mut label = vec![issue.file.clone(), location.level.clone()];
                    if let Some(point) = location.position {
                        label.push(format!("({}, {}) px", point[0], point[1]));
                    }
                    if !location.entity.is_empty() {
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
                    if let Some(cell) = cell
                        && project_dialogs::action_with_width(ui, "Copy cell address", false, 170.)
                            .clicked()
                    {
                        ui.ctx().copy_text(cell);
                    }
                    if (!location.level.is_empty() || !location.entity.is_empty())
                        && let Some(dest) =
                            self.project.as_ref().and_then(|p| location.destination(p))
                        && project_dialogs::action(ui, "Locate", true).clicked()
                    {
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
