//! Explicit, local launch profiles. Project files never supply the program to execute.
use super::*;
use chrome::{ActionTooltip as _, TOOLBAR_GAP, TOOLBAR_HEIGHT};
use panels::source_controls as controls;
use serde::{Deserialize, Serialize};
use std::io::Read as _;
use std::process::{Command, ExitStatus, Stdio};
use std::time::Duration;

#[path = "playtest_view.rs"]
mod playtest_view;
#[path = "validation.rs"]
mod validation;

#[derive(Default)]
pub(super) struct Playtest {
    validation: validation::Validation,
    dialog: Option<Dialog>,
    failure: Option<Failure>,
    after_save: Option<Launch>,
    running: Option<Running>,
}

struct Failure {
    project: PathBuf,
    details: String,
    location: Location,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Location {
    level: String,
    entity: String,
    position: Option<[i32; 2]>,
}

#[derive(Deserialize)]
struct Reply {
    version: u32,
    revision: u64,
    ok: bool,
    #[serde(default, rename = "viewportSupported")]
    viewport_supported: bool,
    #[serde(default)]
    message: String,
    #[serde(default)]
    messages: std::collections::HashMap<String, String>,
    #[serde(flatten)]
    location: Location,
}

enum Feedback {
    Waiting { next: Instant, resume_view: bool },
    Ready,
    Failed,
}

struct Running {
    program: String,
    project: PathBuf,
    result: Receiver<std::io::Result<ExitStatus>>,
    session: Option<Session>,
}

#[derive(Clone, Default, Deserialize, Serialize, PartialEq)]
#[serde(default)]
struct Profile {
    name: String,
    program: String,
    directory: String,
    arguments: String,
    show_viewport: bool,
}

#[derive(Default, Deserialize, Serialize)]
struct Profiles {
    active: usize,
    entries: Vec<Profile>,
}

impl Profiles {
    fn selector(&self, ui: &mut egui::Ui) -> Option<usize> {
        let height = controls::FORM_ICON_SIZE;
        let width = ui.available_width() - 3. * (height + ui.spacing().item_spacing.x);
        ui.allocate_ui(egui::vec2(width.max(0.), height), |ui| {
            if self.entries.is_empty() {
                ui.disable();
            }
            controls::indexed_form_select(
                ui,
                "launch-profile",
                height,
                self.entries.len(),
                Some(self.active),
                "",
                |index| self.entries[index].name.as_str().into(),
            )
        })
        .inner
    }
}

struct Dialog {
    path: PathBuf,
    profiles: Profiles,
    error: String,
    point: Option<[i32; 2]>,
}

struct Launch {
    path: PathBuf,
    command: Command,
    session: Option<Session>,
    expects_report: bool,
}

// Keep the hint and the validated package preset identical. Godot consumes
// the standalone separator before passing --play to the game.
const GODOT_PLAYTEST_ARGS: &str = "-- --play {file}";

fn uses_playtest_file(text: &str) -> bool {
    text.contains("{file}") || text.contains("{playtestFile}")
}

// Recognize only the old hint and the documented package templates. Keep
// extra game options verbatim, including quoted values.
fn retired_playtest_suffix(arguments: &str) -> Option<&str> {
    if arguments == "--level {level}" {
        return Some("");
    }
    if let Some(tail) = arguments
        .strip_prefix("-- --playtest {playtestFile}")
        .or_else(|| arguments.strip_prefix(r#"-- --playtest "{playtestFile}""#))
    {
        return (tail.is_empty() || tail.starts_with(" --")).then_some(tail);
    }
    let tail = arguments
        .strip_prefix("-- --project {project} --level {level}")
        .or_else(|| arguments.strip_prefix(r#"-- --project "{project}" --level {level}"#))?;
    let tail = tail.strip_prefix(" --x {x} --y {y}").unwrap_or(tail);
    if tail.is_empty() || (tail.starts_with(" --") && !tail.contains('{')) {
        Some(tail)
    } else {
        None
    }
}

struct PackageArguments {
    playtest: &'static str,
    short_play: bool,
    check: &'static str,
    #[cfg(any(target_os = "macos", test))]
    macos_window: Option<MacWindow>,
}

// Godot shows its native window before the game's first script runs. Only the
// locally chosen client may declare a default size, in Cocoa points.
#[cfg(any(target_os = "macos", test))]
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MacWindow {
    width: u32,
    height: u32,
    reserve_height: u32,
    user_dir: String,
    adaptive: Option<AdaptiveWindow>,
}

#[cfg(any(target_os = "macos", test))]
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AdaptiveWindow {
    unit: [u32; 2],
    max_percent: u32,
    compact: [u32; 2],
}

#[cfg(any(target_os = "macos", test))]
impl MacWindow {
    fn points(&self, full: [u32; 2], usable: [u32; 2]) -> Option<[u32; 2]> {
        let width = usable[0];
        let height = usable[1].checked_sub(self.reserve_height)?;
        let Some(policy) = &self.adaptive else {
            return Some([self.width.min(width), self.height.min(height)]);
        };
        let [w, h] = policy.unit;
        let [small_w, small_h] = policy.compact;
        if !(1..=100).contains(&policy.max_percent)
            || w == 0
            || h == 0
            || !(1..=self.width).contains(&small_w)
            || !(1..=self.height).contains(&small_h)
        {
            return None;
        }
        if width < self.width || height < self.height {
            return Some([small_w.min(width), small_h.min(height)]);
        }
        // Compute the preferred multiple from the entire display, then fit the
        // work area. A dock should not drop a full step if the window still fits.
        let limit = |edge: u32| edge.checked_mul(policy.max_percent).map(|v| v / 100);
        let step = (width.min(limit(full[0])?) / w).min(height.min(limit(full[1])?) / h);
        if w * step < self.width || h * step < self.height {
            return Some([self.width, self.height]);
        }
        Some([w * step, h * step])
    }

    fn resolution(
        &self,
        support: &Path,
        args: &[String],
        full: [u32; 2],
        usable: [u32; 2],
        scale: u32,
    ) -> Option<String> {
        // Never override custom engine flags or Godot's own persisted client pixels.
        if !matches!(args, [sep, flag, file, ..] if sep == "--" && matches!(flag.as_str(), "--play" | "--playtest") && matches!(file.as_str(), "{file}" | "{playtestFile}"))
            || self.user_dir.is_empty()
            || !self
                .user_dir
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
            || !(1..=4).contains(&scale)
            || support
                .join(&self.user_dir)
                .join("preferences/startup_display.cfg")
                .try_exists()
                .ok()?
        {
            return None;
        }
        let [width, height] = self.points(full, usable)?;
        let w = width.checked_mul(scale)?;
        let h = height.checked_mul(scale)?;
        (w > 0 && h > 0).then(|| format!("{w}x{h}"))
    }

    #[cfg(target_os = "macos")]
    fn initial_resolution(&self, args: &[String]) -> Option<String> {
        let support = PathBuf::from(std::env::var_os("HOME")?).join("Library/Application Support");
        let screens = objc2_app_kit::NSScreen::screens(objc2::MainThreadMarker::new()?);
        let primary = screens.firstObject()?;
        let full = primary.frame().size;
        let area = primary.visibleFrame().size;
        // Godot 4.8 uses the maximum backing scale even on a mixed-DPI desktop.
        let scale = (0..screens.count())
            .map(|i| screens.objectAtIndex(i).backingScaleFactor() as u32)
            .max()?;
        self.resolution(
            &support,
            args,
            [full.width as u32, full.height as u32],
            [area.width as u32, area.height as u32],
            scale,
        )
    }
}

// The client can replace a file between the metadata check and open. Limit
// the actual read as well, including one byte to detect an oversized file.
fn read_client_json<T: serde::de::DeserializeOwned>(
    path: &Path,
    limit: usize,
) -> std::io::Result<T> {
    let meta = path.symlink_metadata()?;
    if !meta.is_file() || meta.len() > limit as u64 {
        return Err(std::io::Error::other("Invalid or oversized report"));
    }
    let mut bytes = Vec::with_capacity(meta.len() as usize + 1);
    std::fs::File::open(path)?
        .take(limit as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > limit {
        return Err(std::io::Error::other("Invalid or oversized report"));
    }
    Ok(serde_json::from_slice(&bytes)?)
}

// The project can opt into a known preset, never provide a program or raw arguments.
// A missing preset does not disable revision checks for manually configured profiles.
fn checked_playtest_client(
    project: &Path,
    executable: &Path,
) -> Result<Option<PackageArguments>, &'static str> {
    const PROJECT: &str = "Invalid project playtest manifest. Check the .playtest.json file.";
    const CLIENT: &str = "Missing or invalid client manifest. Extract the whole playtest package.";
    let file = project.with_extension("playtest.json");
    if !file.try_exists().map_err(|_| PROJECT)? {
        return Ok(None);
    }
    let required: Value = read_client_json(&file, 4096).map_err(|_| PROJECT)?;
    let name = required["client"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or(PROJECT)?;
    let minimum = required["minRevision"].as_u64().ok_or(PROJECT)?;
    if required["version"] != 1 || !(1..=u32::MAX as u64).contains(&minimum) {
        return Err(PROJECT);
    }
    let package = executable
        .ancestors()
        .nth(3)
        .filter(|p| p.extension().is_some_and(|ext| ext == "app"))
        .unwrap_or(executable);
    if !package
        .file_stem()
        .and_then(|s| s.to_str())
        .is_some_and(|s| s.eq_ignore_ascii_case(name))
    {
        return Ok(None);
    }
    let info: Value =
        read_client_json(&package.with_extension("playtest.json"), 4096).map_err(|_| CLIENT)?;
    let revision = info["revision"].as_u64().ok_or(CLIENT)?;
    if info["version"] != 1 || info["client"] != name || !(1..=u32::MAX as u64).contains(&revision)
    {
        return Err(CLIENT);
    }
    if revision < minimum {
        return Err(
            "This project requires a newer playtest client. Close it and update the whole package.",
        );
    }
    let supported = if package == executable {
        package
            .extension()
            .is_some_and(|ext| ext == "exe" || ext == "app")
    } else {
        executable == package.join("Contents").join("MacOS").join(name)
    };
    Ok(match required["argumentPreset"].as_str() {
        Some("godot-playtest-v1") if supported => Some(PackageArguments {
            playtest: GODOT_PLAYTEST_ARGS,
            short_play: info["shortPlay"] == true,
            check: "--headless -- --check-project {project} --report {report}",
            #[cfg(any(target_os = "macos", test))]
            macos_window: package
                .extension()
                .filter(|ext| *ext == "app")
                .and_then(|_| serde_json::from_value(info["macosWindow"].clone()).ok()),
        }),
        _ => None,
    })
}

#[cfg(any(target_os = "macos", test))]
fn macos_launch_command(executable: &Path, resolution: Option<String>) -> Command {
    let mut command = if executable.extension().is_some_and(|ext| ext == "app") {
        let mut open = Command::new("/usr/bin/open");
        open.args(["-n", "-W", "-a"]).arg(executable).arg("--args");
        open
    } else {
        Command::new(executable)
    };
    // Godot consumes engine options before the profile's "--" separator.
    if let Some(size) = resolution {
        command.arg("--resolution").arg(size);
    }
    command
}

// Only a profile using the request file opts in. The game reads data, never commands.
struct Session {
    view: playtest_view::ViewLink,
    folder: std::sync::Arc<tempfile::TempDir>,
    profile: Profile,
    project: PathBuf,
    revision: u64,
    feedback: Feedback,
    level: String,
    iid: Option<String>,
    uid: Option<i64>,
    point: Option<[i32; 2]>,
    default_point: Option<[i32; 2]>,
}

impl Session {
    fn can_resume_view(&self) -> bool {
        self.view.supported
            || matches!(
                self.feedback,
                Feedback::Waiting {
                    resume_view: true,
                    ..
                }
            )
    }

    // A rename keeps the same level. Never transfer a click to a different
    // level (including a deleted level recreated with the same name).
    fn matches_level(&self, level: &Value) -> bool {
        let iid = level["iid"].as_str();
        let uid = level["uid"].as_i64();
        if self.iid.is_some() || iid.is_some() {
            self.iid.as_deref() == iid
        } else if self.uid.is_some() || uid.is_some() {
            self.uid == uid
        } else {
            level["identifier"] == self.level
        }
    }

    // The level can be cropped without changing its identity or saved start.
    // Only reuse a click while it is still a local pixel of this level.
    fn reload_point(&self, level: &Value, default_point: Option<[i32; 2]>) -> Option<[i32; 2]> {
        let point = self.point?;
        if self.default_point != default_point || !self.matches_level(level) {
            return None;
        }
        for (value, dimension) in point.into_iter().zip(["pxWid", "pxHei"]) {
            if value < 0
                || level[dimension]
                    .as_i64()
                    .is_some_and(|n| i64::from(value) >= n)
            {
                return None;
            }
        }
        Some(point)
    }

    fn path(&self) -> PathBuf {
        self.folder.path().join("playtest.json")
    }

    fn reply_path(&self) -> PathBuf {
        self.folder
            .path()
            .join(format!("playtest-{}.result.json", self.revision))
    }

    // A client may ignore feedback. Check only outstanding requests, at most
    // five times per second, and once on exit before dropping the temp folder.
    fn poll_reply(&mut self, ctx: &egui::Context, exiting: bool) -> Option<Reply> {
        let Feedback::Waiting { next, resume_view } = &mut self.feedback else {
            return None;
        };
        let now = Instant::now();
        if !exiting && now < *next {
            ctx.request_repaint_after(*next - now);
            return None;
        }
        *next = now + Duration::from_millis(200);
        let resume_view = *resume_view;
        ctx.request_repaint_after(Duration::from_millis(200));
        let reply: Reply = read_client_json(&self.reply_path(), 65536).ok()?;
        if reply.version != 1
            || reply.revision != self.revision
            || (!reply.ok && reply.message.is_empty())
        {
            return None;
        }
        // A failed reload may leave the previous scene running. The client
        // must have opted in on a successful launch and confirm it again.
        if !exiting && reply.viewport_supported && (reply.ok || resume_view) {
            self.enable_view_feedback(ctx);
        }
        self.feedback = if reply.ok {
            Feedback::Ready
        } else {
            Feedback::Failed
        };
        Some(reply)
    }

    fn publish(&self) -> std::io::Result<()> {
        let mut file = tempfile::NamedTempFile::new_in(self.folder.path())?;
        let mut request = serde_json::json!({
            "version": 1, "revision": self.revision, "project": self.project.to_string_lossy(),
            "level": self.level, "levelUid": self.uid, "feedback": true,
        });
        if let Some(point) = self.point.or(self.default_point) {
            request["position"] = serde_json::json!(point);
            if self.point.is_none() {
                request["positionSource"] = "level".into();
            }
        }
        if self.profile.show_viewport {
            request["viewport"] = self.view.ticket().into();
        }
        serde_json::to_writer(file.as_file_mut(), &request)?;
        file.persist(self.path())?;
        Ok(())
    }
}

impl Playtest {
    #[cfg(test)]
    pub(super) fn pending_point(&self) -> Option<[i32; 2]> {
        self.dialog.as_ref()?.point
    }

    pub(super) fn can_launch(&self) -> bool {
        self.running.as_ref().is_none_or(|r| r.session.is_some())
    }

    pub(super) fn configuring(&self) -> bool {
        self.dialog.is_some() || self.failure.is_some() || self.validation.modal()
    }

    pub(super) fn cancel_launch(&mut self) {
        self.after_save = None;
        self.validation.after_save = None;
    }
}

impl Profile {
    // Only a matching local package can supply defaults or upgrade an old template.
    fn fill_package_arguments(&mut self, path: &Path, check: bool) {
        let program = Path::new(self.program.trim());
        let current = self.arguments.trim();
        let suffix = if current.is_empty() {
            ""
        } else if !check && let Some(suffix) = retired_playtest_suffix(current) {
            suffix
        } else {
            return;
        };
        if program.is_absolute()
            && let Ok(Some(preset)) = checked_playtest_client(path, program)
        {
            self.arguments = if check {
                preset.check.into()
            } else {
                format!("{}{suffix}", preset.playtest)
            };
        }
    }

    fn fields(&mut self, ui: &mut egui::Ui, path: &Path, check: bool) {
        let mut refresh_arguments = false;
        let label_width = controls::PROPERTY_LABEL_WIDTH.min(ui.available_width() * 0.38);
        for (label, help, value, hint, browse) in [
            (
                "Profile name",
                "playtestProfileName",
                &mut self.name,
                "",
                None,
            ),
            (
                "Program",
                if check {
                    "projectCheckProgram"
                } else {
                    "playtestProgram"
                },
                &mut self.program,
                "Executable path or command",
                Some(Browse::Program),
            ),
            (
                "Working directory",
                "playtestDirectory",
                &mut self.directory,
                "Project directory",
                Some(Browse::Directory),
            ),
            (
                "Arguments",
                if check {
                    "projectCheckArguments"
                } else {
                    "playtestArguments"
                },
                &mut self.arguments,
                if check {
                    "{project} {report}"
                } else {
                    GODOT_PLAYTEST_ARGS
                },
                None,
            ),
        ] {
            if check && label == "Profile name" {
                continue;
            }
            controls::form_row(ui, label, help, label_width, |ui| {
                let mut width = ui.available_width();
                if browse.is_some() {
                    width -= controls::FORM_ICON_SIZE + ui.spacing().item_spacing.x;
                }
                let edit = controls::form_text_box(value).hint_text(locale::tr(ui, hint));
                let response = ui.add_sized([width.max(0.), ui.spacing().interact_size.y], edit);
                refresh_arguments |=
                    matches!(browse, Some(Browse::Program)) && response.lost_focus();
                if response.hovered()
                    && !response.has_focus()
                    && ui
                        .painter()
                        .layout_no_wrap(
                            value.clone(),
                            theme::TextRole::FormValue.font(),
                            Color32::PLACEHOLDER,
                        )
                        .size()
                        .x
                        > response.rect.width() - 2. * f32::from(controls::FORM_TEXT_INSET)
                {
                    response.detail_tooltip(value.as_str());
                }
                if let Some(kind) = browse
                    && controls::form_icon_button(
                        ui,
                        egui::include_image!("../../assets/icons/folder.svg"),
                        "Browse…",
                        true,
                    )
                    .action_tooltip(locale::tr(ui, "Browse…"))
                    .clicked()
                {
                    let picker =
                        FileDialog::new().set_directory(path.parent().unwrap_or(Path::new(".")));
                    let file = match kind {
                        Browse::Program => picker.pick_file(),
                        Browse::Directory => picker.pick_folder(),
                    };
                    if let Some(file) = file {
                        *value = file.to_string_lossy().into_owned();
                        refresh_arguments |= matches!(kind, Browse::Program);
                    }
                }
            });
        }
        if refresh_arguments {
            self.fill_package_arguments(path, check);
        }
        if !check {
            controls::form_row(ui, "Playtest view", "playtestViewport", label_width, |ui| {
                ui.add_enabled_ui(uses_playtest_file(&self.arguments), |ui| {
                    controls::checkbox(ui, &mut self.show_viewport, "Show camera and player");
                });
            });
        }
    }

    fn prepare(
        &self,
        path: &Path,
        level: Option<&Value>,
        previous: Option<&Session>,
        point: Option<[i32; 2]>,
    ) -> Result<Launch, &'static str> {
        self.prepare_launch(path, level, previous, point, None)
    }

    fn prepare_check(&self, path: &Path, report: &Path) -> Result<Launch, &'static str> {
        self.prepare_launch(path, None, None, None, Some(report))
    }

    fn prepare_launch(
        &self,
        path: &Path,
        level: Option<&Value>,
        previous: Option<&Session>,
        point: Option<[i32; 2]>,
        report: Option<&Path>,
    ) -> Result<Launch, &'static str> {
        let parent = path
            .parent()
            .ok_or("Save the project before playtesting.")?;
        let program = self.program.trim();
        if program.is_empty() {
            return Err("Choose a program to launch.");
        }
        if let Some(last) = previous
            && (last.profile != *self || last.project != path)
        {
            return Err("Close the running playtest before switching projects or profiles.");
        }
        // The playtest shortcut and the toolbar both reload the running session. A new "Play
        // from here" click replaces its point, including at pixel (0, 0).
        let default_point = level.and_then(Project::playtest_position);
        let point = point.or_else(|| previous?.reload_point(level?, default_point));
        let [x, y] = point.or(default_point).unwrap_or([-1, -1]);
        let tokens = [
            ("x", x.to_string().into()),
            ("y", y.to_string().into()),
            (
                "report",
                report.map(|p| p.to_string_lossy()).unwrap_or_default(),
            ),
            ("project", path.to_string_lossy()),
            ("projectDir", parent.to_string_lossy()),
            (
                "level",
                level
                    .and_then(|v| v["identifier"].as_str())
                    .unwrap_or_default()
                    .into(),
            ),
            (
                "levelUid",
                level
                    .and_then(|v| v["uid"].as_i64())
                    .map(|uid| uid.to_string())
                    .unwrap_or_default()
                    .into(),
            ),
        ];
        let expand = |input: &str, file: &str| -> Result<String, &'static str> {
            let files = [("file", file.into()), ("playtestFile", file.into())];
            let mut rest = input;
            let mut result = String::new();
            // Single pass: an inserted path or identifier is always literal data.
            while let Some((before, tail)) = rest.split_once('{') {
                result.push_str(before);
                rest = tail;
                if let Some((_, value)) = tokens.iter().chain(&files).find(|(key, _)| {
                    (*key != "report" || report.is_some())
                        && tail.strip_prefix(key).is_some_and(|s| s.starts_with('}'))
                }) {
                    if value.is_empty() {
                        return Err("Select a level to use this launch profile.");
                    }
                    result.push_str(value);
                    rest = tail.split_once('}').unwrap().1;
                } else {
                    result.push('{');
                }
            }
            result.push_str(rest);
            Ok(result)
        };
        let cwd = parent.join(expand(self.directory.trim(), "")?);
        if !cwd.is_dir() {
            return Err("Working directory not found.");
        }
        let executable = PathBuf::from(program);
        // Keep bare names on PATH. Resolve relative paths before changing the child cwd.
        let executable = if executable.is_relative() && executable.components().count() > 1 {
            cwd.join(executable)
        } else {
            executable
        };
        let package = checked_playtest_client(path, &executable)?;
        // Resolve the actual executable first. A pasted or saved blank profile may
        // never have gone through the picker, including paths relative to the cwd.
        let arguments = match &package {
            Some(preset) if self.arguments.trim().is_empty() => {
                if report.is_some() {
                    preset.check
                } else {
                    preset.playtest
                }
            }
            _ => self.arguments.as_str(),
        };
        let mut args =
            command_args::checked(arguments).ok_or("Close the double quote in the arguments.")?;
        let live = args.iter().any(|s| uses_playtest_file(s));
        if report.is_some()
            && (live
                || args.iter().any(|s| {
                    ["{level}", "{levelUid}", "{x}", "{y}"]
                        .iter()
                        .any(|t| s.contains(t))
                }))
        {
            return Err("Use project arguments for the checker.");
        }
        if point.is_some() && !live && !["{x}", "{y}"].iter().all(|token| arguments.contains(token))
        {
            return Err("To play from a point, use {file} with a compatible client.");
        }
        let session = if live {
            let id = level
                .and_then(|v| v["identifier"].as_str())
                .filter(|s| !s.is_empty())
                .ok_or("Select a level to use this launch profile.")?;
            let (folder, revision) = if let Some(last) = previous {
                (last.folder.clone(), last.revision + 1)
            } else {
                let dir =
                    tempfile::tempdir().map_err(|_| "Cannot create a temporary playtest file.")?;
                (std::sync::Arc::new(dir), 1)
            };
            Some(Session {
                view: Default::default(),
                folder,
                revision,
                feedback: Feedback::Waiting {
                    next: Instant::now(),
                    resume_view: previous.is_some_and(Session::can_resume_view),
                },
                profile: self.clone(),
                project: path.into(),
                level: id.into(),
                iid: level.and_then(|v| v["iid"].as_str()).map(str::to_owned),
                uid: level.and_then(|v| v["uid"].as_i64()),
                point,
                default_point,
            })
        } else {
            None
        };
        let file = session
            .as_ref()
            .map(|s| s.path().to_string_lossy().into_owned())
            .unwrap_or_default();
        // A matched v1 package without shortPlay expects the longer spelling.
        // Only translate the playtest flag, never custom programs or option values.
        if package.as_ref().is_some_and(|p| !p.short_play)
            && let Some(index) = args.windows(3).position(|w| {
                w[0] == "--"
                    && w[1] == "--play"
                    && matches!(w[2].as_str(), "{file}" | "{playtestFile}")
            })
        {
            args[index + 1] = "--playtest".into();
        }
        #[cfg(not(target_os = "macos"))]
        let mut command = Command::new(&executable);
        #[cfg(target_os = "macos")]
        let mut command = macos_launch_command(
            &executable,
            package
                .filter(|_| previous.is_none() && report.is_none())
                .and_then(|p| p.macos_window)
                .and_then(|window| window.initial_resolution(&args)),
        );
        command.current_dir(cwd).stdin(Stdio::null());
        for arg in args {
            command.arg(expand(&arg, &file)?);
        }
        Ok(Launch {
            path: path.to_owned(),
            command,
            session,
            expects_report: report.is_some() && arguments.contains("{report}"),
        })
    }
}

impl EditorApp {
    fn playtest_path(&self) -> Option<PathBuf> {
        let project = self.project.as_ref().filter(|p| !p.is_backup())?;
        std::path::absolute(project.path.as_ref()?).ok()
    }

    fn playtest_profiles(&self, path: &Path) -> Profiles {
        let mut profiles: Profiles = serde_json::from_value(
            self.settings.value["playtests"][path.to_string_lossy().as_ref()].clone(),
        )
        .unwrap_or_default();
        if profiles.entries.is_empty() {
            profiles.entries.push(Profile {
                name: self.settings.language().translate("Default").to_owned(),
                ..Default::default()
            });
        }
        // The settings dialog and playtest shortcut use the same effective arguments.
        // Keep the stored profiles untouched until the user saves.
        for profile in &mut profiles.entries {
            profile.fill_package_arguments(path, false);
        }
        profiles.active = profiles.active.min(profiles.entries.len() - 1);
        profiles
    }

    fn configure_playtest(&mut self) {
        if MAC_APP_STORE || self.is_busy() {
            return;
        }
        if let Some(path) = self.playtest_path() {
            self.playtest.dialog = Some(Dialog {
                profiles: self.playtest_profiles(&path),
                path,
                error: String::new(),
                point: None,
            });
        } else {
            self.status = "Save the project before playtesting.".into();
            self.status_error = true;
        }
    }

    pub(super) fn set_default_playtest_point(&mut self, key: LevelKey, point: Option<[i32; 2]>) {
        if MAC_APP_STORE || self.is_busy() || self.selected != Some(key) {
            return;
        }
        self.edit_level("Default playtest position changed", key, |p| {
            p.set_playtest_position(key, point)
        });
    }

    pub(super) fn request_playtest(&mut self, ctx: &egui::Context) {
        self.request_playtest_at(ctx, None);
    }

    pub(super) fn request_playtest_at(&mut self, ctx: &egui::Context, point: Option<[i32; 2]>) {
        if MAC_APP_STORE
            || self.is_busy()
            || self.pending.is_some()
            || !self.playtest.can_launch()
            || self.defer_ui_action(ctx, ui_commit::DeferredUiAction::Playtest(point))
        {
            return;
        }
        let Some(path) = self.playtest_path() else {
            self.configure_playtest();
            return;
        };
        let profiles = self.playtest_profiles(&path);
        let profile = &profiles.entries[profiles.active];
        let level = self
            .selected
            .and_then(|key| self.project.as_ref()?.level_summary(key));
        let previous = self
            .playtest
            .running
            .as_ref()
            .and_then(|r| r.session.as_ref());
        let launch = match profile.prepare(&path, level, previous, point) {
            Ok(launch) => launch,
            Err(message) => {
                self.playtest.dialog = Some(Dialog {
                    path,
                    point,
                    error: if profile.program.is_empty() {
                        String::new()
                    } else {
                        locale::tr_ctx(ctx, message).to_owned()
                    },
                    profiles,
                });
                return;
            }
        };
        if !self.settle_deferred_auto_paint() {
            return;
        }
        self.finish_gesture();
        self.finish_stroke();
        if self.dirty {
            self.playtest.after_save = Some(launch);
            self.save(false);
        } else {
            self.start_playtest(ctx, launch);
        }
    }

    pub(super) fn launch_saved_playtest(&mut self, ctx: &egui::Context) {
        self.launch_saved_validation(ctx);
        if let Some(launch) = self.playtest.after_save.take()
            && !self.dirty
            && self.pending.is_none()
            && self.playtest_path().as_ref() == Some(&launch.path)
        {
            self.start_playtest(ctx, launch);
        }
    }

    fn start_playtest(&mut self, ctx: &egui::Context, mut launch: Launch) {
        let conflicts = self.changed_document_files();
        if !conflicts.is_empty() {
            self.external_changes = Some(conflicts);
            return;
        }
        if let Some(session) = &launch.session {
            if let Err(e) = session.publish() {
                self.status = locale::format_ctx(
                    ctx,
                    "Could not write playtest file ({error})",
                    &[("error", &e.to_string())],
                );
                self.status_error = true;
                self.playtest.failure = Some(Failure {
                    project: launch.path,
                    details: self.status.clone(),
                    location: Location::default(),
                });
                return;
            }
            if let Some(running) = &mut self.playtest.running {
                running.session = launch.session;
                self.set_operation_status("Playtest reload requested.");
                return;
            }
        }
        let (tx, rx) = mpsc::channel();
        self.playtest.running = Some(Running {
            program: launch.command.get_program().to_string_lossy().into_owned(),
            project: launch.path,
            result: rx,
            session: launch.session,
        });
        self.set_operation_status("Starting playtest…");
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(launch.command.status());
            ctx.request_repaint();
        });
    }

    pub(super) fn poll_playtest(&mut self, ctx: &egui::Context) {
        self.poll_validation(ctx);
        // A failed, declined or conflicting save must not arm a later Ctrl+S.
        if !self.is_saving() && self.hook_flow.is_none() && self.application_write.is_none() {
            self.playtest.cancel_launch();
        }
        let Some(running) = &mut self.playtest.running else {
            return;
        };
        let result = running.result.try_recv();
        let waiting = matches!(result, Err(mpsc::TryRecvError::Empty));
        if let Some(session) = &mut running.session {
            if let Some(mut reply) = session.poll_reply(ctx, !waiting) {
                if reply.ok {
                    self.status = locale::tr_ctx(ctx, "Playtest ready.").into();
                    self.status_error = false;
                } else {
                    if locale::language(ctx) == locale::Language::SimplifiedChinese
                        && let Some(message) =
                            reply.messages.remove("zh-CN").filter(|s| !s.is_empty())
                    {
                        reply.message = message;
                    }
                    self.status = reply.message.clone();
                    self.status_error = true;
                    self.playtest.failure = Some(Failure {
                        project: running.project.clone(),
                        details: reply.message,
                        location: reply.location,
                    });
                }
            }
            session.consume_view_event();
            if matches!(session.feedback, Feedback::Failed) && !waiting {
                // The client explained the failure. Keep that over a generic exit status.
                self.playtest.running = None;
                return;
            }
        }
        let error = match result {
            Err(mpsc::TryRecvError::Empty) => return,
            Err(_) => locale::tr_ctx(ctx, "Playtest interrupted.").to_owned(),
            Ok(Ok(status)) if status.success() => {
                self.playtest.running = None;
                self.set_operation_status("Playtest finished.");
                return;
            }
            Ok(Ok(status)) => locale::format_ctx(
                ctx,
                "Playtest ended with {status}.",
                &[("status", &status.to_string())],
            ),
            Ok(Err(e)) => locale::format_ctx(
                ctx,
                "Could not start playtest ({error})",
                &[("error", &e.to_string())],
            ),
        };
        self.playtest.failure = Some(Failure {
            project: running.project.clone(),
            details: format!("{}\n{}", error, running.program),
            location: Location::default(),
        });
        self.playtest.running = None;
        self.status = error;
        self.status_error = true;
    }

    fn playtest_failure_dialog(&mut self, ctx: &egui::Context, failure: Failure) {
        if self.playtest_path().as_ref() != Some(&failure.project) {
            return;
        }
        let location = &failure.location;
        let target = self.project.as_ref().and_then(|p| location.destination(p));
        let modal = project_dialogs::show_dialog(
            ctx,
            egui::Id::new("playtest-error"),
            "Playtest failed",
            510.,
            |ui| {
                if !location.level.is_empty() {
                    let mut label = location.level.clone();
                    if let Some([x, y]) = location.position {
                        label.push_str(&format!("  ·  ({x}, {y}) px"));
                    }
                    ui.colored_label(theme::ACCENT, label);
                }
                ui.add(egui::Label::new(&failure.details).wrap().selectable(true));
                ui.horizontal_wrapped(|ui| {
                    if target.is_some() && project_dialogs::action(ui, "Locate", true).clicked() {
                        return Some(true);
                    }
                    if project_dialogs::action(ui, "Close", target.is_none()).clicked() {
                        return Some(false);
                    }
                    None
                })
                .inner
            },
        );
        if modal.inner == Some(true)
            && let Some(target) = target
        {
            self.locate_issue(location, target);
        } else if modal.inner.is_none() && !modal.should_close() {
            self.playtest.failure = Some(failure);
        }
    }
    fn locate_issue(&mut self, location: &Location, target: search::Destination) {
        if let search::Destination::Level(key) = target
            && let Some(point) = location.position
            && let Some(level) = self.project.as_ref().and_then(|p| p.level_summary(key))
            && point[0] >= 0
            && i64::from(point[0]) < level["pxWid"].as_i64().unwrap_or(0)
            && point[1] >= 0
            && i64::from(point[1]) < level["pxHei"].as_i64().unwrap_or(0)
        {
            self.bleep_point_effect(key, point.map(|v| v as f32), theme::ACCENT, 0.2, 5);
        }
        self.select_search_destination(target);
    }
}

impl Location {
    fn destination(&self, project: &Project) -> Option<search::Destination> {
        if !self.entity.is_empty()
            && let Some(found) = project.entity_by_iid(&self.entity)
            && (self.level.is_empty()
                || project.level_summary(found.level)?["identifier"] == self.level)
        {
            return Some(search::Destination::Entity(self.entity.clone()));
        }
        if self.level.is_empty() {
            return None;
        }
        project
            .iter_level_keys()
            .find(|&key| {
                project
                    .level_summary(key)
                    .is_some_and(|level| level["identifier"] == self.level)
            })
            .map(search::Destination::Level)
    }
}

const PLAY_WIDTH: f32 = 94.;
const RIGHT_INSET: f32 = 6.;

impl EditorApp {
    pub(super) fn playtest_toolbar_width(&self) -> f32 {
        if MAC_APP_STORE || self.zen || self.project.as_ref().is_none_or(|p| p.is_backup()) {
            0.
        } else {
            PLAY_WIDTH
                + TOOLBAR_GAP
                + TOOLBAR_HEIGHT
                + chrome::toolbar_frame().total_margin().sum().x
                + RIGHT_INSET
        }
    }

    pub(super) fn playtest_toolbar(&mut self, ctx: &egui::Context) {
        if self.playtest_toolbar_width() == 0. {
            return;
        }
        let running = self.playtest.running.is_some();
        let reload = self
            .playtest
            .running
            .as_ref()
            .is_some_and(|r| r.session.is_some());
        egui::Area::new(egui::Id::new("playtest-toolbar"))
            .anchor(Align2::RIGHT_TOP, [-RIGHT_INSET, chrome::TOOLBAR_TOP])
            .order(egui::Order::Foreground)
            .fade_in(false)
            .show(ctx, |ui| {
                if self.is_busy() || self.pending.is_some() || self.command_open {
                    ui.disable();
                }
                chrome::toolbar_frame().show(ui, |ui| {
                    ui.spacing_mut().item_spacing.x = TOOLBAR_GAP;
                    ui.horizontal(|ui| {
                        let play = ui
                            .add_enabled_ui(!running || reload, |ui| {
                                let label = locale::tr(
                                    ui,
                                    if reload {
                                        "Reload"
                                    } else if running {
                                        "Running"
                                    } else {
                                        "Playtest"
                                    },
                                );
                                controls::colored_button(
                                    ui,
                                    [PLAY_WIDTH, TOOLBAR_HEIGHT],
                                    egui::Button::image_and_text(
                                        egui::Image::new(egui::include_image!(
                                            "../../assets/icons/playtest.svg"
                                        ))
                                        .fit_to_exact_size(Vec2::splat(chrome::TOOLBAR_ICON_SIZE)),
                                        RichText::new(label)
                                            .color(Color32::WHITE)
                                            .font(theme::TextRole::OptionTitle.font()),
                                    ),
                                    theme::button::GUIDE,
                                )
                            })
                            .inner;
                        chrome::source_tooltip(
                            &play,
                            if reload {
                                "Save changes and reload the current level"
                            } else {
                                "Save changes and launch the game"
                            },
                            &["CTRL", "F5"],
                            false,
                        );
                        if play.clicked() {
                            self.request_playtest(ctx);
                        }
                        if controls::icon_button(
                            ui,
                            egui::include_image!("../../assets/icons/settings.svg"),
                            "Playtest settings",
                            egui::vec2(TOOLBAR_HEIGHT, play.rect.height()),
                            theme::LIGHT,
                        )
                        .clicked()
                        {
                            self.configure_playtest();
                        }
                    });
                });
            });
    }

    pub(super) fn playtest_dialog(&mut self, ctx: &egui::Context) {
        if self.validation_dialog(ctx) {
            return;
        }
        if self.playtest.dialog.is_none()
            && let Some(failure) = self.playtest.failure.take()
        {
            self.playtest_failure_dialog(ctx, failure);
            return;
        }
        let Some(mut dialog) = self.playtest.dialog.take() else {
            return;
        };
        if self.playtest_path().as_ref() != Some(&dialog.path) {
            return;
        }
        let modal = project_dialogs::show_dialog(
            ctx,
            egui::Id::new("playtest-settings"),
            "Playtest settings",
            620.,
            |ui| dialog.form(ui, self.playtest.running.is_none()),
        );
        if modal.should_close() || modal.inner == Some(Choice::Cancel) {
            return;
        }
        if let Some(action) = modal.inner {
            match dialog.save(&mut self.settings) {
                Ok(()) => {
                    if let Some(session) = self
                        .playtest
                        .running
                        .as_mut()
                        .and_then(|r| r.session.as_mut())
                        && session.project == dialog.path
                        && let Some(profile) = dialog
                            .profiles
                            .entries
                            .iter()
                            .find(|p| p.name == session.profile.name)
                    {
                        session.set_view_enabled(ctx, profile.show_viewport);
                    }
                    if action == Choice::Run {
                        if self.panel == Some(Panel::Project) {
                            self.show_panel(None);
                        }
                        self.request_playtest_at(ctx, dialog.point);
                    } else {
                        self.report_canvas_notice(
                            notifications::CanvasNotice::SavedPlaytestSettings,
                        );
                    }
                    return;
                }
                Err(error) => dialog.error = error,
            }
        }
        self.playtest.dialog = Some(dialog);
    }
}

#[derive(PartialEq)]
enum Choice {
    Run,
    Save,
    Cancel,
}

enum Browse {
    Program,
    Directory,
}

impl Dialog {
    fn save(&self, settings: &mut Settings) -> Result<(), String> {
        let mut names = HashSet::new();
        let lang = settings.language();
        for profile in &self.profiles.entries {
            if profile.name.trim().is_empty() || !names.insert(profile.name.trim()) {
                return Err(lang
                    .translate("Give each launch profile a unique name.")
                    .into());
            }
            if profile.program.trim().is_empty() {
                return Err(lang.translate("Choose a program to launch.").into());
            }
            if command_args::checked(&profile.arguments).is_none() {
                return Err(lang
                    .translate("Close the double quote in the arguments.")
                    .into());
            }
        }
        let value = if self.profiles.entries.is_empty() {
            Value::Null
        } else {
            serde_json::json!(self.profiles)
        };
        settings
            .store_playtests(&self.path.to_string_lossy(), value)
            .map_err(|e| e.to_string())
    }

    fn form(&mut self, ui: &mut egui::Ui, can_run: bool) -> Option<Choice> {
        ui.label(locale::tr(
            ui,
            "Stored on this computer for this project only.",
        ));
        ui.horizontal(|ui| {
            if let Some(index) = self.profiles.selector(ui) {
                self.profiles.active = index;
            }
            let Profiles { entries, active } = &mut self.profiles;
            if controls::form_icon_button(
                ui,
                egui::include_image!("../../assets/icons/add.svg"),
                "Add launch profile",
                true,
            )
            .action_tooltip(locale::tr(ui, "Add launch profile"))
            .clicked()
            {
                *active = entries.len();
                entries.push(Profile {
                    name: format!("{} {}", locale::tr(ui, "Profile"), *active + 1),
                    ..Default::default()
                });
            }
            if controls::form_icon_button(
                ui,
                egui::include_image!("../../assets/icons/copy.svg"),
                "Duplicate",
                !entries.is_empty(),
            )
            .action_tooltip(locale::tr(ui, "Duplicate"))
            .clicked()
            {
                let mut next = entries[*active].clone();
                *active = entries.len();
                next.name = format!("{} ({})", next.name, *active + 1);
                entries.push(next);
            }
            if controls::form_icon_button(
                ui,
                egui::include_image!("../../assets/icons/delete.svg"),
                "Delete",
                !entries.is_empty(),
            )
            .action_tooltip(locale::tr(ui, "Delete"))
            .clicked()
            {
                entries.remove(*active);
                *active = (*active).min(entries.len().saturating_sub(1));
            }
        });
        let Profiles { entries, active } = &mut self.profiles;
        if let Some(profile) = entries.get_mut(*active) {
            ui.push_id(*active, |ui| {
                profile.fields(ui, &self.path, false);
            });
        }
        if !self.error.is_empty() {
            ui.colored_label(theme::ACCENT, &self.error);
        }
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled_ui(can_run && !entries.is_empty(), |ui| {
                    project_dialogs::action_with_width(ui, "Save and play", true, 152.)
                })
                .inner
                .clicked()
            {
                Some(Choice::Run)
            } else if project_dialogs::action(ui, "Save", false).clicked() {
                Some(Choice::Save)
            } else if project_dialogs::action(ui, "Cancel", false).clicked() {
                Some(Choice::Cancel)
            } else {
                None
            }
        })
        .inner
    }
}

#[cfg(test)]
#[path = "playtest_tests.rs"]
mod tests;
