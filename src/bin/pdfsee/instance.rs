//! Local launch requests. Only the owner consumes the private inbox. A sender
//! keeps its own window if the running reader cannot acknowledge the request.
use eframe::egui;
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::mpsc,
    time::Duration,
};

fn folder() -> io::Result<PathBuf> {
    let root =
        eframe::storage_dir("pdfsee").ok_or_else(|| io::Error::other("Missing data folder"))?;
    let dir = root.join(if cfg!(debug_assertions) {
        "launch-dev"
    } else {
        "launch"
    });
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.recursive(true).create(&dir)?;
    Ok(dir)
}
fn preference() -> io::Result<PathBuf> {
    Ok(folder()?.join("separate-windows"))
}
pub fn enabled() -> bool {
    !preference().is_ok_and(|p| p.exists())
}
pub fn set_enabled(on: bool) -> io::Result<()> {
    let path = preference()?;
    if on {
        match fs::remove_file(path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            result => result,
        }
    } else {
        fs::write(path, [])
    }
}

pub struct Owner {
    _lock: fs::File,
    dir: PathBuf,
}
pub enum Launch {
    Window(Option<Owner>),
    Forwarded,
}

fn claim(dir: &Path) -> io::Result<Option<Owner>> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(false);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.share_mode(0);
    }
    let file = match options.open(dir.join("owner.lock")) {
        #[cfg(windows)]
        Err(e) if e.raw_os_error() == Some(32) => return Ok(None),
        result => result?,
    };
    #[cfg(unix)]
    {
        use rustix::fs::{flock, FlockOperation};
        match flock(&file, FlockOperation::NonBlockingLockExclusive) {
            Err(rustix::io::Errno::WOULDBLOCK) => return Ok(None),
            result => result?,
        }
    }
    Ok(Some(Owner {
        _lock: file,
        dir: dir.to_owned(),
    }))
}

pub fn launch(paths: &[PathBuf]) -> io::Result<Launch> {
    let dir = folder()?;
    if let Some(owner) = claim(&dir)? {
        return Ok(Launch::Window(Some(owner)));
    }
    if !enabled() {
        return Ok(Launch::Window(None));
    }
    forward(&dir, paths)
}
fn forward(dir: &Path, paths: &[PathBuf]) -> io::Result<Launch> {
    let mut file = tempfile::NamedTempFile::new_in(dir)?;
    let paths = paths
        .iter()
        .map(std::path::absolute)
        .collect::<io::Result<Vec<_>>>()?;
    serde_json::to_writer(&mut file, &paths)?;
    file.flush()?;
    let path = file.path().with_extension("open");
    file.persist_noclobber(&path)?;
    for _ in 0..100 {
        std::thread::sleep(Duration::from_millis(30));
        if !path.try_exists()? {
            return Ok(Launch::Forwarded);
        }
    }
    match fs::remove_file(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Launch::Forwarded),
        result => {
            result?;
            Ok(Launch::Window(claim(dir)?))
        }
    }
}

pub struct Inbox {
    pub requests: mpsc::Receiver<Vec<PathBuf>>,
    _stop: mpsc::Sender<()>,
}
impl Owner {
    pub fn listen(self, ctx: egui::Context) -> Inbox {
        let (tx, requests) = mpsc::channel();
        let (stop, quit) = mpsc::channel();
        std::thread::spawn(move || {
            loop {
                if let Ok(entries) = fs::read_dir(&self.dir) {
                    for entry in entries.flatten() {
                        let path = entry.path();
                        if path.extension().is_some_and(|s| s == "open") {
                            let Ok(data) = fs::read(&path) else { continue };
                            let Ok(paths) = serde_json::from_slice::<Vec<PathBuf>>(&data) else {
                                continue;
                            };
                            if tx.send(paths).is_err() {
                                return;
                            }
                            let _ = fs::remove_file(path);
                            ctx.request_repaint();
                        }
                    }
                }
                if quit.recv_timeout(Duration::from_millis(220))
                    != Err(mpsc::RecvTimeoutError::Timeout)
                {
                    break;
                }
            }
            drop(self);
        });
        Inbox {
            requests,
            _stop: stop,
        }
    }
}

#[test]
fn concurrent_launch_forwards_paths_and_activation() {
    let dir = tempfile::tempdir().unwrap();
    let owner = claim(dir.path()).unwrap().unwrap();
    assert!(claim(dir.path()).unwrap().is_none());
    let inbox = owner.listen(egui::Context::default());
    for paths in [
        vec![PathBuf::from("中文 1.pdf"), PathBuf::from("2.pdf")],
        vec![],
    ] {
        assert!(matches!(
            forward(dir.path(), &paths).unwrap(),
            Launch::Forwarded
        ));
        assert_eq!(
            inbox.requests.recv().unwrap(),
            paths
                .iter()
                .map(|p| std::path::absolute(p).unwrap())
                .collect::<Vec<_>>()
        );
    }
}
