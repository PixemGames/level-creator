use super::*;
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{self, Write},
    path::Path,
    sync::{OnceLock, mpsc::SyncSender},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const MAX_SESSIONS: usize = 20;
const PART_BYTES: u64 = 5 * 1024 * 1024;
const TOTAL_BYTES: u64 = 50 * 1024 * 1024;

fn now() -> Duration {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
}

pub(super) fn path(settings: Option<&Path>) -> Option<PathBuf> {
    static NAME: OnceLock<String> = OnceLock::new();
    let root = settings?.parent()?.join("logs");
    let name = NAME.get_or_init(|| {
        let time = now();
        format!(
            "{}.{:03}-{}.log",
            ldtk_core::local_timestamp(time.as_secs()),
            time.subsec_millis(),
            std::process::id()
        )
    });
    Some(root.join(name))
}

// Only manage our timestamp, millisecond, PID and optional part suffix.
// The live file sorts after its numbered parts and keeps the same path.
fn session_id(name: &str) -> Option<&str> {
    let stem = name.strip_suffix(".log")?;
    let (stamp, suffix) = stem.split_once('.')?;
    if stamp.len() != 19
        || !stamp.bytes().enumerate().all(|(i, b)| match i {
            4 | 7 | 13 | 16 => b == b'-',
            10 => b == b'_',
            _ => b.is_ascii_digit(),
        })
    {
        return None;
    }
    let (ms, rest) = suffix.split_once('-')?;
    if ms.len() != 3 || !ms.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let (pid, part) = rest
        .split_once('.')
        .map_or((rest, None), |(p, n)| (p, Some(n)));
    if pid.is_empty()
        || !pid.bytes().all(|b| b.is_ascii_digit())
        || part.is_some_and(|s| s.len() != 6 || !s.bytes().all(|b| b.is_ascii_digit()))
    {
        return None;
    }
    Some(if part.is_some() {
        stem.rsplit_once('.')?.0
    } else {
        stem
    })
}

pub(super) fn sessions(root: &Path) -> io::Result<BTreeMap<String, Vec<PathBuf>>> {
    let mut groups = BTreeMap::<String, Vec<PathBuf>>::new();
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        let name = entry.file_name();
        if let Some(key) = name.to_str().and_then(session_id)
            && entry.file_type()?.is_file()
        {
            groups.entry(key.to_owned()).or_default().push(entry.path());
        }
    }
    for files in groups.values_mut() {
        files.sort();
    }
    Ok(groups)
}

fn remove_inactive(path: &Path) -> io::Result<()> {
    // A second running editor may still be writing this session.
    #[cfg(unix)]
    let _lock = {
        let file = File::open(path)?;
        file.try_lock()?;
        file
    };
    fs::remove_file(path)
}

// Reserve enough space for the next record. Rescan only on open, rollover
// or when the remaining budget is exhausted.
fn free_space(active: &Path, incoming: u64) -> io::Result<u64> {
    let groups = sessions(active.parent().unwrap())?;
    let mut excess = groups.len().saturating_sub(MAX_SESSIONS);
    let mut total = incoming;
    let mut entries = vec![];
    for files in groups.values() {
        let expired = excess > 0 && !files.iter().any(|path| path == active);
        if expired {
            excess -= 1;
        }
        for file in files {
            let size = fs::metadata(file)?.len();
            total += size;
            if file != active {
                entries.push((file, size, expired));
            }
        }
    }
    for (path, size, expired) in entries {
        if (expired || total > TOTAL_BYTES) && remove_inactive(path).is_ok() {
            total -= size;
        }
    }
    Ok(TOTAL_BYTES.saturating_sub(total))
}

struct LogFile {
    path: PathBuf,
    file: File,
    bytes: u64,
    remaining: u64,
}

impl LogFile {
    fn open(path: &Path) -> io::Result<Self> {
        fs::create_dir_all(path.parent().unwrap())?;
        let mut options = File::options();
        options.create(true).append(true).read(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            options.share_mode(3); // FILE_SHARE_READ | FILE_SHARE_WRITE, prevent deletion
        }
        let file = options.open(path)?;
        #[cfg(unix)]
        file.try_lock_shared()?;
        let bytes = file.metadata()?.len();
        Ok(Self {
            path: path.to_owned(),
            file,
            bytes,
            remaining: 0,
        })
    }

    fn append(current: &mut Option<Self>, path: &Path, line: &str) -> io::Result<()> {
        let size = line.len() as u64;
        if current.as_ref().is_none_or(|log| log.path != path) {
            *current = Some(Self::open(path)?);
        }
        if current.as_ref().unwrap().bytes + size > PART_BYTES {
            *current = None; // Close before renaming on Windows.
            let key = path.file_stem().unwrap().to_str().unwrap();
            let files = sessions(path.parent().unwrap())?;
            let part = files
                .get(key)
                .into_iter()
                .flatten()
                .filter_map(|p| {
                    p.file_stem()?
                        .to_str()?
                        .rsplit_once('.')?
                        .1
                        .parse::<u32>()
                        .ok()
                })
                .max()
                .unwrap_or(0)
                + 1;
            let archive = path.with_extension(format!("{part:06}.log"));
            if archive.symlink_metadata().is_ok() {
                return Err(io::ErrorKind::AlreadyExists.into());
            }
            fs::rename(path, archive)?;
            *current = Some(Self::open(path)?);
        }
        let log = current.as_mut().unwrap();
        if log.remaining < size {
            log.remaining = free_space(path, size)?;
        } else {
            log.remaining -= size;
        }
        log.file.write_all(line.as_bytes())?;
        log.bytes += size;
        Ok(())
    }
}

enum Message {
    Entry(PathBuf, String),
    Flush(std::sync::mpsc::Sender<()>),
}
fn writer() -> &'static SyncSender<Message> {
    static WRITER: OnceLock<SyncSender<Message>> = OnceLock::new();
    WRITER.get_or_init(|| {
        let (tx, rx) = std::sync::mpsc::sync_channel::<Message>(128);
        std::thread::spawn(move || {
            let mut current = None;
            while let Ok(message) = rx.recv() {
                match message {
                    Message::Entry(path, line) => {
                        if let Err(error) = LogFile::append(&mut current, &path, &line) {
                            current = None;
                            eprintln!("Cannot write application log: {error}");
                        }
                    }
                    Message::Flush(reply) => {
                        let _ = reply.send(());
                    }
                }
            }
        });
        tx
    })
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Level {
    Info,
    Warning,
    Error,
}
impl Level {
    pub(super) fn tag(self) -> &'static str {
        match self {
            Self::Info => "INFO",
            Self::Warning => "WARN",
            Self::Error => "ERROR",
        }
    }
}

pub(super) fn record(ctx: &egui::Context, settings: Option<&Path>, message: &str, error: bool) {
    let key = egui::Id::new("last-app-log-status");
    let previous = ctx.data_mut(|d| d.get_temp::<(String, bool)>(key));
    if previous
        .as_ref()
        .is_some_and(|(last, level)| last == message && *level == error)
    {
        return;
    }
    ctx.data_mut(|d| d.insert_temp(key, (message.to_owned(), error)));
    event(
        settings,
        if error { Level::Error } else { Level::Info },
        message,
    );
}

pub(crate) fn event(settings: Option<&Path>, level: Level, message: &str) {
    let Some(path) = path(settings) else { return };
    if message.is_empty() {
        return;
    }
    let stamp = ldtk_core::local_timestamp(now().as_secs());
    let time = stamp[11..].replace('-', ":");
    // One physical line per event, even for multi-line diagnostics.
    let mut line = format!(
        "[{time}] {} {}",
        level.tag(),
        message.replace(['\r', '\n'], " ")
    );
    if line.len() >= PART_BYTES as usize {
        line.truncate(line.floor_char_boundary(PART_BYTES as usize - "…\n".len()));
        line.push('…');
    }
    line.push('\n');
    if cfg!(debug_assertions) {
        eprint!("{line}");
    }
    let _ = writer().try_send(Message::Entry(path, line));
}
pub(super) fn flush() {
    let (tx, rx) = std::sync::mpsc::channel();
    if writer().send(Message::Flush(tx)).is_ok() {
        let _ = rx.recv_timeout(Duration::from_secs(1));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(dir: &Path, day: usize) -> PathBuf {
        dir.join(format!("2026-12-{day:02}_12-45-01.123-12.log"))
    }

    #[test]
    fn logs_are_scoped_to_the_run_and_keep_existing_diagnostics() {
        let dir = tempfile::tempdir().unwrap();
        let settings = dir.path().join("settings.json");
        let legacy = dir.path().join("LDtk.log");
        fs::write(&legacy, "old").unwrap();
        let ctx = egui::Context::default();
        record(&ctx, Some(&settings), "first", false);
        record(&ctx, Some(&settings), "first", false);
        event(Some(&settings), Level::Warning, "warning");
        record(&ctx, Some(&settings), "错误\n详情", true);
        flush();
        let active = path(Some(&settings)).unwrap();
        assert_eq!(active.parent().unwrap(), dir.path().join("logs"));
        let log = fs::read_to_string(&active).unwrap();
        assert_eq!(log.lines().count(), 3);
        assert!(log.contains("INFO first"));
        assert!(log.contains("WARN warning"));
        assert!(log.contains("ERROR 错误 详情"));
        assert_eq!(fs::read_to_string(legacy).unwrap(), "old");
        assert_eq!(sessions(active.parent().unwrap()).unwrap().len(), 1);
    }

    #[test]
    fn rollover_keeps_one_session_in_chronological_order() {
        let dir = tempfile::tempdir().unwrap();
        let active = session(dir.path(), 1);
        let mut log = None;
        let full = "x".repeat(PART_BYTES as usize);
        LogFile::append(&mut log, &active, &full).unwrap();
        LogFile::append(&mut log, &active, &full).unwrap();
        LogFile::append(&mut log, &active, "last\n").unwrap();
        let groups = sessions(dir.path()).unwrap();
        assert_eq!(groups.len(), 1);
        assert_eq!(
            groups.values().next().unwrap(),
            &[
                active.with_extension("000001.log"),
                active.with_extension("000002.log"),
                active.clone()
            ]
        );
        assert_eq!(fs::read_to_string(active).unwrap(), "last\n");
    }

    #[test]
    fn session_limit_removes_all_old_parts_but_preserves_unrelated_files() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for i in 1..=MAX_SESSIONS {
            fs::write(session(root, i), "test").unwrap();
        }
        let part = session(root, 1).with_extension("000001.log");
        fs::write(&part, "old").unwrap();
        let unrelated = root.join("2026-12-01_12-45-01.123-12.extra.log");
        fs::write(&unrelated, "keep").unwrap();
        LogFile::append(&mut None, &session(root, 21), "now").unwrap();
        assert_eq!(sessions(root).unwrap().len(), MAX_SESSIONS);
        assert!(!session(root, 1).exists());
        assert!(!part.exists());
        assert!(session(root, 2).exists());
        assert_eq!(fs::read_to_string(unrelated).unwrap(), "keep");
    }

    #[test]
    fn total_limit_is_checked_while_appending_without_rotating() {
        let dir = tempfile::tempdir().unwrap();
        let active = session(dir.path(), 3);
        for i in 1..=10 {
            let part = active.with_extension(format!("{i:06}.log"));
            File::create(part).unwrap().set_len(PART_BYTES - 1).unwrap();
        }
        let first = active.with_extension("000001.log");
        let mut log = None;
        LogFile::append(&mut log, &active, "1234567890").unwrap();
        assert!(first.exists());
        LogFile::append(&mut log, &active, "x").unwrap();
        assert!(!first.exists());
        assert!(active.with_extension("000002.log").exists());
        assert_eq!(fs::read_to_string(active).unwrap(), "1234567890x");
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn cleanup_does_not_delete_another_editors_live_file() {
        let dir = tempfile::tempdir().unwrap();
        let active = session(dir.path(), 1);
        let _writer = LogFile::open(&active).unwrap();
        assert!(remove_inactive(&active).is_err());
        assert!(active.exists());
    }
}
