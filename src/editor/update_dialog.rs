use super::chrome::ActionTooltip as _;
use super::panels::source_controls;
use super::*;
use crate::updater::{self, State, Updater};
use app_log::Level;
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Default)]
struct Dialog {
    updater: Updater,
    settings: Option<PathBuf>,
    open: bool,
}

impl Dialog {
    fn log(&self, level: Level, message: &str) {
        app_log::event(self.settings.as_deref(), level, message);
    }

    fn poll(&mut self) {
        let phase = match self.updater.state {
            State::Checking => "check",
            State::Downloading { .. } => "download",
            State::Installing => "installation",
            _ => return self.updater.poll(),
        };
        self.updater.poll();
        match &self.updater.state {
            State::Current(version) => {
                self.log(Level::Info, &format!("Update check: v{version} is current"))
            }
            State::Available(release) => self.log(
                Level::Info,
                &format!("Update available: v{}", release.version),
            ),
            State::Ready(version) => self.log(
                Level::Info,
                &format!("Update v{version} downloaded and verified"),
            ),
            State::Restarting => self.log(Level::Info, "Update installer ready, restarting editor"),
            State::Cancelled => self.log(Level::Warning, &format!("Update {phase} cancelled")),
            State::Failed(error) => {
                self.log(Level::Error, &format!("Update {phase} failed: {error}"))
            }
            _ => {}
        }
    }
}

fn id() -> egui::Id {
    egui::Id::new("native-rust-updater")
}
pub(super) fn banner_rect(ctx: &egui::Context) -> Option<Rect> {
    let layer = egui::LayerId::new(egui::Order::Foreground, id().with("banner"));
    ctx.memory(|m| {
        m.area_rect(layer.id)
            .filter(|_| m.areas().is_visible(&layer))
    })
}
fn state(ctx: &egui::Context) -> Arc<Mutex<Dialog>> {
    ctx.data_mut(|data| {
        if let Some(state) = data.get_temp::<Arc<Mutex<Dialog>>>(id()) {
            state
        } else {
            let state = Arc::new(Mutex::new(Dialog::default()));
            data.insert_temp(id(), state.clone());
            state
        }
    })
}
pub(super) fn settings_update_version(ctx: &egui::Context) -> Option<String> {
    if MAC_APP_STORE {
        return None;
    }
    let shared = state(ctx);
    let dialog = shared.lock().unwrap_or_else(|error| error.into_inner());
    match &dialog.updater.state {
        State::Available(release) => Some(release.version.clone()),
        State::Ready(version) => Some(version.clone()),
        _ => None,
    }
}
pub(super) fn is_open(ctx: &egui::Context) -> bool {
    state(ctx)
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .open
}
fn check(dialog: &mut Dialog, ctx: &egui::Context) {
    let ctx = ctx.clone();
    dialog.updater.check(move || ctx.request_repaint());
    dialog.log(Level::Info, "Checking for updates");
}
fn download(dialog: &mut Dialog, ctx: &egui::Context) {
    let ctx = ctx.clone();
    dialog.updater.download(move || ctx.request_repaint());
    if let State::Downloading { version, .. } = &dialog.updater.state {
        dialog.log(Level::Info, &format!("Downloading update v{version}"));
    }
}

impl EditorApp {
    pub(super) fn shutdown_updater(&self, ctx: &egui::Context) {
        if MAC_APP_STORE {
            return;
        }
        state(ctx)
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .updater
            .shutdown();
    }
    pub(super) fn initialize_updater(&mut self, ctx: &egui::Context) {
        if MAC_APP_STORE {
            return;
        }
        let state = state(ctx);
        let mut dialog = state.lock().unwrap_or_else(|e| e.into_inner());
        dialog.settings = self.settings.path.clone();
        if let Some(error) = updater::prior_install_failure() {
            dialog.log(
                Level::Error,
                &format!("Previous update installation failed: {error}"),
            );
            dialog.updater.state = State::Failed(error);
            dialog.open = true;
        } else {
            check(&mut dialog, ctx);
        }
    }
    pub(super) fn open_updater(&mut self, ctx: &egui::Context) {
        if MAC_APP_STORE {
            return;
        }
        let state = state(ctx);
        let mut dialog = state.lock().unwrap_or_else(|e| e.into_inner());
        dialog.open = true;
        if !dialog.updater.has_prepared_update()
            && matches!(
                dialog.updater.state,
                State::Idle | State::Current(_) | State::Cancelled | State::Failed(_)
            )
        {
            check(&mut dialog, ctx);
        }
    }
    pub(super) fn update_installing(&self, ctx: &egui::Context) -> bool {
        let state = state(ctx);
        let dialog = state.lock().unwrap_or_else(|e| e.into_inner());
        matches!(dialog.updater.state, State::Installing | State::Restarting)
    }
    pub(super) fn install_pending_update(&mut self, ctx: &egui::Context) {
        if MAC_APP_STORE {
            return;
        }
        let state = state(ctx);
        let mut dialog = state.lock().unwrap_or_else(|e| e.into_inner());
        let reopen = self.project.as_ref().and_then(|p| p.path.clone());
        let wake = ctx.clone();
        dialog
            .updater
            .install(reopen, move || wake.request_repaint());
        if matches!(dialog.updater.state, State::Installing) {
            dialog.log(Level::Info, "Starting update installation");
        }
    }
    pub(super) fn update_dialog(&mut self, ctx: &egui::Context) {
        if MAC_APP_STORE {
            return;
        }
        let state = state(ctx);
        let mut dialog = state.lock().unwrap_or_else(|e| e.into_inner());
        dialog.poll();
        if self.settings.bool("autoInstallUpdates")
            && matches!(dialog.updater.state, State::Available(_))
        {
            download(&mut dialog, ctx);
        }
        let snapshot = dialog.updater.state.clone();
        if matches!(snapshot, State::Installing | State::Restarting) {
            egui::CentralPanel::default()
                .frame(egui::Frame::new().fill(theme::DARK))
                .show(ctx, |ui| {
                    ui.vertical_centered(|ui| {
                        ui.add_space((ui.available_height() * 0.4).max(20.));
                        ui.spinner();
                        ui.heading(locale::tr(ui, "Installing update…"));
                        ui.label(locale::tr(
                            ui,
                            "Level Creator will restart when installation is ready.",
                        ));
                    });
                });
            if matches!(snapshot, State::Restarting) {
                self.allow_close = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            return;
        }
        let mut install = false;
        if self.update_banner(ctx, &snapshot) {
            match snapshot {
                State::Available(_) => {
                    download(&mut dialog, ctx);
                    dialog.open = true;
                }
                State::Ready(_) => install = true,
                _ => dialog.open = true,
            }
        }
        if dialog.open {
            let modal = project_dialogs::show_dialog(
                ctx,
                id().with("dialog"),
                "Level Creator updates",
                520.,
                |ui| self.update_dialog_body(ui, &mut dialog, &snapshot, &mut install),
            );
            if modal.inner || modal.should_close() {
                dialog.open = false;
            }
        }
        if dialog.updater.busy() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        if install {
            dialog.open = false;
        }
        drop(dialog);
        if install {
            self.request(ctx, Action::InstallUpdate);
        }
    }

    fn update_banner(&self, ctx: &egui::Context, snapshot: &State) -> bool {
        let (label, version) = match snapshot {
            State::Checking => ("Checking for update…", None),
            State::Available(release) => ("Download update", Some(&release.version)),
            State::Downloading { version, .. } => ("Downloading", Some(version)),
            State::Ready(version) => ("Install update", Some(version)),
            State::Failed(_) => ("Could not update · Details", None),
            _ => return false,
        };
        let label = locale::tr_ctx(ctx, label);
        let title = match version {
            Some(version) => format!("v{version} {label}"),
            None => label.to_owned(),
        };
        let font = theme::TextRole::OptionTitle.font();
        let text = ctx
            .fonts_mut(|fonts| fonts.layout_no_wrap(title.clone(), font.clone(), Color32::WHITE));
        let spacing = &ctx.style().spacing;
        let preferred = text.size().x.ceil()
            + chrome::TOOLBAR_ICON_SIZE
            + spacing.icon_spacing
            + 2. * spacing.button_padding.x;
        let frame = chrome::toolbar_frame();
        let margin = frame.total_margin().sum().x;
        let mut offset = egui::vec2(-10., chrome::TOOLBAR_TOP);
        let mut width = preferred;
        let play = self.playtest_toolbar_width();
        if play > 0. {
            let screen = ctx.content_rect();
            let tabs = ctx.memory(|m| {
                let layer = egui::LayerId::new(
                    egui::Order::Foreground,
                    egui::Id::new(chrome::WORLD_SWITCHER),
                );
                m.area_rect(layer.id)
                    .filter(|_| m.areas().is_visible(&layer))
            });
            let sidebar = screen.left() + chrome::SIDEBAR_WIDTH;
            let start = tabs.map_or(sidebar, |rect| rect.right());
            let right = screen.right() + offset.x - margin - chrome::TOOLBAR_GAP;
            if right - start >= play + preferred {
                offset.x -= play;
            } else {
                // Keep a single line below the toolbars when the world tabs need the row.
                offset.y = tabs.map_or(40., |r| (r.bottom() - screen.top() + 6.).max(40.));
                width = preferred.min((right - sidebar).max(40.));
            }
        }
        egui::Area::new(id().with("banner"))
            .anchor(Align2::RIGHT_TOP, offset)
            .order(egui::Order::Foreground)
            .fade_in(false)
            .show(ctx, |ui| {
                frame
                    .show(ui, |ui| {
                        let (icon, color) = if matches!(snapshot, State::Failed(_)) {
                            (
                                egui::include_image!("../../assets/icons/warn.svg"),
                                theme::ACCENT,
                            )
                        } else {
                            (
                                egui::include_image!("../../assets/icons/appUpdate.svg"),
                                Color32::WHITE,
                            )
                        };
                        let icon = egui::Image::new(icon)
                            .fit_to_exact_size(Vec2::splat(chrome::TOOLBAR_ICON_SIZE))
                            .tint(color);
                        let caption = RichText::new(&title).font(font).color(color);
                        let response = source_controls::colored_button(
                            ui,
                            [width, chrome::TOOLBAR_HEIGHT],
                            egui::Button::image_and_text(icon, caption).truncate(),
                            theme::LIGHT,
                        );
                        let clicked = response.clicked();
                        if matches!(snapshot, State::Ready(_)) {
                            response.action_tooltip(locale::tr(ui, "Install update and restart"));
                        } else if width < preferred {
                            response.action_tooltip(&title);
                        }
                        clicked
                    })
                    .inner
            })
            .inner
    }

    fn update_dialog_body(
        &mut self,
        ui: &mut egui::Ui,
        dialog: &mut Dialog,
        snapshot: &State,
        install: &mut bool,
    ) -> bool {
        let ctx = ui.ctx().clone();
        let version = locale::format(
            ui,
            "Installed version {version}",
            &[("version", env!("CARGO_PKG_VERSION"))],
        );
        ui.label(RichText::new(version).small());
        ui.add_space(4.);
        egui::Frame::new()
            .fill(theme::DARK)
            .stroke(Stroke::new(1_f32, theme::LIGHT))
            .inner_margin(10)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                match snapshot {
                    State::Idle => {
                        ui.label(locale::tr(
                            ui,
                            "Check for a published Level Creator release.",
                        ));
                    }
                    State::Checking => {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(locale::tr(ui, "Looking for update…"));
                        });
                    }
                    State::Current(version) => {
                        ui.label(locale::format(
                            ui,
                            "App is up-to-date ({version}).",
                            &[("version", version)],
                        ));
                    }
                    State::Available(release) => {
                        ui.label(locale::format(
                            ui,
                            "Update {version} is available.",
                            &[("version", &release.version)],
                        ));
                        if !release.notes.is_empty() {
                            egui::ScrollArea::vertical()
                                .max_height(120.)
                                .show(ui, |ui| {
                                    ui.label(&release.notes);
                                });
                        }
                        source_controls::hyperlink(ui, "Release notes", &release.page);
                    }
                    State::Downloading {
                        version,
                        done,
                        total,
                    } => {
                        ui.label(locale::format(
                            ui,
                            "Downloading update {version}…",
                            &[("version", version)],
                        ));
                        let progress = if *total == 0 {
                            0.
                        } else {
                            *done as f32 / *total as f32
                        };
                        ui.add(
                            egui::ProgressBar::new(progress)
                                .fill(theme::ACCENT)
                                .show_percentage(),
                        );
                        ui.label(format!(
                            "{:.1} / {:.1} MiB",
                            *done as f64 / 1_048_576.,
                            *total as f64 / 1_048_576.
                        ));
                    }
                    State::Ready(version) => {
                        ui.label(locale::format(
                            ui,
                            "Update {version} downloaded and SHA-256 verified.",
                            &[("version", version)],
                        ));
                    }
                    State::Cancelled => {
                        ui.label(locale::tr(ui, "Update cancelled. Nothing was installed."));
                    }
                    State::Failed(error) => {
                        ui.horizontal_top(|ui| {
                            ui.add(
                                egui::Image::new(egui::include_image!(
                                    "../../assets/icons/warn.svg"
                                ))
                                .fit_to_exact_size(Vec2::splat(18.))
                                .tint(theme::ACCENT),
                            );
                            ui.vertical(|ui| {
                                ui.label(
                                    RichText::new(locale::tr(ui, "Update failed"))
                                        .font(theme::TextRole::NoticeTitle.font())
                                        .color(theme::ACCENT),
                                );
                                ui.add(
                                    egui::Label::new(
                                        locale::language(ui.ctx()).update_error(error),
                                    )
                                    .wrap()
                                    .selectable(true),
                                );
                            });
                        });
                    }
                    State::Installing | State::Restarting => {}
                }
            });

        ui.add_space(6.);
        let mut automatic = self.settings.bool("autoInstallUpdates");
        if source_controls::checkbox(ui, &mut automatic, "Automatically download updates").changed()
        {
            self.settings.value["autoInstallUpdates"] = serde_json::json!(automatic);
            let _ = self.settings.save();
        }
        source_controls::hyperlink(ui, "Open Releases", updater::RELEASES_URL);
        ui.add_space(6.);
        ui.horizontal_wrapped(|ui| {
            let retry_install =
                matches!(snapshot, State::Failed(_)) && dialog.updater.has_prepared_update();
            match snapshot {
                State::Available(_)
                    if project_dialogs::action(ui, "Download update", true).clicked() =>
                {
                    download(dialog, &ctx);
                }
                State::Ready(_)
                    if project_dialogs::action(ui, "Install update and restart", true)
                        .clicked() =>
                {
                    *install = true;
                }
                State::Failed(_)
                    if retry_install
                        && project_dialogs::action(ui, "Retry installation", true).clicked() =>
                {
                    *install = true;
                }
                State::Checking if project_dialogs::action(ui, "Cancel check", false).clicked() => {
                    dialog.updater.cancel();
                }
                State::Downloading { .. }
                    if project_dialogs::action(ui, "Cancel download", false).clicked() =>
                {
                    dialog.updater.cancel();
                }
                _ => {}
            }
            ui.add_enabled_ui(!dialog.updater.busy(), |ui| {
                let label = if matches!(snapshot, State::Failed(_)) && !retry_install {
                    "Retry"
                } else {
                    "Check for updates"
                };
                let primary =
                    !matches!(snapshot, State::Available(_) | State::Ready(_)) && !retry_install;
                if project_dialogs::action(ui, label, primary).clicked() {
                    check(dialog, &ctx);
                }
            });
            project_dialogs::action(ui, "Close", false).clicked()
        })
        .inner
    }
}

#[cfg(all(test, not(all(target_os = "macos", feature = "mac-app-store"))))]
mod tests {
    use super::*;
    #[test]
    fn escape_closes_updater_without_closing_parent_settings() {
        let ctx = egui::Context::default();
        theme::configure(&ctx);
        let mut app = EditorApp::empty();
        app.repaint = Some(ctx.clone());
        app.show_panel(Some(Panel::Settings));
        let shared = state(&ctx);
        {
            let mut dialog = shared.lock().unwrap();
            dialog.open = true;
            dialog.updater.state = State::Current("0.1.1".into());
        }
        for escape in [false, false, false, true] {
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1440., 900.),
                    )),
                    focused: true,
                    events: if escape {
                        vec![egui::Event::Key {
                            key: Key::Escape,
                            physical_key: None,
                            pressed: true,
                            repeat: false,
                            modifiers: Default::default(),
                        }]
                    } else {
                        vec![]
                    },
                    ..Default::default()
                },
                |ctx| {
                    app.shortcuts(ctx);
                    app.dialogs(ctx, false);
                    app.update_dialog(ctx);
                },
            );
        }
        assert!(!shared.lock().unwrap().open);
        assert_eq!(app.panel, Some(Panel::Settings));
    }
    fn frame(
        app: &mut EditorApp,
        ctx: &egui::Context,
        events: Vec<egui::Event>,
    ) -> egui::FullOutput {
        let mut input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1200., 800.),
            )),
            events,
            ..Default::default()
        };
        app.ui_commit_raw_input(ctx, &mut input);
        ctx.run(input, |ctx| {
            app.playtest_toolbar(ctx);
            app.dialogs(ctx, false);
            app.update_dialog(ctx);
            app.flush_ui_action(ctx);
        })
    }
    fn center(output: &egui::FullOutput, label: &str) -> egui::Pos2 {
        output
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == label => {
                    Some(t.pos + t.galley.size() * 0.5)
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("missing {label}"))
    }
    fn click(app: &mut EditorApp, ctx: &egui::Context, position: egui::Pos2) -> egui::FullOutput {
        frame(
            app,
            ctx,
            vec![
                egui::Event::PointerMoved(position),
                egui::Event::PointerButton {
                    pos: position,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: Default::default(),
                },
            ],
        );
        frame(
            app,
            ctx,
            vec![egui::Event::PointerButton {
                pos: position,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: Default::default(),
            }],
        )
    }
    #[test]
    fn localized_update_actions_use_the_common_dialog_button_size() {
        let ctx = egui::Context::default();
        theme::configure(&ctx);
        ctx.style_mut(|style| style.animation_time = 0.);
        locale::set(&ctx, locale::Language::SimplifiedChinese);
        let mut app = EditorApp::empty();
        {
            let shared = state(&ctx);
            let mut dialog = shared.lock().unwrap();
            dialog.open = true;
            dialog.updater.state = State::Current("0.1.1".into());
        }
        frame(&mut app, &ctx, vec![]);
        let output = frame(&mut app, &ctx, vec![]);
        for (label, fill) in [("检查更新", theme::button::PRIMARY), ("关闭", theme::LIGHT)] {
            let at = center(&output, label);
            assert!(
                output.shapes.iter().any(|s| matches!(&s.shape,
                    egui::Shape::Rect(r) if r.fill == fill && r.rect.contains(at)
                        && r.rect.size() == egui::vec2(112., 34.)
                )),
                "wrong button size for {label}"
            );
        }
    }

    #[test]
    fn releases_link_uses_a_shared_underline_and_opens_the_release_page() {
        let ctx = egui::Context::default();
        theme::configure(&ctx);
        ctx.style_mut(|style| style.animation_time = 0.);
        let mut app = EditorApp::empty();
        {
            let shared = state(&ctx);
            let mut dialog = shared.lock().unwrap();
            dialog.open = true;
            dialog.updater.state = State::Current("0.1.1".into());
        }
        let _ = frame(&mut app, &ctx, vec![]);
        let output = frame(&mut app, &ctx, vec![]);
        let link = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == "Open Releases" => Some(text),
                _ => None,
            })
            .expect("release link");
        assert_eq!(link.underline, Stroke::new(1_f32, theme::ACCENT));
        let clicked = click(&mut app, &ctx, link.pos + link.galley.size() * 0.5);
        assert!(clicked.platform_output.commands.iter().any(|command| {
            matches!(command, egui::OutputCommand::OpenUrl(url) if url.url == updater::RELEASES_URL)
        }));
    }

    #[test]
    fn editor_wait_and_handshake_errors_keep_distinct_diagnostics() {
        let zh = locale::Language::SimplifiedChinese;
        let timeout = "Timed out waiting for the editor to exit. Update not installed.";
        assert_eq!(zh.update_error(timeout), "等待编辑器退出超时，未安装更新。");
        for (source, translated) in [
            ("Editor update handshake failed", "编辑器更新连接失败"),
            (
                "Cannot open the editor process for updating",
                "无法获取编辑器进程句柄",
            ),
            (
                "Cannot wait for the editor process to exit",
                "等待编辑器进程退出失败",
            ),
        ] {
            let error = format!("{source}: access denied (os error 5)");
            assert_eq!(
                zh.update_error(&error),
                format!("{translated}：access denied (os error 5)")
            );
            assert_eq!(locale::Language::English.update_error(&error), error);
        }
    }

    #[test]
    fn helper_exit_details_follow_dialog_language_and_keep_the_os_status() {
        let ctx = egui::Context::default();
        locale::configure(&ctx, locale::Language::SimplifiedChinese);
        let mut app = EditorApp::empty();
        let shared = state(&ctx);
        let error = "Update helper exited before the restart handshake (signal: 9 (SIGKILL))";
        {
            let mut dialog = shared.lock().unwrap();
            dialog.updater = Updater::ready_fixture();
            dialog.updater.state = State::Failed(error.into());
        }
        app.open_updater(&ctx);
        frame(&mut app, &ctx, vec![]);
        let output = frame(&mut app, &ctx, vec![]);
        center(&output, "更新助手在确认重启前退出（signal: 9 (SIGKILL)）");
        locale::set(&ctx, locale::Language::English);
        let output = frame(&mut app, &ctx, vec![]);
        center(&output, error);
        click(&mut app, &ctx, center(&output, "Retry installation"));
        assert_eq!(shared.lock().unwrap().updater.test_install_requests, 1);
    }

    #[test]
    fn reopening_a_failed_install_shows_its_error_and_retries_installation() {
        let ctx = egui::Context::default();
        locale::configure(&ctx, locale::Language::SimplifiedChinese);
        let mut app = EditorApp::empty();
        let shared = state(&ctx);
        let error = "Install a Level Creator release package before using automatic updates. Download it from the Releases page.";
        {
            let mut dialog = shared.lock().unwrap();
            dialog.updater = Updater::ready_fixture();
            dialog.updater.state = State::Failed(error.into());
        }
        app.open_updater(&ctx);
        frame(&mut app, &ctx, vec![]);
        let output = frame(&mut app, &ctx, vec![]);
        center(
            &output,
            "请先从发行页面下载并安装 Level Creator 正式版，再使用自动更新。",
        );
        click(&mut app, &ctx, center(&output, "关闭"));
        app.open_updater(&ctx);
        frame(&mut app, &ctx, vec![]);
        let output = frame(&mut app, &ctx, vec![]);
        click(&mut app, &ctx, center(&output, "重试安装"));
        assert_eq!(shared.lock().unwrap().updater.test_install_requests, 1);
    }

    #[test]
    fn compact_home_version_clears_the_update_banner() {
        let ctx = egui::Context::default();
        theme::configure(&ctx);
        let mut app = EditorApp::empty();
        let screen = Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800., 600.));
        for status in [
            State::Failed("offline".into()),
            State::Ready("2.0.0".into()),
        ] {
            state(&ctx).lock().unwrap().updater.state = status;
            let mut draw = || {
                ctx.run(
                    egui::RawInput {
                        screen_rect: Some(screen),
                        ..Default::default()
                    },
                    |ctx| {
                        egui::CentralPanel::default()
                            .show(ctx, |ui| app.library_home(ctx, ui, screen));
                        app.update_dialog(ctx);
                    },
                )
            };
            draw();
            let output = draw();
            let version = env!("CARGO_PKG_VERSION");
            let version_rect = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(t) if t.galley.text() == version => {
                        Some(t.galley.rect.translate(t.pos.to_vec2()))
                    }
                    _ => None,
                })
                .unwrap();
            let banner = ctx.memory(|m| m.area_rect(id().with("banner"))).unwrap();
            assert!(
                !banner.intersects(version_rect),
                "{banner:?} overlaps {version_rect:?}"
            );
        }
    }

    #[test]
    fn update_actions_share_the_playtest_row_and_show_one_versioned_label() {
        let ctx = egui::Context::default();
        locale::configure(&ctx, locale::Language::SimplifiedChinese);
        ctx.style_mut(|style| style.animation_time = 0.);
        let mut app = EditorApp::empty();
        app.set_project(Project::new());
        for (status, label) in [
            (
                State::Downloading {
                    version: "0.2.2".into(),
                    done: 100,
                    total: 100,
                },
                "v0.2.2 正在下载",
            ),
            (State::Ready("0.2.2".into()), "v0.2.2 安装更新"),
        ] {
            state(&ctx).lock().unwrap().updater.state = status;
            frame(&mut app, &ctx, vec![]);
            let output = frame(&mut app, &ctx, vec![]);
            let button = |caption, fill| {
                let at = center(&output, caption);
                output
                    .shapes
                    .iter()
                    .find_map(|s| match &s.shape {
                        egui::Shape::Rect(r) if r.fill == fill && r.rect.contains(at) => {
                            Some(r.rect)
                        }
                        _ => None,
                    })
                    .unwrap()
            };
            let play = button("试玩", theme::button::GUIDE);
            let update = button(label, theme::LIGHT);
            let gear = output
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Rect(r)
                        if r.fill == theme::LIGHT && r.rect.left() > play.right() =>
                    {
                        Some(r.rect)
                    }
                    _ => None,
                })
                .expect("settings button to the right of Playtest");
            assert_eq!(update.y_range(), play.y_range());
            assert_eq!(gear.y_range(), play.y_range());
            assert!(update.right() < play.left());
            assert!(output.shapes.iter().any(|s| matches!(&s.shape,
                egui::Shape::Text(t) if t.galley.text() == label
                    && t.galley.rows.len() == 1 && !t.galley.elided
            )));
            assert!(!output.shapes.iter().any(|s| matches!(&s.shape,
                egui::Shape::Text(t) if t.galley.text() == "×"
            )));
        }
    }

    #[test]
    fn download_banner_opens_progress_and_cancel_controls() {
        let ctx = egui::Context::default();
        theme::configure(&ctx);
        let mut app = EditorApp::empty();
        app.set_project(Project::new());
        state(&ctx).lock().unwrap().updater.state = State::Downloading {
            version: "1.2.3".into(),
            done: 1_048_576,
            total: 2_097_152,
        };
        frame(&mut app, &ctx, vec![]);
        let output = frame(&mut app, &ctx, vec![]);
        click(&mut app, &ctx, center(&output, "v1.2.3 Downloading"));
        let output = frame(&mut app, &ctx, vec![]);
        center(&output, "1.0 / 2.0 MiB");
        center(&output, "Cancel download");
    }

    #[test]
    fn project_banner_clears_world_tabs_sidebar_and_playtest_in_narrow_windows() {
        let ctx = egui::Context::default();
        theme::configure(&ctx);
        let mut app = EditorApp::empty();
        let mut project = Project::new();
        for n in 1..=4 {
            project.add_world(&format!("Map_{n}")).unwrap();
        }
        app.set_project(project);
        for (width, status) in [
            (560., State::Failed("offline".into())),
            (560., State::Ready("2.0.0".into())),
            (1000., State::Failed("offline".into())),
        ] {
            state(&ctx).lock().unwrap().updater.state = status;
            let screen = Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 480.));
            for _ in 0..3 {
                let _ = ctx.run(
                    egui::RawInput {
                        screen_rect: Some(screen),
                        ..Default::default()
                    },
                    |ctx| {
                        app.world_switcher(ctx);
                        app.playtest_toolbar(ctx);
                        app.update_dialog(ctx);
                    },
                );
            }
            let area = |name| ctx.memory(|m| m.area_rect(egui::Id::new(name))).unwrap();
            let tabs = area(chrome::WORLD_SWITCHER);
            let play = area("playtest-toolbar");
            let banner = banner_rect(&ctx).unwrap();
            assert!(banner.left() >= chrome::SIDEBAR_WIDTH, "{banner:?}");
            assert!(!tabs.intersects(play), "{tabs:?} overlaps {play:?}");
            assert!(!banner.intersects(tabs), "{banner:?} overlaps {tabs:?}");
            assert!(!banner.intersects(play), "{banner:?} overlaps {play:?}");
        }
    }

    #[test]
    fn failed_banner_opens_error_details_and_can_retry_or_close() {
        let ctx = egui::Context::default();
        theme::configure(&ctx);
        let mut app = EditorApp::empty();
        let shared = state(&ctx);
        let error = "Fixture: release lookup failed";
        shared.lock().unwrap().updater = Updater::failed_fixture(error);

        frame(&mut app, &ctx, vec![]);
        let output = frame(&mut app, &ctx, vec![]);
        let banner = center(&output, "Could not update · Details");
        let hovered = frame(&mut app, &ctx, vec![egui::Event::PointerMoved(banner)]);
        assert_eq!(
            hovered.platform_output.cursor_icon,
            egui::CursorIcon::PointingHand
        );
        click(&mut app, &ctx, banner);
        frame(&mut app, &ctx, vec![]);
        let output = frame(&mut app, &ctx, vec![]);
        assert!(is_open(&ctx));
        center(&output, error);
        click(&mut app, &ctx, center(&output, "Close"));
        assert!(!is_open(&ctx));

        frame(&mut app, &ctx, vec![]);
        click(&mut app, &ctx, banner);
        frame(&mut app, &ctx, vec![]);
        let output = frame(&mut app, &ctx, vec![]);
        click(&mut app, &ctx, center(&output, "Retry"));
        let output = frame(&mut app, &ctx, vec![]);
        center(
            &output,
            &format!("App is up-to-date ({}).", env!("CARGO_PKG_VERSION")),
        );
        click(&mut app, &ctx, center(&output, "Close"));
        assert!(!is_open(&ctx));
    }
    #[test]
    fn install_closes_its_dialog_before_showing_clickable_unsaved_cancel_and_discard() {
        for choice in ["CANCEL", "NO", "YES"] {
            let ctx = egui::Context::default();
            theme::configure(&ctx);
            let mut app = EditorApp::empty();
            let dir = tempfile::tempdir().unwrap();
            let mut project = Project::new();
            project.save(dir.path().join("project.ldtk")).unwrap();
            app.repaint = Some(ctx.clone());
            app.set_project(project);
            app.dirty = true;
            let shared = state(&ctx);
            {
                let mut d = shared.lock().unwrap();
                d.open = true;
                d.updater = Updater::ready_fixture();
            }
            frame(&mut app, &ctx, vec![]);
            let output = frame(&mut app, &ctx, vec![]);
            click(
                &mut app,
                &ctx,
                center(&output, "Install update and restart"),
            );
            assert!(matches!(app.pending, Some(Action::InstallUpdate)));
            assert!(
                !shared.lock().unwrap().open,
                "the update modal must close before the unsaved modal owns input"
            );
            frame(&mut app, &ctx, vec![]);
            let output = frame(&mut app, &ctx, vec![]);
            click(&mut app, &ctx, center(&output, choice));
            if choice == "YES" {
                for _ in 0..200 {
                    app.poll_hooks(&ctx);
                    app.poll_services(&ctx);
                    if shared.lock().unwrap().updater.test_install_requests == 1 {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
            assert!(
                app.pending.is_none(),
                "{choice} must receive the actual click"
            );
            assert_eq!(
                shared.lock().unwrap().updater.test_install_requests,
                usize::from(choice != "CANCEL")
            );
        }
    }
    #[test]
    fn clicking_install_from_a_focused_field_commits_its_draft_before_the_unsaved_prompt() {
        let ctx = egui::Context::default();
        theme::configure(&ctx);
        let mut app = EditorApp::empty();
        app.repaint = Some(ctx.clone());
        let mut p = Project::new();
        p.add_layer("Actors", "Entities", 16).unwrap();
        let actor = p.add_entity_def("Actor", 16, 16).unwrap();
        let uid = p
            .add_field_definition(Some(actor), "Text", "String", false)
            .unwrap();
        let key = p.level_keys()[0];
        p.add_entity(key, 0, actor, 32, 32).unwrap();
        let iid = p.layer(key, 0).unwrap()["entityInstances"][0]["iid"]
            .as_str()
            .unwrap()
            .to_owned();
        p.set_field_editor_value(key, Some(&iid), uid, serde_json::json!("old"))
            .unwrap();
        app.set_project(p);
        app.entity_index = Some(0);
        app.panel = Some(Panel::Entity);
        app.dirty = false;
        let shared = state(&ctx);
        shared.lock().unwrap().updater = Updater::ready_fixture();
        frame(&mut app, &ctx, vec![]);
        let output = frame(&mut app, &ctx, vec![]);
        click(&mut app, &ctx, center(&output, "old"));
        let command = egui::Modifiers {
            command: true,
            mac_cmd: cfg!(target_os = "macos"),
            ctrl: !cfg!(target_os = "macos"),
            ..Default::default()
        };
        let output = frame(
            &mut app,
            &ctx,
            vec![
                egui::Event::Key {
                    key: Key::A,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: command,
                },
                egui::Event::Text("draft".into()),
            ],
        );
        click(&mut app, &ctx, center(&output, "v1.1.0 Install update"));
        for _ in 0..5 {
            frame(&mut app, &ctx, vec![]);
        }
        assert_eq!(
            app.project.as_ref().unwrap().layer(key, 0).unwrap()["entityInstances"][0]["fieldInstances"]
                [0]["__value"],
            "draft"
        );
        assert!(matches!(app.pending, Some(Action::InstallUpdate)));
        assert_eq!(shared.lock().unwrap().updater.test_install_requests, 0);
        let output = frame(&mut app, &ctx, vec![]);
        click(&mut app, &ctx, center(&output, "CANCEL"));
        assert!(app.pending.is_none());
    }
    #[test]
    fn failed_update_offers_public_releases_without_asking_for_credentials() {
        let ctx = egui::Context::default();
        locale::configure(&ctx, locale::Language::SimplifiedChinese);
        ctx.style_mut(|style| style.animation_time = 0.);
        let mut app = EditorApp::empty();
        {
            let shared = state(&ctx);
            let mut dialog = shared.lock().unwrap();
            dialog.open = true;
            dialog.updater.state = State::Failed(
                "Release service returned HTTP 403. Retry later or open the Releases page.".into(),
            );
        }
        frame(&mut app, &ctx, vec![]);
        let output = frame(&mut app, &ctx, vec![]);
        for shape in &output.shapes {
            if let egui::Shape::Text(text) = &shape.shape {
                let label = text.galley.text();
                assert!(
                    !label.contains("令牌") && !label.contains("token"),
                    "{label}"
                );
            }
        }
        center(&output, "更新服务返回 HTTP 403。请稍后重试或打开发行页面。");
        let clicked = click(&mut app, &ctx, center(&output, "打开发行页面"));
        assert!(clicked.platform_output.commands.iter().any(|command| {
            matches!(command, egui::OutputCommand::OpenUrl(url)
                if url.url == "https://github.com/PixemGames/level-creator/releases")
        }));
    }
}
