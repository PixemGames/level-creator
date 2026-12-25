#![cfg(not(all(target_os = "macos", feature = "mac-app-store")))]

use ldtk_core::Project;
use serde_json::{Value, json};
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

const TIMEOUT: Duration = Duration::from_secs(10);
const PROTOCOL: &str = "2025-11-25";

struct Client {
    child: Child,
    input: Option<ChildStdin>,
    output: Receiver<String>,
    id: u32,
}

impl Client {
    fn start(path: &Path) -> Self {
        Self::start_with_binary(path, Path::new(env!("CARGO_BIN_EXE_level-creator")))
    }

    fn start_with_binary(path: &Path, binary: &Path) -> Self {
        Self::spawn(Command::new(binary).arg("--mcp").arg(path))
    }

    fn spawn(command: &mut Command) -> Self {
        let mut child = command
            .env_remove("DISPLAY")
            .env_remove("WAYLAND_DISPLAY")
            .env_remove("WAYLAND_SOCKET")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let input = child.stdin.take();
        let stdout = child.stdout.take().unwrap();
        let (sender, output) = mpsc::channel();
        thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                if sender.send(line.unwrap()).is_err() {
                    break;
                }
            }
        });
        Self {
            child,
            input,
            output,
            id: 0,
        }
    }

    fn send(&mut self, message: Value) {
        writeln!(self.input.as_mut().unwrap(), "{message}").unwrap();
    }

    fn receive(&self) -> Value {
        let response = self
            .output
            .recv_timeout(TIMEOUT)
            .expect("Level Creator MCP should return a response over stdout");
        serde_json::from_str(&response).unwrap_or_else(|_| panic!("Invalid MCP line: {response}"))
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        self.id += 1;
        self.send(json!({"jsonrpc":"2.0","id":self.id,"method":method,"params":params}));
        let response = self.receive();
        assert_eq!(response["jsonrpc"], "2.0");
        assert_eq!(response["id"], self.id, "{response}");
        response
    }

    fn initialize(&mut self, version: &str) -> Value {
        self.request(
            "initialize",
            json!({
                "protocolVersion":version,
                "capabilities":{},
                "clientInfo":{"name":"stdio-test","version":"1"}
            }),
        )["result"]
            .clone()
    }

    fn initialized(&mut self) {
        self.send(json!({"jsonrpc":"2.0","method":"notifications/initialized"}));
    }

    fn call(&mut self, name: &str, args: Value) -> Value {
        let response = self.request("tools/call", json!({"name":name,"arguments":args}));
        let result = &response["result"];
        assert!(result.is_object(), "{response}");
        result.clone()
    }

    fn tool(&mut self, name: &str, args: Value) -> Value {
        let result = self.call(name, args);
        assert_eq!(result["isError"], false, "{name} failed: {result}");
        let text = result["content"][0]["text"].as_str().unwrap();
        let value: Value = serde_json::from_str(text).unwrap();
        if let Some(structured) = result.get("structuredContent") {
            assert_eq!(structured, &value);
        }
        value
    }

    fn close(mut self) {
        self.input.take();
        let deadline = Instant::now() + TIMEOUT;
        loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                assert!(status.success(), "{status}");
                assert!(self.output.recv_timeout(TIMEOUT).is_err());
                break;
            }
            assert!(
                Instant::now() < deadline,
                "MCP process stayed alive after EOF"
            );
            thread::sleep(Duration::from_millis(10));
        }
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        if self.child.try_wait().unwrap().is_none() {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

fn sample_path(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("examples/original")
        .join(name)
}

#[test]
fn editor_bridge_forwards_each_reply_before_the_next_request() {
    #[cfg(unix)]
    use std::os::unix::net::UnixListener;
    #[cfg(windows)]
    use uds_windows::UnixListener;

    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join("mcp")).unwrap();
    let listener = UnixListener::bind(dir.path().join("mcp/editor.sock")).unwrap();
    let mut client = Client::spawn(
        Command::new(env!("CARGO_BIN_EXE_level-creator"))
            .arg("--mcp-editor")
            .env("LDTK_CONFIG_DIR", dir.path()),
    );
    let server = thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut reader = BufReader::new(stream);
        for _ in 0..2 {
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            reader.get_mut().write_all(line.as_bytes()).unwrap();
        }
    });
    for id in 1..=2 {
        let ping = json!({"jsonrpc":"2.0","method":"ping","id":id});
        client.send(ping.clone());
        assert_eq!(client.receive(), ping);
    }
    server.join().unwrap();
    assert_eq!(
        client.output.recv_timeout(TIMEOUT),
        Err(mpsc::RecvTimeoutError::Disconnected)
    );
    client.close();
}

fn copy_external_project(directory: &Path) -> PathBuf {
    let sample = "SeparateLevelFiles";
    let path = directory.join(format!("{sample}.ldtk"));
    fs::copy(sample_path("SeparateLevelFiles.ldtk"), &path).unwrap();
    fs::create_dir(directory.join(sample)).unwrap();
    for source in fs::read_dir(sample_path(sample)).unwrap() {
        let source = source.unwrap();
        fs::copy(
            source.path(),
            directory.join(sample).join(source.file_name()),
        )
        .unwrap();
    }
    path
}

#[test]
fn reopened_project_keeps_enum_values_and_rebases_only_file_fields() {
    let dir = tempfile::tempdir().unwrap();
    let mut project = Project::new();
    let key = project.level_keys()[0];
    project
        .add_enum_definition("FilePathKind", &["Forest", "Snow"])
        .unwrap();
    let enum_kind = "LocalEnum.FilePathKind";
    let biomes = project
        .add_field_definition(None, "Biomes", enum_kind, true)
        .unwrap();
    let biome = project
        .add_field_definition(None, "Biome", enum_kind, false)
        .unwrap();
    let files = project
        .add_field_definition(None, "Files", "FilePath", true)
        .unwrap();
    project
        .set_field_value(key, None, biomes, json!(["Forest", "Snow"]))
        .unwrap();
    project.set_field_default(biome, json!("Forest")).unwrap();
    project
        .set_field_value(key, None, files, json!(["Forest/map.txt"]))
        .unwrap();
    project.set_external_levels(true).unwrap();
    project.save(dir.path().join("Forest.ldtk")).unwrap();
    fs::write(dir.path().join("Forest/map.txt"), b"map asset").unwrap();
    let expected_biomes = project.level(key).unwrap()["fieldInstances"][0].clone();
    let expected_default = project.json["defs"]["levelFields"][1]["defaultOverride"].clone();

    project.rename_project("Moved").unwrap();
    let copy = dir.path().join("copy");
    fs::create_dir(&copy).unwrap();
    let path = copy.join("Game.ldtk");
    project.save(&path).unwrap();
    let mut client = Client::start(&path);
    client.initialize(PROTOCOL);
    client.initialized();
    let level = client.tool(
        "get_level",
        json!({"level_iid":project.level(key).unwrap()["iid"]}),
    );
    assert_eq!(level["field_instances"][0], expected_biomes);
    let definitions = client.tool("get_definitions", json!({}));
    assert_eq!(
        definitions["levelFields"][1]["defaultOverride"],
        expected_default
    );
    let paths = &level["field_instances"][2]["__value"];
    assert_eq!(paths, &json!(["../Moved/map.txt"]));
    assert_eq!(
        fs::read(copy.join(paths[0].as_str().unwrap())).unwrap(),
        b"map asset"
    );
    client.close();
}

#[test]
fn mcp_level_lookup_tracks_reindexed_levels_after_reload() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("reload.ldtk");
    let mut project = Project::new();
    let old_iid = project.json["levels"][0]["iid"]
        .as_str()
        .unwrap()
        .to_owned();
    fs::write(&path, serde_json::to_vec(&project.json).unwrap()).unwrap();
    let mut client = Client::start(&path);
    client.initialize(PROTOCOL);
    client.initialized();
    assert_eq!(
        client.tool("get_level", json!({"level_iid":old_iid}))["iid"],
        old_iid
    );

    let added = project.add_level(None, "Added", 64, 96).unwrap();
    let added_iid = project.level(added).unwrap()["iid"]
        .as_str()
        .unwrap()
        .to_owned();
    project.json["levels"].as_array_mut().unwrap().reverse();
    fs::write(&path, serde_json::to_vec(&project.json).unwrap()).unwrap();
    assert!(client.tool("reload_project", json!({})).is_object());
    assert_eq!(
        client.tool("get_level", json!({"level_iid":old_iid}))["iid"],
        old_iid
    );
    assert_eq!(
        client.tool("get_level", json!({"level_iid":added_iid}))["px_height"],
        96
    );
    client.close();
}

#[test]
fn fields_and_size_follow_editor_rules_across_external_save_and_reload() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("fields.ldtk");
    let mut project = Project::new();
    let key = project.level_keys()[0];
    project.add_layer("Actors", "Entities", 16).unwrap();
    let zone = project.add_entity_def("Guide", 16, 16).unwrap();
    project
        .update_entity_definition(
            zone,
            &json!({
                "resizableX":true, "resizableY":true, "minWidth":16, "maxWidth":128
            }),
        )
        .unwrap();
    project
        .add_enum_definition("Direction", &["Auto", "Left", "Right"])
        .unwrap();
    project
        .add_field_definition(Some(zone), "GameId", "String", false)
        .unwrap();
    let direction = project
        .add_field_definition(Some(zone), "Direction", "LocalEnum.Direction", false)
        .unwrap();
    project.set_field_default(direction, json!("Auto")).unwrap();
    project
        .add_field_definition(Some(zone), "Route", "Point", true)
        .unwrap();
    project
        .add_field_definition(Some(zone), "Target", "EntityRef", false)
        .unwrap();
    project
        .add_field_definition(None, "Spawn", "Point", false)
        .unwrap();
    assert!(project.add_entity(key, 0, zone, 0, 0).unwrap());
    project.set_external_levels(true).unwrap();
    project.save(&path).unwrap();
    let level = &project.level(key).unwrap()["iid"];
    let layer = &project.layer(key, 0).unwrap()["iid"];
    let target = &project.layer(key, 0).unwrap()["entityInstances"][0]["iid"];
    let mut client = Client::start(&path);
    client.initialize(PROTOCOL);
    client.initialized();
    let list = client.request("tools/list", json!({}));
    for name in ["set_entity_fields", "set_level_fields", "resize_entity"] {
        let tool = list["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .find(|tool| tool["name"] == name)
            .unwrap();
        assert_eq!(tool["annotations"]["readOnlyHint"], false);
        assert_eq!(tool["inputSchema"]["additionalProperties"], false);
    }
    let placed = client.tool(
        "add_entity",
        json!({
            "level_iid":level, "layer_iid":layer, "def_uid":zone, "x":32, "y":48,
            "width":96, "height":32, "fields":{"GameId":"climb", "Direction":"Right"}
        }),
    );
    let id = &placed["entity_iid"];
    let read = json!({"entity_iid":id});
    let initial = client.tool("get_entity", read.clone());
    assert_eq!(initial["entity"]["width"], 96);
    assert_eq!(initial["entity"]["height"], 32);
    assert_eq!(initial["entity"]["fieldInstances"][1]["__value"], "Right");
    let patch = |fields: Value| json!({"level_iid":level,"layer_iid":layer,"entity_iid":id,"fields":fields});
    let edit = patch(json!({
        "Direction":"Left","Route":[{"cx":3,"cy":4},{"cx":5,"cy":6}],"Target":target
    }));
    assert_eq!(
        client.tool("set_entity_fields", edit.clone())["changed"],
        true
    );
    let size = json!({"level_iid":level,"layer_iid":layer,"entity_iid":id,"width":180,"height":64});
    let resized = client.tool("resize_entity", size.clone());
    assert_eq!(resized["width"], 128);
    assert_eq!(resized["height"], 64);
    let spawn = json!({"level_iid":level,"fields":{"Spawn":{"cx":4,"cy":3}}});
    assert_eq!(
        client.tool("set_level_fields", spawn.clone())["changed"],
        true
    );
    let current = client.tool("get_entity", read.clone());
    assert_eq!(current["entity"]["px"], initial["entity"]["px"]);
    let fields = &current["entity"]["fieldInstances"];
    assert_eq!(fields[0]["__value"], "climb");
    assert_eq!(fields[1]["__value"], "Left");
    assert_eq!(fields[1]["realEditorValues"][0]["params"][0], "Left");
    assert_eq!(fields[2]["__value"], edit["fields"]["Route"]);
    assert_eq!(fields[3]["__value"]["entityIid"], *target);
    assert_eq!(fields[3]["__value"]["layerIid"], *layer);
    assert_eq!(client.tool("save_project", json!({}))["saved"], true);
    client.tool("reload_project", json!({}));
    assert_eq!(client.tool("get_entity", read.clone()), current);
    assert_eq!(
        client.tool("get_level", json!({"level_iid":level}))["field_instances"][0]["__value"],
        spawn["fields"]["Spawn"]
    );
    for (tool, args) in [
        ("resize_entity", size),
        ("set_entity_fields", edit),
        ("set_level_fields", spawn),
    ] {
        let result = client.tool(tool, args);
        assert_eq!(result["changed"], false);
        assert_eq!(result["dirty"], false);
    }
    for bad in [
        json!({}),
        json!([]),
        json!({"GameId":"bad","Direction":"Typo"}),
        json!({"GameId":"bad","Spawn":1}),
        json!({"Route":[{"cx":3}]}),
        json!({"Target":"missing"}),
    ] {
        let result = client.call("set_entity_fields", patch(bad));
        assert_eq!(result["isError"], true, "{result}");
    }
    assert_eq!(client.tool("get_entity", read.clone()), current);
    assert_eq!(client.tool("project_info", json!({}))["dirty"], false);
    let reset = patch(json!({"Direction":null,"Target":null}));
    assert_eq!(client.tool("set_entity_fields", reset)["changed"], true);
    let updated = client.tool("get_entity", read);
    let fields = &updated["entity"]["fieldInstances"];
    assert_eq!(fields[1]["__value"], "Auto");
    assert_eq!(fields[1]["realEditorValues"], json!([]));
    assert!(fields[3]["__value"].is_null());
    client.close();
}

#[test]
fn entity_lookup_tracks_placement_limits_removals_and_external_reload() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("entities.ldtk");
    let mut project = Project::new();
    let first = project.level_keys()[0];
    let second = project.add_level(None, "Second", 64, 64).unwrap();
    project.add_layer("Actors", "Entities", 16).unwrap();
    let actor = project.add_entity_def("Actor", 16, 16).unwrap();
    let marker = project.add_entity_def("Marker", 8, 8).unwrap();
    let definition = &mut project.json["defs"]["entities"][0];
    definition["maxCount"] = json!(1);
    definition["limitScope"] = json!("PerWorld");
    definition["limitBehavior"] = json!("MoveLastOne");
    assert!(project.add_entity(first, 0, actor, 0, 0).unwrap());
    assert!(project.add_entity(first, 0, marker, 16, 0).unwrap());
    project.set_external_levels(true).unwrap();
    project.save(&path).unwrap();
    let original = &project.layer(first, 0).unwrap()["entityInstances"][0];
    let marker_iid = &project.layer(first, 0).unwrap()["entityInstances"][1]["iid"];
    let read_marker = json!({"entity_iid":marker_iid});
    let read = json!({"entity_iid":original["iid"]});
    let first_iid = &project.level(first).unwrap()["iid"];
    let second_iid = &project.level(second).unwrap()["iid"];
    let layer_iid = &project.layer(second, 0).unwrap()["iid"];

    let mut client = Client::start(&path);
    client.initialize(PROTOCOL);
    client.initialized();
    assert_eq!(
        client.tool("get_entity", read.clone())["level_iid"],
        *first_iid
    );
    assert_eq!(
        client.tool("get_entity", read_marker.clone())["entity"]["iid"],
        *marker_iid
    );
    // A failed placement must also undo MoveLastOne's cross-level removal.
    for options in [
        json!({"fields":{"Unknown":1}}),
        json!({"width":32,"height":32}),
        json!({"width":32}),
    ] {
        let mut add =
            json!({"level_iid":second_iid,"layer_iid":layer_iid,"def_uid":actor,"x":16,"y":32});
        add.as_object_mut()
            .unwrap()
            .extend(options.as_object().unwrap().clone());
        assert_eq!(client.call("add_entity", add)["isError"], true);
        assert_eq!(client.tool("get_entity", read.clone())["entity"], *original);
        assert_eq!(client.tool("project_info", json!({}))["dirty"], false);
    }
    let placed = client.tool(
        "add_entity",
        json!({
            "level_iid":second_iid,"layer_iid":layer_iid,"def_uid":actor,"x":16,"y":32
        }),
    );
    assert_eq!(placed["entity_iid"], original["iid"]);
    let moved = client.tool("get_entity", read.clone());
    assert_eq!(moved["level_iid"], *second_iid);
    assert_eq!(moved["entity"]["px"], json!([16, 32]));
    assert_eq!(
        client.tool("get_entity", read_marker)["entity"]["iid"],
        *marker_iid
    );
    assert_eq!(
        client.tool(
            "remove_entity",
            json!({
                "level_iid":second_iid,"layer_iid":layer_iid,"entity_iid":original["iid"]
            })
        )["changed"],
        true
    );
    assert_eq!(client.call("get_entity", read.clone())["isError"], true);

    // When an external writer duplicates an IID, the first level still wins.
    let external = dir.path().join(
        project.json["levels"][1]["externalRelPath"]
            .as_str()
            .unwrap(),
    );
    let mut document: Value = serde_json::from_slice(&fs::read(&external).unwrap()).unwrap();
    document["layerInstances"][0]["entityInstances"] = json!([original]);
    fs::write(&external, serde_json::to_vec(&document).unwrap()).unwrap();
    client.tool("reload_project", json!({"discard_changes":true}));
    assert_eq!(
        client.call("get_entity", json!({"entity_iid":"missing"}))["isError"],
        true
    );
    let reloaded = client.tool("get_entity", read);
    assert_eq!(reloaded["level_iid"], *first_iid);
    assert_eq!(reloaded["entity"], *original);
    client.close();
}

#[test]
fn layer_response_preserves_escaped_json_for_every_protocol() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("escaping.ldtk");
    let mut project = Project::new();
    let key = project.level_keys()[0];
    project.resize_level(key, 64 * 16, 64 * 16, 0, 0).unwrap();
    project.add_layer("Terrain", "IntGrid", 16).unwrap();
    let level_iid = project.level(key).unwrap()["iid"]
        .as_str()
        .unwrap()
        .to_owned();
    let layer = project.layer_mut(key, 0).unwrap();
    // The digit-heavy response exercises the fast text encoder.
    layer["intGridCsv"].as_array_mut().unwrap().fill(json!(123));
    layer["extension"] = json!({
        "text":"关卡 🎨 \"quote\"\nline\\path\t\r\0\u{0008}\u{000C}\u{001F}",
        "list":[-129,0,255,256,4294967296u64,u64::MAX,1.25,null]
    });
    let args = json!({"level_iid":level_iid,"layer_iid":layer["iid"]});
    let expected = json!({"layer":layer});
    fs::write(&path, serde_json::to_vec(&project.json).unwrap()).unwrap();

    for version in ["2025-11-25", "2025-06-18", "2024-11-05"] {
        let mut client = Client::start(&path);
        assert_eq!(client.initialize(version)["protocolVersion"], version);
        client.initialized();
        let id = "图层 \"quote\"\nline\\path";
        client.send(json!({
            "jsonrpc":"2.0","id":id,"method":"tools/call",
            "params":{"name":"get_layer","arguments":args}
        }));
        let output = client.receive();
        assert_eq!(output["id"], id);
        assert_eq!(output["jsonrpc"], "2.0");
        let result = &output["result"];
        assert_eq!(result["isError"], false);
        assert_eq!(result["content"][0]["type"], "text");
        assert_eq!(result["content"][0]["text"], expected.to_string());
        if version == "2024-11-05" {
            assert!(result.get("structuredContent").is_none());
        } else {
            assert_eq!(result["structuredContent"], expected);
        }
        client.close();
    }
}

#[test]
#[ignore = "manual large MCP response performance comparison"]
fn benchmark_large_mcp_layer_response() {
    for kind in ["IntGrid", "Tiles"] {
        benchmark_layer_response(kind);
    }
}

fn benchmark_layer_response(kind: &str) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("large-layer.ldtk");
    let mut project = Project::new();
    let key = project.level_keys()[0];
    let rows = if kind == "IntGrid" { 256 } else { 64 };
    project
        .resize_level(key, 512 * 16, rows * 16, 0, 0)
        .unwrap();
    project.add_layer("Terrain", kind, 16).unwrap();
    let level_iid = project.level(key).unwrap()["iid"]
        .as_str()
        .unwrap()
        .to_owned();
    let layer = project.layer_mut(key, 0).unwrap();
    layer["opaque_extra"] = json!("关卡 \"quoted\"\ntext\\path");
    if kind == "IntGrid" {
        for (i, value) in layer["intGridCsv"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .enumerate()
        {
            *value = (i % 256).into();
        }
    } else {
        layer["gridTiles"] = (0..512 * rows)
            .map(|index| {
                json!({
                    "px":[index % 512 * 16, index / 512 * 16],
                    "src":[index % 8 * 16, 0],"f":index % 4,"t":index % 8,"a":1.,"d":[index]
                })
            })
            .collect::<Vec<_>>()
            .into();
    }
    let args = json!({"level_iid":level_iid,"layer_iid":layer["iid"]});
    let layer = project.layer(key, 0).unwrap();
    fs::write(&path, serde_json::to_vec(&project.json).unwrap()).unwrap();
    let binary = std::env::var_os("LEVEL_CREATOR_MCP_BENCH_BIN")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_BIN_EXE_level-creator")));
    let mut client = Client::start_with_binary(&path, &binary);
    client.initialize(PROTOCOL);
    client.initialized();
    assert_eq!(&client.tool("get_layer", args.clone())["layer"], layer);
    let mut times = [Duration::ZERO; 5];
    for time in &mut times {
        let message = json!({
            "jsonrpc":"2.0","id":"large-layer","method":"tools/call",
            "params":{"name":"get_layer","arguments":args}
        });
        let start = Instant::now();
        let mut output = None;
        for _ in 0..5 {
            client.send(message.clone());
            output = Some(client.output.recv_timeout(TIMEOUT).unwrap());
        }
        *time = start.elapsed();
        let output: Value = serde_json::from_str(&output.unwrap()).unwrap();
        assert_eq!(output["id"], "large-layer");
        let result = &output["result"];
        assert_eq!(&result["structuredContent"]["layer"], layer);
        let text: Value =
            serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(text, result["structuredContent"]);
    }
    client.close();
    times.sort_unstable();
    eprintln!(
        "Large MCP {kind} layer response: median {:?}; samples {times:?}",
        times[2]
    );
}

#[test]
#[ignore = "manual large project MCP save performance comparison"]
fn benchmark_large_mcp_save() {
    benchmark_mcp_save(false, 0);
    benchmark_mcp_save(true, 0);
    benchmark_mcp_save(true, 7);
}

fn benchmark_mcp_save(external: bool, other_levels: usize) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("large-save.ldtk");
    let mut project = Project::new();
    let key = project.level_keys()[0];
    project
        .resize_level(key, 1024 * 16, 256 * 16, 0, 0)
        .unwrap();
    for i in 0..other_levels {
        project
            .add_level(None, &format!("Unedited_{i}"), 1024 * 16, 256 * 16)
            .unwrap();
    }
    project.add_layer("Terrain", "IntGrid", 16).unwrap();
    project.json["jsonStyle"] = json!("Minified");
    let level_iid = project.level(key).unwrap()["iid"]
        .as_str()
        .unwrap()
        .to_owned();
    let layer_iid = project.layer(key, 0).unwrap()["iid"]
        .as_str()
        .unwrap()
        .to_owned();
    if external {
        project.set_external_levels(true).unwrap();
        project.save(&path).unwrap();
    } else {
        fs::write(&path, serde_json::to_vec(&project.json).unwrap()).unwrap();
    }

    let binary = std::env::var_os("LEVEL_CREATOR_MCP_BENCH_BIN")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_BIN_EXE_level-creator")));
    let mut client = Client::start_with_binary(&path, &binary);
    client.initialize(PROTOCOL);
    client.initialized();
    let mut times = [Duration::ZERO; 5];
    for (run, time) in times.iter_mut().enumerate() {
        let value = if run % 2 == 0 { 1 } else { 0 };
        assert_eq!(
            client.tool(
                "paint_int_grid",
                json!({
                    "level_iid":level_iid, "layer_iid":layer_iid, "x":0, "y":0, "value":value
                })
            )["changed"],
            true
        );
        let start = Instant::now();
        let result = client.tool("save_project", json!({}));
        *time = start.elapsed();
        assert_eq!(result, json!({"saved":true,"dirty":false}));
        let saved = Project::load(&path).unwrap();
        let layer = saved.layer(key, 0).unwrap();
        assert_eq!(layer["intGridCsv"][0], value);
        assert_eq!(layer["intGridCsv"].as_array().unwrap().len(), 1024 * 256);
        assert!(layer.get("intGrid").is_none());
    }
    let inspected = client.tool(
        "get_layer",
        json!({"level_iid":level_iid,"layer_iid":layer_iid}),
    );
    assert_eq!(
        &inspected["layer"],
        Project::load(&path).unwrap().layer(key, 0).unwrap()
    );
    client.close();
    times.sort_unstable();
    let storage = match (external, other_levels) {
        (false, _) => "inline",
        (true, 0) => "external",
        (true, _) => "multi-external",
    };
    eprintln!(
        "Large MCP {storage} save: median {:?}; samples {times:?}",
        times[2]
    );
}

#[test]
#[ignore = "manual MCP level lookup performance comparison"]
fn benchmark_large_mcp_level_lookup() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("large.ldtk");
    let mut project = Project::new();
    let template = project.json["levels"][0].clone();
    let count = 8_192;
    project.json["levels"] = (0..count)
        .map(|i| {
            let mut level = template.clone();
            level["uid"] = json!(i + 1);
            level["iid"] = json!(format!("level-{i}"));
            level["identifier"] = json!(format!("Level_{i}"));
            level["worldX"] = json!(i * 256);
            level
        })
        .collect::<Vec<_>>()
        .into();
    fs::write(&path, serde_json::to_vec(&project.json).unwrap()).unwrap();
    let mut client = Client::start(&path);
    client.initialize(PROTOCOL);
    client.initialized();
    assert_eq!(
        client.tool("get_level", json!({"level_iid":"level-0"}))["identifier"],
        "Level_0"
    );
    let mut times = [Duration::ZERO; 5];
    for time in &mut times {
        let start = Instant::now();
        for i in 0..128 {
            let index = i * 997 % count;
            let iid = format!("level-{index}");
            let level = client.tool("get_level", json!({"level_iid":iid}));
            assert_eq!(level["iid"], iid);
            assert_eq!(level["world_x"], index * 256);
        }
        *time = start.elapsed();
    }
    client.close();
    times.sort_unstable();
    eprintln!(
        "Large MCP level lookup: median {:?}; samples {times:?}",
        times[2]
    );
}

#[test]
#[ignore = "manual MCP level listing performance comparison"]
fn benchmark_large_mcp_level_listing() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("large-list.ldtk");
    let mut project = Project::new();
    let template = project.json["levels"][0].clone();
    let count = 8192;
    project.json["levels"] = (0..count)
        .map(|i| {
            let mut level = template.clone();
            level["uid"] = json!(i + 1);
            level["iid"] = json!(format!("level-{i}"));
            level["identifier"] = json!(format!("Level_{i}"));
            level["worldX"] = json!(i * 256);
            level
        })
        .collect::<Vec<_>>()
        .into();
    fs::write(&path, serde_json::to_vec(&project.json).unwrap()).unwrap();
    let binary = std::env::var_os("LEVEL_CREATOR_MCP_BENCH_BIN")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_BIN_EXE_level-creator")));
    let mut client = Client::start_with_binary(&path, &binary);
    client.initialize(PROTOCOL);
    client.initialized();
    let request = json!({
        "jsonrpc":"2.0", "id":"list", "method":"tools/call",
        "params":{"name":"list_levels","arguments":{}}
    });
    client.send(request.clone());
    client.output.recv_timeout(TIMEOUT).unwrap();
    let mut times = [Duration::ZERO; 5];
    for time in &mut times {
        let start = Instant::now();
        client.send(request.clone());
        let output = client.output.recv_timeout(TIMEOUT).unwrap();
        *time = start.elapsed();
        let output: Value = serde_json::from_str(&output).unwrap();
        let result = &output["result"];
        let text: Value =
            serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(text, result["structuredContent"]);
        let levels = text["levels"].as_array().unwrap();
        assert_eq!(levels.len(), count);
        for (index, level) in levels.iter().enumerate() {
            assert_eq!(level["iid"], format!("level-{index}"));
            assert_eq!(level["world_x"], index * 256);
        }
    }
    client.close();
    times.sort_unstable();
    eprintln!(
        "Large MCP level listing: median {:?}; samples {times:?}",
        times[2]
    );
}

#[test]
fn negotiates_mcp_and_discover_tools_without_a_window() {
    let path = sample_path("Typical_TopDown_example.ldtk");
    let mut client = Client::start(&path);
    writeln!(client.input.as_mut().unwrap(), "{{").unwrap();
    let malformed = client.receive();
    assert_eq!(malformed["error"]["code"], -32700);
    assert!(malformed.get("id").is_none());
    client.send(json!([]));
    assert_eq!(client.receive()["error"]["code"], -32600);
    assert_eq!(client.request("ping", json!({}))["result"], json!({}));
    assert_eq!(
        client.request("initialize", json!({}))["error"]["code"],
        -32602
    );
    let initialize = client.initialize("2099-01-01");
    assert_eq!(initialize["protocolVersion"], PROTOCOL);
    assert_eq!(initialize["serverInfo"]["name"], "level-creator");
    assert!(initialize["capabilities"]["tools"].is_object());
    client.send(json!({"jsonrpc":"2.0","id":"ping-1","method":"ping"}));
    assert_eq!(client.receive()["id"], "ping-1");
    client.send(json!({"jsonrpc":"2.0","id":1.5,"method":"ping"}));
    assert_eq!(client.receive()["error"]["code"], -32600);
    assert!(client.request("tools/list", json!({}))["error"].is_object());
    client.initialized();
    client
        .send(json!({"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":1}}));
    let list = client.request("tools/list", json!({}));
    let tools = list["result"]["tools"].as_array().unwrap();
    for name in [
        "project_info",
        "get_definitions",
        "paint_int_grid",
        "save_project",
    ] {
        let tool = tools.iter().find(|tool| tool["name"] == name).unwrap();
        assert_eq!(tool["inputSchema"]["type"], "object");
    }
    assert_eq!(
        client.request("tools/call", json!({"name":"missing"}))["error"]["code"],
        -32602
    );
    assert_eq!(
        client.request("tools/call", json!({"name":"project_info","arguments":[]}))["error"]["code"],
        -32602
    );
    assert_eq!(
        client.request("missing", json!({}))["error"]["code"],
        -32601
    );
    let result = client.tool("project_info", json!({}));
    assert_eq!(result["path"], json!(path.canonicalize().unwrap()));
    assert_eq!(result["dirty"], false);
    client.close();

    let mut client = Client::start(&path);
    assert_eq!(
        client.initialize("2024-11-05")["protocolVersion"],
        "2024-11-05"
    );
    client.initialized();
    let result = client.call("project_info", json!({}));
    assert_eq!(result["isError"], false);
    assert!(result.get("structuredContent").is_none());
    client.close();
}

#[test]
fn world_filter_distinguishes_empty_unknown_and_legacy_root_worlds() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("worlds.ldtk");
    let mut root = Project::new().json;
    let level = root["levels"][0].take();
    root["levels"] = json!([]);
    root["dummyWorldIid"] = json!("legacy");
    root["worlds"] = json!([{"iid":"empty","levels":[]}, {"iid":"populated","levels":[level]}]);
    fs::write(&path, serde_json::to_vec(&root).unwrap()).unwrap();
    let mut client = Client::start(&path);
    client.initialize(PROTOCOL);
    client.initialized();
    assert_eq!(
        client.tool("list_worlds", json!({}))["worlds"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        client.tool("list_levels", json!({"world_iid":"empty"}))["levels"],
        json!([])
    );
    assert_eq!(
        client.call("list_levels", json!({"world_iid":"legacy"}))["isError"],
        true
    );
    let all = client.tool("list_levels", json!({}));
    assert_eq!(all["levels"].as_array().unwrap().len(), 1);
    assert_eq!(all["levels"][0]["world_iid"], "populated");
    client.close();
}

#[test]
fn inspects_worlds_edits_cells_and_entities_and_reopens_the_saved_project() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("中文 示例.ldtk");
    let mut root: Value =
        serde_json::from_slice(&fs::read(sample_path("Typical_TopDown_example.ldtk")).unwrap())
            .unwrap();
    let level = root["levels"].as_array_mut().unwrap().remove(0);
    root["worlds"] = json!([{
        "iid":"world-for-mcp",
        "identifier":"TestWorld",
        "worldLayout":"Free",
        "levels":[level]
    }]);
    let original = serde_json::to_vec(&root).unwrap();
    fs::write(&path, &original).unwrap();

    let mut client = Client::start(&path);
    assert_eq!(client.initialize(PROTOCOL)["protocolVersion"], PROTOCOL);
    client.initialized();
    let worlds = client.tool("list_worlds", json!({}));
    assert!(
        worlds["worlds"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w["iid"] == root["dummyWorldIid"])
    );
    assert!(
        worlds["worlds"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w["iid"] == "world-for-mcp")
    );
    let levels = client.tool("list_levels", json!({"world_iid":"world-for-mcp"}));
    assert_eq!(levels["levels"].as_array().unwrap().len(), 1);
    let level_iid = levels["levels"][0]["iid"].as_str().unwrap();
    let level = client.tool("get_level", json!({"level_iid":level_iid}));
    let layers = level["layers"].as_array().unwrap();
    let layer_iid = |name| {
        layers.iter().find(|l| l["identifier"] == name).unwrap()["iid"]
            .as_str()
            .unwrap()
    };
    let collision = layer_iid("Collisions");
    let tiles = layer_iid("Custom_floor");
    let entities = layer_iid("Entities");
    let collisions_args = json!({"level_iid":level_iid,"layer_iid":collision});
    let definitions = client.tool("get_definitions", json!({}));
    let item_uid = definitions["entities"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entity| entity["identifier"] == "Item")
        .unwrap()["uid"]
        .as_i64()
        .unwrap();
    assert_eq!(
        client.tool("get_layer", collisions_args.clone())["layer"]["intGridCsv"][0],
        0
    );
    assert_eq!(
        client.call(
            "paint_int_grid",
            json!({
                "level_iid":level_iid,"layer_iid":collision,"x":0,"y":0,"value":999
            })
        )["isError"],
        true
    );
    assert_eq!(client.tool("project_info", json!({}))["dirty"], false);
    assert_eq!(
        client.tool(
            "paint_int_grid",
            json!({
                "level_iid":level_iid,"layer_iid":collision,"x":0,"y":0,"value":1
            })
        )["changed"],
        true
    );
    assert_eq!(client.tool("paint_tile", json!({
        "level_iid":level_iid,"layer_iid":tiles,"x":0,"y":0,"tile_id":0,"src_x":0,"src_y":0,"flips":1
    }))["changed"], true);
    let item = client.tool(
        "add_entity",
        json!({
            "level_iid":level_iid,"layer_iid":entities,"def_uid":item_uid,"x":80,"y":80
        }),
    );
    let item_iid = item["entity_iid"].as_str().unwrap();
    let read_item = json!({"entity_iid":item_iid});
    let found = client.tool("get_entity", read_item.clone());
    assert_eq!(found["level_iid"], level_iid);
    assert_eq!(found["layer_iid"], entities);
    assert_eq!(found["entity"]["px"], json!([80, 80]));
    assert_eq!(
        client.tool(
            "move_entity",
            json!({
                "level_iid":level_iid,"layer_iid":entities,"entity_iid":item_iid,"x":96,"y":80
            })
        )["changed"],
        true
    );
    assert_eq!(
        client.tool("get_layer", collisions_args.clone())["layer"]["intGridCsv"][0],
        1
    );
    assert_eq!(fs::read(&path).unwrap(), original);
    assert_eq!(client.tool("project_info", json!({}))["dirty"], true);
    assert_eq!(client.call("reload_project", json!({}))["isError"], true);
    assert_eq!(client.tool("save_project", json!({}))["saved"], true);
    assert_eq!(client.tool("save_project", json!({}))["saved"], false);
    client.close();

    let project = Project::load(&path).unwrap();
    let saved = project
        .level_keys()
        .into_iter()
        .find_map(|key| project.level(key).filter(|level| level["iid"] == level_iid))
        .unwrap();
    let saved_layers = saved["layerInstances"].as_array().unwrap();
    let get_layer = |iid| {
        saved_layers
            .iter()
            .find(|layer| layer["iid"] == iid)
            .unwrap()
    };
    assert_eq!(get_layer(collision)["intGridCsv"][0], 1);
    assert!(
        get_layer(tiles)["gridTiles"]
            .as_array()
            .unwrap()
            .iter()
            .any(|tile| tile["px"] == json!([0, 0]) && tile["t"] == 0 && tile["f"] == 1)
    );
    let saved_entity = get_layer(entities)["entityInstances"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entity| entity["iid"] == item_iid)
        .unwrap();
    assert_eq!(saved_entity["defUid"], item_uid);
    assert_eq!(saved_entity["px"], json!([96, 80]));

    let mut client = Client::start(&path);
    client.initialize(PROTOCOL);
    client.initialized();
    assert_eq!(
        client.tool(
            "remove_entity",
            json!({
                "level_iid":level_iid,"layer_iid":entities,"entity_iid":item_iid
            })
        )["changed"],
        true
    );
    let removed = client.call("get_entity", read_item);
    assert_eq!(removed["isError"], true);
    assert!(
        removed["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains(item_iid)
    );
    assert_eq!(
        client.tool(
            "erase_tile",
            json!({
                "level_iid":level_iid,"layer_iid":tiles,"x":0,"y":0
            })
        )["changed"],
        true
    );
    client.close();
    assert_eq!(Project::load(&path).unwrap().json, project.json);
}

#[test]
fn reads_bounded_int_grid_regions_from_external_levels_and_sees_unsaved_edits() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("regions.ldtk");
    let mut project = Project::new();
    let key = project.level_keys()[0];
    project.resize_level(key, 1600, 1280, 0, 0).unwrap();
    project.add_layer("Actors", "Entities", 16).unwrap();
    project.add_layer("Terrain", "IntGrid", 16).unwrap();
    let definition = &mut project.json["defs"]["layers"][0];
    assert_eq!(definition["identifier"], "Terrain");
    definition["intGridValues"] = json!([{"value":257,"identifier":"Solid","color":"#FFFFFF"}]);
    project.set_external_levels(true).unwrap();
    project.save(&path).unwrap();
    let level = project.level(key).unwrap();
    let level_iid = &level["iid"];
    let terrain = &level["layerInstances"][0]["iid"];
    let actors = &level["layerInstances"][1]["iid"];

    let mut client = Client::start(&path);
    client.initialize(PROTOCOL);
    client.initialized();
    let tools = client.request("tools/list", json!({}));
    let region_tool = tools["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|tool| tool["name"] == "get_int_grid_region")
        .expect("the IntGrid region reader is discoverable");
    assert_eq!(region_tool["annotations"]["readOnlyHint"], true);
    assert_eq!(
        region_tool["inputSchema"]["required"],
        json!(["level_iid", "layer_iid", "x", "y", "width", "height"])
    );
    let region = |layer: &Value, x: i32, y: i32, width: i32, height: i32| json!({"level_iid":level_iid,"layer_iid":layer,"x":x,"y":y,"width":width,"height":height});
    let selection = region(terrain, 97, 78, 3, 2);
    assert_eq!(
        client.tool("get_int_grid_region", selection.clone()),
        json!({"x":97,"y":78,"width":3,"height":2,"values":[0,0,0,0,0,0]})
    );
    let full_page = client.tool("get_int_grid_region", region(terrain, 0, 0, 64, 64));
    assert_eq!(full_page["values"].as_array().unwrap().len(), 4096);
    for (args, message) in [
        (region(terrain, 0, 0, 0, 1), "Invalid argument: width"),
        (region(terrain, 0, 0, 65, 64), "4096"),
        (region(terrain, -1, 0, 2, 1), "outside"),
        (region(terrain, 99, 79, 2, 1), "outside"),
        (region(terrain, i32::MAX, i32::MAX, 2, 2), "outside"),
        (region(actors, 0, 0, 1, 1), "requires an IntGrid layer"),
    ] {
        let error = client.call("get_int_grid_region", args);
        assert_eq!(error["isError"], true);
        assert!(
            error["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains(message),
            "{error}"
        );
    }
    assert_eq!(client.tool("project_info", json!({}))["dirty"], false);
    assert_eq!(
        client.tool(
            "paint_int_grid_cells",
            json!({
                "level_iid":level_iid,"layer_iid":terrain,
                "cells":[{"x":98,"y":78,"value":257},{"x":99,"y":79,"value":257}]
            })
        )["changed_cells"],
        2
    );
    assert_eq!(
        client.tool("get_int_grid_region", selection.clone())["values"],
        json!([0, 257, 0, 0, 0, 257])
    );
    client.tool("reload_project", json!({"discard_changes":true}));
    assert_eq!(
        client.tool("get_int_grid_region", selection)["values"],
        json!([0, 0, 0, 0, 0, 0])
    );
    client.close();
}

#[test]
fn paints_int_grid_cells_atomically_and_matches_sequential_auto_layers() {
    let temp = tempfile::tempdir().unwrap();
    let source = sample_path("AutoLayers_3_Mosaic.ldtk");
    let path = temp.path().join("mosaic.ldtk");
    fs::copy(&source, &path).unwrap();

    let mut client = Client::start(&path);
    client.initialize(PROTOCOL);
    client.initialized();
    let tools = client.request("tools/list", json!({}));
    let tool = tools["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|tool| tool["name"] == "paint_int_grid_cells")
        .expect("discoverable IntGrid batch tool");
    let cells_schema = &tool["inputSchema"]["properties"]["cells"];
    assert_eq!(cells_schema["type"], "array");
    assert_eq!(
        cells_schema["items"]["required"],
        json!(["x", "y", "value"])
    );
    assert_eq!(cells_schema["items"]["additionalProperties"], false);

    let levels = client.tool("list_levels", json!({}));
    let level_iid = &levels["levels"][0]["iid"];
    let level = client.tool("get_level", json!({"level_iid":level_iid}));
    let layer_iid = |name: &str| {
        &level["layers"]
            .as_array()
            .unwrap()
            .iter()
            .find(|l| l["identifier"] == name)
            .unwrap()["iid"]
    };
    let walls = json!({"level_iid":level_iid,"layer_iid":layer_iid("Walls")});
    let background = json!({"level_iid":level_iid,"layer_iid":layer_iid("Background")});
    let batch = |cells| {
        let mut args = walls.clone();
        args["cells"] = cells;
        args
    };
    let before = client.tool("get_layer", walls.clone());
    let background_before = client.tool("get_layer", background.clone());
    let first = json!({"x":4,"y":4,"value":0});
    let second = json!({"x":5,"y":4,"value":0});
    for invalid in [
        json!({"x":5,"y":4,"value":0,"typo":true}),
        json!({"x":5,"y":4,"value":0.25}),
        json!({"x":23,"y":4,"value":0}),
        json!({"x":5,"y":4,"value":999}),
    ] {
        assert_eq!(
            client.call("paint_int_grid_cells", batch(json!([first, invalid])))["isError"],
            true
        );
    }
    assert_eq!(client.tool("project_info", json!({}))["dirty"], false);
    assert_eq!(client.tool("get_layer", walls.clone()), before);
    assert_eq!(
        client.tool("get_layer", background.clone()),
        background_before
    );

    let edits = batch(json!([first, {"x":4,"y":4,"value":1}, second, first]));
    assert_eq!(
        client.tool("paint_int_grid_cells", edits),
        json!({"changed":true,"changed_cells":2,"dirty":true})
    );
    let edited = client.tool("get_layer", walls.clone());
    let edited_background = client.tool("get_layer", background.clone());
    assert_ne!(edited["layer"]["intGridCsv"], before["layer"]["intGridCsv"]);
    assert_ne!(
        edited["layer"]["autoLayerTiles"],
        before["layer"]["autoLayerTiles"]
    );
    assert_ne!(
        edited_background["layer"]["autoLayerTiles"],
        background_before["layer"]["autoLayerTiles"]
    );
    assert_eq!(
        client.tool("paint_int_grid_cells", batch(json!([first, second]))),
        json!({"changed":false,"changed_cells":0,"dirty":true})
    );
    assert_eq!(fs::read(&path).unwrap(), fs::read(&source).unwrap());
    assert_eq!(client.tool("save_project", json!({}))["saved"], true);
    client.close();

    let mut reopened = Client::start(&path);
    reopened.initialize(PROTOCOL);
    reopened.initialized();
    assert_eq!(reopened.tool("get_layer", walls.clone()), edited);
    assert_eq!(
        reopened.tool("get_layer", background.clone()),
        edited_background
    );
    reopened.close();

    let mut sequential = Client::start(&source);
    sequential.initialize(PROTOCOL);
    sequential.initialized();
    for cell in [first, second] {
        let mut args = walls.clone();
        args.as_object_mut()
            .unwrap()
            .extend(cell.as_object().unwrap().clone());
        assert_eq!(sequential.tool("paint_int_grid", args)["changed"], true);
    }
    assert_eq!(sequential.tool("get_layer", walls), edited);
    assert_eq!(sequential.tool("get_layer", background), edited_background);
    sequential.close();
}

#[test]
fn batches_manual_tile_paint_and_erase_with_sequential_results() {
    let temp = tempfile::tempdir().unwrap();
    let source = sample_path("Typical_TopDown_example.ldtk");
    let mut project: Value = serde_json::from_slice(&fs::read(source).unwrap()).unwrap();
    let level = &mut project["levels"][0];
    let layer = level["layerInstances"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|layer| layer["__type"] == "Tiles")
        .unwrap();
    let layer_iid = layer["iid"].clone();
    let tiles = layer["gridTiles"].as_array_mut().unwrap();
    let mut stacked = tiles
        .iter()
        .find(|tile| tile["px"] == json!([32, 0]))
        .unwrap()
        .clone();
    stacked["f"] = json!(1);
    tiles.push(stacked);
    let target = json!({"level_iid":level["iid"],"layer_iid":layer_iid});
    let bytes = serde_json::to_vec(&project).unwrap();
    let start = |name| {
        let path = temp.path().join(name);
        fs::write(&path, &bytes).unwrap();
        let mut client = Client::start(&path);
        client.initialize(PROTOCOL);
        client.initialized();
        (client, path)
    };
    let (mut batch, path) = start("batch.ldtk");
    let (mut sequential, _) = start("sequential.ldtk");
    let tools = batch.request("tools/list", json!({}));
    let tools = tools["result"]["tools"].as_array().unwrap();
    for name in ["paint_tile_cells", "erase_tile_cells"] {
        let tool = tools.iter().find(|tool| tool["name"] == name).expect(name);
        assert_eq!(tool["inputSchema"]["properties"]["cells"]["type"], "array");
    }
    for name in ["paint_tile", "paint_tile_cells"] {
        let tool = tools.iter().find(|tool| tool["name"] == name).expect(name);
        let properties = &tool["inputSchema"]["properties"];
        let fields = if name == "paint_tile" {
            properties
        } else {
            &properties["cells"]["items"]["properties"]
        };
        for field in ["tile_id", "src_x", "src_y", "flips"] {
            assert_eq!(fields[field]["minimum"], 0, "{name}.{field}");
        }
        assert_eq!(fields["flips"]["maximum"], 3, "{name}.flips");
    }
    let batch_args = |cells| {
        let mut args = target.clone();
        args["cells"] = cells;
        args
    };
    let initial = batch.tool("get_layer", target.clone());
    let first = json!({"x":0,"y":0,"tile_id":0,"src_x":0,"src_y":0,"flips":1});
    let second = json!({"x":1,"y":0,"tile_id":1,"src_x":16,"src_y":0,"flips":2});
    let mut wrong_atlas = second.clone();
    wrong_atlas["src_x"] = json!(0);
    let mut wrong_flip = second.clone();
    wrong_flip["flips"] = json!(4);
    for invalid in [wrong_atlas, wrong_flip] {
        assert_eq!(
            batch.call("paint_tile_cells", batch_args(json!([first, invalid])))["isError"],
            true
        );
    }
    let erase = json!({"x":2,"y":0});
    let error = batch.call(
        "erase_tile_cells",
        batch_args(json!([erase, {"x":32,"y":0}])),
    );
    assert_eq!(error["isError"], true);
    assert!(
        error["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("cells[1]")
    );
    assert_eq!(batch.tool("project_info", json!({}))["dirty"], false);
    assert_eq!(batch.tool("get_layer", target.clone()), initial);

    let mut last = first.clone();
    last["flips"] = json!(3);
    let paint = [first, second, last];
    assert_eq!(
        batch.tool("paint_tile_cells", batch_args(json!(paint))),
        json!({"changed":true,"changed_cells":2,"dirty":true})
    );
    let mut sequential_call = |name, edits: &[Value]| {
        for cell in edits {
            let mut args = target.clone();
            args.as_object_mut()
                .unwrap()
                .extend(cell.as_object().unwrap().clone());
            assert_eq!(sequential.tool(name, args)["changed"], true);
        }
        sequential.tool("get_layer", target.clone())
    };
    let after_paint = batch.tool("get_layer", target.clone());
    assert_eq!(after_paint, sequential_call("paint_tile", &paint));
    let erases = [erase, json!({"x":1,"y":0})];
    assert_eq!(
        batch.tool(
            "erase_tile_cells",
            batch_args(json!([erases[0], erases[1], erases[0]]))
        ),
        json!({"changed":true,"changed_cells":2,"dirty":true})
    );
    let after_erase = batch.tool("get_layer", target.clone());
    assert_eq!(after_erase, sequential_call("erase_tile", &erases));
    assert_eq!(
        batch.tool("erase_tile_cells", batch_args(json!(erases))),
        json!({"changed":false,"changed_cells":0,"dirty":true})
    );
    assert_eq!(fs::read(&path).unwrap(), bytes);
    assert_eq!(batch.tool("save_project", json!({}))["saved"], true);
    batch.close();
    sequential.close();

    let mut reopened = Client::start(&path);
    reopened.initialize(PROTOCOL);
    reopened.initialized();
    assert_eq!(reopened.tool("get_layer", target), after_erase);
    reopened.close();
}

#[test]
fn entity_edits_use_level_coordinates_on_offset_layers() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("Map.ldtk");
    let mut project = Project::new();
    let key = project.level_keys()[0];
    let layer = project.add_layer("Actors", "Entities", 16).unwrap();
    let entity = project.add_entity_def("Actor", 16, 16).unwrap();
    project.layer_mut(key, 0).unwrap()["pxOffsetX"] = json!(-8);
    project.layer_mut(key, 0).unwrap()["pxOffsetY"] = json!(8);
    project
        .update_layer_properties(layer, &json!({"pxOffsetX":24,"pxOffsetY":-16}))
        .unwrap();
    project.set_external_levels(true).unwrap();
    project.save(&path).unwrap();
    let target = json!({"level_iid":project.level(key).unwrap()["iid"], "layer_iid":project.layer(key, 0).unwrap()["iid"]});
    let args = |extra: Value| {
        let mut args = target.clone();
        args.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        args
    };

    let mut client = Client::start(&path);
    client.initialize(PROTOCOL);
    client.initialized();
    let initial = client.tool("get_layer", target.clone());
    assert_eq!(initial["layer"]["__pxTotalOffsetX"], 16);
    assert_eq!(initial["layer"]["__pxTotalOffsetY"], -8);
    let result = client.tool("add_entity", args(json!({"def_uid":entity,"x":12,"y":20})));
    let iid = &result["entity_iid"];
    assert!(iid.is_string());
    let read = json!({"entity_iid":iid});
    let added = client.tool("get_entity", read.clone());
    assert_eq!(
        added,
        json!({
            "entity":client.tool("get_layer", target.clone())["layer"]["entityInstances"][0],
            "level_iid":target["level_iid"],"layer_iid":target["layer_iid"],
            "layer_offset_px":[16,-8]
        })
    );
    assert_eq!(added["entity"]["px"], json!([-4, 28]));
    let destination = args(json!({"entity_iid":iid,"x":50,"y":40}));
    assert_eq!(
        client.tool("move_entity", destination.clone())["changed"],
        true
    );
    assert_eq!(
        client.tool("get_entity", read.clone())["entity"]["px"],
        json!([34, 48])
    );
    assert_eq!(client.tool("save_project", json!({}))["saved"], true);
    client.close();

    let mut reopened = Client::start(&path);
    reopened.initialize(PROTOCOL);
    reopened.initialized();
    let after_save = reopened.tool("get_layer", target.clone());
    let saved = &after_save["layer"]["entityInstances"][0];
    assert_eq!(&saved["iid"], iid);
    assert_eq!(saved["px"], json!([34, 48]));
    assert_eq!(reopened.tool("get_entity", read)["entity"], *saved);
    assert_eq!(
        reopened.tool("move_entity", destination),
        json!({"changed":false,"dirty":false})
    );
    assert_eq!(
        reopened.call("move_entity", args(json!({"entity_iid":iid,"x":-1,"y":40})))["isError"],
        true
    );
    assert_eq!(reopened.tool("get_layer", target), after_save);
    assert_eq!(reopened.tool("save_project", json!({}))["saved"], false);
    reopened.close();
}

#[test]
fn unavailable_artwork_keeps_mcp_usable_and_watches_its_recovery() {
    let temp = tempfile::tempdir().unwrap();
    let path = copy_external_project(temp.path());
    let external_path = path.with_extension("").join("World_Level_0.ldtkl");
    let artwork = temp.path().join("unavailable.png");
    fs::create_dir(&artwork).unwrap();
    let mut root: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    root["levels"][0]["bgRelPath"] = json!("unavailable.png");
    fs::write(&path, serde_json::to_vec(&root).unwrap()).unwrap();
    let mut external: Value = serde_json::from_slice(&fs::read(&external_path).unwrap()).unwrap();
    external["bgRelPath"] = json!("unavailable.png");
    fs::write(&external_path, serde_json::to_vec(&external).unwrap()).unwrap();
    let level_iid = &root["levels"][0]["iid"];
    let layer_iid = &external["layerInstances"][0]["iid"];
    let target = json!({"level_iid":level_iid,"layer_iid":layer_iid});
    let paint =
        |value| json!({"level_iid":level_iid,"layer_iid":layer_iid,"x":0,"y":0,"value":value});

    let mut client = Client::start(&path);
    client.initialize(PROTOCOL);
    client.initialized();
    assert_eq!(
        client.tool("get_layer", target.clone())["layer"]["intGridCsv"][0],
        0
    );
    assert_eq!(client.tool("paint_int_grid", paint(1))["changed"], true);
    assert_eq!(
        client.tool("save_project", json!({})),
        json!({"saved":true,"dirty":false})
    );

    let mut level_bytes = fs::read(&external_path).unwrap();
    level_bytes.push(b'\n');
    fs::write(&external_path, &level_bytes).unwrap();
    assert_eq!(client.tool("paint_int_grid", paint(0))["changed"], true);
    let conflict = client.call("save_project", json!({}));
    assert_eq!(conflict["isError"], true, "{conflict}");
    assert!(
        conflict["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("World_Level_0.ldtkl")
    );
    assert_eq!(fs::read(&external_path).unwrap(), level_bytes);
    client.tool("reload_project", json!({"discard_changes":true}));
    assert_eq!(
        client.tool("get_layer", target)["layer"]["intGridCsv"][0],
        1
    );

    fs::remove_dir(&artwork).unwrap();
    fs::write(&artwork, b"restored artwork").unwrap();
    assert_eq!(client.tool("paint_int_grid", paint(0))["changed"], true);
    let conflict = client.call("save_project", json!({}));
    assert_eq!(conflict["isError"], true, "{conflict}");
    assert!(
        conflict["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("unavailable.png")
    );
    assert_eq!(fs::read(&external_path).unwrap(), level_bytes);
    assert_eq!(client.tool("project_info", json!({}))["dirty"], true);
    client.close();
}

#[test]
fn save_detects_changes_to_root_external_levels_and_watched_assets() {
    let temp = tempfile::tempdir().unwrap();
    let path = copy_external_project(temp.path());
    let external_path = path.with_extension("").join("World_Level_0.ldtkl");
    let asset = temp.path().join("watched.png");
    fs::write(&asset, vec![0; 128 * 1024 + 1]).unwrap();
    let mut root: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    root["levels"][0]["bgRelPath"] = json!("watched.png");
    fs::write(&path, serde_json::to_vec(&root).unwrap()).unwrap();
    let external: Value = serde_json::from_slice(&fs::read(&external_path).unwrap()).unwrap();
    let level_iid = root["levels"][0]["iid"].as_str().unwrap();
    let layer_iid = external["layerInstances"][0]["iid"].as_str().unwrap();
    let paint = json!({"level_iid":level_iid,"layer_iid":layer_iid,"x":0,"y":0,"value":1});
    let inspect = json!({"level_iid":level_iid,"layer_iid":layer_iid});

    let mut client = Client::start(&path);
    client.initialize(PROTOCOL);
    client.initialized();
    for changed in [&path, &external_path, &asset] {
        assert_eq!(
            client.tool("paint_int_grid", paint.clone())["changed"],
            true
        );
        let mut bytes = fs::read(changed).unwrap();
        if changed == &asset {
            *bytes.last_mut().unwrap() = 1;
        } else {
            bytes.push(b'\n');
        }
        fs::write(changed, &bytes).unwrap();
        let root_before = fs::read(&path).unwrap();
        let level_before = fs::read(&external_path).unwrap();
        let conflict = client.call("save_project", json!({}));
        assert_eq!(conflict["isError"], true, "{conflict}");
        assert!(
            conflict["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains(changed.file_name().unwrap().to_str().unwrap())
        );
        assert_eq!(fs::read(&path).unwrap(), root_before);
        assert_eq!(fs::read(&external_path).unwrap(), level_before);
        assert_eq!(
            client.tool("get_layer", inspect.clone())["layer"]["intGridCsv"][0],
            1
        );
        assert_eq!(client.call("reload_project", json!({}))["isError"], true);
        assert_eq!(
            client.tool("reload_project", json!({"discard_changes":true}))["dirty"],
            false
        );
        assert_eq!(
            client.tool("get_layer", inspect.clone())["layer"]["intGridCsv"][0],
            0
        );
    }
    assert_eq!(client.tool("paint_int_grid", paint)["changed"], true);
    let verified_artwork = fs::read(&asset).unwrap();
    fs::remove_file(&asset).unwrap();
    fs::create_dir(&asset).unwrap();
    let conflict = client.call("save_project", json!({}));
    assert_eq!(conflict["isError"], true, "{conflict}");
    assert!(
        conflict["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("watched.png")
    );
    assert_eq!(client.tool("project_info", json!({}))["dirty"], true);
    fs::remove_dir(&asset).unwrap();
    fs::write(&asset, verified_artwork).unwrap();
    assert_eq!(client.tool("save_project", json!({}))["saved"], true);
    client.close();
    let saved: Value = serde_json::from_slice(&fs::read(external_path).unwrap()).unwrap();
    assert_eq!(saved["layerInstances"][0]["intGridCsv"][0], 1);
}

#[test]
fn refuses_to_replace_an_unrelated_file_at_a_normalized_external_level_path() {
    for indexed in [false, true] {
        check_external_path_collision(indexed);
    }
}

fn check_external_path_collision(indexed: bool) {
    let temp = tempfile::tempdir().unwrap();
    let path = copy_external_project(temp.path());
    let normalized = path.with_extension("").join("World_Level_0.ldtkl");
    let source = normalized.with_file_name("legacy name.ldtkl");
    fs::rename(&normalized, &source).unwrap();
    let normalized = if indexed {
        normalized.with_file_name("0000-World_Level_0.ldtkl")
    } else {
        normalized
    };
    let unrelated = b"Unrelated file at the default external level path";
    fs::write(&normalized, unrelated).unwrap();
    let mut root: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    if indexed {
        root["flags"]
            .as_array_mut()
            .unwrap()
            .push(json!("PrependIndexToLevelFileNames"));
    }
    root["levels"][0]["externalRelPath"] = json!("SeparateLevelFiles/legacy name.ldtkl");
    let root_bytes = serde_json::to_vec(&root).unwrap();
    fs::write(&path, &root_bytes).unwrap();
    let source_bytes = fs::read(&source).unwrap();
    let external: Value = serde_json::from_slice(&source_bytes).unwrap();
    let target = json!({
        "level_iid":root["levels"][0]["iid"], "layer_iid":external["layerInstances"][0]["iid"]
    });
    let mut client = Client::start(&path);
    client.initialize(PROTOCOL);
    client.initialized();
    let mut paint = target.clone();
    paint["x"] = json!(0);
    paint["y"] = json!(0);
    paint["value"] = json!(1);
    assert_eq!(client.tool("paint_int_grid", paint)["changed"], true);
    let conflict = client.call("save_project", json!({}));
    assert_eq!(conflict["isError"], true);
    assert!(
        conflict["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains(normalized.file_name().unwrap().to_str().unwrap())
    );
    assert_eq!(fs::read(&normalized).unwrap(), unrelated);
    assert_eq!(fs::read(&source).unwrap(), source_bytes);
    assert_eq!(fs::read(&path).unwrap(), root_bytes);
    assert_eq!(client.tool("project_info", json!({}))["dirty"], true);
    assert_eq!(
        client.tool("get_layer", target.clone())["layer"]["intGridCsv"][0],
        1
    );

    fs::remove_file(&normalized).unwrap();
    assert_eq!(
        client.tool("save_project", json!({})),
        json!({"saved":true,"dirty":false})
    );
    assert_eq!(
        client.tool("get_layer", target)["layer"]["intGridCsv"][0],
        1
    );
    client.close();
    let saved: Value = serde_json::from_slice(&fs::read(&normalized).unwrap()).unwrap();
    assert_eq!(saved["layerInstances"][0]["intGridCsv"][0], 1);
    let root: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(
        root["levels"][0]["externalRelPath"],
        format!(
            "SeparateLevelFiles/{}",
            normalized.file_name().unwrap().to_str().unwrap()
        )
    );
}
#[test]
fn definitions_and_conversion_preserve_ids_fields_and_references_across_external_levels() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("definitions.ldtk");
    let mut p = Project::new();
    let first = p.level_keys()[0];
    let second = p.add_level(None, "Second", 96, 96).unwrap();
    p.add_layer("Actors", "Entities", 16).unwrap();
    let old = p.add_entity_def("Legacy", 16, 16).unwrap();
    p.add_field_definition(Some(old), "Name", "String", false)
        .unwrap();
    let link = p
        .add_field_definition(Some(old), "Link", "EntityRef", false)
        .unwrap();
    p.add_entity(first, 0, old, 16, 32).unwrap();
    p.add_entity(first, 0, old, 48, 32).unwrap();
    p.add_entity(second, 0, old, 48, 32).unwrap();
    p.set_external_levels(true).unwrap();
    p.save(&path).unwrap();
    let level = &p.level(first).unwrap()["iid"];
    let layer = &p.layer(first, 0).unwrap()["iid"];
    let iid = &p.layer(first, 0).unwrap()["entityInstances"][0]["iid"];
    let other = &p.layer(second, 0).unwrap()["entityInstances"][0]["iid"];
    let mut c = Client::start(&path);
    c.initialize(PROTOCOL);
    c.initialized();
    let read = json!({"entity_iid":iid});
    let convert =
        |uid: &Value| json!({"level_iid":level,"layer_iid":layer,"entity_iid":iid,"def_uid":uid});
    let create = json!({"identifier":"Device","width":32,"height":16,"properties":{"pivotX":0.5,"color":"#aabbcc"}});
    let uid = c.tool("add_entity_definition", create.clone())["def_uid"].clone();
    assert_eq!(c.call("add_entity_definition", create)["isError"], true);
    c.tool(
        "set_entity_fields",
        json!({"level_iid":level,"layer_iid":layer,"entity_iid":iid,"fields":{"Name":"stable"}}),
    );
    c.tool("set_entity_fields",json!({"level_iid":p.level(second).unwrap()["iid"],"layer_iid":p.layer(second,0).unwrap()["iid"],"entity_iid":other,"fields":{"Link":iid}}));
    let expected =
        json!({"checks":{"expected_fields":[{"entity_iid":iid,"fields":{"Name":"stable"}}]}});
    assert_eq!(c.tool("validate_project", expected.clone())["valid"], true);
    let before = c.tool("get_entity", read.clone());
    assert_eq!(c.call("convert_entity", convert(&uid))["isError"], true);
    let name = c.tool(
        "add_field_definition",
        json!({"def_uid":uid,"identifier":"Name","type":"String"}),
    )["field_uid"]
        .clone();
    // Inbound OnlySame must block a conversion even after the fields match.
    assert_eq!(c.call("convert_entity", convert(&uid))["isError"], true);
    assert_eq!(c.tool("get_entity", read.clone()), before);
    c.tool(
        "update_field_definition",
        json!({"field_uid":link,"properties":{"allowedRefs":"Any"}}),
    );
    let e = c.tool(
        "add_enum_definition",
        json!({"identifier":"Skill","values":["Jump","Dash"],"colors":{"Dash":65535}}),
    )["enum_uid"]
        .clone();
    let defs = c.tool("get_definitions", json!({}));
    let mut field = json!({"def_uid":uid,"identifier":"Type","type":"LocalEnum.Skill","default":"Typo","properties":{"editorDisplayMode":"ValueOnly","editorAlwaysShow":true}});
    assert_eq!(
        c.call("add_field_definition", field.clone())["isError"],
        true
    );
    assert_eq!(c.tool("get_definitions", json!({})), defs);
    field["default"] = json!("Jump");
    let skill = c.tool("add_field_definition", field)["field_uid"].clone();
    let mut args = convert(&uid);
    args["fields"] = json!({"Type":"Dash"});
    assert_eq!(c.tool("convert_entity", args)["entity_iid"], *iid);
    c.tool(
        "update_enum_definition",
        json!({"enum_uid":e,"values":["Jump","Dash","Hook"]}),
    );
    c.tool(
        "rename_enum_value",
        json!({"enum_uid":e,"old":"Dash","new":"Run"}),
    );
    assert_eq!(
        c.call(
            "update_enum_definition",
            json!({"enum_uid":e,"values":["Jump"]})
        )["isError"],
        true
    );
    c.tool(
        "update_enum_definition",
        json!({"enum_uid":e,"identifier":"Ability"}),
    );
    c.tool(
        "update_entity_definition",
        json!({"def_uid":uid,"properties":{"identifier":"Machine","width":48}}),
    );
    c.tool(
        "update_field_definition",
        json!({"field_uid":name,"properties":{"identifier":"Code"}}),
    );
    assert_eq!(
        c.tool("validate_project", expected)["issues"][0]["code"],
        "unexpected_value"
    );
    c.tool("save_project", json!({"validate":true}));
    c.tool("reload_project", json!({}));
    let defs = c.tool("get_definitions", json!({}));
    let options = &defs["enums"][0]["values"];
    assert_eq!(options[1]["id"], "Run");
    assert_eq!(options[1]["color"], 65535);
    assert_eq!(options[2]["id"], "Hook");
    let after = c.tool("get_entity", read.clone());
    let obj = &after["entity"];
    assert_eq!(obj["px"], before["entity"]["px"]);
    assert_eq!(obj["__identifier"], "Machine");
    assert_eq!(obj["width"], 48);
    assert_eq!(obj["__pivot"][0], 0.5);
    assert_eq!(obj["fieldInstances"][0]["__identifier"], "Code");
    assert_eq!(obj["fieldInstances"][0]["__value"], "stable");
    assert_eq!(obj["fieldInstances"][1]["__type"], "LocalEnum.Ability");
    assert_eq!(obj["fieldInstances"][1]["__value"], "Run");
    assert_eq!(
        c.tool("get_layer", json!({"level_iid":level,"layer_iid":layer}))["layer"]["entityInstances"]
            [0]["iid"],
        *iid
    );
    let referring = c.tool("get_entity", json!({"entity_iid":other}));
    assert_eq!(
        referring["entity"]["fieldInstances"][1]["__value"]["entityIid"],
        *iid
    );
    assert_eq!(c.tool("validate_project", json!({}))["valid"], true);
    for (tool, args) in [
        ("remove_enum_definition", json!({"enum_uid":e})),
        ("remove_field_definition", json!({"field_uid":skill})),
        ("remove_entity_definition", json!({"def_uid":uid})),
        (
            "update_entity_definition",
            json!({"def_uid":uid,"properties":{"fieldDefs":[]}}),
        ),
        (
            "update_field_definition",
            json!({"field_uid":skill,"properties":{"type":"Int"}}),
        ),
        (
            "update_field_definition",
            json!({"field_uid":skill,"properties":{"editorDisplayMode":"TYPO"}}),
        ),
        (
            "update_entity_definition",
            json!({"def_uid":uid,"properties":{"width":0}}),
        ),
        (
            "update_entity_definition",
            json!({"def_uid":uid,"properties":{"pivotX":2}}),
        ),
        (
            "add_enum_definition",
            json!({"identifier":"Other","values":["a","a"]}),
        ),
    ] {
        assert_eq!(c.call(tool, args)["isError"], true, "{tool}");
    }
    assert_eq!(c.tool("project_info", json!({}))["dirty"], false);
    let mut revert = convert(&json!(old));
    revert["allow_field_loss"] = json!(true);
    c.tool("convert_entity", revert);
    c.tool("remove_field_definition", json!({"field_uid":skill}));
    c.tool("remove_enum_definition", json!({"enum_uid":e}));
    c.tool("remove_entity_definition", json!({"def_uid":uid}));
    assert_eq!(
        c.tool("get_entity", read)["entity"]["__identifier"],
        "Legacy"
    );
    c.close();
}

#[test]
fn batch_and_preflight_are_atomic_across_levels_and_preserve_unsaved_work() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("batch.ldtk");
    let mut p = Project::new();
    let first = p.level_keys()[0];
    let second = p.add_level(None, "Second", 96, 96).unwrap();
    p.add_layer("Actors", "Entities", 16).unwrap();
    p.set_external_levels(true).unwrap();
    p.save(&path).unwrap();
    let disk = fs::read(&path).unwrap();
    let mut c = Client::start(&path);
    c.initialize(PROTOCOL);
    c.initialized();
    let zone=c.tool("add_entity_definition",json!({"identifier":"Zone","width":16,"height":16,"properties":{"resizableX":true,"pivotX":0,"pivotY":0}}))["def_uid"].clone();
    c.tool(
        "add_field_definition",
        json!({"def_uid":zone,"identifier":"Key","type":"String"}),
    );
    c.tool(
        "add_field_definition",
        json!({"identifier":"Area","type":"String"}),
    );
    for (level, area) in [(first, "east"), (second, "west")] {
        c.tool(
            "set_level_fields",
            json!({"level_iid":p.level(level).unwrap()["iid"],"fields":{"Area":area}}),
        );
    }
    let add = |level, x: i32, name: &str| {
        json!({"tool":"add_entity","arguments":{
            "level_iid":p.level(level).unwrap()["iid"],"layer_iid":p.layer(level,0).unwrap()["iid"],
            "x":x,"y":16,"def_uid":zone,"fields":{"Key":name}
        }})
    };
    let checks = json!({"unique_fields":["Key"],"group_by_level_field":"Area","grid_aligned":["Zone"],"non_overlapping":["Zone"]});
    let batch = json!({"operations":[add(first,16,"same"),add(first,32,"next"),add(second,16,"same")],"checks":checks});
    let placed = c.tool("edit_entities", batch);
    let id = &placed["results"][0]["entity_iid"];
    let read = json!({"entity_iid":id});
    let original = c.tool("get_entity", read.clone());
    assert_eq!(original["entity"]["fieldInstances"][0]["__value"], "same");
    assert_eq!(
        c.tool(
            "validate_project",
            json!({"checks":{"unique_fields":["Key"]}})
        )["valid"],
        false
    );
    assert_eq!(
        c.tool("validate_project", json!({"checks":checks}))["valid"],
        true
    );
    let change = json!({"tool":"set_entity_fields","arguments":{"level_iid":original["level_iid"],"layer_iid":original["layer_iid"],"entity_iid":id,"fields":{"Key":"rollback"}}});
    let mut invalid = add(second, 48, "broken");
    invalid["arguments"]["fields"] = json!({"NoSuchField":1});
    for args in [
        json!({"operations":[]}),
        json!({"operations":[change,{"tool":"save_project","arguments":{}}]}),
        json!({"operations":[change,add(first,64,"test"),invalid]}),
        json!({"operations":[change,add(first,16,"overlap")],"checks":checks}),
        json!({"operations":[change,add(first,65,"misaligned")],"checks":checks}),
        json!({"operations":[change,add(first,64,"next")],"checks":checks}),
    ] {
        let err = c.call("edit_entities", args);
        assert_eq!(err["isError"], true, "{err}");
        assert_eq!(c.tool("get_entity", read.clone()), original);
        assert_eq!(
            c.tool(
                "get_layer",
                json!({"level_iid":original["level_iid"],"layer_iid":original["layer_iid"]})
            )["layer"]["entityInstances"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
    }
    assert_eq!(c.tool("project_info", json!({}))["dirty"], true);
    let extra = c.tool("add_entity", add(first, 17, "next")["arguments"].clone());
    let report = c.tool("validate_project", json!({"checks":checks}));
    for code in ["overlap", "duplicate_value", "grid_alignment"] {
        assert!(
            report["issues"]
                .as_array()
                .unwrap()
                .iter()
                .any(|i| i["code"] == code && i["entity_iid"] == extra["entity_iid"]),
            "{report}"
        );
    }
    assert_eq!(
        c.call("save_project", json!({"checks":checks}))["isError"],
        true
    );
    assert_eq!(fs::read(&path).unwrap(), disk);
    c.tool("remove_entity",json!({"level_iid":original["level_iid"],"layer_iid":original["layer_iid"],"entity_iid":extra["entity_iid"]}));
    c.tool("save_project", json!({"checks":checks}));
    c.tool("reload_project", json!({}));
    assert_eq!(c.tool("get_entity", read.clone()), original);
    assert_eq!(
        c.call("edit_entities", json!({"operations":[change,invalid]}))["isError"],
        true
    );
    assert_eq!(c.tool("project_info", json!({}))["dirty"], false);
    c.close();
}
