use super::*;
use egui::{Event, PointerButton, Pos2};

struct PanelTest {
    app: EditorApp,
    ctx: egui::Context,
    uid: i64,
    texture: egui::TextureHandle,
    atlas: Rect,
    tick: usize,
    _files: tempfile::TempDir,
}

impl PanelTest {
    fn new() -> Self {
        let files = tempfile::tempdir().unwrap();
        let path = files.path().join("Water.png");
        image::RgbaImage::from_pixel(64, 64, image::Rgba([10, 80, 120, 255]))
            .save(&path)
            .unwrap();
        let mut project = Project::new();
        let uid = project.add_tileset(&path, 16, 64, 64).unwrap();
        let mut app = EditorApp::empty();
        app.set_project(project);
        app.show_panel(Some(Panel::TileAnimations));
        let ctx = egui::Context::default();
        egui_extras::install_image_loaders(&ctx);
        theme::configure(&ctx);
        let texture = (0..100)
            .find_map(|_| {
                app.assets.poll(&ctx);
                let texture = app.assets.texture(&ctx, &path);
                if texture.is_none() {
                    std::thread::sleep(std::time::Duration::from_millis(2));
                }
                texture
            })
            .expect("atlas loaded");
        let mut fixture = Self {
            app,
            ctx,
            uid,
            texture,
            atlas: Rect::NOTHING,
            tick: 0,
            _files: files,
        };
        fixture.draw(vec![]);
        let out = fixture.draw(vec![]);
        fixture.atlas = fixture
            .textures(&out)
            .next()
            .expect("current atlas is drawn before any definition exists");
        fixture
    }

    fn textures<'a>(&self, out: &'a egui::FullOutput) -> impl Iterator<Item = Rect> + use<'a> {
        let id = self.texture.id();
        out.shapes.iter().filter_map(move |s| match &s.shape {
            egui::Shape::Mesh(m) if m.texture_id == id => Some(m.calc_bounds()),
            _ => None,
        })
    }

    fn draw(&mut self, events: Vec<Event>) -> egui::FullOutput {
        self.tick += 1;
        self.ctx.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(900., 810.))),
                time: Some(self.tick as f64 * 0.05),
                events,
                ..Default::default()
            },
            |ctx| {
                self.app.source_panel(ctx, Panel::TileAnimations);
            },
        )
    }

    fn gesture(&mut self, start: Pos2, end: Pos2, button: PointerButton) {
        self.draw(vec![Event::PointerMoved(start)]);
        self.draw(vec![Event::PointerButton {
            pos: start,
            button,
            pressed: true,
            modifiers: Default::default(),
        }]);
        for step in 1..=6 {
            self.draw(vec![Event::PointerMoved(
                start + (end - start) * step as f32 / 6.,
            )]);
        }
        self.draw(vec![Event::PointerButton {
            pos: end,
            button,
            pressed: false,
            modifiers: Default::default(),
        }]);
    }

    fn click(&mut self, pos: Pos2) {
        self.gesture(pos, pos, PointerButton::Primary);
    }

    fn tile(&self, x: i32, y: i32) -> Pos2 {
        self.atlas.min
            + (egui::vec2(x as f32, y as f32) + Vec2::splat(0.5)) * (self.atlas.width() / 4.)
    }

    fn duration_menu(&mut self) -> (egui::FullOutput, egui::FullOutput) {
        let out = self.draw(vec![]);
        let row = self
            .textures(&out)
            .find(|r| (r.width() - 24.).abs() < 0.01)
            .unwrap()
            .center();
        self.gesture(row, row, PointerButton::Secondary);
        let popup = self.draw(vec![]);
        self.draw(vec![Event::PointerMoved(label_center(
            &popup,
            "Set all frame durations",
        ))]);
        self.draw(vec![]);
        (popup, self.draw(vec![]))
    }

    fn select_base(&mut self) {
        self.click(egui::pos2(60., 125.));
        self.click(self.tile(3, 3));
    }

    fn frames(&self) -> Vec<(i64, u64)> {
        self.app
            .project
            .as_ref()
            .unwrap()
            .tile_animations()
            .animations[0]
            .frames
            .iter()
            .map(|f| (f.tile_id, f.duration_ms))
            .collect()
    }

    fn thumbs(&mut self) -> Vec<Rect> {
        let out = self.draw(vec![]);
        self.textures(&out)
            .filter(|r| (r.width() - 36.).abs() < 0.01)
            .collect()
    }

    fn trash_at(&mut self, index: usize) -> Pos2 {
        let y = self.thumbs()[index].center().y;
        self.draw(vec![])
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Rect(r)
                    if r.fill == Color32::from_rgb(121, 17, 5) && r.rect.y_range().contains(y) =>
                {
                    Some(r.rect.center())
                }
                _ => None,
            })
            .expect("frame trash button")
    }
}

#[test]
fn picking_a_base_isolates_the_old_frames_until_cancel_or_selection() {
    let mut f = PanelTest::new();
    let old = TileAnimation {
        display_name: None,
        tileset_uid: f.uid,
        base_tile_id: 7,
        frames: [0, 1, 2]
            .map(|tile_id| AnimationFrame {
                tile_id,
                duration_ms: 100,
            })
            .into(),
        start_mode: StartMode::Sync,
    };
    f.app
        .project
        .as_mut()
        .unwrap()
        .set_tile_animation(&old)
        .unwrap();
    let third_trash = f.trash_at(2);
    let add = egui::pos2(60., 125.);
    f.click(add);
    f.click(third_trash);
    assert_eq!(
        f.frames(),
        [(0, 100), (1, 100), (2, 100)],
        "pending base selection modified the old animation"
    );
    assert!(!f.app.history.can_undo() && !f.app.dirty);

    f.click(add); // Cancel returns to the original animation.
    assert_eq!(f.thumbs().len(), 3);
    f.click(add);
    f.click(f.tile(3, 1)); // Existing base 7 opens for editing.
    assert_eq!(f.thumbs().len(), 3);
    assert!(!f.app.history.can_undo() && !f.app.dirty);
    f.click(third_trash);
    assert_eq!(f.frames(), [(0, 100), (1, 100)]);
    assert!(f.app.history.undo(f.app.project.as_mut().unwrap()));

    f.click(add);
    f.click(f.tile(3, 3)); // New base 15 is a draft until its first frame.
    assert!(f.thumbs().is_empty());
    let read = |f: &PanelTest| f.app.project.as_ref().unwrap().tile_animations().animations;
    assert_eq!(read(&f).as_slice(), std::slice::from_ref(&old));
    assert!(!f.app.history.can_undo());
    f.click(f.tile(2, 1));
    let saved = read(&f);
    assert_eq!(saved.len(), 2);
    assert_eq!(saved[0], old);
    assert_eq!(saved[1].base_tile_id, 15);
    assert_eq!(
        saved[1].frames,
        [AnimationFrame {
            tile_id: 6,
            duration_ms: 100
        }]
    );
    assert!(f.app.history.undo(f.app.project.as_mut().unwrap()));
    assert_eq!(read(&f), [old]);
    assert!(!f.app.history.can_undo());
}

#[test]
fn picking_a_base_blocks_the_old_animation_row_menu() {
    let mut f = PanelTest::new();
    f.select_base();
    f.gesture(f.tile(0, 0), f.tile(2, 0), PointerButton::Primary);
    let out = f.draw(vec![]);
    let row = out
        .shapes
        .iter()
        .find_map(|s| match &s.shape {
            egui::Shape::Rect(r)
                if r.fill == theme::ACCENT && r.rect.height() > 27. && r.rect.width() > 130. =>
            {
                Some(r.rect)
            }
            _ => None,
        })
        .expect("selected definition row");
    f.click(egui::pos2(60., 125.));
    f.click(row.right_center() - egui::vec2(12., 0.));
    let popup = f.draw(vec![]);
    assert!(
        !popup.shapes.iter().any(|s| matches!(&s.shape,
        egui::Shape::Text(t) if t.galley.text() == "Delete animation")),
        "old animation menu opened while picking a new base"
    );
    assert!(f.app.history.undo(f.app.project.as_mut().unwrap()));
    assert!(!f.app.history.can_undo());
}

#[test]
fn selecting_base_and_marquee_only_record_actual_frame_edits() {
    let mut f = PanelTest::new();
    f.select_base();
    assert!(f.app.project.as_ref().unwrap().json["levelEditor"]["tileAnimations"].is_null());
    assert!(!f.app.dirty);
    f.gesture(f.tile(1, 1), f.tile(0, 0), PointerButton::Primary);
    let records = |app: &EditorApp| {
        app.project.as_ref().unwrap().json["levelEditor"]["tileAnimations"].clone()
    };
    let four = records(&f.app);
    assert_eq!(four[0]["baseTileId"], 15);
    assert_eq!(four[0]["tilesetUid"], f.uid);
    assert_eq!(f.frames(), [(0, 100), (1, 100), (4, 100), (5, 100)]);
    f.gesture(f.tile(0, 0), f.tile(1, 1), PointerButton::Primary);
    f.gesture(f.tile(1, 0), f.tile(1, 1), PointerButton::Secondary);
    assert_eq!(f.frames(), [(0, 100), (4, 100)]);
    assert!(f.app.history.undo(f.app.project.as_mut().unwrap()));
    assert_eq!(records(&f.app), four);
    assert!(f.app.history.undo(f.app.project.as_mut().unwrap()));
    assert!(
        records(&f.app).is_null(),
        "selecting existing frames must not add an undo entry"
    );
}

#[test]
fn repeats_can_be_inserted_reordered_and_removed_individually() {
    let mut f = PanelTest::new();
    f.select_base();
    f.click(f.tile(1, 0));
    let first = f.thumbs()[0];
    let append = first.center() + egui::vec2(10., 44.);
    f.gesture(f.tile(1, 0), append, PointerButton::Primary);
    assert_eq!(f.frames(), [(1, 100), (1, 100)]);
    let thumbs = f.thumbs();
    f.gesture(
        f.tile(2, 0),
        thumbs[1].center() - egui::vec2(0., 10.),
        PointerButton::Primary,
    );
    assert_eq!(f.frames(), [(1, 100), (2, 100), (1, 100)]);
    let marks = |f: &mut PanelTest| {
        f.draw(vec![])
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Rect(rect)
                    if rect.fill == Color32::from_rgba_unmultiplied(0, 102, 255, 50) =>
                {
                    Some(rect.rect.center())
                }
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let used = marks(&mut f);
    assert_eq!(used.len(), 2);
    assert!(used.contains(&f.tile(1, 0)) && used.contains(&f.tile(2, 0)));
    let rows = f.thumbs();
    f.click(rows[1].center());
    assert_eq!(f.app.tile_animation_editor.selected_frame, 1);
    let at = rows[1].right_center() + egui::vec2(22., 0.);
    f.click(at);
    let command = egui::Modifiers::COMMAND;
    let key = |key, modifiers| Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    };
    f.draw(vec![
        key(Key::A, command),
        Event::Text("240".into()),
        key(Key::Enter, Default::default()),
    ]);
    assert_eq!(f.frames(), [(1, 100), (2, 240), (1, 100)]);
    f.gesture(
        rows[1].center(),
        rows[2].center() + egui::vec2(0., 44.),
        PointerButton::Primary,
    );
    assert_eq!(f.frames(), [(1, 100), (1, 100), (2, 240)]);
    let outside = egui::pos2(280., 90.);
    f.gesture(rows[0].center(), outside, PointerButton::Primary);
    f.gesture(f.tile(0, 0), outside, PointerButton::Primary);
    assert_eq!(f.frames(), [(1, 100), (1, 100), (2, 240)]);
    let trash = f.trash_at(1);
    f.click(trash);
    assert_eq!(f.frames(), [(1, 100), (2, 240)]);
    f.gesture(f.tile(1, 0), f.tile(1, 0), PointerButton::Secondary);
    assert_eq!(f.frames(), [(2, 240)]);
    f.gesture(f.tile(2, 0), f.tile(2, 0), PointerButton::Secondary);
    assert!(f.app.project.as_ref().unwrap().json["levelEditor"]["tileAnimations"].is_null());
}

fn label_center(out: &egui::FullOutput, label: &str) -> Pos2 {
    out.shapes
        .iter()
        .rev()
        .find_map(|s| match &s.shape {
            egui::Shape::Text(text) if text.galley.text() == label => {
                Some(text.visual_bounding_rect().center())
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("missing label {label}"))
}

#[test]
fn frame_sequence_title_stays_in_place_when_picking_a_base() {
    for lang in [
        locale::Language::English,
        locale::Language::SimplifiedChinese,
    ] {
        let mut f = PanelTest::new();
        locale::configure(&f.ctx, lang);
        let title = locale::tr_ctx(&f.ctx, "Frame sequence");
        let empty = label_center(&f.draw(vec![]), title);
        f.select_base();
        f.click(f.tile(0, 0));
        assert_eq!(label_center(&f.draw(vec![]), title), empty, "{lang:?}");
        f.click(egui::pos2(60., 125.));
        assert_eq!(label_center(&f.draw(vec![]), title), empty, "{lang:?}");
    }
}

#[test]
fn truncated_atlas_name_shows_the_full_identifier_on_hover() {
    let name = "Willow_Lake_Shore_Waterfalls_Summer_Sprite_Sheet_Alternate";
    for lang in [
        locale::Language::English,
        locale::Language::SimplifiedChinese,
    ] {
        let mut f = PanelTest::new();
        locale::configure(&f.ctx, lang);
        f.app.project.as_mut().unwrap().json["defs"]["tilesets"][0]["identifier"] = name.into();
        let out = f.draw(vec![]);
        let field = out
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == name => Some(t),
                _ => None,
            })
            .expect("selected atlas");
        assert!(
            field.galley.elided,
            "long atlas name must end in an ellipsis"
        );
        f.draw(vec![Event::PointerMoved(
            field.visual_bounding_rect().center(),
        )]);
        for _ in 0..16 {
            f.draw(vec![]);
        }
        assert!(
            f.draw(vec![])
                .shapes
                .iter()
                .any(|s| matches!(&s.shape, egui::Shape::Text(t)
            if t.galley.text() == name && !t.galley.elided
            && t.galley.job.sections[0].format.color == theme::HELP_TEXT)),
            "{lang:?}"
        );
        assert!(!f.app.dirty && !f.app.history.can_undo());
    }
}

#[test]
fn playing_tiling_and_changing_atlas_are_temporary() {
    let mut f = PanelTest::new();
    let second = f
        .app
        .project
        .as_mut()
        .unwrap()
        .add_tileset(&f._files.path().join("Still.png"), 16, 64, 64)
        .unwrap();
    let a = TileAnimation {
        display_name: None,
        tileset_uid: f.uid,
        base_tile_id: 3,
        frames: vec![
            AnimationFrame {
                tile_id: 0,
                duration_ms: 100,
            },
            AnimationFrame {
                tile_id: 1,
                duration_ms: 120,
            },
        ],
        start_mode: StartMode::Directional {
            direction: Direction::Down,
            cells_per_cycle: 4,
        },
    };
    f.app
        .project
        .as_mut()
        .unwrap()
        .set_tile_animation(&a)
        .unwrap();
    let project = f.app.project.as_ref().unwrap().json.clone();
    let initial = f.draw(vec![]);
    let image = f
        .textures(&initial)
        .find(|r| [72., 96.].contains(&r.width()))
        .expect("single preview");
    let (caption, clip) = initial
        .shapes
        .iter()
        .find_map(|s| match &s.shape {
            egui::Shape::Text(t) if t.galley.text() == "Tiled preview" => Some((t, s.clip_rect)),
            _ => None,
        })
        .unwrap();
    assert_eq!(
        caption.galley.rows.len(),
        1,
        "tiling label wraps in preview header"
    );
    assert!(
        clip.expand(1.)
            .contains_rect(caption.visual_bounding_rect()),
        "tiling label clipped at {clip:?} ({:?})",
        caption.visual_bounding_rect()
    );
    f.click(label_center(&initial, "Tiled preview"));
    let out = f.draw(vec![]);
    assert_eq!(
        f.textures(&out).filter(|r| image.contains_rect(*r)).count(),
        9
    );
    let heading = label_center(&out, "Frame sequence");
    let play = out
        .shapes
        .iter()
        .find_map(|s| match &s.shape {
            egui::Shape::Path(path) if path.fill == Color32::WHITE && path.points.len() == 3 => {
                let r = path.visual_bounding_rect();
                (r.center().y > image.bottom()
                    && r.center().y < heading.y
                    && r.center().x < image.center().x)
                    .then_some(r.center())
            }
            _ => None,
        })
        .expect("play icon below the preview");
    f.click(play);
    assert!(f.app.tile_animation_editor.playing_since.is_some());
    let rows = f.thumbs();
    f.click(rows[1].center());
    assert_eq!(f.app.tile_animation_editor.selected_frame, 1);
    assert!(f.app.tile_animation_editor.playing_since.is_none());
    let out = f.draw(vec![]);
    let select = label_center(&out, "Water");
    f.click(select);
    let choices = f.draw(vec![]);
    f.click(label_center(&choices, "Still"));
    f.draw(vec![]);
    assert_eq!(f.app.tile_animation_editor.tileset, Some(second));
    assert_eq!(f.app.tile_animation_editor.base, None);
    assert!(f.thumbs().is_empty());
    assert_eq!(f.app.project.as_ref().unwrap().json, project);
    assert!(!f.app.dirty);
    assert!(!f.app.history.can_undo());
}

#[test]
fn dismissing_the_duration_menu_on_the_atlas_does_not_paint_a_frame() {
    let mut f = PanelTest::new();
    f.select_base();
    f.click(f.tile(0, 0));
    let (_, opened) = f.duration_menu();
    let apply = label_center(&opened, "Apply");
    f.click(egui::pos2(label_center(&opened, "ms").x - 45., apply.y));
    f.draw(vec![Event::Text("333".into())]);
    let target = f.tile(3, 2);
    f.click(target);
    assert!(!egui::Popup::is_any_open(&f.ctx));
    assert_eq!(f.frames(), [(0, 100)]);
    f.click(target);
    assert_eq!(f.frames(), [(0, 100), (11, 100)]);
}

#[test]
fn duration_submenu_matches_its_neighbors_and_applies_in_one_undo() {
    let mut f = PanelTest::new();
    f.select_base();
    f.click(f.tile(0, 0));
    f.click(f.tile(1, 0));
    let before = f.frames();
    let (popup, opened) = f.duration_menu();
    let labels = [
        "Reverse frames",
        "Set all frame durations",
        "Delete animation",
    ];
    let [first, middle, last] = labels.map(|label| {
        popup
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == label => Some(t.pos),
                _ => None,
            })
            .unwrap()
    });
    assert_eq!(first.x, middle.x);
    assert_eq!(middle.x, last.x);
    assert!((middle.y - first.y - 31.).abs() <= 1.);
    assert!((last.y - middle.y - 31.).abs() <= 1.);
    let apply = label_center(&opened, "Apply");
    f.click(egui::pos2(label_center(&opened, "ms").x - 45., apply.y));
    f.draw(vec![
        Event::Key {
            key: Key::A,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::COMMAND,
        },
        Event::Text("175".into()),
    ]);
    assert_eq!(f.frames(), before);
    f.click(apply);
    assert_eq!(f.frames(), [(0, 175), (1, 175)]);
    assert!(f.app.history.undo(f.app.project.as_mut().unwrap()));
    assert_eq!(f.frames(), before);
    let (_, reopened) = f.duration_menu();
    f.click(label_center(&reopened, "Apply"));
    assert_eq!(f.frames(), before, "undo must also be reflected on reopen");
}

#[test]
fn list_handle_reorders_by_base_and_menu_edits_the_clicked_definition() {
    let mut f = PanelTest::new();
    let definitions = [(0, vec![1, 2]), (3, vec![4, 5, 6])];
    for (base, ids) in definitions {
        let a = TileAnimation {
            display_name: None,
            tileset_uid: f.uid,
            base_tile_id: base,
            start_mode: StartMode::Sync,
            frames: ids
                .into_iter()
                .map(|tile_id| AnimationFrame {
                    tile_id,
                    duration_ms: 100 + tile_id as u64,
                })
                .collect(),
        };
        f.app
            .project
            .as_mut()
            .unwrap()
            .set_tile_animation(&a)
            .unwrap();
    }
    let out = f.draw(vec![]);
    let selected = out
        .shapes
        .iter()
        .find_map(|s| match &s.shape {
            egui::Shape::Rect(r)
                if r.fill == theme::ACCENT && r.rect.height() > 27. && r.rect.width() > 130. =>
            {
                Some(r.rect)
            }
            _ => None,
        })
        .expect("selected definition row");
    let rows: Vec<_> = f
        .textures(&out)
        .filter(|r| (r.width() - 24.).abs() < 0.01)
        .collect();
    assert_eq!(rows.len(), 2);
    let grip = egui::pos2(selected.left() + 12., rows[0].center().y);
    let end = egui::pos2(selected.center().x, rows[1].center().y + 7.);
    f.gesture(grip, end, PointerButton::Primary);
    let read = |f: &PanelTest| f.app.project.as_ref().unwrap().tile_animations().animations;
    let reordered = read(&f);
    assert_eq!(
        [reordered[0].base_tile_id, reordered[1].base_tile_id],
        [3, 0]
    );
    assert_eq!(f.app.tile_animation_editor.base, Some(0));
    let menu = egui::pos2(selected.right() - 12., rows[0].center().y);
    f.click(menu);
    let popup = f.draw(vec![]);
    f.click(label_center(&popup, "Reverse frames"));
    let reversed = read(&f);
    assert_eq!(reversed[1], reordered[1]);
    let frames = &reversed[0].frames;
    assert_eq!(
        frames
            .iter()
            .map(|f| (f.tile_id, f.duration_ms))
            .collect::<Vec<_>>(),
        [(6, 106), (5, 105), (4, 104)]
    );
    f.click(menu);
    let popup = f.draw(vec![]);
    f.click(label_center(&popup, "Delete animation"));
    assert_eq!(read(&f), [reordered[1].clone()]);
    assert!(f.app.history.undo(f.app.project.as_mut().unwrap()));
    assert_eq!(read(&f), reversed);
    assert!(f.app.history.undo(f.app.project.as_mut().unwrap()));
    assert_eq!(read(&f), reordered);
}

#[test]
fn hovering_a_frame_uses_the_localized_theme_tooltip() {
    for (lang, label) in [
        (locale::Language::English, "Frame 1 · Tile #0"),
        (locale::Language::SimplifiedChinese, "第 1 帧 · 图块 #0"),
    ] {
        let mut f = PanelTest::new();
        locale::configure(&f.ctx, lang);
        f.ctx.style_mut(|s| {
            s.interaction.tooltip_delay = 0.;
            s.animation_time = 0.;
        });
        f.app
            .project
            .as_mut()
            .unwrap()
            .set_tile_animation(&TileAnimation {
                display_name: None,
                tileset_uid: f.uid,
                base_tile_id: 0,
                start_mode: StartMode::Sync,
                frames: vec![AnimationFrame {
                    tile_id: 0,
                    duration_ms: 100,
                }],
            })
            .unwrap();
        f.draw(vec![]);
        let pos = f.thumbs()[0].center();
        f.draw(vec![Event::PointerMoved(pos)]);
        for _ in 0..4 {
            f.draw(vec![]);
        }
        let out = f.draw(vec![]);
        assert!(
            out.shapes
                .iter()
                .any(|s| matches!(&s.shape, egui::Shape::Text(t)
            if t.galley.text() == label && t.galley.job.sections[0].format.color == theme::HELP_TEXT
            && t.galley.job.sections[0].format.font_id == theme::TextRole::TooltipBody.font())),
            "{label}"
        );
    }
}

#[test]
fn narrow_animation_list_keeps_the_entire_tile_id_visible() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("examples/original/Animated_Tiles_Molten_Spring.ldtk");
    let project = Project::load(path).unwrap();
    let ids = project
        .tile_animations()
        .animations
        .iter()
        .map(|a| format!("#{}", a.base_tile_id))
        .collect::<Vec<_>>();
    let ctx = egui::Context::default();
    theme::configure(&ctx);
    let mut app = EditorApp::empty();
    app.set_project(project);
    let mut draw = || {
        ctx.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(800., 600.))),
                ..Default::default()
            },
            |ctx| {
                app.source_panel(ctx, Panel::TileAnimations);
            },
        )
    };
    draw();
    let out = draw();
    assert!(!ids.is_empty());
    for id in ids {
        assert!(
            out.shapes
                .iter()
                .any(|s| matches!(&s.shape, egui::Shape::Text(t)
            if t.galley.text().ends_with(&id)
                && t.pos.x < 200. && t.pos.x + t.galley.rect.right() <= s.clip_rect.right() + 1.)),
            "{id}"
        );
    }
}

#[test]
fn both_languages_show_the_help_for_each_animation_property() {
    for lang in [
        locale::Language::English,
        locale::Language::SimplifiedChinese,
    ] {
        let mut f = PanelTest::new();
        locale::configure(&f.ctx, lang);
        f.ctx.style_mut(|s| {
            s.interaction.tooltip_delay = 0.;
            s.animation_time = 0.;
        });
        f.app
            .project
            .as_mut()
            .unwrap()
            .set_tile_animation(&TileAnimation {
                display_name: None,
                tileset_uid: f.uid,
                base_tile_id: 0,
                start_mode: StartMode::Directional {
                    direction: Direction::Down,
                    cells_per_cycle: 4,
                },
                frames: vec![AnimationFrame {
                    tile_id: 1,
                    duration_ms: 100,
                }],
            })
            .unwrap();
        f.draw(vec![]);
        let out = f.draw(vec![]);
        let mut badges = out
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == "?" => {
                    Some(t.visual_bounding_rect().center())
                }
                _ => None,
            })
            .collect::<Vec<_>>();
        badges.sort_by(|a, b| a.y.total_cmp(&b.y));
        assert_eq!(badges.len(), 4);
        let expected = if lang == locale::Language::SimplifiedChinese {
            [
                "选择项目图集",
                "选择各格动画的起播方式",
                "沿这个方向",
                "沿所选方向",
            ]
        } else {
            [
                "Choose a project atlas",
                "Choose how tiles start",
                "Tiles start progressively",
                "Number of cells before",
            ]
        };
        for (badge, expect) in badges.into_iter().zip(expected) {
            f.draw(vec![Event::PointerMoved(badge)]);
            let out = f.draw(vec![]);
            assert!(out.shapes.iter().any(|s|matches!(&s.shape,egui::Shape::Text(t) if t.galley.text().starts_with(expect))),"missing {lang:?} tooltip {expect}");
        }
    }
}

#[test]
fn diagnostics_for_missing_atlases_are_visible_even_without_any_atlas() {
    let mut f = PanelTest::new();
    locale::configure(&f.ctx, locale::Language::SimplifiedChinese);
    let extension = serde_json::json!({"version":1,"tileAnimations":[
        {"tilesetUid":98765, "baseTileId":0, "startMode":"Sync", "frames":[{"tileId":0,"durationMs":100}]}
    ]});
    f.app.project.as_mut().unwrap().json["levelEditor"] = extension.clone();
    for empty in [false, true] {
        if empty {
            f.app.project.as_mut().unwrap().json["defs"]["tilesets"] = serde_json::json!([]);
        }
        let out = f.draw(vec![]);
        assert!(
            out.shapes
                .iter()
                .any(|s| matches!(&s.shape, egui::Shape::Text(t)
            if t.galley.text().contains("找不到动画引用的图集"))),
            "missing atlas diagnostic (empty={empty})"
        );
    }
    assert_eq!(
        f.app.project.as_ref().unwrap().json["levelEditor"],
        extension
    );
}
