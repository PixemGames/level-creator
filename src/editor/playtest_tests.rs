use super::*;
use serde_json::json;

fn profile(program: &str, arguments: &str) -> Profile {
    Profile {
        name: "Local".into(),
        program: program.into(),
        arguments: arguments.into(),
        directory: String::new(),
        show_viewport: false,
    }
}

#[test]
fn godot_first_window_uses_the_local_client_and_respects_saved_geometry() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let project = root.join("room.ldtk");
    let app = root.join("Demo.app");
    let client = root.join("Demo.playtest.json");
    let window = json!({"width":960,"height":540,"reserveHeight":60,"userDir":"DemoPlaytest"});
    std::fs::write(
        project.with_extension("playtest.json"),
        json!({"version":1,"client":"Demo","minRevision":2,"argumentPreset":"godot-playtest-v1",
               "macosWindow":window})
        .to_string(),
    )
    .unwrap();
    let mut info = json!({"version":1,"client":"Demo","revision":2});
    let read = |data: &Value| {
        std::fs::write(&client, data.to_string()).unwrap();
        checked_playtest_client(&project, &app)
            .unwrap()
            .unwrap()
            .macos_window
    };
    assert!(
        read(&info).is_none(),
        "the project cannot supply the window"
    );
    info["macosWindow"] = json!({"width":"invalid"});
    assert!(read(&info).is_none());
    info["macosWindow"] = window;
    let spec = read(&info).unwrap();
    assert!(
        checked_playtest_client(&project, &root.join("Demo.exe"))
            .unwrap()
            .unwrap()
            .macos_window
            .is_none()
    );
    let initial = |args: &str, (w, h, scale)| {
        spec.resolution(
            root,
            &command_args::checked(args).unwrap(),
            [w, h],
            [w, h],
            scale,
        )
    };
    let normal = "-- --play {file} --world";
    assert_eq!(
        initial("-- --playtest {playtestFile}", (1512, 919, 2)).as_deref(),
        Some("1920x1080")
    );
    let mut launch = macos_launch_command(&app, initial(normal, (1512, 919, 2)));
    launch.args(["--", "--play", "point.json", "--world"]);
    assert_eq!(launch.get_program(), "/usr/bin/open");
    assert_eq!(
        launch.get_args().collect::<Vec<_>>(),
        [
            "-n",
            "-W",
            "-a",
            app.to_str().unwrap(),
            "--args",
            "--resolution",
            "1920x1080",
            "--",
            "--play",
            "point.json",
            "--world"
        ]
    );
    assert_eq!(initial(normal, (1920, 1030, 1)).as_deref(), Some("960x540"));
    assert_eq!(initial(normal, (900, 570, 2)).as_deref(), Some("1800x1020"));
    for custom in [
        "--headless -- --check-project {project}",
        "--resolution 1300x780 -- --play {file}",
        "--fullscreen -- --play {file}",
        "--level {level}",
    ] {
        assert!(initial(custom, (1512, 919, 2)).is_none());
    }
    info["macosWindow"]["userDir"] = json!("../Other");
    assert!(
        read(&info)
            .unwrap()
            .resolution(
                root,
                &command_args::checked(normal).unwrap(),
                [1512, 945],
                [1512, 919],
                2,
            )
            .is_none()
    );
    let prefs = root.join("DemoPlaytest/preferences");
    std::fs::create_dir_all(&prefs).unwrap();
    std::fs::write(
        prefs.join("startup_display.cfg"),
        "[display]\nwindow/size/window_width_override=2270",
    )
    .unwrap();
    assert!(initial(normal, (1512, 919, 2)).is_none());
}

#[test]
fn godot_adaptive_window_fits_integer_steps_before_backing_scale() {
    let dir = tempfile::tempdir().unwrap();
    let args = command_args::checked("-- --play {file}").unwrap();
    let mut spec: MacWindow = serde_json::from_value(json!({
        "width":1280, "height":720, "reserveHeight":60, "userDir":"DemoPlaytest",
        "adaptive":{"unit":[640,360],"maxPercent":75,"compact":[960,540]}
    }))
    .unwrap();
    for (full, usable, scale, expected) in [
        ([1512, 945], [1512, 919], 2, "2560x1440"),
        ([1920, 1080], [1920, 1030], 1, "1280x720"),
        ([2560, 1440], [2560, 1390], 1, "1920x1080"),
        ([3840, 2160], [3840, 2100], 1, "2560x1440"),
        ([2560, 1440], [2560, 1139], 1, "1280x720"),
        ([1280, 800], [1280, 780], 1, "1280x720"),
        ([1366, 768], [1366, 738], 1, "960x540"),
        ([1440, 900], [1279, 858], 2, "1920x1080"),
        ([900, 600], [900, 570], 2, "1800x1020"),
    ] {
        assert_eq!(
            spec.resolution(dir.path(), &args, full, usable, scale)
                .as_deref(),
            Some(expected)
        );
    }
    spec.adaptive.as_mut().unwrap().unit[0] = 0;
    assert!(spec.points([1920, 1080], [1920, 1030]).is_none());
}

#[test]
fn playtest_revision_is_checked_on_start_reload_and_project_check() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let project = root.join("sample.ldtk");
    let level = json!({"identifier":"Hall"});
    let manifest = root.join("sample.playtest.json");
    let client = root.join("Demo.playtest.json");
    let exe = root.join("Demo.exe");
    let p = profile(exe.to_str().unwrap(), "--request {playtestFile}");
    let prepare = || p.prepare(&project, Some(&level), None, None);
    assert!(prepare().is_ok());
    let require = |revision| {
        std::fs::write(
            &manifest,
            json!({"version":1,"client":"Demo","minRevision":revision}).to_string(),
        )
        .unwrap();
    };
    require(2);
    assert!(prepare().is_err());
    let check = profile(exe.to_str().unwrap(), "--output {report}");
    assert!(
        check
            .prepare_check(&project, &root.join("result.json"))
            .is_err()
    );
    assert!(
        profile("just", "demo {level}")
            .prepare(&project, Some(&level), None, None)
            .is_ok()
    );
    std::fs::write(
        &client,
        r#"{"version":1,"client":"Demo","revision":3,"gameVersion":"0.1.5"}"#,
    )
    .unwrap();
    let session = prepare().unwrap().session.unwrap();
    require(3);
    assert!(
        check
            .prepare_check(&project, &root.join("result.json"))
            .is_ok()
    );
    require(4);
    assert!(
        p.prepare(&project, Some(&level), Some(&session), None)
            .is_err()
    );
    for name in ["Demo.app", "Demo.app/Contents/MacOS/Demo"] {
        let app = profile(root.join(name).to_str().unwrap(), "{project}");
        assert!(app.prepare(&project, None, None, None).is_err());
        require(2);
        assert!(app.prepare(&project, None, None, None).is_ok());
        require(4);
    }
    require(1);
    for bad in [
        r#"{"version":1,"client":"Other","revision":9}"#,
        "{}",
        "broken",
    ] {
        std::fs::write(&client, bad).unwrap();
        assert!(prepare().is_err());
    }
    std::fs::write(&manifest, "{}").unwrap();
    assert!(prepare().is_err());
}

#[test]
fn picker_fills_blank_or_retired_defaults_only_for_compatible_local_packages() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("策划 project");
    // Keep demo.playtest.json and Demo.playtest.json distinct on case-insensitive volumes.
    let levels = root.join("levels");
    std::fs::create_dir_all(&levels).unwrap();
    let project = levels.join("demo.ldtk");
    let client = root.join("Demo.playtest.json");
    let mut p = profile(root.join("Demo.exe").to_str().unwrap(), "");
    p.fill_package_arguments(&project, false);
    assert!(p.arguments.is_empty());
    let set_preset = |preset: Option<&str>| {
        let mut manifest = json!({
            "version": 1, "client": "Demo", "minRevision": 2, "arguments": "from project",
        });
        if let Some(preset) = preset {
            manifest["argumentPreset"] = json!(preset);
        }
        std::fs::write(
            project.with_extension("playtest.json"),
            manifest.to_string(),
        )
        .unwrap();
    };
    set_preset(Some("godot-playtest-v1"));
    for bad in [None, Some(1)] {
        if let Some(revision) = bad {
            std::fs::write(
                &client,
                json!({"version":1,"client":"Demo","revision":revision}).to_string(),
            )
            .unwrap();
        }
        p.fill_package_arguments(&project, false);
        assert!(p.arguments.is_empty());
    }
    std::fs::write(&client, r#"{"version":1,"client":"Demo","revision":2}"#).unwrap();
    for preset in [None, Some("unknown"), Some("--arbitrary {project}")] {
        set_preset(preset);
        for check in [true, false] {
            p.fill_package_arguments(&project, check);
            assert!(p.arguments.is_empty());
        }
    }
    set_preset(Some("godot-playtest-v1"));
    let level = json!({"identifier":"camp"});
    for name in ["Demo.exe", "Demo.app", "Demo.app/Contents/MacOS/Demo"] {
        let mut p = profile(root.join(name).to_str().unwrap(), "  ");
        // A pasted program or an existing blank profile can bypass the picker.
        let direct = p
            .prepare(&project, Some(&level), None, Some([0, 10]))
            .unwrap();
        assert!(direct.session.is_some());
        let report = root.join("check.json");
        let check = p.prepare_check(&project, &report).unwrap();
        assert!(check.expects_report);
        assert!(check.command.get_args().any(|arg| arg == "--check-project"));
        assert_eq!(check.command.get_args().last(), Some(report.as_os_str()));
        p.fill_package_arguments(&project, false);
        assert_eq!(p.arguments, "-- --play {file}");
        let launch = p.prepare(&project, Some(&level), None, None).unwrap();
        let args = launch.command.get_args().collect::<Vec<_>>();
        assert_eq!(args[args.len() - 3..args.len() - 1], ["--", "--playtest"]);
        assert_eq!(
            launch.command.get_args().last(),
            Some(launch.session.unwrap().path().as_os_str())
        );
        p.arguments = "-- --playtest {playtestFile} --world --preset all".into();
        p.fill_package_arguments(&project, false);
        assert_eq!(p.arguments, "-- --play {file} --world --preset all");
        std::fs::write(
            &client,
            r#"{"version":1,"client":"Demo","revision":2,"shortPlay":true}"#,
        )
        .unwrap();
        let launch = p
            .prepare(&project, Some(&level), None, Some([0, 10]))
            .unwrap();
        let args = launch.command.get_args().collect::<Vec<_>>();
        let args = &args[args.len() - 6..];
        assert_eq!(args[..2], ["--", "--play"]);
        assert_eq!(args[2], launch.session.unwrap().path().as_os_str());
        assert_eq!(args[3..], ["--world", "--preset", "all"]);
        std::fs::write(&client, r#"{"version":1,"client":"Demo","revision":2}"#).unwrap();
        p.arguments = "-- --play {file} --mode test".into();
        let custom = p.arguments.clone();
        p.fill_package_arguments(&project, false);
        assert_eq!(p.arguments, custom);
        p.arguments = "--level {level}".into();
        p.fill_package_arguments(&project, false);
        assert_eq!(p.arguments, "-- --play {file}");
        p.arguments.clear();
        p.fill_package_arguments(&project, true);
        assert_eq!(
            p.arguments,
            "--headless -- --check-project {project} --report {report}"
        );
        assert!(p.prepare_check(&project, &root.join("report.json")).is_ok());
    }
    for name in [
        "other.exe",
        "Demo.cmd",
        "launcher",
        "Demo.app/Contents/MacOS/other",
        "Demo.app/tools/bin/Demo",
    ] {
        let mut p = profile(root.join(name).to_str().unwrap(), "");
        p.fill_package_arguments(&project, true);
        assert!(p.arguments.is_empty());
    }
}

#[test]
fn retired_example_in_saved_profiles_requires_a_matching_godot_package() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("map.ldtk");
    let exe = dir.path().join("Demo.exe");
    let program = exe.to_str().unwrap();
    let mut app = EditorApp::empty();
    app.settings = Settings::load_at(Some(dir.path().join("settings.json")));
    let mut config = dialog(&path, profile(program, "--level {level}"));
    for (name, program, args) in [
        (
            "World",
            program,
            r#"-- --project "{project}" --level {level} --x {x} --y {y} --world --quest Q_LENS:ready"#,
        ),
        (
            "Preset",
            program,
            "-- --project {project} --level {level} --preset climb",
        ),
        ("Live", program, r#"-- --playtest "{playtestFile}" --world"#),
        ("Custom", program, "--level {level} --x {x} --y {y}"),
        ("Wrapper", "just", "demo --playtest {playtestFile}"),
        ("Other", "my-game", "--level {level}"),
        ("Blank", program, ""),
    ] {
        let mut entry = profile(program, args);
        entry.name = name.into();
        config.profiles.entries.push(entry);
    }
    config.save(&mut app.settings).unwrap();
    std::fs::write(
        exe.with_extension("playtest.json"),
        r#"{"version":1,"client":"Demo","revision":2}"#,
    )
    .unwrap();
    assert_eq!(
        app.playtest_profiles(&path).entries[0].arguments,
        "--level {level}"
    );
    std::fs::write(
        path.with_extension("playtest.json"),
        r#"{"version":1,"client":"Demo","minRevision":2,"argumentPreset":"godot-playtest-v1"}"#,
    )
    .unwrap();
    let loaded = app.playtest_profiles(&path);
    assert_eq!(loaded.entries[0].arguments, "-- --play {file}");
    assert_eq!(
        loaded.entries[1].arguments,
        "-- --play {file} --world --quest Q_LENS:ready"
    );
    assert_eq!(
        loaded.entries[2].arguments,
        "-- --play {file} --preset climb"
    );
    assert_eq!(loaded.entries[3].arguments, "-- --play {file} --world");
    for (actual, saved) in loaded.entries[4..7]
        .iter()
        .zip(&config.profiles.entries[4..7])
    {
        assert_eq!(actual.arguments, saved.arguments);
    }
    assert_eq!(loaded.entries[7].arguments, GODOT_PLAYTEST_ARGS);
    assert_eq!(
        app.settings.value["playtests"][path.to_string_lossy().as_ref()]["entries"][7]["arguments"],
        ""
    );
    assert_eq!(
        app.settings.value["playtests"][path.to_string_lossy().as_ref()]["entries"][0]["arguments"],
        "--level {level}"
    );
    config.profiles = loaded;
    config.save(&mut app.settings).unwrap();
    let saved = &app.settings.value["playtests"][path.to_string_lossy().as_ref()]["entries"];
    assert_eq!(saved[0]["arguments"], GODOT_PLAYTEST_ARGS);
    assert_eq!(saved[3]["arguments"], "-- --play {file} --world");
    assert_eq!(
        saved[1]["arguments"],
        "-- --play {file} --world --quest Q_LENS:ready"
    );
    assert_eq!(saved[2]["arguments"], "-- --play {file} --preset climb");
}

#[test]
fn templates_preserve_arguments_and_do_not_expand_inserted_values() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("游戏 {level}");
    std::fs::create_dir(&root).unwrap();
    let path = root.join("world 1.ldtk");
    let level = json!({"identifier": "Room {project} \"A\"", "uid": 13});
    let mut p = profile(
        "./my game",
        r#"--map {project} --room={level} "one {levelUid}" "" {unknown} | {projectDir}"#,
    );
    p.directory = "..".into();
    let launch = p.prepare(&path, Some(&level), None, None).unwrap();
    let command = launch.command;
    assert_eq!(command.get_program(), root.join("../my game"));
    assert_eq!(command.get_current_dir(), Some(root.join("..").as_path()));
    assert_eq!(
        command.get_args().collect::<Vec<_>>(),
        [
            "--map",
            path.to_str().unwrap(),
            "--room=Room {project} \"A\"",
            "one 13",
            "",
            "{unknown}",
            "|",
            root.to_str().unwrap()
        ]
    );
}

#[test]
fn play_from_here_keeps_the_point_only_for_live_reloads_of_that_level() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("project.ldtk");
    let level = json!({"identifier":"Room", "uid":3});
    let direct = profile("client", "--level {level} --x {x} --y={y}");
    let launch = direct
        .prepare(&path, Some(&level), None, Some([0, 37]))
        .unwrap();
    assert_eq!(
        launch.command.get_args().collect::<Vec<_>>(),
        ["--level", "Room", "--x", "0", "--y=37"]
    );
    let launch = direct.prepare(&path, Some(&level), None, None).unwrap();
    assert_eq!(launch.command.get_args().last().unwrap(), "--y=-1");
    for arg in ["--level {level}", "--x {x}", "--y {y}"] {
        assert!(
            profile("client", arg)
                .prepare(&path, Some(&level), None, Some([0, 0]))
                .is_err()
        );
    }
    let p = profile("client", "--playtest {playtestFile}");
    let live = p
        .prepare(&path, Some(&level), None, Some([0, 37]))
        .unwrap()
        .session
        .unwrap();
    live.publish().unwrap();
    let read = || serde_json::from_slice::<Value>(&std::fs::read(live.path()).unwrap()).unwrap();
    assert_eq!(read()["position"], json!([0, 37]));
    let next = p
        .prepare(&path, Some(&level), Some(&live), None)
        .unwrap()
        .session
        .unwrap();
    next.publish().unwrap();
    assert_eq!(next.path(), live.path());
    assert_eq!(read()["position"], json!([0, 37]));
    let prepare = |target: &Value, previous: Option<&Session>, point| {
        p.prepare(&path, Some(target), previous, point)
            .unwrap()
            .session
            .unwrap()
    };
    let moved = prepare(&level, Some(&next), Some([42, 0]));
    let again = prepare(&level, Some(&moved), None);
    again.publish().unwrap();
    assert_eq!(read()["position"], json!([42, 0]));

    let other = json!({"identifier":"Other", "uid":4});
    let switched = prepare(&other, Some(&again), None);
    switched.publish().unwrap();
    assert!(read().get("position").is_none());
    assert_eq!(prepare(&level, Some(&switched), None).point, None);
    let fresh = prepare(&level, None, None);
    assert_eq!(fresh.point, None);
    assert_eq!(prepare(&level, Some(&fresh), None).point, None);
}

#[test]
fn saved_playtest_point_is_local_and_reloads_only_keep_a_temporary_override_until_edited() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("project.ldtk");
    let mut level = json!({"identifier":"Room","iid":"r","pxWid":128,"pxHei":96,
        "worldX":-256,"levelEditor":{"playtestPosition":[0,45]}});
    let p = profile("client", "--play {file}");
    let prepare = |target: &Value, previous: Option<&Session>, point| {
        let live = p
            .prepare(&path, Some(target), previous, point)
            .unwrap()
            .session
            .unwrap();
        live.publish().unwrap();
        let request: Value = serde_json::from_slice(&std::fs::read(live.path()).unwrap()).unwrap();
        (live, request)
    };
    let (live, request) = prepare(&level, None, None);
    assert_eq!(request["position"], json!([0, 45]));
    assert_eq!(request["positionSource"], "level");
    let (temp, request) = prepare(&level, Some(&live), Some([24, 0]));
    assert_eq!(request["position"], json!([24, 0]));
    assert!(request.get("positionSource").is_none());
    let (again, request) = prepare(&level, Some(&temp), None);
    assert_eq!(request["position"], json!([24, 0]));
    level["levelEditor"]["playtestPosition"] = json!([6, 8]);
    let (changed, request) = prepare(&level, Some(&again), None);
    assert_eq!(request["position"], json!([6, 8]));
    let direct = profile("client", "{x} {y}")
        .prepare(&path, Some(&level), None, None)
        .unwrap();
    assert_eq!(direct.command.get_args().collect::<Vec<_>>(), ["6", "8"]);
    level.as_object_mut().unwrap().remove("levelEditor");
    assert!(
        prepare(&level, Some(&changed), None)
            .1
            .get("position")
            .is_none()
    );
}

#[test]
fn reloading_a_cropped_level_drops_only_the_out_of_bounds_click() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("project.ldtk");
    let p = profile("client", "--play {file}");
    let mut level = json!({"identifier":"Room","iid":"r","pxWid":120,"pxHei":96,
        "levelEditor":{"playtestPosition":[12,12]}});
    let prepare = |level: &Value, previous: Option<&Session>, point| {
        p.prepare(&path, Some(level), previous, point)
            .unwrap()
            .session
            .unwrap()
    };
    let first = prepare(&level, None, Some([72, 48]));
    level["pxWid"] = json!(73);
    level["pxHei"] = json!(49);
    let edge = prepare(&level, Some(&first), None);
    assert_eq!(edge.point, Some([72, 48]));
    level["pxWid"] = json!(72);
    let cropped = prepare(&level, Some(&edge), None);
    cropped.publish().unwrap();
    let request: Value = serde_json::from_slice(&std::fs::read(cropped.path()).unwrap()).unwrap();
    assert_eq!(request["position"], json!([12, 12]));
    assert_eq!(request["positionSource"], "level");
    assert_eq!(
        prepare(&level, Some(&edge), Some([0, 0])).point,
        Some([0, 0])
    );

    level.as_object_mut().unwrap().remove("levelEditor");
    let clicked = prepare(&level, None, Some([0, 48]));
    level["pxHei"] = json!(48);
    let cropped = prepare(&level, Some(&clicked), None);
    cropped.publish().unwrap();
    let request: Value = serde_json::from_slice(&std::fs::read(cropped.path()).unwrap()).unwrap();
    assert!(request.get("position").is_none());
}

#[test]
fn point_tracks_level_identity_not_an_old_name_or_reused_uid() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("project.ldtk");
    let p = profile("client", "--playtest {playtestFile}");
    let reload = |from: Value, to: Value| {
        let first = p.prepare(&path, Some(&from), None, Some([0, 0])).unwrap();
        p.prepare(&path, Some(&to), first.session.as_ref(), None)
            .unwrap()
            .session
            .unwrap()
            .point
    };
    let room = json!({"identifier":"Room","uid":7,"iid":"a"});
    assert_eq!(
        reload(
            room.clone(),
            json!({"identifier":"Renamed","uid":7,"iid":"a"})
        ),
        Some([0, 0])
    );
    assert_eq!(
        reload(room, json!({"identifier":"Room","uid":7,"iid":"b"})),
        None
    );
    assert_eq!(
        reload(json!({"identifier":"A"}), json!({"identifier":"A"})),
        Some([0, 0])
    );
    assert_eq!(
        reload(json!({"identifier":"A"}), json!({"identifier":"B"})),
        None
    );
}

#[test]
fn validation_allows_a_plain_command_without_a_current_level() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("game.ldtk");
    let p = profile("runner", "");
    let launch = p.prepare(&path, None, None, None).unwrap();
    assert_eq!(launch.command.get_program(), "runner");
    assert_eq!(launch.command.get_current_dir(), Some(dir.path()));
    for args in ["{level}", "id={levelUid}", "\"unterminated"] {
        assert!(
            profile("runner", args)
                .prepare(&path, None, None, None)
                .is_err()
        );
    }
    assert!(profile(" ", "").prepare(&path, None, None, None).is_err());
    let mut p = p;
    p.directory = "missing".into();
    assert!(p.prepare(&path, None, None, None).is_err());
}

fn dialog(path: &Path, p: Profile) -> Dialog {
    Dialog {
        point: None,
        path: path.into(),
        profiles: Profiles {
            active: 0,
            entries: vec![p],
        },
        error: String::new(),
    }
}

#[test]
fn local_profiles_survive_other_windows_and_stay_separate_by_project() {
    let dir = tempfile::tempdir().unwrap();
    let settings = || Settings::load_at(Some(dir.path().join("settings.json")));
    let mut first = settings();
    let mut second = settings();
    let a = dir.path().join("one.ldtk");
    let b = dir.path().join("two.ldtk");
    let mut config = dialog(&a, profile("tool", ""));
    config.profiles.entries.push(profile("tool", "{level}"));
    assert!(config.save(&mut first).is_err());
    config.profiles.entries[1].name = "Level".into();
    config.profiles.entries[1].show_viewport = true;
    config.profiles.active = 1;
    config.save(&mut first).unwrap();
    dialog(&b, profile("other", "")).save(&mut second).unwrap();
    let mut app = EditorApp::empty();
    app.settings = settings();
    let profiles = app.playtest_profiles(&a);
    assert_eq!(profiles.active, 1);
    assert_eq!(profiles.entries[1].arguments, "{level}");
    assert!(profiles.entries[1].show_viewport);
    assert!(!profiles.entries[0].show_viewport);
    assert_eq!(app.playtest_profiles(&b).entries[0].program, "other");
    config.profiles.entries.clear();
    config.save(&mut first).unwrap();
    app.settings = settings();
    assert!(app.playtest_profiles(&a).entries[0].program.is_empty());
    assert_eq!(app.playtest_profiles(&b).entries[0].program, "other");
}

fn project_with_profile(dir: &Path, profile: Profile) -> (EditorApp, egui::Context) {
    let path = dir.join("Sample project.ldtk");
    let mut project = Project::new();
    project.save(&path).unwrap();
    let ctx = egui::Context::default();
    theme::configure(&ctx);
    let mut app = EditorApp::empty();
    app.repaint = Some(ctx.clone());
    app.set_project(project);
    dialog(&path, profile).save(&mut app.settings).unwrap();
    (app, ctx)
}

fn wait_for_playtest(app: &mut EditorApp, ctx: &egui::Context) {
    let until = Instant::now() + std::time::Duration::from_secs(5);
    while app.saving.is_some() || app.playtest.running.is_some() || app.hook_flow.is_some() {
        assert!(Instant::now() < until, "{}", app.status);
        app.poll_command(ctx);
        app.poll_hooks(ctx);
        app.poll_services(ctx);
        app.poll_playtest(ctx);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

#[test]
fn missing_program_releases_launch_button_and_shows_error() {
    if MAC_APP_STORE {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let (mut app, ctx) = project_with_profile(dir.path(), profile("./missing", ""));
    app.request_playtest(&ctx);
    assert!(app.playtest.running.is_some());
    wait_for_playtest(&mut app, &ctx);
    assert!(app.status_error && app.status.contains("Could not start playtest"));
}

#[test]
fn changed_document_does_not_launch_or_leave_a_pending_request() {
    if MAC_APP_STORE {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let (mut app, ctx) = project_with_profile(dir.path(), profile("./missing", ""));
    let path = app.playtest_path().unwrap();
    std::fs::write(path, "external change").unwrap();
    for dirty in [false, true] {
        app.dirty = dirty;
        app.request_playtest(&ctx);
        app.poll_playtest(&ctx);
        assert!(app.external_changes.take().is_some());
        assert!(app.playtest.after_save.is_none());
        assert!(app.playtest.running.is_none());
    }
}

#[cfg(unix)]
#[test]
fn dirty_project_is_saved_before_launch_and_repeated_clicks_are_ignored() {
    if MAC_APP_STORE {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let stub = dir.path().join("test game.sh");
    std::fs::write(&stub, r#"grep -q "$1" "$2" && echo "$1" >> result"#).unwrap();
    let (mut app, ctx) = project_with_profile(
        dir.path(),
        profile("/bin/sh", r#""test game.sh" {level} {project}"#),
    );
    app.project.as_mut().unwrap().json["levels"][0]["identifier"] = json!("EditedLevel");
    app.dirty = true;
    app.request_playtest(&ctx);
    assert!(app.playtest.after_save.is_some());
    assert!(app.playtest.running.is_none());
    app.request_playtest(&ctx);
    wait_for_playtest(&mut app, &ctx);
    assert!(!app.status_error, "{}", app.status);
    assert!(!app.dirty);
    assert_eq!(
        std::fs::read_to_string(dir.path().join("result")).unwrap(),
        "EditedLevel\n"
    );
}

#[test]
fn live_requests_are_scoped_to_a_project_and_profile() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("project 关卡.ldtk");
    let level = json!({"identifier":"room", "uid":23});
    let mut p = profile("client", "-- --play {file}");
    assert!(p.prepare(&path, None, None, None).is_err());
    let start = p.prepare(&path, Some(&level), None, None).unwrap();
    let live = start.session.unwrap();
    let file = live.path();
    assert_eq!(start.command.get_args().last(), Some(file.as_os_str()));
    assert!(!file.exists());
    live.publish().unwrap();
    let data: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    assert_eq!(
        data,
        json!({"version":1,"revision":1,"level":"room","levelUid":23,"project":path,"feedback":true})
    );
    assert!(
        p.prepare(
            &dir.path().join("other.ldtk"),
            Some(&level),
            Some(&live),
            None
        )
        .is_err()
    );
    p.arguments.push_str(" --world");
    assert!(p.prepare(&path, Some(&level), Some(&live), None).is_err());
    drop(live);
    assert!(!file.exists());
}

#[cfg(unix)]
#[test]
fn reload_publishes_only_after_save_and_reuses_one_child() {
    if MAC_APP_STORE {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("client.sh"),
        r#"
        echo started >> count
        for i in $(seq 1 200); do
            if grep -q '"revision":2' "$1"; then
                grep -q EditedLevel "$1" && grep -q EditedLevel "$2" &&
                    grep -Fq '"position":[0,37]' "$1"
                exit $?
            fi
            sleep .02
        done
        exit 1
    "#,
    )
    .unwrap();
    let (mut app, ctx) = project_with_profile(
        dir.path(),
        profile("/bin/sh", "client.sh {playtestFile} {project}"),
    );
    app.request_playtest_at(&ctx, Some([0, 37]));
    let file = app
        .playtest
        .running
        .as_ref()
        .unwrap()
        .session
        .as_ref()
        .unwrap()
        .path();
    let before = std::fs::read(&file).unwrap();
    app.project.as_mut().unwrap().json["levels"][0]["identifier"] = json!("EditedLevel");
    app.dirty = true;
    app.request_playtest(&ctx);
    assert!(app.playtest.after_save.is_some());
    assert_eq!(std::fs::read(&file).unwrap(), before);
    wait_for_playtest(&mut app, &ctx);
    assert!(!app.status_error, "{}", app.status);
    assert_eq!(
        std::fs::read_to_string(dir.path().join("count")).unwrap(),
        "started\n"
    );
    assert!(!file.exists());
}

#[test]
fn profile_menu_uses_shared_navigation_and_escape_only_closes_one_layer() {
    if MAC_APP_STORE {
        return;
    }
    for lang in [
        locale::Language::English,
        locale::Language::SimplifiedChinese,
    ] {
        let dir = tempfile::tempdir().unwrap();
        let (mut app, ctx) = project_with_profile(dir.path(), profile("runner", "--one"));
        locale::set(&ctx, lang);
        app.configure_playtest();
        let mut second = profile("runner", "--two");
        second.name = "Save".into();
        app.playtest
            .dialog
            .as_mut()
            .unwrap()
            .profiles
            .entries
            .push(second);
        let frame = |app: &mut EditorApp, keys: &[Key]| {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(560., 520.),
                )),
                events: keys
                    .iter()
                    .map(|&key| egui::Event::Key {
                        key,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: egui::Modifiers::NONE,
                    })
                    .collect(),
                ..Default::default()
            };
            ctx.run(input, |ctx| app.playtest_dialog(ctx))
        };
        frame(&mut app, &[]);
        frame(&mut app, &[]);
        frame(&mut app, &[Key::Tab]);
        let trigger = ctx
            .memory(|m| m.focused())
            .expect("profile selector receives focus");
        frame(&mut app, &[Key::Enter]);
        assert!(egui::ComboBox::is_open(&ctx, trigger));
        frame(&mut app, &[Key::ArrowDown]);
        frame(&mut app, &[Key::Escape]);
        assert!(!egui::ComboBox::is_open(&ctx, trigger));
        assert!(ctx.memory(|m| m.has_focus(trigger)));
        assert_eq!(app.playtest.dialog.as_ref().unwrap().profiles.active, 0);
        frame(&mut app, &[Key::Space]);
        frame(&mut app, &[Key::ArrowDown, Key::Enter]);
        assert_eq!(app.playtest.dialog.as_ref().unwrap().profiles.active, 1);
        let visible = frame(&mut app, &[]);
        // "Save" is the user's profile name even when the action label is translated.
        assert!(visible.shapes.iter().any(|s| matches!(&s.shape,
            egui::Shape::Text(t) if t.galley.text() == "Save"
        )));
        frame(&mut app, &[Key::Escape]);
        assert!(!app.playtest.configuring());
        assert_eq!(
            app.playtest_profiles(&app.playtest_path().unwrap())
                .entries
                .len(),
            1
        );
        assert!(!app.dirty);
    }
}

#[test]
fn only_current_complete_bounded_feedback_is_consumed_once() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("demo.ldtk");
    let p = profile("client", "--play {file}");
    let level = json!({"identifier":"lake"});
    let mut session = p
        .prepare(&path, Some(&level), None, None)
        .unwrap()
        .session
        .unwrap();
    let ctx = egui::Context::default();
    session.publish().unwrap();
    for invalid in [
        "{".to_owned(),
        " ".repeat(65537),
        json!({"version":1,"revision":2,"ok":true}).to_string(),
        json!({"version":2,"revision":1,"ok":true}).to_string(),
        json!({"version":1,"revision":1,"ok":false}).to_string(),
    ] {
        std::fs::write(session.reply_path(), invalid).unwrap();
        assert!(session.poll_reply(&ctx, true).is_none());
    }
    let mut next = p
        .prepare(&path, Some(&level), Some(&session), None)
        .unwrap()
        .session
        .unwrap();
    next.publish().unwrap();
    std::fs::write(
        session.reply_path(),
        r#"{"version":1,"revision":1,"ok":false,"message":"stale"}"#,
    )
    .unwrap();
    assert!(next.poll_reply(&ctx, true).is_none());
    std::fs::write(next.reply_path(), r#"{"version":1,"revision":2,"ok":true}"#).unwrap();
    assert!(next.poll_reply(&ctx, true).unwrap().ok);
    assert!(next.poll_reply(&ctx, true).is_none());
}

#[test]
fn viewport_opt_in_waits_for_capability_before_changing_a_running_request() {
    let path = std::env::temp_dir().join("demo.ldtk");
    let ctx = egui::Context::default();
    for supported in [true, false] {
        let mut session = profile("client", "-- --play {file}")
            .prepare(&path, Some(&json!({"identifier":"abc"})), None, None)
            .unwrap()
            .session
            .unwrap();
        session.publish().unwrap();
        let file = session.path();
        let original = std::fs::read(&file).unwrap();
        session.set_view_enabled(&ctx, true);
        assert_eq!(std::fs::read(&file).unwrap(), original);
        let mut reply = json!({"version":1,"revision":1,"ok":true});
        if supported {
            reply["viewportSupported"] = true.into();
        }
        std::fs::write(session.reply_path(), reply.to_string()).unwrap();
        assert!(session.poll_reply(&ctx, false).unwrap().ok);
        let new_request = std::fs::read(&file).unwrap();
        assert_eq!(new_request != original, supported);
        assert_eq!(
            serde_json::from_slice::<Value>(&new_request).unwrap()["revision"],
            1
        );
    }
}

#[test]
fn returning_from_playtest_follows_the_player_across_worlds() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("MyWorld.ldtk");
    let mut project = Project::new();
    let world = project.add_world("SecondWorld").unwrap();
    let target = project.add_level(Some(world), "Target", 256, 256).unwrap();
    project.save(&path).unwrap();
    let ctx = egui::Context::default();
    theme::configure(&ctx);
    let mut app = EditorApp::empty();
    app.repaint = Some(ctx.clone());
    app.set_project(project);
    app.world = false;
    let src = app.selected.unwrap();
    assert_ne!(src.world, target.world);
    let project = app.project.as_ref().unwrap();
    let level = project.level(target).unwrap();
    let mut cfg = profile("client", "-- --play {file}");
    cfg.show_viewport = true;
    let mut session = cfg
        .prepare(&path, project.level(src), None, None)
        .unwrap()
        .session
        .unwrap();
    session.publish().unwrap();
    session.enable_view_feedback(&ctx);
    let request = session.path();
    let recv = session.folder.path().join("playtest.viewport.json");
    let (_tx, result) = mpsc::channel();
    app.playtest.running = Some(Running {
        program: "client".into(),
        project: path,
        result,
        session: Some(session),
    });
    let mut state = json!({"version":1,"revision":1,"view":{"level":level["identifier"],"iid":level["iid"],"player":[150,110],"rect":[50,60,200,100]}});
    app.request_playtest_view();
    let cur: Value = serde_json::from_slice(&std::fs::read(&request).unwrap()).unwrap();
    state["request"] = cur["viewport"].clone();
    std::fs::write(&recv, state.to_string()).unwrap();
    app.poll_playtest(&ctx);
    let screen = Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1024., 768.));
    let _ = ctx.run(
        egui::RawInput {
            focused: true,
            screen_rect: Some(screen),
            ..Default::default()
        },
        |ctx| app.position_playtest_view(ctx, screen),
    );
    assert_eq!(app.active_world, target.world);
    assert_eq!(app.selected, Some(target));
}

#[test]
fn viewport_events_preserve_the_playtest_and_pan_only_on_return() {
    let dir = tempfile::tempdir().unwrap();
    let mut p = profile("client", "-- --play {file}");
    let (mut app, ctx) = project_with_profile(dir.path(), p.clone());
    let path = app.playtest_path().unwrap();
    let key = app.selected.unwrap();
    let level = app.project.as_ref().unwrap().level(key).unwrap().clone();
    let mut session = p
        .prepare(&path, Some(&level), None, Some([0, 37]))
        .unwrap()
        .session
        .unwrap();
    let request = session.path();
    let read = || serde_json::from_slice::<Value>(&std::fs::read(&request).unwrap()).unwrap();
    session.publish().unwrap();
    assert!(read().get("viewport").is_none());
    std::fs::write(
        session.reply_path(),
        r#"{"version":1,"revision":1,"ok":true,"viewportSupported":true}"#,
    )
    .unwrap();
    assert!(session.poll_reply(&ctx, false).unwrap().ok);
    p.show_viewport = true;
    session.set_view_enabled(&ctx, true);
    let ticket = read()["viewport"].clone();
    let file = session.folder.path().join("playtest.viewport.json");
    let write = |revision: u64, ticket: &Value, x: f32| {
        let tmp = file.with_extension("tmp");
        std::fs::write(
            &tmp,
            json!({"version":1,"revision":revision,"request":ticket,
            "view":{"level":level["identifier"],"iid":level["iid"],"player":[x,110],
            "rect":[x-100.,60,200,100]}})
            .to_string(),
        )
        .unwrap();
        std::fs::rename(tmp, &file).unwrap();
    };
    let (_tx, result) = mpsc::channel();
    app.playtest.running = Some(Running {
        program: "client".into(),
        project: path.clone(),
        result,
        session: Some(session),
    });
    let canvas = Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800., 600.));
    app.world = false;
    app.viewport.zoom = 2.;
    app.viewport.center = [700., 600.];
    let frame = |app: &mut EditorApp| {
        app.poll_playtest(&ctx);
        let output = ctx.run(
            egui::RawInput {
                focused: true,
                screen_rect: Some(canvas),
                ..Default::default()
            },
            |ctx| {
                app.position_playtest_view(ctx, canvas);
                app.draw_playtest_view(&ctx.debug_painter(), canvas, key);
            },
        );
        output.shapes.iter().find_map(|s| match &s.shape {
            egui::Shape::Circle(circle) => Some(circle.center.x),
            _ => None,
        })
    };
    let wait_for_player = |app: &mut EditorApp, x: f32| {
        let until = Instant::now() + Duration::from_secs(5);
        while frame(app) != Some(x) {
            assert!(
                Instant::now() < until,
                "file notification did not reach the canvas"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    write(7, &ticket, 150.);
    assert_eq!(frame(&mut app), None, "ignore a stale playtest response");
    eframe::App::raw_input_hook(
        &mut app,
        &ctx,
        &mut egui::RawInput {
            events: vec![egui::Event::WindowFocused(true)],
            ..Default::default()
        },
    );
    let current = read();
    assert_eq!(current["revision"], 1);
    assert_eq!(current["position"], json!([0, 37]));
    assert_ne!(current["viewport"], ticket);
    write(1, &ticket, 150.);
    assert_eq!(frame(&mut app), None);
    write(1, &current["viewport"], 150.);
    wait_for_player(&mut app, 400.);
    assert_eq!(app.viewport.center, [150., 110.]);
    assert_eq!(app.viewport.zoom, 2.);
    app.viewport.center = [170., 130.];
    app.request_playtest_view();
    write(1, &read()["viewport"], 160.);
    wait_for_player(&mut app, 380.);
    assert_eq!(
        app.viewport.center,
        [170., 130.],
        "a visible frame should not recenter"
    );
    let session = app
        .playtest
        .running
        .as_mut()
        .unwrap()
        .session
        .as_mut()
        .unwrap();
    let next = p
        .prepare(&path, Some(&level), Some(session), None)
        .unwrap()
        .session
        .unwrap();
    assert_eq!(next.revision, 2);
    assert_eq!(next.point, Some([0, 37]));
    session.set_view_enabled(&ctx, false);
    assert!(read().get("viewport").is_none());
    assert_eq!(frame(&mut app), None);
    assert!(!app.dirty);
}

#[test]
fn startup_failure_keeps_game_diagnostics_after_client_exit() {
    let dir = tempfile::tempdir().unwrap();
    let p = profile("client", "--play {file}");
    let (mut app, ctx) = project_with_profile(dir.path(), p.clone());
    locale::set(&ctx, locale::Language::SimplifiedChinese);
    let path = app.playtest_path().unwrap();
    let session = p
        .prepare(&path, Some(&json!({"identifier":"lake"})), None, None)
        .unwrap()
        .session
        .unwrap();
    session.publish().unwrap();
    std::fs::write(
        session.reply_path(),
        json!({
            "version":1,"revision":1,"ok":false,"message":"occupied",
            "messages":{"zh-CN":"无法在这里出生"},"level":"Level_0","position":[0,14]
        })
        .to_string(),
    )
    .unwrap();
    let (tx, result) = mpsc::channel();
    app.playtest.running = Some(Running {
        program: "client".into(),
        project: path,
        result,
        session: Some(session),
    });
    drop(tx);
    app.poll_playtest(&ctx);
    assert!(app.playtest.running.is_none() && app.status_error);
    let failure = app.playtest.failure.as_ref().unwrap();
    assert_eq!(failure.details, "无法在这里出生");
    assert_eq!(failure.location.position, Some([0, 14]));
    assert!(matches!(
        failure.location.destination(app.project.as_ref().unwrap()),
        Some(search::Destination::Level(_))
    ));
}

#[test]
fn locate_entity_checks_its_owning_level_and_falls_back_after_deletion() {
    let mut project = Project::new();
    project.json["levels"][0]["layerInstances"] =
        json!([{"entityInstances":[{"iid":"some-actor"}]}]);
    let mut location = Location {
        entity: "some-actor".to_owned(),
        level: "Level_0".to_owned(),
        position: None,
    };
    assert!(matches!(
        location.destination(&project),
        Some(search::Destination::Entity(_))
    ));
    location.level = "unrelated".into();
    assert!(location.destination(&project).is_none());
    location.level = "Level_0".into();
    location.entity = "missing".into();
    assert!(matches!(
        location.destination(&project),
        Some(search::Destination::Level(_))
    ));
}

#[test]
fn locating_an_issue_does_not_unpack_untouched_levels() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("map.ldtk");
    let mut project = Project::new();
    project.add_layer("Actors", "Entities", 16).unwrap();
    let def = project.add_entity_def("Actor", 16, 16).unwrap();
    let key = project.add_level(None, "Distant", 256, 256).unwrap();
    project.add_entity(key, 0, def, 16, 16).unwrap();
    project.set_external_levels(true).unwrap();
    project.save(&path).unwrap();
    let mut project = Project::load(&path).unwrap();
    let mut location = Location {
        level: "Distant".into(),
        entity: project.iter_entities().next().unwrap().entity["iid"]
            .as_str()
            .unwrap()
            .to_owned(),
        position: None,
    };
    assert!(matches!(
        location.destination(&project),
        Some(search::Destination::Entity(_))
    ));
    location.entity.clear();
    assert!(
        matches!(location.destination(&project),Some(search::Destination::Level(found)) if found==key)
    );
    // One idle sweep marks recently accessed documents, the next evicts them.
    assert_eq!(
        project.external_levels.release_unused() + project.external_levels.release_unused(),
        0
    );
}

#[test]
fn project_check_resolves_paths_without_playtest_state() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("示例 {report}.ldtk");
    let output = dir.path().join("project report.json");
    let p = profile("validator", "--input {project} --report {report}");
    let launch = p.prepare_check(&path, &output).unwrap();
    assert!(launch.session.is_none());
    assert_eq!(launch.command.get_args().nth(1).unwrap(), path.as_os_str());
    assert_eq!(
        launch.command.get_args().nth(3).unwrap(),
        output.as_os_str()
    );
    assert!(
        profile("validator", "{file}")
            .prepare_check(&path, &output)
            .is_err()
    );
    assert!(
        profile("validator", "{playtestFile}")
            .prepare_check(&path, &output)
            .is_err()
    );
}

#[test]
fn playtest_and_checker_show_localized_help_for_each_field() {
    for (check, expected) in [
        (
            false,
            &[
                "不同名称",
                "选择要启动",
                "工程文件所在",
                "{file}",
                "视口同步",
            ][..],
        ),
        (true, &["检查已保存", "工程文件所在", "{report}"][..]),
    ] {
        let ctx = egui::Context::default();
        theme::configure(&ctx);
        locale::set(&ctx, locale::Language::SimplifiedChinese);
        ctx.style_mut(|style| style.interaction.tooltip_delay = 0.);
        let mut profile = profile("./game", if check { "--test" } else { "" });
        let mut time = 0.;
        let mut draw = |pos| {
            time += 0.25;
            ctx.run(
                egui::RawInput {
                    time: Some(time),
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(800., 600.),
                    )),
                    events: vec![egui::Event::PointerMoved(pos)],
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        ui.set_width(600.);
                        profile.fields(ui, Path::new("sample.ldtk"), check);
                    });
                },
            )
        };
        let output = draw(egui::Pos2::ZERO);
        if !check {
            assert!(output.shapes.iter().any(|s| matches!(&s.shape,
                egui::Shape::Text(t) if t.galley.text() == "-- --play {file}")));
        }
        let badges: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == "?" => {
                    Some(t.pos + t.galley.size() * 0.5)
                }
                _ => None,
            })
            .collect();
        assert_eq!(badges.len(), expected.len());
        for (pos, text) in badges.iter().copied().zip(expected) {
            for _ in 0..4 {
                draw(pos);
            }
            assert!(
                draw(pos).shapes.iter().any(|s| matches!(&s.shape,
                egui::Shape::Text(t) if t.galley.text().contains(text))),
                "missing help for {text}"
            );
        }
        let arguments = if check {
            &["{project}", "{projectDir}", "{report}"][..]
        } else {
            &["--", "--play", "{file}"][..]
        };
        for language in [
            locale::Language::SimplifiedChinese,
            locale::Language::English,
        ] {
            locale::set(&ctx, language);
            let args = badges[if check { 2 } else { 3 }];
            for _ in 0..4 {
                draw(args);
            }
            let output = draw(args);
            let rows: Vec<_> = output
                .shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    egui::Shape::Text(t)
                        if t.galley.text().starts_with('{')
                            || (!check
                                && t.galley.text().starts_with("--")
                                && t.galley.text() != GODOT_PLAYTEST_ARGS) =>
                    {
                        Some(t)
                    }
                    _ => None,
                })
                .collect();
            assert_eq!(rows.len(), arguments.len());
            for (row, key) in rows.iter().zip(arguments) {
                assert!(row.galley.text().starts_with(key));
                assert_eq!(row.galley.rows.len(), 1, "{key} must stay on one line");
                assert!(!row.galley.elided);
            }
        }
    }
}

#[test]
fn local_settings_dialog_never_displays_the_background_operation_overlay() {
    if MAC_APP_STORE {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let (mut app, ctx) = project_with_profile(dir.path(), profile("./game", ""));
    app.configure_playtest();
    for _ in 0..3 {
        let frame = ctx.run(Default::default(), |ctx| {
            app.playtest_dialog(ctx);
            app.service_dialogs(ctx);
        });
        assert!(
            !frame.shapes.iter().any(|s| matches!(&s.shape,
                egui::Shape::Text(t) if t.galley.text().contains("{levelUid}")
            )),
            "the argument reference belongs in the tooltip"
        );
        assert!(!frame.shapes.iter().any(|s| matches!(&s.shape,
            egui::Shape::Text(t) if t.galley.text()=="Please wait…"
        )));
    }
}

#[test]
fn toolbar_gear_opens_the_saved_profile_without_launching() {
    if MAC_APP_STORE {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let (mut app, ctx) = project_with_profile(dir.path(), profile("runner", "--world"));
    let frame = |app: &mut EditorApp, events| {
        ctx.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(560., 480.),
                )),
                events,
                ..Default::default()
            },
            |ctx| app.playtest_toolbar(ctx),
        )
    };
    frame(&mut app, vec![]);
    let output = frame(&mut app, vec![]);
    let gear = output
        .shapes
        .iter()
        .find_map(|shape| {
            let egui::Shape::Rect(rect) = &shape.shape else {
                return None;
            };
            ctx.tex_manager()
                .read()
                .meta(rect.fill_texture_id())?
                .name
                .ends_with("/settings.svg")
                .then_some(rect.rect.center())
        })
        .expect("settings gear beside Playtest");
    for pressed in [true, false] {
        frame(
            &mut app,
            vec![
                egui::Event::PointerMoved(gear),
                egui::Event::PointerButton {
                    pos: gear,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                },
            ],
        );
    }
    let dialog = app.playtest.dialog.as_ref().unwrap();
    assert_eq!(
        dialog.profiles.entries[dialog.profiles.active].arguments,
        "--world"
    );
    assert!(app.playtest.running.is_none());
    assert!(!app.dirty);
}
