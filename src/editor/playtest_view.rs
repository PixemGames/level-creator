//! The client replaces one snapshot in the session directory on events.
//! Never poll files for camera motion or put playtest data in an LDtk project.
use super::*;
use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use std::sync::atomic::{AtomicBool, Ordering};

const FILE: &str = "playtest.viewport.json";

#[derive(Deserialize)]
struct Snapshot {
    version: u32,
    revision: u64,
    request: u32,
    // Require the field. Only an explicit null means "no matching level".
    #[serde(deserialize_with = "Deserialize::deserialize")]
    view: Option<CameraView>,
}

#[derive(Deserialize)]
struct CameraView {
    level: String,
    iid: String,
    rect: [f32; 4],
    player: [f32; 2],
    // Level slots can change between paints. Never reuse a slot without
    // checking both names against the lightweight project summary.
    #[serde(skip)]
    slot: std::cell::Cell<Option<LevelKey>>,
}

impl CameraView {
    fn valid(&self) -> bool {
        !self.level.is_empty()
            && !self.iid.is_empty()
            && self.rect[2] > 0.
            && self.rect[3] > 0.
            && self
                .rect
                .iter()
                .chain(&self.player)
                .all(|v| v.abs() <= 16_777_216.)
    }

    fn matches(&self, project: &Project, key: LevelKey) -> bool {
        project
            .level_summary(key)
            .is_some_and(|level| level["iid"] == self.iid && level["identifier"] == self.level)
    }

    fn resolve(&self, project: &Project) -> Option<LevelKey> {
        if let Some(key) = self.slot.get().filter(|&key| self.matches(project, key)) {
            return Some(key);
        }
        let key = project
            .iter_level_keys()
            .find(|&key| self.matches(project, key));
        self.slot.set(key);
        key
    }

    fn geometry(&self, offset: [f32; 2]) -> (Rect, egui::Pos2) {
        let [x, y, w, h] = self.rect;
        let offset = Vec2::from(offset);
        (
            Rect::from_min_size(egui::pos2(x, y) + offset, egui::vec2(w, h)),
            egui::Pos2::from(self.player) + offset,
        )
    }
}

#[derive(Default)]
pub(super) struct ViewLink {
    pub(super) supported: bool,
    counter: u32,
    watcher: Option<RecommendedWatcher>,
    changed: Arc<AtomicBool>,
    snapshot: Option<CameraView>,
    on_return: bool,
    pan: bool,
}

impl ViewLink {
    pub(super) fn ticket(&self) -> u32 {
        self.counter + 1
    }

    fn watch(&mut self, ctx: &egui::Context, folder: &Path) -> notify::Result<()> {
        let changed = self.changed.clone();
        let ctx = ctx.clone();
        let mut watcher =
            notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
                if let Ok(event) = event
                    && !matches!(event.kind, EventKind::Access(_))
                    && (event.need_rescan() || event.paths.iter().any(|p| p.ends_with(FILE)))
                    && !changed.swap(true, Ordering::AcqRel)
                {
                    ctx.request_repaint();
                }
            })?;
        watcher.watch(folder, RecursiveMode::NonRecursive)?;
        self.watcher = Some(watcher);
        Ok(())
    }
}

impl Session {
    pub(super) fn enable_view_feedback(&mut self, ctx: &egui::Context) {
        self.view.supported = true;
        if self.profile.show_viewport {
            self.start_view_watch(ctx);
        }
        // A user may switch windows or save settings before the first reply.
        if self.view.counter != 0 {
            self.publish_view_request();
        }
    }

    fn start_view_watch(&mut self, ctx: &egui::Context) {
        if let Err(error) = self.view.watch(ctx, self.folder.path()) {
            eprintln!("Could not watch playtest viewport: {error}");
        }
        // The first snapshot may have arrived before the launch acknowledgement.
        self.view.changed.store(true, Ordering::Release);
    }

    pub(super) fn set_view_enabled(&mut self, ctx: &egui::Context, enabled: bool) {
        if enabled == self.profile.show_viewport {
            return;
        }
        self.profile.show_viewport = enabled;
        self.view.watcher = None;
        self.view.snapshot = None;
        self.view.on_return = false;
        self.view.pan = false;
        if self.view.supported && enabled {
            self.start_view_watch(ctx);
        }
        self.refresh_view(false);
    }

    // Only an acknowledging client understands a changed ticket without a manual reload.
    fn refresh_view(&mut self, on_return: bool) {
        self.view.on_return = on_return;
        if on_return && self.view.supported && self.view.watcher.is_none() {
            // No native notifications. Use the last focus-loss snapshot.
            self.view.changed.store(true, Ordering::Release);
            return;
        }
        self.view.counter = (self.view.counter + 1) % (i32::MAX as u32);
        if self.view.supported {
            self.publish_view_request();
        }
    }

    fn publish_view_request(&mut self) {
        if let Err(error) = self.publish() {
            self.view.on_return = false;
            eprintln!("Could not request playtest viewport: {error}");
        }
    }

    pub(super) fn consume_view_event(&mut self) {
        if !self.profile.show_viewport || !self.view.changed.swap(false, Ordering::AcqRel) {
            return;
        }
        let Ok(snapshot) = read_client_json::<Snapshot>(&self.folder.path().join(FILE), 4096)
        else {
            return;
        };
        if snapshot.version != 1
            || snapshot.revision != self.revision
            || snapshot.request != self.view.ticket()
            || snapshot.view.as_ref().is_some_and(|view| !view.valid())
        {
            return;
        }
        self.view.snapshot = snapshot.view;
        self.view.pan |= std::mem::take(&mut self.view.on_return);
    }
}

impl EditorApp {
    pub(in crate::app) fn request_playtest_view(&mut self) {
        if let Some(session) = self
            .playtest
            .running
            .as_mut()
            .and_then(|r| r.session.as_mut())
            && session.profile.show_viewport
            && self.project.as_ref().and_then(|p| p.path.as_ref()) == Some(&session.project)
        {
            session.refresh_view(true);
        }
    }

    fn playtest_view(&self) -> Option<&CameraView> {
        let session = self.playtest.running.as_ref()?.session.as_ref()?;
        let snapshot = session.view.snapshot.as_ref()?;
        (self.project.as_ref()?.path.as_ref()? == &session.project).then_some(snapshot)
    }

    pub(in crate::app) fn position_playtest_view(&mut self, ctx: &egui::Context, rect: Rect) {
        let Some(session) = self
            .playtest
            .running
            .as_mut()
            .and_then(|r| r.session.as_mut())
        else {
            return;
        };
        if !std::mem::take(&mut session.view.pan)
            || !ctx.input(|i| i.focused)
            || self.is_busy()
            || self.stroke
            || self.gesture.is_some()
            || self.camera_drag.is_some()
            || self.async_paint.is_some()
            || self.pending.is_some()
            || ctx.wants_keyboard_input()
        {
            return;
        }
        let (Some(snapshot), Some(project)) = (self.playtest_view(), self.project.as_ref()) else {
            return;
        };
        let Some(key) = snapshot.resolve(project) else {
            return;
        };
        let offset = if self.world {
            navigation::level_world_origin(project, key)
        } else {
            [0.; 2]
        };
        let (frame, player) = snapshot.geometry(offset);
        let switch = key.world != self.active_world || (!self.world && self.selected != Some(key));
        if switch {
            self.navigate_level(key, false);
            if self.selected != Some(key) {
                return;
            }
        }
        let usable = self.uncovered_canvas_rect(rect);
        let to_world = |p: egui::Pos2| {
            egui::Pos2::from(
                self.viewport
                    .to_world(p.into(), rect.min.into(), rect.size().into()),
            )
        };
        let visible = Rect::from_min_max(to_world(usable.min), to_world(usable.max));
        let fits = frame.width() <= visible.width() && frame.height() <= visible.height();
        if !switch && visible.contains(player) && (!fits || visible.contains_rect(frame)) {
            return;
        }
        let target = if fits && frame.contains(player) {
            frame.center()
        } else {
            player
        };
        self.camera_motion.cancel();
        self.fit = false;
        self.viewport.center =
            (target - (usable.center() - rect.center()) / self.viewport.zoom).into();
    }

    pub(in crate::app) fn draw_playtest_view(
        &self,
        painter: &egui::Painter,
        rect: Rect,
        selected: LevelKey,
    ) {
        let (Some(snapshot), Some(project)) = (self.playtest_view(), self.project.as_ref()) else {
            return;
        };
        let offset = if self.world {
            let Some(key) = snapshot
                .resolve(project)
                .filter(|k| k.world == selected.world)
            else {
                return;
            };
            navigation::level_world_origin(project, key)
        } else if snapshot.matches(project, selected) {
            [0.; 2]
        } else {
            return;
        };
        let (frame, player) = snapshot.geometry(offset);
        let origin = self
            .viewport
            .level_render_canvas_origin(rect, painter.ctx().pixels_per_point());
        let project = |p: egui::Pos2| {
            egui::Pos2::from(
                self.viewport
                    .to_screen(p.into(), origin, rect.size().into()),
            )
        };
        let frame = Rect::from_min_max(project(frame.min), project(frame.max));
        let painter = painter.with_clip_rect(self.uncovered_canvas_rect(rect));
        let ink = Color32::from_black_alpha(195);
        let mint = Color32::from_rgb(80, 244, 213);
        for (width, color) in [(3.5_f32, ink), (1.5_f32, mint)] {
            painter.rect_stroke(frame, 0., Stroke::new(width, color), StrokeKind::Middle);
        }
        let center = project(player);
        painter.circle_filled(center, 5.5, ink);
        painter.circle_filled(center, 4., Color32::from_rgb(255, 209, 76));
    }
}

#[test]
fn failed_reload_can_follow_the_still_running_client_after_a_successful_handshake() {
    use serde_json::json;
    let dir = tempfile::tempdir().unwrap();
    let profile = Profile {
        program: "client".into(),
        arguments: "--play {file}".into(),
        show_viewport: true,
        ..Default::default()
    };
    let ctx = egui::Context::default();
    let respond = |last: Option<&Session>, ok: bool, supported: bool| {
        let mut session = profile
            .prepare(
                &dir.path().join("test.ldtk"),
                Some(&json!({"identifier":"Room"})),
                last,
                None,
            )
            .unwrap()
            .session
            .unwrap();
        session.publish().unwrap();
        std::fs::write(
            session.reply_path(),
            json!({
                "version":1, "revision":session.revision, "ok":ok, "message":"reload failed",
                "viewportSupported":supported
            })
            .to_string(),
        )
        .unwrap();
        assert_eq!(session.poll_reply(&ctx, false).unwrap().ok, ok);
        session
    };
    let initial_error = respond(None, false, true);
    assert!(!initial_error.view.supported);
    let live = respond(None, true, true);
    let mut failed = respond(Some(&live), false, true);
    assert!(matches!(failed.feedback, Feedback::Failed));
    assert!(failed.view.supported);
    failed.refresh_view(true);
    let request: Value = read_client_json(&failed.path(), 4096).unwrap();
    assert_eq!(request["revision"], 2);
    assert_eq!(request["viewport"], failed.view.ticket());
    assert!(!respond(Some(&failed), false, false).view.supported);
}

#[test]
fn viewport_rechecks_identity_after_level_reordering_and_removal() {
    let mut project = Project::new();
    let first = project.iter_level_keys().next().unwrap();
    let second = project.add_level(first.world, "Room", 480, 270).unwrap();
    let iid = project.level_summary(second).unwrap()["iid"].clone();
    let view: CameraView = serde_json::from_value(serde_json::json!({
        "level":"Room", "iid":iid, "rect":[0,0,480,270], "player":[24,48]
    }))
    .unwrap();
    assert_eq!(view.resolve(&project), Some(second));
    assert_eq!(view.slot.get(), Some(second));
    project.json["levels"].as_array_mut().unwrap().swap(0, 1);
    assert_eq!(view.resolve(&project), Some(first));
    project.json["levels"][0]["identifier"] = "Renamed".into();
    assert_eq!(view.resolve(&project), None);
    project.json["levels"].as_array_mut().unwrap().remove(0);
    assert_eq!(view.resolve(&project), None);
}

#[test]
fn only_an_explicit_null_clears_the_last_valid_view() {
    use serde_json::json;
    let dir = tempfile::tempdir().unwrap();
    let profile = Profile {
        program: "client".into(),
        arguments: "--play {file}".into(),
        show_viewport: true,
        ..Default::default()
    };
    let mut session = profile
        .prepare(
            &dir.path().join("test.ldtk"),
            Some(&json!({"identifier":"Room"})),
            None,
            None,
        )
        .unwrap()
        .session
        .unwrap();
    let mut receive = |fields: Value| {
        let mut packet =
            json!({"version":1, "revision":session.revision, "request":session.view.ticket()});
        packet
            .as_object_mut()
            .unwrap()
            .extend(fields.as_object().unwrap().clone());
        std::fs::write(session.folder.path().join(FILE), packet.to_string()).unwrap();
        session.view.changed.store(true, Ordering::Release);
        session.consume_view_event();
        session.view.snapshot.is_some()
    };
    let mut packet =
        json!({"view":{"level":"Room","iid":"r","rect":[0,0,480,270],"player":[24,48]}});
    assert!(receive(packet.clone()));
    assert!(receive(json!({})));
    packet["view"]["rect"][2] = json!(0);
    assert!(receive(packet));
    assert!(!receive(json!({"view":null})));
}
