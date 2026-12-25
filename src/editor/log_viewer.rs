//! Read-only session browser for the application settings dialog.
use super::app_log::Level;
use super::panels::source_controls;
use super::*;
use std::{
    fs::File,
    io::{self, BufRead, BufReader, Read},
    time::Duration,
};

#[derive(Clone, Default, PartialEq)]
struct Filter {
    session: String,
    level: Option<Level>,
    search: String,
    revision: u64,
}

fn level(line: &str) -> Option<Level> {
    let (tag, _) = line.split_once("] ")?.1.split_once(' ')?;
    [Level::Info, Level::Warning, Level::Error]
        .into_iter()
        .find(|l| tag == l.tag())
}

#[derive(Default)]
struct Log {
    sessions: Vec<String>,
    text: String,
    starts: Vec<usize>,
}

impl Log {
    // Keep one copy of the matching text for both display and clipboard.
    // Limit each read to the length at open so new writes wait for Refresh.
    fn read(root: &Path, filter: &Filter) -> io::Result<Self> {
        let groups = app_log::sessions(root)?;
        let mut log = Self {
            sessions: groups.keys().cloned().collect(),
            ..Self::default()
        };
        let mut bytes = Vec::new();
        for path in groups.get(&filter.session).ok_or(io::ErrorKind::NotFound)? {
            let file = File::open(path)?;
            let size = file.metadata()?.len();
            let mut reader = BufReader::new(file.take(size));
            loop {
                bytes.clear();
                if reader.read_until(b'\n', &mut bytes)? == 0 {
                    break;
                }
                // A crash can leave the final UTF-8 character incomplete.
                let line = String::from_utf8_lossy(&bytes);
                if filter.level.is_some_and(|l| level(&line) != Some(l))
                    || (!filter.search.is_empty() && !line.to_lowercase().contains(&filter.search))
                {
                    continue;
                }
                log.starts.push(log.text.len());
                log.text.push_str(&line);
                if !line.ends_with('\n') {
                    log.text.push('\n');
                }
            }
        }
        Ok(log)
    }

    fn line(&self, i: usize) -> &str {
        let end = self.starts.get(i + 1).copied().unwrap_or(self.text.len());
        self.text[self.starts[i]..end].trim_end_matches(['\r', '\n'])
    }

    fn show(&self, ui: &mut egui::Ui, scroll: egui::ScrollArea) {
        ui.spacing_mut().item_spacing.y = 6.;
        // Wrap ordinary diagnostics. For large sessions, lay out only the
        // visible rows and allow sideways scrolling for long messages.
        if self.starts.len() <= 512 && self.text.len() <= 128 * 1024 {
            scroll.show(ui, |ui| {
                for line in self.text.lines() {
                    ui.add(label(line).wrap());
                }
            });
        } else {
            let height = ui.fonts_mut(|fonts| fonts.row_height(&FontId::monospace(14.)));
            scroll
                .hscroll(true)
                .show_rows(ui, height, self.starts.len(), |ui, rows| {
                    for i in rows {
                        ui.add(label(self.line(i)).extend());
                    }
                });
        }
    }
}

fn label(line: &str) -> egui::Label {
    let color = match level(line) {
        Some(Level::Error) => Color32::LIGHT_RED,
        Some(Level::Warning) => theme::ACCENT,
        _ => theme::TEXT,
    };
    egui::Label::new(RichText::new(line).monospace().size(14.).color(color)).selectable(true)
}

struct Viewer {
    path: PathBuf,
    filter: Filter,
    tx: mpsc::Sender<Filter>,
    rx: Receiver<(Filter, io::Result<Log>)>,
    log: Log,
    loading: bool,
    copied: Option<Instant>,
    error: Option<String>,
}

impl Viewer {
    fn new(path: PathBuf) -> Self {
        let (tx, requests) = mpsc::channel::<Filter>();
        let (results, rx) = mpsc::channel();
        let root = path.parent().unwrap().to_owned();
        std::thread::spawn(move || {
            while let Ok(first) = requests.recv() {
                // Coalesce keystrokes that arrived during the previous scan.
                let filter = requests.try_iter().last().unwrap_or(first);
                app_log::flush();
                let result = Log::read(&root, &filter);
                if results.send((filter, result)).is_err() {
                    return;
                }
            }
        });
        let filter = Filter {
            session: path.file_stem().unwrap().to_string_lossy().into_owned(),
            ..Filter::default()
        };
        let _ = tx.send(filter.clone());
        Self {
            path,
            filter,
            tx,
            rx,
            log: Log::default(),
            loading: true,
            copied: None,
            error: None,
        }
    }

    fn controls(&mut self, ui: &mut egui::Ui, narrow: bool, count: &str) {
        let filter = &mut self.filter;
        let sessions = &self.log.sessions;
        let position = sessions.iter().position(|s| *s == filter.session);
        ui.horizontal_wrapped(|ui| {
            let prev = position.and_then(|i| i.checked_sub(1));
            let next = position.map(|i| i + 1).filter(|i| *i < sessions.len());
            if action(
                ui,
                "Previous session",
                prev.is_some() && !self.loading,
                138.,
            ) {
                filter.session = sessions[prev.unwrap()].clone();
            }
            let stamp = format!(
                "{}  {}",
                &filter.session[..10],
                filter.session[11..19].replace('-', ":")
            );
            ui.add_space(8.);
            ui.label(RichText::new(stamp).monospace().color(Color32::WHITE));
            ui.add_space(8.);
            if action(ui, "Next session", next.is_some() && !self.loading, 116.) {
                filter.session = sessions[next.unwrap()].clone();
            }
            if narrow {
                ui.end_row();
                ui.label(count);
            }
            if self.path.file_stem().unwrap() == filter.session.as_str() {
                ui.colored_label(theme::HELP_TEXT, locale::tr(ui, "Current session"));
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if action(ui, "Refresh", true, 88.) {
                    filter.revision += 1;
                }
            });
        });
        ui.horizontal_wrapped(|ui| {
            for (label, value) in [
                ("All", None),
                ("Info", Some(Level::Info)),
                ("Warning", Some(Level::Warning)),
                ("Error", Some(Level::Error)),
            ] {
                let color = if filter.level == value {
                    theme::button::BLUE
                } else {
                    theme::button::NEUTRAL
                };
                if source_controls::colored_button(
                    ui,
                    [if narrow { 70. } else { 82. }, 33.],
                    egui::Button::new(
                        RichText::new(locale::tr(ui, label))
                            .size(14.)
                            .color(Color32::WHITE),
                    ),
                    color,
                )
                .clicked()
                {
                    filter.level = value;
                }
            }
            if ui.available_size_before_wrap().x < 150. {
                ui.end_row();
            }
            let width = ui.available_size_before_wrap().x.max(150.);
            filter.search = source_controls::SearchBox::List(id().with("search")).show(ui, width);
        });
    }

    fn body(&mut self, ui: &mut egui::Ui) -> bool {
        let mut reset_scroll = false;
        while let Ok((filter, result)) = self.rx.try_recv() {
            if filter != self.filter {
                continue;
            }
            self.loading = false;
            reset_scroll = true;
            match result {
                Ok(log) => self.log = log,
                Err(error) => self.error = Some(error.to_string()),
            }
        }
        let old = self.filter.clone();
        let narrow = ui.available_width() < 700.;
        let count = if !self.loading && self.error.is_none() {
            locale::format(
                ui,
                "{count} entries",
                &[("count", &self.log.starts.len().to_string())],
            )
        } else {
            String::new()
        };
        self.controls(ui, narrow, &count);
        if old != self.filter {
            self.error = None;
            self.copied = None;
            self.loading = true;
            let _ = self.tx.send(self.filter.clone());
        }
        if self.loading {
            ui.ctx().request_repaint_after(Duration::from_millis(30));
        }
        let reserved = if narrow { 302. } else { 258. };
        let height = (ui.ctx().content_rect().height() - reserved).clamp(100., 480.);
        egui::Frame::new()
            .fill(theme::DARK)
            .inner_margin(10)
            .show(ui, |ui| {
                let mut scroll = egui::ScrollArea::vertical()
                    .id_salt("log-rows")
                    .max_height(height)
                    .auto_shrink([false, false]);
                if reset_scroll {
                    scroll = scroll.scroll_offset(Vec2::ZERO);
                }
                if self.loading || self.error.is_some() || self.log.text.is_empty() {
                    scroll.show(ui, |ui| {
                        if self.loading {
                            ui.spinner();
                        } else if let Some(error) = &self.error {
                            ui.colored_label(Color32::LIGHT_RED, error);
                        } else {
                            ui.label(locale::tr(ui, "No matching log entries"));
                        }
                    });
                } else {
                    self.log.show(ui, scroll);
                }
            });
        let mut close = false;
        ui.horizontal_wrapped(|ui| {
            let ready = !self.loading && self.error.is_none();
            if !narrow {
                ui.label(count);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                close = project_dialogs::action_with_width(ui, "Close", true, 88.).clicked();
                let label = if self
                    .copied
                    .is_some_and(|t| t.elapsed() < Duration::from_secs(2))
                {
                    "Copied"
                } else if self.filter.level.is_some() || !self.filter.search.is_empty() {
                    "Copy filtered results"
                } else {
                    "Copy log"
                };
                if action(ui, label, ready && !self.log.text.is_empty(), 164.) {
                    ui.ctx().copy_text(self.log.text.clone());
                    self.copied = Some(Instant::now());
                    ui.ctx().request_repaint_after(Duration::from_secs(2));
                }
                if action(ui, "Open logs folder", true, 150.)
                    && let Err(error) = home_files::locate(self.path.parent().unwrap(), false)
                {
                    self.error = Some(error.to_string());
                }
            });
        });
        close
    }
}

fn action(ui: &mut egui::Ui, label: &str, enabled: bool, width: f32) -> bool {
    ui.add_enabled_ui(enabled, |ui| {
        project_dialogs::action_with_width(ui, label, false, width)
    })
    .inner
    .clicked()
}

fn id() -> egui::Id {
    egui::Id::new("app-log-viewer")
}
type Shared = Arc<Mutex<Viewer>>;
pub(super) fn is_open(ctx: &egui::Context) -> bool {
    ctx.data(|data| data.get_temp::<Shared>(id()).is_some())
}
pub(super) fn open(ctx: &egui::Context, path: PathBuf) {
    let viewer = Viewer::new(path);
    ctx.data_mut(|data| {
        data.remove::<String>(id().with("search"));
        data.insert_temp(id(), Arc::new(Mutex::new(viewer)));
    });
}

pub(super) fn show(ctx: &egui::Context, settings_layer: egui::LayerId) {
    let Some(state) = ctx.data(|data| data.get_temp::<Shared>(id())) else {
        return;
    };
    let modal = project_dialogs::show_dialog(ctx, id(), "Level Creator logs", 940., |ui| {
        state.lock().unwrap_or_else(|e| e.into_inner()).body(ui)
    });
    // The opening click may also bring the settings area to the front.
    ctx.set_sublayer(settings_layer, modal.response.layer_id);
    if modal.inner || modal.should_close() {
        ctx.data_mut(|data| data.remove::<Shared>(id()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_cannot_cover_the_open_log_viewer() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("2026-12-19_08-00-00.012-456.log");
        std::fs::write(&path, "[08:00:00] INFO started\n").unwrap();
        let ctx = egui::Context::default();
        theme::configure(&ctx);
        let mut app = EditorApp::empty();
        app.show_panel(Some(Panel::Settings));
        open(&ctx, path);
        for _ in 0..4 {
            let _ = ctx.run(egui::RawInput::default(), |ctx| {
                app.show_settings_dialog(ctx);
                ctx.move_to_top(
                    egui::Modal::default_area(egui::Id::new("app-settings-dialog")).layer(),
                );
            });
        }
        assert_eq!(
            ctx.memory(|m| m.top_modal_layer()),
            Some(egui::Modal::default_area(id()).layer())
        );
    }

    #[test]
    fn copy_includes_every_matching_line_across_volumes_in_order() {
        let dir = tempfile::tempdir().unwrap();
        let mut filter = Filter {
            session: "2026-12-19_08-00-00.012-456".into(),
            ..Filter::default()
        };
        let path = dir.path().join(format!("{}.log", filter.session));
        let lines: Vec<_> = (0..1201)
            .map(|i| {
                let tag = if i % 2 == 0 { "ERROR" } else { "INFO" };
                format!("[08:00:00] {tag} Update 失败 {i}\n")
            })
            .collect();
        std::fs::write(path.with_extension("000001.log"), lines[..501].concat()).unwrap();
        std::fs::write(&path, lines[501..].concat()).unwrap();
        std::fs::write(
            dir.path().join("2026-12-18_08-00-00.012-456.log"),
            "previous",
        )
        .unwrap();
        let log = Log::read(dir.path(), &filter).unwrap();
        assert_eq!(log.sessions.len(), 2);
        assert_eq!(log.text, lines.concat());
        assert_eq!(log.line(501), lines[501].trim_end());
        assert_eq!(log.line(1200), lines[1200].trim_end());
        filter.search = "update 失败".into();
        filter.level = Some(Level::Error);
        let log = Log::read(dir.path(), &filter).unwrap();
        assert_eq!(
            log.text,
            lines.iter().step_by(2).cloned().collect::<String>()
        );
        filter.level = Some(Level::Warning);
        assert!(Log::read(dir.path(), &filter).unwrap().text.is_empty());
    }

    #[test]
    fn incomplete_final_record_does_not_hide_previous_diagnostics() {
        let dir = tempfile::tempdir().unwrap();
        let filter = Filter {
            session: "2026-12-19_08-00-00.012-456".into(),
            ..Filter::default()
        };
        let path = dir.path().join(format!("{}.log", filter.session));
        std::fs::write(&path, b"[08:00:00] ERROR offline\n[08:00:01] INFO \xe4").unwrap();
        let log = Log::read(dir.path(), &filter).unwrap();
        assert_eq!(log.line(0), "[08:00:00] ERROR offline");
        assert_eq!(log.starts.len(), 2);
    }
}
