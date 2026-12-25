//! Finder can launch a downloaded bundle on a new read-only mount on every run.
//! Only those launches use a per-user installation. Keep the original as a fallback.
use super::*;

pub(super) fn translocated(bundle: &Path) -> bool {
    bundle.parent().is_some_and(|parent| {
        parent.ends_with("d")
            && parent
                .ancestors()
                .nth(2)
                .is_some_and(|p| p.ends_with("AppTranslocation"))
    })
}

pub(super) fn private_bundle(home: &Path, version: &str, create: bool) -> Result<PathBuf> {
    if !home.is_absolute() || Version::parse(version).is_err() {
        return Err("Invalid private update location".into());
    }
    let mut path = home.to_owned();
    let base = format!("mac-{}-{version}", std::env::consts::ARCH);
    for component in ["Library", "Application Support", PRODUCT, "updates", &base] {
        path.push(component);
        if create
            && let Err(error) = fs::create_dir(&path)
            && error.kind() != std::io::ErrorKind::AlreadyExists
        {
            return Err(format!("Cannot create {}: {error}", path.display()));
        }
        if !path.symlink_metadata().is_ok_and(|m| m.is_dir()) {
            return Err(format!("Invalid update directory: {}", path.display()));
        }
    }
    Ok(path.join("Level Creator.app"))
}

// Seed the existing replacement/rollback protocol with a copy of the running app.
// The helper never has to rename anything on the translocation mount.
pub(super) fn seed(original: &Path, target: &Path) -> Result<()> {
    if !target.try_exists().map_err(|e| e.to_string())? {
        let parent = target.parent().ok_or("Missing update directory")?;
        let temp = tempfile::tempdir_in(parent).map_err(|e| e.to_string())?;
        let copy = temp.path().join("Level Creator.app");
        copy_tree(original, &copy)?;
        validate_root(&copy)?;
        fs::rename(copy, target).map_err(|e| e.to_string())?;
    }
    validate_root(target)?;
    Ok(())
}

#[cfg(unix)]
fn managed(bundle: &Path) -> bool {
    bundle
        .parent()
        .and_then(Path::parent)
        .is_some_and(|p| p.ends_with("Library/Application Support/level-creator/updates"))
}

// A rename preserves both identities. An earlier acknowledgement must not authorize
// the next staged bundle, and a rollback must restore the previous acknowledgement.
#[cfg(unix)]
fn bundle_id(bundle: &Path) -> std::io::Result<String> {
    use std::os::unix::fs::MetadataExt;
    let dir = bundle.symlink_metadata()?;
    let exe = executable(bundle, PRODUCT).symlink_metadata()?;
    Ok(format!(
        "{}:{}:{}:{}",
        dir.dev(),
        dir.ino(),
        exe.dev(),
        exe.ino()
    ))
}

#[cfg(unix)]
const CONFIRMATION: &str = ".level-creator-confirmed";

#[cfg(unix)]
pub(super) fn prepare_confirmation(
    target: &Path,
    staged: &Path,
) -> impl FnOnce() -> std::io::Result<()> {
    // Capture the staged identity before the swap. A concurrent updater could
    // replace the target again while we wait for the first frame.
    let id = managed(target).then(|| bundle_id(staged));
    move || {
        if let Some(id) = id {
            let parent = target.parent().unwrap();
            let mut receipt = tempfile::NamedTempFile::new_in(parent)?;
            receipt.write_all(id?.as_bytes())?;
            receipt.persist(parent.join(CONFIRMATION))?;
        }
        Ok(())
    }
}

pub(super) fn confirmed(target: &Path) -> Option<PathBuf> {
    // Older installations have no receipt. With an outstanding backup, require
    // proof that this exact installation acknowledged its first frame.
    for entry in fs::read_dir(target.parent()?).ok()? {
        if entry
            .ok()?
            .file_name()
            .to_string_lossy()
            .starts_with(".level-creator-backup-")
        {
            #[cfg(unix)]
            if fs::read_to_string(target.parent()?.join(CONFIRMATION)).ok()?
                == bundle_id(target).ok()?
            {
                break;
            }
            return None;
        }
    }
    if validate_root(target).ok()? != PRODUCT {
        return None;
    }
    let exe = executable(target, PRODUCT);
    let expected = executable(&fs::canonicalize(target).ok()?, PRODUCT);
    (fs::canonicalize(&exe).ok()? == expected).then_some(exe)
}

#[cfg(target_os = "macos")]
fn location(create: bool) -> Result<PathBuf> {
    let home = std::env::home_dir().ok_or("Cannot locate Application Support")?;
    private_bundle(&home, env!("CARGO_PKG_VERSION"), create)
}

// A writable directory and a JSON installation marker alone must never authorize
// a cold launch. Require a Developer ID signature from the original app's team.
#[cfg(target_os = "macos")]
fn verify_signature(original: &Path, candidate: &Path) -> Result<()> {
    let info = Command::new("/usr/bin/codesign")
        .args(["-d", "--verbose=4"])
        .arg(original)
        .output()
        .map_err(|e| e.to_string())?;
    let details = String::from_utf8_lossy(&info.stderr);
    let team = details
        .lines()
        .find_map(|s| s.strip_prefix("TeamIdentifier="))
        .filter(|id| id.len() == 10 && id.bytes().all(|c| c.is_ascii_alphanumeric()))
        .ok_or("Cannot identify the installed Developer ID team")?;
    let requirement = format!(
        r#"-R=anchor apple generic and identifier "io.ldtk.rust-port" and certificate leaf[subject.OU] = "{team}" and certificate leaf[field.1.2.840.113635.100.6.1.13] exists"#
    );
    let status = Command::new("/usr/bin/codesign")
        .args(["--verify", "--deep", "--strict", &requirement])
        .arg(candidate)
        .status()
        .map_err(|e| e.to_string())?;
    if !info.status.success() || !status.success() {
        return Err("Cannot verify Level Creator update signature".into());
    }
    Ok(())
}

#[cfg(target_os = "macos")]
pub(super) fn verify_update(original: &Path, candidate: &Path, current: &str) -> Result<()> {
    verify_signature(original, candidate)?;
    let version = Command::new("/usr/bin/plutil")
        .args(["-extract", "CFBundleShortVersionString", "raw", "-o", "-"])
        .arg(candidate.join("Contents/Info.plist"))
        .output()
        .map_err(|e| e.to_string())?;
    let next = Version::parse(String::from_utf8_lossy(&version.stdout).trim())
        .map_err(|e| e.to_string())?;
    if !version.status.success()
        || !next.pre.is_empty()
        || next <= Version::parse(current).map_err(|e| e.to_string())?
    {
        return Err("Expected a newer stable Level Creator release".into());
    }
    Ok(())
}

#[cfg(target_os = "macos")]
pub(super) fn update_target(original: PathBuf, update: &Path) -> Result<PathBuf> {
    let isolated = translocated(&original);
    // The next upgrade from an already forwarded copy stays in its current directory.
    let managed = managed(&original);
    if !isolated && !managed {
        return Ok(original);
    }
    verify_update(&original, update, env!("CARGO_PKG_VERSION"))?;
    if managed {
        return Ok(original);
    }
    let target = location(true)?;
    seed(&original, &target)?;
    // The helper may restart this copy if the new version fails its first frame.
    verify_signature(&original, &target)?;
    Ok(target)
}

#[cfg(target_os = "macos")]
pub(super) fn forward_launch(args: &[std::ffi::OsString]) {
    use std::os::unix::process::CommandExt;
    let Ok(original) = std::env::current_exe()
        .map_err(|e| e.to_string())
        .and_then(|exe| installed_root(&exe))
    else {
        return;
    };
    if !translocated(&original) {
        return;
    }
    let Ok(target) = location(false) else { return };
    let Some(exe) = confirmed(&target) else {
        return;
    };
    if let Err(reason) = verify_update(&original, &target, env!("CARGO_PKG_VERSION")) {
        eprintln!("Using the original Level Creator: {reason}");
        return;
    }
    // Preserve Finder's process and any project path, including non-UTF8 arguments.
    let error = Command::new(exe).args(args).exec();
    eprintln!("Using the original Level Creator: {error}");
}
