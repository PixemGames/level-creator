use super::*;
use crate::app::chrome::ActionTooltip as _;
use std::{
    collections::{HashMap, HashSet},
    path::Path,
    sync::{Arc, Mutex},
};

#[derive(Default)]
struct HomeIndex {
    paths: Vec<PathBuf>,
    directories: Vec<PathBuf>,
    missing: Arc<HashSet<PathBuf>>,
    focused: bool,
    generation: u64,
    entries: HashMap<PathBuf, Vec<ldtk_core::BackupInfo>>,
    frame: u64,
    loading: bool,
}
fn index(ctx: &egui::Context) -> Arc<Mutex<HomeIndex>> {
    ctx.data_mut(|d| {
        d.get_temp_mut_or_default::<Arc<Mutex<HomeIndex>>>(egui::Id::new("home-backups"))
            .clone()
    })
}
fn read_backups(path: &Path) -> Vec<ldtk_core::BackupInfo> {
    Project::list_backups_at(path).unwrap_or_default()
}
const DELETE_CRASH_BACKUPS: &str = "delete-home-crash-backups";

fn backup_labels(
    ui: &egui::Ui,
    entry: &ldtk_core::BackupInfo,
    age: Option<u64>,
) -> (String, Option<String>) {
    let stamp = &entry.timestamp;
    let date = (|| {
        let month = stamp.get(5..7)?.parse::<usize>().ok()?;
        let month_name = [
            "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
        ]
        .get(month.checked_sub(1)?)?;
        let day = stamp.get(8..10)?.parse::<u8>().ok()?;
        let ordinal = match day {
            1 => "st",
            2 => "nd",
            3 => "rd",
            _ => "th",
        };
        Some(locale::format(
            ui,
            "{month_name} {day}{ordinal} {year} at {hour}:{minute}",
            &[
                ("month_name", month_name),
                ("month", &month.to_string()),
                ("day", &day.to_string()),
                ("ordinal", ordinal),
                ("year", stamp.get(..4)?),
                ("hour", stamp.get(11..13)?),
                ("minute", stamp.get(14..16)?),
            ],
        ))
    })()
    .unwrap_or_else(|| stamp.clone());
    if entry.crash {
        return (locale::tr(ui, "Crash recovery").to_uppercase(), Some(date));
    }
    let (count, unit) = match age {
        Some(s @ 0..=59) => (s, "s"),
        Some(s @ 60..=3599) => (s / 60, "min"),
        Some(s @ 3600..=86399) => (s / 3600, "h"),
        _ => return (date.to_uppercase(), None),
    };
    let title = locale::format(ui, "{age} AGO", &[("age", &format!("{count} {unit}"))]);
    (title, Some(date))
}

fn backup_menu_row(
    ui: &mut egui::Ui,
    width: f32,
    title: &str,
    subtitle: Option<&str>,
    fill: Color32,
) -> bool {
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(width, if subtitle.is_some() { 48. } else { 32. }),
        Sense::click(),
    );
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, title));
    let ink = panels::source_controls::paint_menu_row(ui, &response, fill);
    let name_pos = rect.left_top() + egui::vec2(20., 16.);
    ui.painter().text(
        name_pos,
        Align2::LEFT_CENTER,
        title,
        theme::TextRole::FormValue.font(),
        ink,
    );
    if let Some(subtitle) = subtitle {
        ui.painter().text(
            name_pos + egui::vec2(0., 16.),
            Align2::LEFT_CENTER,
            subtitle,
            FontId::proportional(12.),
            if response.hovered() || response.has_focus() {
                ink
            } else {
                theme::GROUP_BAR
            },
        );
    }
    response.clicked()
}
pub(super) fn prepare(
    ctx: &egui::Context,
    paths: &[PathBuf],
    directories: &[PathBuf],
) -> Arc<HashSet<PathBuf>> {
    let state = index(ctx);
    let frame = ctx.cumulative_frame_nr();
    let focused = ctx.input(|input| input.focused);
    let mut guard = state.lock().unwrap();
    let refresh = guard.paths != paths
        || guard.directories != directories
        || frame > guard.frame + 1
        || (focused && !guard.focused);
    guard.frame = frame;
    guard.focused = focused;
    let missing = guard.missing.clone();
    if !refresh {
        return missing;
    }
    guard.paths = paths.to_vec();
    guard.directories = directories.to_vec();
    guard.generation += 1;
    guard.entries.clear();
    if guard.loading {
        return missing;
    }
    if paths.is_empty() && directories.is_empty() {
        guard.missing = Arc::default();
        return guard.missing.clone();
    }
    guard.loading = true;
    drop(guard);
    let ctx = ctx.clone();
    // One reader coalesces changes, even if a network drive blocks a previous scan.
    // Publish path status before the more expensive backup discovery.
    std::thread::spawn(move || {
        loop {
            let (generation, paths, directories) = {
                let state = state.lock().unwrap();
                (
                    state.generation,
                    state.paths.clone(),
                    state.directories.clone(),
                )
            };
            let missing = paths
                .iter()
                .chain(&directories)
                .filter(|path| matches!(path.try_exists(), Ok(false)))
                .cloned()
                .collect();
            {
                let mut state = state.lock().unwrap();
                if state.generation != generation {
                    continue;
                }
                state.missing = Arc::new(missing);
            }
            ctx.request_repaint();
            let entries = paths
                .into_iter()
                .map(|path| {
                    let backups = read_backups(&path);
                    (path, backups)
                })
                .collect();
            let mut state = state.lock().unwrap();
            if state.generation != generation {
                continue;
            }
            state.entries = entries;
            state.loading = false;
            drop(state);
            ctx.request_repaint();
            break;
        }
    });
    missing
}
pub(super) fn locate(path: &Path, select: bool) -> std::io::Result<()> {
    #[cfg(target_os = "macos")]
    let mut command = std::process::Command::new("open");
    #[cfg(target_os = "macos")]
    if select {
        command.arg("-R");
    }
    #[cfg(target_os = "windows")]
    let mut command = std::process::Command::new("explorer");
    #[cfg(target_os = "windows")]
    if select {
        command.arg("/select,");
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let mut command = std::process::Command::new("xdg-open");
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let path = if select {
        path.parent().unwrap_or(path)
    } else {
        path
    };
    command.arg(path).spawn().map(|_| ())
}
impl EditorApp {
    pub(super) fn home_backups_menu(&mut self, ui: &mut egui::Ui, path: &Path) {
        let state = index(ui.ctx());
        let state = state.lock().unwrap();
        let entries = state.entries.get(path).cloned();
        let loading = state.loading;
        drop(state);
        if let Some(entries) = entries.filter(|e| !e.is_empty()) {
            let button = |ui: &mut egui::Ui| {
                ui.spacing_mut().button_padding = egui::vec2(2., 0.);
                panels::source_controls::colored_button(
                    ui,
                    ui.max_rect().size(),
                    egui::Button::image(
                        egui::Image::new(egui::include_image!("../../assets/icons/history.svg"))
                            .fit_to_exact_size(Vec2::splat(24.)),
                    ),
                    theme::LIGHT,
                )
            };
            let button = button(ui).action_tooltip(locale::tr(ui, "Backups"));
            button.widget_info(|| {
                egui::WidgetInfo::labeled(egui::WidgetType::Button, true, locale::tr(ui, "Backups"))
            });
            egui::Popup::menu(&button)
                .anchor(Rect::from_pos(button.rect.left_top() + egui::vec2(2., 8.)))
                .align(egui::emath::RectAlign::TOP_START)
                .frame(panels::source_controls::context_menu_frame(
                    &ui.ctx().style(),
                ))
                .show(|ui| {
                    ui.spacing_mut().item_spacing.y = 0.;
                    let now = std::time::SystemTime::now();
                    let labels = entries
                        .iter()
                        .map(|entry| backup_labels(ui, entry, entry.age_in_seconds(now)))
                        .collect::<Vec<_>>();
                    let crashes = entries
                        .iter()
                        .filter(|entry| entry.crash)
                        .map(|entry| entry.path.clone())
                        .collect::<Vec<_>>();
                    let delete = locale::tr(ui, "Delete all crash recovery files").to_uppercase();
                    let width = labels
                        .iter()
                        .flat_map(|(title, subtitle)| {
                            std::iter::once(title.as_str()).chain(subtitle.as_deref())
                        })
                        .chain((!crashes.is_empty()).then_some(delete.as_str()))
                        .map(|label| {
                            ui.painter()
                                .layout_no_wrap(
                                    label.to_owned(),
                                    theme::TextRole::FormValue.font(),
                                    Color32::WHITE,
                                )
                                .size()
                                .x
                        })
                        .fold(0., f32::max)
                        + 40.;
                    for (entry, (title, subtitle)) in entries.into_iter().zip(labels) {
                        let fill = if entry.crash {
                            theme::HELP_FILL
                        } else {
                            theme::DARK
                        };
                        if backup_menu_row(ui, width, &title, subtitle.as_deref(), fill) {
                            self.request(
                                ui.ctx(),
                                Action::OpenBackup {
                                    backup: entry.path,
                                    original: path.to_owned(),
                                },
                            );
                            ui.close();
                        }
                    }
                    if !crashes.is_empty()
                        && backup_menu_row(ui, width, &delete, None, theme::button::DANGER)
                    {
                        ui.ctx().data_mut(|data| {
                            data.insert_temp(
                                egui::Id::new(DELETE_CRASH_BACKUPS),
                                (path.to_owned(), crashes),
                            )
                        });
                        ui.close();
                    }
                });
        } else if loading {
            ui.spinner();
        }
    }

    pub(super) fn home_backup_delete_open(ctx: &egui::Context) -> bool {
        ctx.data(|data| {
            data.get_temp::<(PathBuf, Vec<PathBuf>)>(egui::Id::new(DELETE_CRASH_BACKUPS))
                .is_some()
        })
    }

    pub(super) fn home_backup_delete_dialog(&mut self, ctx: &egui::Context) {
        let id = egui::Id::new(DELETE_CRASH_BACKUPS);
        let Some((project, files)) = ctx.data(|data| data.get_temp::<(PathBuf, Vec<PathBuf>)>(id))
        else {
            return;
        };
        let modal = project_dialogs::modal(
            id,
            project_dialogs::dialog_frame(20).fill(theme::button::DANGER),
        )
        .show(ctx, |ui| {
            let name = project.file_stem().unwrap_or_default().to_string_lossy();
            let message = locale::format(
                ui,
                "Delete all crash recovery files project {name}?",
                &[("name", &name)],
            );
            project_dialogs::confirm_cancel_prompt(ui, &message)
        });
        let (confirm, cancel) = modal.inner;
        let cancel = cancel || modal.should_close();
        let confirm = confirm
            || modal.is_top_modal
                && ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, Key::Enter));
        if confirm || cancel {
            ctx.data_mut(|data| data.remove::<(PathBuf, Vec<PathBuf>)>(id));
        }
        if confirm && !cancel {
            let result = Project::list_backups_at(&project)
                .map_err(|error| error.to_string())
                .and_then(|entries| {
                    for entry in entries
                        .into_iter()
                        .filter(|entry| entry.crash && files.contains(&entry.path))
                    {
                        if let Err(error) = std::fs::remove_file(&entry.path)
                            && error.kind() != std::io::ErrorKind::NotFound
                        {
                            return Err(format!("{}: {error}", entry.path.display()));
                        }
                    }
                    Ok(())
                });
            index(ctx).lock().unwrap().paths.clear();
            ctx.request_repaint();
            if let Err(error) = result {
                self.status = error;
                self.status_error = true;
            }
        }
    }
    pub(super) fn recent_path_menu(
        &mut self,
        ui: &mut egui::Ui,
        path: &Path,
        file: bool,
        assigned: bool,
    ) {
        enum RecentAction {
            Open,
            Locate,
            AssignColor,
            ResetColor,
            Remove,
            Clear,
        }
        let (directory, history, open, open_icon, locate_label, clear) = if file {
            (
                path.parent().unwrap_or(Path::new(".")),
                "recentProjects",
                "Load from this folder",
                egui::include_image!("../../assets/icons/open.svg"),
                "Locate file",
                "Clear all history",
            )
        } else {
            (
                path,
                "recentDirs",
                "New project in this folder",
                egui::include_image!("../../assets/icons/new.svg"),
                "Locate folder",
                "Clear all folder history",
            )
        };
        let color = egui::include_image!("../../assets/icons/color.svg");
        let font = theme::TextRole::FormValue.font();
        let rows: Vec<_> = [
            Some((RecentAction::Open, open, Some(open_icon), false)),
            Some((
                RecentAction::Locate,
                locate_label,
                Some(egui::include_image!("../../assets/icons/locate.svg")),
                false,
            )),
            Some((
                RecentAction::AssignColor,
                "Assign custom color",
                Some(color.clone()),
                true,
            )),
            assigned.then_some((
                RecentAction::ResetColor,
                "Reset assigned color",
                Some(color),
                false,
            )),
            Some((RecentAction::Remove, "Remove from history", None, true)),
            Some((RecentAction::Clear, clear, None, false)),
        ]
        .into_iter()
        .flatten()
        .map(|(action, label, icon, gap)| {
            let label = locale::tr(ui, label).to_uppercase();
            let galley = ui
                .painter()
                .layout_no_wrap(label, font.clone(), Color32::PLACEHOLDER);
            let left = if icon.is_some() { 50. } else { 20. };
            (action, galley, icon, gap, left)
        })
        .collect();
        let width = rows
            .iter()
            .map(|(_, text, _, _, left)| text.size().x + left + 20.)
            .fold(0., f32::max);
        ui.spacing_mut().item_spacing.y = 0.;
        for (index, (action, text, icon, gap, left)) in rows.into_iter().enumerate() {
            if gap {
                ui.add_space(8.);
            }
            let border = if index == 0 { 0. } else { 1. };
            let height = if icon.is_some() { 38. } else { 31. };
            let (rect, response) =
                ui.allocate_exact_size(egui::vec2(width, height + border), Sense::click());
            let center = rect.left_center() + egui::vec2(0., border * 0.5);
            let text_color =
                panels::source_controls::paint_menu_row(ui, &response, Color32::TRANSPARENT);
            if border > 0. {
                ui.painter().hline(
                    rect.x_range(),
                    rect.top() + 0.5,
                    Stroke::new(1_f32, theme::MEDIUM),
                );
            }
            if let Some(icon) = icon {
                egui::Image::new(icon)
                    .tint(Color32::from_white_alpha(179))
                    .paint_at(
                        ui,
                        Rect::from_center_size(center + egui::vec2(31., 0.), Vec2::splat(22.)),
                    );
            }
            response.widget_info(|| {
                egui::WidgetInfo::labeled(egui::WidgetType::Button, true, text.text())
            });
            ui.painter().galley(
                center + egui::vec2(left, -text.size().y * 0.5),
                text,
                text_color,
            );
            if !response.clicked() {
                continue;
            }
            ui.close();
            match action {
                RecentAction::Open => self.request(
                    ui.ctx(),
                    if file {
                        Action::BrowseInDir(directory.to_owned())
                    } else {
                        Action::NewInDir(directory.to_owned())
                    },
                ),
                RecentAction::Locate => {
                    if let Err(error) = locate(path, file) {
                        self.status = error.to_string();
                        self.status_error = true;
                    }
                }
                RecentAction::AssignColor => self.edit_recent_directory_color(ui.ctx(), directory),
                RecentAction::ResetColor => self.settings.force_dir_color(directory, None),
                RecentAction::Remove => self.settings.remove_recent(history, path),
                RecentAction::Clear => self.settings.clear_recent(history),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recent_paths_refresh_on_focus_and_history_changes_only() {
        let ctx = egui::Context::default();
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("demo.ldtk");
        let folder = dir.path().join("folder");
        let state = index(&ctx);
        let frame = |focused: bool, dirs: &[PathBuf]| {
            let _ = ctx.run(
                egui::RawInput {
                    focused,
                    ..Default::default()
                },
                |ctx| {
                    prepare(ctx, std::slice::from_ref(&project), dirs);
                },
            );
        };
        let wait = || {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            loop {
                let guard = state.lock().unwrap();
                if !guard.loading {
                    return guard.missing.clone();
                }
                drop(guard);
                assert!(std::time::Instant::now() < deadline);
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        };
        let dirs = std::slice::from_ref(&folder);
        frame(true, dirs);
        let first = wait();
        assert!(first.contains(&project) && first.contains(&folder));
        std::fs::create_dir(&folder).unwrap();
        frame(true, dirs);
        assert!(Arc::ptr_eq(&first, &wait()));
        frame(false, dirs);
        frame(true, dirs);
        assert!(!wait().contains(&folder));
        frame(true, &[dir.path().join("other")]);
        frame(true, &[]);
        assert_eq!(*wait(), HashSet::from([project.clone()]));
        Project::new().save(&project).unwrap();
        let _ = ctx.run(Default::default(), |_| {});
        frame(true, &[]);
        assert!(wait().is_empty());
    }

    #[test]
    fn backup_menu_highlights_the_whole_row_and_keeps_delete_distinct() {
        for (fill, hover) in [
            (theme::DARK, theme::ACCENT),
            (theme::HELP_FILL, theme::ACCENT),
            (
                theme::button::DANGER,
                theme::button::hover(theme::button::DANGER),
            ),
        ] {
            let ctx = egui::Context::default();
            theme::configure(&ctx);
            let draw = |events| {
                ctx.run(
                    egui::RawInput {
                        events,
                        ..Default::default()
                    },
                    |ctx| {
                        egui::CentralPanel::default().show(ctx, |ui| {
                            let subtitle = (fill != theme::button::DANGER).then_some("timestamp");
                            backup_menu_row(ui, 200., "action", subtitle, fill);
                        });
                    },
                )
            };
            let out = draw(vec![egui::Event::PointerGone]);
            let row = out
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Rect(r) if r.rect.width() == 200. && r.fill == fill => {
                        Some(r.rect)
                    }
                    _ => None,
                })
                .unwrap();
            let out = draw(vec![egui::Event::PointerMoved(
                row.right_bottom() - Vec2::splat(4.),
            )]);
            assert!(out.shapes.iter().any(|s| matches!(&s.shape,
                egui::Shape::Rect(r) if r.rect == row && r.fill == hover
            )));
            assert_eq!(
                out.platform_output.cursor_icon,
                egui::CursorIcon::PointingHand
            );
        }
    }

    #[test]
    fn backup_menu_labels_distinguish_recent_old_and_crash_backups_in_both_languages() {
        let ctx = egui::Context::default();
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let mut entry = ldtk_core::BackupInfo {
                    path: "World.ldtk".into(),
                    timestamp: "2024-01-06_13-15-00".into(),
                    crash: false,
                };
                let date = "Jan 6th 2024 at 13:15";
                assert_eq!(backup_labels(ui, &entry, None), (date.to_uppercase(), None));
                assert_eq!(
                    backup_labels(ui, &entry, Some(120)),
                    ("2 min AGO".into(), Some(date.into()))
                );
                entry.crash = true;
                assert_eq!(
                    backup_labels(ui, &entry, Some(120)),
                    ("CRASH RECOVERY".into(), Some(date.into()))
                );
                locale::set(ctx, locale::Language::SimplifiedChinese);
                assert_eq!(
                    backup_labels(ui, &entry, None),
                    ("崩溃恢复".into(), Some("2024年1月6日 13:15".into()))
                );
                entry.crash = false;
                for (age, title) in [(3, "3 s 前"), (60, "1 min 前"), (7200, "2 h 前")] {
                    assert_eq!(backup_labels(ui, &entry, Some(age)).0, title);
                }
                locale::set(ctx, locale::Language::English);
            });
        });
    }

    #[test]
    fn home_backup_index_reads_metadata_without_building_a_project_or_its_large_ignored_data() {
        use std::io::Write;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("World.ldtk");
        let folder = dir.path().join("saved/home-id_2026-11-17_01-02-03_crash");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("World.ldtk"), r#"{"iid":"home-id"}"#).unwrap();
        let mut file = std::fs::File::create(&path).unwrap();
        file.write_all(b"{\"iid\":\"home-id\",\"backupRelPath\":\"saved\",\"future\":\"")
            .unwrap();
        let chunk = [b'x'; 8192];
        for _ in 0..1024 {
            file.write_all(&chunk).unwrap();
        }
        file.write_all(b"\",\"levels\":[{\"externalRelPath\":\"missing.ldtkl\"}]}")
            .unwrap();
        drop(file);
        let entries = read_backups(&path);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].path, folder.join("World.ldtk"));
        assert!(entries[0].crash);
        assert_eq!(entries[0].timestamp, "2026-11-17_01-02-03");
    }
    #[test]
    fn home_backup_discovery_does_not_require_external_levels_to_be_loadable() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("World.ldtk");
        let mut project = Project::new();
        project.set_external_levels(true).unwrap();
        project.save(&path).unwrap();
        let backup = project.backup().unwrap().unwrap();
        let external = project.json["levels"][0]["externalRelPath"]
            .as_str()
            .unwrap();
        std::fs::remove_file(dir.path().join(external)).unwrap();
        assert!(Project::load(&path).is_err());
        assert!(
            read_backups(&path)
                .iter()
                .any(|entry| entry.path == backup.join("World.ldtk"))
        );
    }
}
