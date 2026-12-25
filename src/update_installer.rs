use super::*;
use std::{
    net::{TcpListener, TcpStream},
    process::{Command, Stdio},
    time::{Instant, SystemTime},
};

#[cfg(any(target_os = "macos", test))]
#[path = "update_macos.rs"]
mod macos;

struct Plan {
    staged: PathBuf,
    target: PathBuf,
    backup: PathBuf,
    reopen: Option<PathBuf>,
    socket: String,
    nonce: String,
    #[cfg(windows)]
    editor_pid: u32,
}
fn path(value: &Value, name: &str) -> Result<PathBuf> {
    let path = PathBuf::from(
        value[name]
            .as_str()
            .ok_or_else(|| format!("Update plan is missing {name}"))?,
    );
    if !path.is_absolute() {
        return Err("Update plan paths must be absolute".into());
    }
    Ok(path)
}
impl Plan {
    fn read(pathname: &Path) -> Result<Self> {
        let value: Value = serde_json::from_slice(&fs::read(pathname).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
        let socket = value["socket"]
            .as_str()
            .ok_or("Update plan has no process handshake")?
            .to_owned();
        let address = socket
            .parse::<std::net::SocketAddr>()
            .map_err(|_| "Invalid update handshake".to_owned())?;
        if !address.ip().is_loopback() {
            return Err("Update handshake must be local".into());
        }
        let nonce = value["nonce"]
            .as_str()
            .filter(|v| v.len() == 64 && v.bytes().all(|b| b.is_ascii_hexdigit()))
            .ok_or("Invalid update handshake token")?
            .to_owned();
        Ok(Self {
            staged: path(&value, "staged")?,
            target: path(&value, "target")?,
            backup: path(&value, "backup")?,
            reopen: value["reopen"].as_str().map(PathBuf::from),
            socket,
            nonce,
            #[cfg(windows)]
            editor_pid: value["editor_pid"]
                .as_u64()
                .and_then(|pid| u32::try_from(pid).ok())
                .filter(|&pid| pid != 0)
                .ok_or("Invalid editor process ID in update plan")?,
        })
    }
    fn write(&self, path: &Path) -> Result<()> {
        let text = |path: &Path| {
            path.to_str()
                .ok_or("Installation paths must be valid Unicode")
                .map(str::to_owned)
        };
        let mut value = json!({
            "staged": text(&self.staged)?,
            "target": text(&self.target)?,
            "backup": text(&self.backup)?,
            "socket": self.socket,
            "nonce": self.nonce,
        });
        value["reopen"] = json!(self.reopen.as_deref().map(text).transpose()?);
        #[cfg(windows)]
        {
            value["editor_pid"] = json!(self.editor_pid);
        }
        fs::write(path, serde_json::to_vec(&value).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())
    }
}
fn installed_root(exe: &Path) -> Result<PathBuf> {
    let root = if cfg!(target_os = "macos") {
        exe.parent().and_then(Path::parent).and_then(Path::parent)
    } else {
        exe.parent()
    }
    .ok_or("Cannot locate the installed application")?
    .to_owned();
    let product = validate_root(&root)?;
    if fs::canonicalize(executable(&root, product)).map_err(|e| e.to_string())?
        != fs::canonicalize(exe).map_err(|e| e.to_string())?
    {
        return Err("Current executable is outside the packaged installation".into());
    }
    Ok(root)
}
fn copy_tree(source: &Path, target: &Path) -> Result<()> {
    fs::create_dir(target).map_err(|e| e.to_string())?;
    for entry in fs::read_dir(source).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let kind = entry.file_type().map_err(|e| e.to_string())?;
        let dest = target.join(entry.file_name());
        if kind.is_symlink() {
            return Err("Update packages cannot contain symbolic links".into());
        }
        if kind.is_dir() {
            copy_tree(&entry.path(), &dest)?;
        } else if kind.is_file() {
            fs::copy(entry.path(), &dest).map_err(|e| e.to_string())?;
            OpenOptions::new()
                .write(true)
                .open(&dest)
                .and_then(|file| file.sync_all())
                .map_err(|e| e.to_string())?;
        } else {
            return Err("Update package contains a non-regular file".into());
        }
    }
    Ok(())
}
fn prepare_helper(exe: &Path, work: &Path, os: &str) -> Result<PathBuf> {
    // The macOS main executable is signed together with its bundle. It can
    // keep running while the helper renames that bundle to the backup.
    if os == "macos" {
        return Ok(exe.to_owned());
    }
    let helper = work.join(if os == "windows" {
        "level-creator-update-helper.exe"
    } else {
        "level-creator-update-helper"
    });
    fs::copy(exe, &helper).map_err(|e| e.to_string())?;
    Ok(helper)
}

fn helper_command(exe: &Path, work: &Path) -> Result<Command> {
    let helper = prepare_helper(exe, work, std::env::consts::OS)?;
    let mut command = Command::new(helper);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // Inheriting the installation as the working directory would keep
        // it locked even after the editor has exited.
        command.current_dir(work).creation_flags(0x08000000);
    }
    Ok(command)
}

pub(super) fn launch(prepared: &Prepared, reopen: Option<PathBuf>) -> Result<()> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let target = installed_root(&exe)?;
    validate_root(&prepared.root)?;
    #[cfg(target_os = "macos")]
    let target = macos::update_target(target, &prepared.root)?;
    let parent = target
        .parent()
        .ok_or("Installation has no parent directory")?;
    let work = prepared.work.path();
    let nonce = format!(
        "{:x}",
        Sha256::digest(work.as_os_str().to_string_lossy().as_bytes())
    );
    let staged = parent.join(format!(".level-creator-stage-{}", &nonce[..16]));
    let backup = parent.join(format!(".level-creator-backup-{}", &nonce[..16]));
    let listener = TcpListener::bind(("127.0.0.1", 0))
        .map_err(|e| format!("Cannot start the local update handshake: {e}"))?;
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    let plan = Plan {
        staged: staged.clone(),
        target,
        backup,
        reopen,
        socket: listener
            .local_addr()
            .map_err(|e| e.to_string())?
            .to_string(),
        nonce,
        #[cfg(windows)]
        editor_pid: std::process::id(),
    };
    let plan_path = work.join("apply-update.json");
    // Prepare beside the installation before quitting, so permission/copy failures
    // leave the running editor and previous application untouched.
    if let Err(error) = copy_tree(&prepared.root, &staged) {
        let _ = fs::remove_dir_all(&staged);
        return Err(format!(
            "Cannot prepare this installation for replacement: {error}"
        ));
    }
    let result = (|| {
        plan.write(&plan_path)?;
        let mut command = helper_command(&exe, work)?;
        command.arg("--apply-update").arg(&plan_path);
        let mut child = command
            .spawn()
            .map_err(|e| format!("Could not start the update helper: {e}"))?;
        let started = Instant::now();
        loop {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    stream.set_nonblocking(false).map_err(|e| e.to_string())?;
                    stream
                        .set_read_timeout(Some(Duration::from_secs(2)))
                        .map_err(|e| e.to_string())?;
                    let mut nonce = [0; 64];
                    stream.read_exact(&mut nonce).map_err(|e| e.to_string())?;
                    if nonce.as_slice() != plan.nonce.as_bytes() {
                        continue;
                    }
                    // On Windows the nonce confirms the helper already holds
                    // our process handle. Other platforms still wait for EOF.
                    #[cfg(not(windows))]
                    std::mem::forget(stream);
                    return Ok(());
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {}
                Err(error) => return Err(error.to_string()),
            }
            if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
                // Failures opening the editor process happen before the nonce.
                let diagnostic = work.join("apply-error.txt");
                if let Ok(error) = fs::read_to_string(&diagnostic) {
                    let _ = fs::remove_file(diagnostic);
                    return Err(error);
                }
                return Err(format!(
                    "Update helper exited before the restart handshake ({status})"
                ));
            }
            if started.elapsed() > Duration::from_secs(15) {
                let _ = child.kill();
                let _ = child.wait();
                return Err(
                    "Update helper did not become ready; the editor has remained open".into(),
                );
            }
            std::thread::sleep(Duration::from_millis(25));
        }
    })();
    if result.is_err() {
        let _ = fs::remove_dir_all(staged);
    }
    result
}
fn spawn_editor(exe: &Path, reopen: Option<&Path>) -> Result<()> {
    spawn_and_wait(exe, reopen, Duration::from_secs(60))
}
fn receive_startup_ack(listener: &TcpListener, nonce: &str) -> Result<bool> {
    loop {
        let mut socket = match listener.accept() {
            Ok((socket, _)) => socket,
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => return Ok(false),
            Err(error) => return Err(error.to_string()),
        };
        socket.set_nonblocking(false).map_err(|e| e.to_string())?;
        socket
            .set_read_timeout(Some(Duration::from_secs(1)))
            .map_err(|e| e.to_string())?;
        let mut message = [0; 64];
        if socket.read_exact(&mut message).is_ok() && message.as_slice() == nonce.as_bytes() {
            return Ok(true);
        }
    }
}
fn exited_before_ready(
    listener: &TcpListener,
    nonce: &str,
    status: std::process::ExitStatus,
) -> Result<()> {
    // A completed first frame can send its ACK after accept() said WouldBlock,
    // then exit before try_wait(). Inspect that queued ACK before rolling back.
    if receive_startup_ack(listener, nonce)? {
        Ok(())
    } else {
        Err(format!(
            "Updated editor exited before its first successful frame ({status})"
        ))
    }
}
fn spawn_and_wait(exe: &Path, reopen: Option<&Path>, timeout: Duration) -> Result<()> {
    let listener = TcpListener::bind(("127.0.0.1", 0)).map_err(|e| e.to_string())?;
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    let nonce = format!(
        "{:x}",
        Sha256::digest(
            format!(
                "{}-{}-{:?}",
                exe.display(),
                std::process::id(),
                SystemTime::now()
            )
            .as_bytes()
        )
    );
    let mut command = Command::new(exe);
    if let Some(path) = reopen {
        command.arg(path);
    }
    if let Some(parent) = exe.parent() {
        command.current_dir(parent);
    }
    command
        .env(
            "LDTK_UPDATE_READY_ADDR",
            listener
                .local_addr()
                .map_err(|e| e.to_string())?
                .to_string(),
        )
        .env("LDTK_UPDATE_READY_NONCE", &nonce);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    let mut child = command.spawn().map_err(|e| e.to_string())?;
    let started = Instant::now();
    loop {
        if receive_startup_ack(&listener, &nonce)? {
            return Ok(());
        }
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
            return exited_before_ready(&listener, &nonce, status);
        }
        if started.elapsed() >= timeout {
            if receive_startup_ack(&listener, &nonce)? {
                return Ok(());
            }
            let _ = child.kill();
            let _ = child.wait();
            return Err(
                "Updated editor did not confirm a successful first frame; startup was cancelled"
                    .into(),
            );
        }
        std::thread::sleep(Duration::from_millis(25));
    }
}

// A process can signal exit just before Windows releases its directory.
// The same short-lived locks can affect a failed new launch during rollback.
fn move_installation(from: &Path, to: &Path) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::{ERROR_LOCK_VIOLATION, ERROR_SHARING_VIOLATION};
        let started = Instant::now();
        loop {
            let Err(error) = fs::rename(from, to) else {
                return Ok(());
            };
            let locked = error.kind() == std::io::ErrorKind::PermissionDenied
                || matches!(
                    error.raw_os_error().map(|code| code as u32),
                    Some(ERROR_SHARING_VIOLATION | ERROR_LOCK_VIOLATION)
                );
            if !locked || started.elapsed() >= Duration::from_secs(30) {
                return Err(error);
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    #[cfg(not(windows))]
    fs::rename(from, to)
}

fn replace(plan: &Plan, restart: impl Fn(&Path, Option<&Path>) -> Result<()>) -> Result<()> {
    let product = validate_root(&plan.staged)?;
    validate_root(&plan.target)?;
    let parent = plan
        .target
        .parent()
        .ok_or("Installation has no parent directory")?;
    if plan.staged.parent() != Some(parent)
        || plan.backup.parent() != Some(parent)
        || plan.staged == plan.target
        || plan.backup == plan.target
        || plan.backup.exists()
    {
        return Err("Update replacement paths are invalid".into());
    }
    #[cfg(any(target_os = "macos", all(test, unix)))]
    let confirm = macos::prepare_confirmation(&plan.target, &plan.staged);
    move_installation(&plan.target, &plan.backup)
        .map_err(|error| format!("Could not move the previous installation: {error}"))?;
    if let Err(error) = move_installation(&plan.staged, &plan.target) {
        move_installation(&plan.backup, &plan.target).map_err(|restore| {
            format!("Could not install update ({error}); restore the previous application from {} ({restore})", plan.backup.display())
        })?;
        return Err(format!(
            "Could not install update; previous installation restored: {error}"
        ));
    }
    if let Err(error) = restart(&executable(&plan.target, product), plan.reopen.as_deref()) {
        move_installation(&plan.target, &plan.staged)
            .map_err(|e| format!("New executable did not start ({error}); rollback failed: {e}"))?;
        move_installation(&plan.backup, &plan.target).map_err(|e| {
            format!(
                "New executable did not start ({error}); previous application is at {}: {e}",
                plan.backup.display()
            )
        })?;
        return Err(format!(
            "The updated editor could not start. Previous installation restored: {error}"
        ));
    }
    #[cfg(any(target_os = "macos", all(test, unix)))]
    if let Err(error) = confirm() {
        eprintln!("Could not record private update acknowledgement: {error}");
    }
    let _ = fs::remove_dir_all(&plan.backup);
    Ok(())
}
/// Returns false for an ordinary editor launch; this runs before any native UI.
pub fn apply_update_cli() -> Option<Result<()>> {
    let args = std::env::args_os().collect::<Vec<_>>();
    if args.get(1).is_none_or(|arg| arg != "--apply-update") {
        #[cfg(target_os = "macos")]
        macos::forward_launch(&args[1..]);
        return None;
    }
    let Some(path) = args.get(2).map(PathBuf::from) else {
        return Some(Err("Missing update plan".into()));
    };
    let result = run_plan(&path);
    if let Err(error) = &result
        && !path.with_file_name("apply-error.seen").exists()
    {
        let _ = fs::write(path.with_file_name("apply-error.txt"), error);
    }
    Some(result)
}

const EXIT_TIMEOUT: &str = "Timed out waiting for the editor to exit. Update not installed.";

#[cfg(windows)]
mod windows_exit {
    use super::*;
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use windows_sys::Win32::{
        Foundation::{WAIT_FAILED, WAIT_OBJECT_0, WAIT_TIMEOUT},
        System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject},
    };

    pub(super) fn open(pid: u32) -> Result<OwnedHandle> {
        // SAFETY: OpenProcess takes only scalar inputs. A non-null result
        // transfers one non-inheritable, wait-only handle to OwnedHandle.
        let handle = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) };
        if handle.is_null() {
            let error = std::io::Error::last_os_error();
            return Err(format!(
                "Cannot open the editor process for updating: {error}"
            ));
        }
        // SAFETY: this is the only owner of the successful OpenProcess result.
        Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
    }

    pub(super) fn wait(editor: &OwnedHandle, timeout: Duration) -> Result<()> {
        let millis = timeout.as_millis().min(u128::from(u32::MAX - 1)) as u32;
        // SAFETY: the borrowed handle stays open throughout the wait.
        match unsafe { WaitForSingleObject(editor.as_raw_handle(), millis) } {
            WAIT_OBJECT_0 => Ok(()),
            WAIT_TIMEOUT => Err(EXIT_TIMEOUT.into()),
            WAIT_FAILED => {
                let error = std::io::Error::last_os_error();
                Err(format!(
                    "Cannot wait for the editor process to exit: {error}"
                ))
            }
            status => Err(format!("Unexpected editor process wait status: {status}")),
        }
    }
}

fn wait_for_editor(plan: &Plan) -> Result<()> {
    // Pin the live process before telling the editor it can quit. A later
    // OpenProcess could race exit or attach to a recycled PID.
    #[cfg(windows)]
    let editor = windows_exit::open(plan.editor_pid)?;
    let address = plan
        .socket
        .parse()
        .map_err(|_| "Invalid handshake address".to_owned())?;
    let handshake_error = |e| format!("Editor update handshake failed: {e}");
    let mut stream =
        TcpStream::connect_timeout(&address, Duration::from_secs(10)).map_err(handshake_error)?;
    stream
        .write_all(plan.nonce.as_bytes())
        .map_err(handshake_error)?;
    let timeout = Duration::from_secs(120);
    #[cfg(windows)]
    {
        drop(stream);
        windows_exit::wait(&editor, timeout)
    }
    #[cfg(not(windows))]
    {
        stream
            .set_read_timeout(Some(timeout))
            .map_err(handshake_error)?;
        match stream.read(&mut [0]) {
            Ok(0) => Ok(()),
            Ok(_) => Err("Invalid parent-process handshake".into()),
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
                ) =>
            {
                Err(EXIT_TIMEOUT.into())
            }
            Err(e) => Err(handshake_error(e)),
        }
    }
}

fn run_plan(path: &Path) -> Result<()> {
    let plan = Plan::read(path)?;
    wait_for_editor(&plan)?;
    let result = replace(&plan, spawn_editor);
    if let Err(error) = &result {
        let mut error = error.clone();
        let _ = fs::write(path.with_file_name("apply-error.txt"), &error);
        let restart = validate_root(&plan.target).and_then(|product| {
            spawn_editor(&executable(&plan.target, product), plan.reopen.as_deref())
        });
        if let Err(restart) = restart {
            error.push_str(&format!(
                " Previous editor also failed to restart: {restart}"
            ));
        }
        let _ = fs::write(path.with_file_name("apply-error.txt"), &error);
        return Err(error);
    } else if let Some(work) = path.parent()
        && safe_work(work)
    {
        let _ = fs::write(work.join("cleanup-pending"), b"installed");
        cleanup_pending_work();
    }
    result
}
pub(super) fn prior_failure() -> Option<String> {
    let mut paths = fs::read_dir(std::env::temp_dir())
        .ok()?
        .filter_map(std::result::Result::ok)
        .filter(|entry| is_update_work_name(&entry.file_name()))
        .map(|entry| entry.path().join("apply-error.txt"))
        .filter(|path| path.is_file())
        .collect::<Vec<_>>();
    paths.sort_by_key(|path| fs::metadata(path).and_then(|m| m.modified()).ok());
    let path = paths.pop()?;
    let error = fs::read_to_string(&path).ok()?;
    let _ = fs::rename(&path, path.with_extension("seen"));
    Some(error)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn macos_helper_runs_in_the_installed_app_alongside_its_signature_resources() {
        let dir = tempfile::tempdir().unwrap();
        let contents = dir.path().join("Level Creator.app/Contents");
        let installed = contents.join("MacOS/level-creator");
        fs::create_dir_all(installed.parent().unwrap()).unwrap();
        fs::write(&installed, b"packaged executable").unwrap();
        assert_eq!(
            prepare_helper(&installed, dir.path(), "macos").unwrap(),
            installed
        );
    }
    fn package(root: &Path, bytes: &[u8]) {
        package_with_product(root, bytes, PRODUCT);
    }
    fn package_with_product(root: &Path, bytes: &[u8], product: &str) {
        let binary = executable(root, product);
        let marker = marker_path(root, product);
        fs::create_dir_all(binary.parent().unwrap()).unwrap();
        fs::create_dir_all(marker.parent().unwrap()).unwrap();
        fs::write(binary, bytes).unwrap();
        fs::write(marker, json!({"product": product, "layout": 1}).to_string()).unwrap();
    }
    fn test_plan(dir: &Path) -> Plan {
        Plan {
            staged: dir.join("stage"),
            target: dir.join("installed"),
            backup: dir.join("backup"),
            reopen: None,
            socket: "127.0.0.1:1".into(),
            nonce: "0".repeat(64),
            #[cfg(windows)]
            editor_pid: std::process::id(),
        }
    }

    #[test]
    fn translocated_updates_survive_remounts_and_failed_restarts() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("Home");
        fs::create_dir(&home).unwrap();
        let original = dir
            .path()
            .join("AppTranslocation/mount-one/d/Level Creator.app");
        let next = dir
            .path()
            .join("AppTranslocation/mount-two/d/Level Creator.app");
        assert!(macos::translocated(&original) && macos::translocated(&next));
        assert!(!macos::translocated(Path::new(
            "/Applications/Level Creator.app"
        )));
        assert!(!macos::translocated(Path::new(
            "/Volumes/NotAppTranslocation/id/d/Level Creator.app"
        )));
        package(&original, b"base");
        assert!(macos::private_bundle(&home, "0.3.0", false).is_err());
        let target = macos::private_bundle(&home, "0.3.0", true).unwrap();
        let parent = target.parent().unwrap();
        macos::seed(&original, &target).unwrap();
        let plan = Plan {
            target: target.clone(),
            backup: parent.join(".level-creator-backup-test"),
            reopen: Some(home.join("project with spaces.ldtk")),
            ..test_plan(parent)
        };
        // A different update may not have finished cleaning up its own backup.
        #[cfg(unix)]
        let stale = parent.join(".level-creator-backup-old");
        #[cfg(unix)]
        fs::create_dir(&stale).unwrap();
        package(&plan.staged, b"new");
        replace(&plan, |exe, project| {
            assert_eq!(fs::read(exe).unwrap(), b"new");
            assert_eq!(project, plan.reopen.as_deref());
            assert!(macos::confirmed(&target).is_none());
            Ok(())
        })
        .unwrap();
        let active = macos::private_bundle(&home, "0.3.0", false).unwrap();
        assert_eq!(active, target);
        assert!(macos::confirmed(&active).is_some());
        #[cfg(unix)]
        assert!(stale.is_dir());
        assert!(!macos::translocated(&active));
        assert!(macos::private_bundle(&home, "0.4.0", false).is_err());
        macos::seed(&original, &active).unwrap();
        package(&plan.staged, b"bad");
        assert!(
            replace(&plan, |_, _| {
                assert!(macos::confirmed(&active).is_none());
                Err("failed to start".into())
            })
            .is_err()
        );
        assert_eq!(
            fs::read(macos::confirmed(&active).unwrap()).unwrap(),
            b"new"
        );
        assert_eq!(fs::read(executable(&original, PRODUCT)).unwrap(), b"base");
        assert_eq!(fs::read_dir(original.parent().unwrap()).unwrap().count(), 1);
        fs::remove_file(executable(&active, PRODUCT)).unwrap();
        assert!(macos::confirmed(&active).is_none());
    }

    #[cfg(unix)]
    #[test]
    fn private_updates_do_not_follow_links() {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().unwrap();
        let target = macos::private_bundle(dir.path(), "0.3.0", true).unwrap();
        package(&target, b"base");
        let exe = executable(&target, PRODUCT);
        fs::remove_file(&exe).unwrap();
        symlink("/bin/sh", &exe).unwrap();
        assert!(macos::confirmed(&target).is_none());
        let linked = dir.path().join("Other");
        fs::create_dir(&linked).unwrap();
        symlink(dir.path().join("Library"), linked.join("Library")).unwrap();
        assert!(macos::private_bundle(&linked, "0.3.0", true).is_err());
    }

    #[test]
    fn replacement_restarts_the_new_executable_and_removes_only_its_backup() {
        let dir = tempfile::tempdir().unwrap();
        let plan = Plan {
            reopen: Some(dir.path().join("my project.ldtk")),
            ..test_plan(dir.path())
        };
        package(&plan.target, b"old");
        package(&plan.staged, b"new");
        replace(&plan, |exe, reopen| {
            assert_eq!(fs::read(exe).unwrap(), b"new");
            assert_eq!(reopen, plan.reopen.as_deref());
            Ok(())
        })
        .unwrap();
        assert_eq!(fs::read(executable(&plan.target, PRODUCT)).unwrap(), b"new");
        assert!(!plan.backup.exists());
    }
    #[test]
    fn restart_failure_restores_the_previous_installation() {
        let dir = tempfile::tempdir().unwrap();
        let plan = test_plan(dir.path());
        package_with_product(&plan.target, b"old", LEGACY_PRODUCT);
        package(&plan.staged, b"new");
        assert!(
            replace(&plan, |_, _| Err("fixture process could not start".into()))
                .unwrap_err()
                .contains("restored")
        );
        assert_eq!(
            fs::read(executable(&plan.target, LEGACY_PRODUCT)).unwrap(),
            b"old"
        );
        assert_eq!(fs::read(executable(&plan.staged, PRODUCT)).unwrap(), b"new");
    }
    #[test]
    fn development_binaries_cannot_replace_their_containing_directory() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join(PRODUCT);
        fs::write(&exe, b"dev").unwrap();
        assert!(installed_root(&exe).is_err());
    }
    #[test]
    fn installation_copy_flushes_executable_and_resources_and_preserves_an_existing_target() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("package");
        let target = dir.path().join("copied");
        package(&source, b"packaged executable");
        fs::create_dir_all(source.join("assets")).unwrap();
        fs::write(source.join("assets/icon.png"), b"fixture icon").unwrap();
        copy_tree(&source, &target).unwrap();
        assert_eq!(
            fs::read(executable(&target, PRODUCT)).unwrap(),
            b"packaged executable"
        );
        assert_eq!(
            fs::read(target.join("assets/icon.png")).unwrap(),
            b"fixture icon"
        );
        fs::write(executable(&target, PRODUCT), b"existing application").unwrap();
        assert!(copy_tree(&source, &target).is_err());
        assert_eq!(
            fs::read(executable(&target, PRODUCT)).unwrap(),
            b"existing application"
        );
    }
    #[cfg(windows)]
    #[test]
    fn waiting_for_a_live_editor_times_out_without_treating_it_as_an_exit() {
        let editor = windows_exit::open(std::process::id()).unwrap();
        let timeout = windows_exit::wait(&editor, Duration::ZERO).unwrap_err();
        assert!(timeout.contains("Timed out waiting for the editor to exit"));
        let error = windows_exit::open(0).unwrap_err();
        assert!(error.starts_with("Cannot open the editor process for updating: "));
        assert!(error.contains("os error"));
    }

    #[cfg(windows)]
    #[test]
    fn invalid_editor_pid_cannot_authorize_an_update() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("plan.json");
        for pid in [Value::Null, json!(0), json!(1u64 << 32), json!(-1)] {
            let value = json!({
                "target": dir.path(), "backup": dir.path(), "staged": dir.path(),
                "socket": "127.0.0.1:1", "nonce": "a".repeat(64), "editor_pid": pid,
            });
            fs::write(&path, serde_json::to_vec(&value).unwrap()).unwrap();
            assert!(matches!(Plan::read(&path), Err(e) if e.contains("Invalid editor process ID")));
        }
    }

    #[cfg(windows)]
    #[test]
    fn fixture_running_editor() {
        if std::env::var_os("LDTK_TEST_WAIT_FOR_EXIT").is_some() {
            std::io::stdin().read_to_end(&mut Vec::new()).unwrap();
        }
    }

    #[test]
    fn fixture_helper_child() {
        if let Some(path) = std::env::var_os("LDTK_UPDATE_FIXTURE_PLAN") {
            run_plan(Path::new(&path)).unwrap();
        }
    }
    #[test]
    fn fixture_restarted_editor() {
        if let Some(path) = std::env::var_os("LDTK_UPDATE_FIXTURE_RESTART") {
            super::super::send_ready().unwrap();
            fs::write(path, b"Rust process restarted").unwrap();
        }
    }
    #[test]
    fn fixture_exits_without_a_ready_frame() {}
    #[test]
    fn fixture_sends_invalid_startup_message() {
        if let Ok(message) = std::env::var("LDTK_UPDATE_FIXTURE_MESSAGE") {
            let mut socket =
                TcpStream::connect(std::env::var("LDTK_UPDATE_READY_ADDR").unwrap()).unwrap();
            socket.write_all(message.as_bytes()).unwrap();
        }
    }
    fn completed_startup_message(message: Option<&str>) -> (TcpListener, std::process::ExitStatus) {
        let dir = tempfile::tempdir().unwrap();
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        listener.set_nonblocking(true).unwrap();
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .args([
                "--exact",
                if message.is_some() {
                    "updater::installer::tests::fixture_sends_invalid_startup_message"
                } else {
                    "updater::installer::tests::fixture_restarted_editor"
                },
            ])
            .env(
                "LDTK_UPDATE_READY_ADDR",
                listener.local_addr().unwrap().to_string(),
            )
            .env("LDTK_UPDATE_READY_NONCE", "a".repeat(64))
            .env("LDTK_UPDATE_FIXTURE_RESTART", dir.path().join("restarted"))
            .stdout(Stdio::null());
        if let Some(message) = message {
            command.env("LDTK_UPDATE_FIXTURE_MESSAGE", message);
        }
        let status = command.spawn().unwrap().wait().unwrap();
        assert!(status.success());
        (listener, status)
    }
    #[test]
    fn a_queued_first_frame_ack_wins_when_the_process_exits_before_the_status_poll() {
        let (listener, status) = completed_startup_message(None);
        exited_before_ready(&listener, &"a".repeat(64), status).unwrap();
    }
    #[test]
    fn an_exited_process_with_invalid_or_truncated_ack_is_still_rejected() {
        for message in ["b".repeat(64), "a".repeat(12)] {
            let (listener, status) = completed_startup_message(Some(&message));
            assert!(
                exited_before_ready(&listener, &"a".repeat(64), status)
                    .unwrap_err()
                    .contains("exited before its first successful frame")
            );
        }
    }
    #[cfg(windows)]
    #[test]
    fn rollback_waits_for_windows_to_release_the_new_directory() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = tempfile::tempdir().unwrap();
        let plan = test_plan(dir.path());
        package(&plan.target, b"old");
        package(&plan.staged, b"new");
        let error = replace(&plan, |exe, _| {
            // Windows may retain an open directory handle briefly after exit.
            let directory = OpenOptions::new()
                .read(true)
                .custom_flags(0x02000000) // FILE_FLAG_BACKUP_SEMANTICS
                .share_mode(0)
                .open(exe.parent().unwrap())
                .unwrap();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(250));
                drop(directory);
            });
            Err("fixture startup failed".into())
        })
        .unwrap_err();
        assert!(error.contains("Previous installation restored"), "{error}");
        assert_eq!(fs::read(executable(&plan.target, PRODUCT)).unwrap(), b"old");
        assert!(!plan.backup.exists());
    }

    #[test]
    fn an_immediately_exiting_updated_process_is_not_accepted_as_a_successful_restart() {
        let dir = tempfile::tempdir().unwrap();
        let plan = Plan {
            reopen: Some(PathBuf::from("fixture_exits_without_a_ready_frame")),
            ..test_plan(dir.path())
        };
        package(&plan.target, b"old installation");
        package(&plan.staged, b"new");
        fs::copy(
            std::env::current_exe().unwrap(),
            executable(&plan.staged, PRODUCT),
        )
        .unwrap();
        let error = replace(&plan, |exe, reopen| {
            spawn_and_wait(exe, reopen, Duration::from_secs(5))
        })
        .unwrap_err();
        assert!(
            error.contains("exited before its first successful frame"),
            "{error}"
        );
        assert!(error.contains("Previous installation restored"), "{error}");
        assert_eq!(
            fs::read(executable(&plan.target, PRODUCT)).unwrap(),
            b"old installation"
        );
        assert!(!plan.backup.exists());
    }
    #[test]
    fn update_helper_waits_for_editor_exit_then_replaces_and_restarts() {
        exercise_update_helper(None);
    }
    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "requires an extracted, notarized release ZIP"]
    fn notarized_release_helper_confirms_restart_handshake() {
        let bundle = std::env::var_os("LEVEL_CREATOR_TEST_NOTARIZED_BUNDLE").unwrap();
        let bundle = Path::new(&bundle);
        let home = tempfile::tempdir().unwrap();
        let target = macos::private_bundle(home.path(), "0.0.0", true).unwrap();
        macos::seed(bundle, &target).unwrap();
        assert_eq!(
            macos::confirmed(&target),
            Some(executable(&target, PRODUCT))
        );
        macos::verify_update(bundle, &target, "0.0.0").unwrap();
        assert!(macos::verify_update(bundle, &target, env!("CARGO_PKG_VERSION")).is_err());
        exercise_update_helper(Some(bundle));
    }
    fn exercise_update_helper(release_bundle: Option<&Path>) {
        let dir = tempfile::tempdir().unwrap();
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        listener.set_nonblocking(true).unwrap();
        let restart = dir.path().join("restarted.txt");
        #[cfg(windows)]
        let mut editor = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "updater::installer::tests::fixture_running_editor",
            ])
            .env("LDTK_TEST_WAIT_FOR_EXIT", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let plan = Plan {
            staged: dir.path().join("Stage.app"),
            target: dir.path().join("Level Creator.app"),
            backup: dir.path().join("backup"),
            reopen: Some(PathBuf::from("fixture_restarted_editor")),
            socket: listener.local_addr().unwrap().to_string(),
            nonce: "1".repeat(64),
            #[cfg(windows)]
            editor_pid: editor.id(),
        };
        package(&plan.staged, b"new installation");
        let test_binary = std::env::current_exe().unwrap();
        fs::copy(&test_binary, executable(&plan.staged, PRODUCT)).unwrap();
        #[cfg(target_os = "macos")]
        {
            fs::write(
                plan.staged.join("Contents/Info.plist"),
                include_bytes!("../scripts/macos-info.plist"),
            )
            .unwrap();
            assert!(
                Command::new("/usr/bin/codesign")
                    .args(["--force", "--sign", "-", "--options", "runtime"])
                    .arg(&plan.staged)
                    .status()
                    .unwrap()
                    .success()
            );
        }
        let source = if cfg!(target_os = "macos") {
            let bundle = release_bundle.unwrap_or(&plan.staged);
            copy_tree(bundle, &plan.target).unwrap();
            executable(&plan.target, PRODUCT)
        } else {
            package(&plan.target, b"old installation");
            test_binary
        };
        let mut command = helper_command(&source, dir.path()).unwrap();
        #[cfg(windows)]
        assert_eq!(command.get_current_dir(), Some(dir.path()));
        let plan_path = dir.path().join("apply.json");
        plan.write(&plan_path).unwrap();
        if release_bundle.is_some() {
            command.arg("--apply-update").arg(&plan_path);
        } else {
            command
                .args(["--exact", "updater::installer::tests::fixture_helper_child"])
                .env("LDTK_UPDATE_FIXTURE_PLAN", &plan_path);
        }
        let mut child = command
            .env("LDTK_UPDATE_FIXTURE_RESTART", &restart)
            .stderr(Stdio::inherit())
            .spawn()
            .unwrap();
        let start = Instant::now();
        let mut socket = loop {
            if let Ok((stream, _)) = listener.accept() {
                break stream;
            }
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "update helper did not connect"
            );
            std::thread::sleep(Duration::from_millis(10));
        };
        socket.set_nonblocking(false).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut nonce = [0; 64];
        socket.read_exact(&mut nonce).unwrap();
        assert_eq!(nonce.as_slice(), plan.nonce.as_bytes());
        assert!(plan.target.exists());
        assert!(plan.staged.exists());
        assert!(!plan.backup.exists());
        assert!(
            !restart.exists(),
            "helper cannot install while the editor is alive"
        );
        drop(socket);
        #[cfg(windows)]
        {
            // Losing the handshake connection does not release a running editor.
            std::thread::sleep(Duration::from_millis(350));
            assert!(editor.try_wait().unwrap().is_none());
            assert!(
                plan.staged.exists(),
                "helper replaced the editor before it exited"
            );
            assert!(child.try_wait().unwrap().is_none());
            drop(editor.stdin.take());
            assert!(editor.wait().unwrap().success());
        }
        assert!(child.wait().unwrap().success());
        let start = Instant::now();
        while !restart.exists() {
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "updated Rust process did not restart"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(fs::read(restart).unwrap(), b"Rust process restarted");
        assert!(!plan.staged.exists());
        assert!(!plan.backup.exists());
    }
}
