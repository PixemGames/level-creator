//! Local transport for clients that follow the desktop editor's saved project.
use std::{
    fs,
    io::{self, BufRead, BufReader, Write},
    net::Shutdown,
    path::{Path, PathBuf},
    sync::{
        Arc, OnceLock, Weak,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Duration,
};

#[cfg(unix)]
use std::os::unix::{
    fs::DirBuilderExt,
    net::{UnixListener, UnixStream},
};
#[cfg(windows)]
use uds_windows::{UnixListener, UnixStream};

fn socket_path(settings: Option<&Path>) -> io::Result<PathBuf> {
    let settings = settings.ok_or_else(|| io::Error::other("Missing settings directory"))?;
    Ok(settings.with_file_name("mcp").join("editor.sock"))
}

pub(crate) struct EditorServer {
    project: Arc<OnceLock<PathBuf>>,
    stopping: Arc<AtomicBool>,
    worker: Option<thread::JoinHandle<()>>,
}

impl EditorServer {
    pub(crate) fn start(settings: Option<&Path>, project: Option<&Path>) -> io::Result<Self> {
        let socket = socket_path(settings)?;
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        builder.mode(0o700);
        builder.recursive(true).create(socket.parent().unwrap())?;
        // Only the editor owning the profile lock may replace a stale socket.
        let lock = fs::File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(socket.with_extension("lock"))?;
        lock.try_lock()?;
        if let Err(err) = fs::remove_file(&socket)
            && err.kind() != io::ErrorKind::NotFound
        {
            return Err(err);
        }
        let listener = UnixListener::bind(&socket)?;
        listener.set_nonblocking(true)?;
        let stopping = Arc::new(AtomicBool::new(false));
        let stop = stopping.clone();
        let project = Arc::new(
            project
                .map(|p| OnceLock::from(p.to_owned()))
                .unwrap_or_default(),
        );
        let path = project.clone();
        let worker = thread::Builder::new()
            .name("mcp-editor".into())
            .spawn(move || {
                let _lock = lock;
                listen(listener, &path, &stop);
                let _ = fs::remove_file(socket);
            })?;
        Ok(Self {
            project,
            stopping,
            worker: Some(worker),
        })
    }

    // A client may connect on the home screen. Once bound, its requests must
    // never silently target a different project.
    pub(crate) fn bind_project(&self, project: Option<&Path>) -> bool {
        match project {
            Some(path) => self.project.get_or_init(|| path.to_owned()) == path,
            None => self.project.get().is_none(),
        }
    }

    pub(crate) fn running(&self) -> bool {
        self.worker
            .as_ref()
            .is_some_and(|worker| !worker.is_finished())
    }
}

impl Drop for EditorServer {
    fn drop(&mut self) {
        self.stopping.store(true, Ordering::Release);
        if let Some(worker) = self.worker.take() {
            worker.thread().unpark();
            let _ = worker.join();
        }
    }
}

fn listen(listener: UnixListener, path: &Arc<OnceLock<PathBuf>>, stop: &Arc<AtomicBool>) {
    let mut clients: Vec<Weak<UnixStream>> = Vec::new();
    while !stop.load(Ordering::Acquire) {
        let stream = match listener.accept() {
            Ok((stream, _)) => stream,
            Err(err) if err.kind() == io::ErrorKind::WouldBlock => {
                thread::park_timeout(Duration::from_millis(100));
                continue;
            }
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        };
        if stream.set_nonblocking(false).is_err() {
            continue;
        }
        let stream = Arc::new(stream);
        clients.retain(|client| client.strong_count() != 0);
        clients.push(Arc::downgrade(&stream));
        let path = path.clone();
        let stop = stop.clone();
        let _ = thread::Builder::new()
            .name("mcp-session".into())
            .spawn(move || {
                let _ = super::serve(
                    super::ProjectSource::Editor(&path),
                    BufReader::new(&*stream),
                    &*stream,
                    || stop.load(Ordering::Acquire),
                );
            });
    }
    for stream in clients.into_iter().filter_map(|client| client.upgrade()) {
        let _ = stream.shutdown(Shutdown::Both);
    }
}

// Flush each available chunk before blocking again. A bulk pipe/socket copy
// can hold a pipe lock while the client waits for the reply to its request.
fn forward(mut input: impl BufRead, mut output: impl Write) -> io::Result<()> {
    loop {
        let chunk = input.fill_buf()?;
        if chunk.is_empty() {
            return Ok(());
        }
        output.write_all(chunk)?;
        output.flush()?;
        let len = chunk.len();
        input.consume(len);
    }
}

pub(super) fn connect_stdio(settings: Option<&Path>) -> Result<(), Box<dyn std::error::Error>> {
    let socket = UnixStream::connect(socket_path(settings)?)
        .map_err(|err| format!("Enable the MCP server in Level Creator first. {err}"))?;
    let mut writer = socket.try_clone()?;
    // Reading stdin can block indefinitely. The main thread exits as soon as the editor disconnects.
    thread::Builder::new()
        .name("mcp-stdin".into())
        .spawn(move || {
            let _ = forward(io::stdin().lock(), &mut writer);
            let _ = writer.shutdown(Shutdown::Write);
        })?;
    forward(BufReader::new(socket), io::stdout().lock())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    #[test]
    fn editor_client_can_connect_before_open_and_is_disconnected_when_the_server_stops() {
        let dir = tempfile::tempdir().unwrap();
        let settings = dir.path().join("settings.json");
        let socket = socket_path(Some(&settings)).unwrap();
        let server = EditorServer::start(Some(&settings), None).unwrap();
        assert!(EditorServer::start(Some(&settings), None).is_err());
        let stream = UnixStream::connect(&socket).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut client = BufReader::new(stream);
        let request = |client: &mut BufReader<UnixStream>, method: &str, params: Value| {
            writeln!(
                client.get_mut(),
                "{}",
                json!({"jsonrpc":"2.0","method":method,"params":params,"id":1})
            )
            .unwrap();
            let mut line = String::new();
            client.read_line(&mut line).unwrap();
            serde_json::from_str::<Value>(&line).unwrap()["result"].take()
        };
        let init = request(
            &mut client,
            "initialize",
            json!({
                "protocolVersion":"2025-11-25", "capabilities":{}, "clientInfo":{"name":"test","version":"1"}
            }),
        );
        assert_eq!(init["serverInfo"]["name"], "level-creator");
        writeln!(
            client.get_mut(),
            "{}",
            json!({"jsonrpc":"2.0","method":"notifications/initialized"})
        )
        .unwrap();
        let list = request(&mut client, "tools/list", json!({}));
        assert!(
            list["tools"]
                .as_array()
                .unwrap()
                .iter()
                .any(|tool| tool["name"] == "project_info")
        );
        let info = json!({"name":"project_info"});
        assert_eq!(
            request(&mut client, "tools/call", info.clone())["isError"],
            true
        );

        let path = dir.path().join("Map One.ldtk");
        let project = ldtk_core::Project::new();
        assert!(server.bind_project(Some(&path)));
        // A temporarily unavailable file must not take down the connection.
        assert_eq!(
            request(&mut client, "tools/call", info.clone())["isError"],
            true
        );
        fs::write(&path, project.json.to_string()).unwrap();
        let result = request(&mut client, "tools/call", info);
        assert_eq!(result["structuredContent"]["iid"], project.json["iid"]);
        assert!(!server.bind_project(Some(&dir.path().join("Map Two.ldtk"))));
        assert!(!server.bind_project(None));
        drop(server);
        assert_eq!(client.read_line(&mut String::new()).unwrap(), 0);
        assert!(UnixStream::connect(&socket).is_err());
        let restarted = EditorServer::start(Some(&settings), Some(&path)).unwrap();
        assert!(restarted.running());
        assert!(UnixStream::connect(&socket).is_ok());
    }
}
