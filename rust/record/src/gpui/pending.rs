//! One FIFO for pending snapshots. Never send a revision before its file is durable.
use super::hosted::Books;
use std::{fs::File, io, path::PathBuf, sync::mpsc, time::Instant};

type Job = (Vec<Books>, Box<dyn FnOnce(io::Result<()>) + Send>);

pub(super) struct Writer {
    jobs: mpsc::Sender<Job>,
    failures: mpsc::Receiver<String>,
    warned: bool,
}

impl Writer {
    pub fn open(path: PathBuf) -> (Self, io::Result<(Vec<Books>, Option<PathBuf>)>) {
        let lock = (|| -> io::Result<File> {
            std::fs::create_dir_all(path.parent().unwrap())?;
            let file = File::options().create(true).truncate(false).write(true).read(true).open(path.with_extension("lock"))?;
            file.try_lock().map_err(|_| io::Error::other(client_core::copy::say("hosts.pending_in_use", &[])))?;
            Ok(file)
        })();
        let restored = match &lock {
            Ok(_) => Books::restore(&path),
            Err(e) => Err(io::Error::other(e.to_string())),
        };
        // A second process may send normally but must never touch the first process's file.
        let memory_only = lock.is_err();
        let blocked = restored.as_ref().err().map(ToString::to_string);
        let (jobs, rx) = mpsc::channel::<Job>();
        let (errors, failures) = mpsc::channel();
        std::thread::spawn(move || {
            let _lock = lock;
            let mut last = None;
            while let Ok((books, complete)) = rx.recv() {
                let saved = (|| {
                    if memory_only { return Ok(()); }
                    if let Some(why) = &blocked { return Err(io::Error::other(why.clone())); }
                    let bytes = serde_json::to_vec(&books)?;
                    if last.as_ref() != Some(&bytes) {
                        Books::persist(&path, &books)?;
                        last = Some(bytes);
                    }
                    Ok(())
                })();
                if let Err(e) = &saved { let _ = errors.send(e.to_string()); }
                complete(saved);
            }
        });
        (Self { jobs, failures, warned: false }, restored)
    }

    /// One that keeps nothing: put in another's place, that one's file is let go of.
    pub fn ended() -> Self {
        Self { jobs: mpsc::channel().0, failures: mpsc::channel().1, warned: false }
    }

    pub fn submit(&self, books: Vec<Books>, complete: impl FnOnce(bool) + Send + 'static) {
        if let Err(e) = self.jobs.send((books, Box::new(move |r| complete(r.is_ok())))) {
            (e.0.1)(Err(io::ErrorKind::BrokenPipe.into()));
        }
    }

    pub fn warn_once(&mut self, startup: Option<String>) -> Option<String> {
        let error = startup.or_else(|| self.failures.try_iter().last())?;
        (!std::mem::replace(&mut self.warned, true)).then_some(error)
    }

    pub fn finish(&self, books: Vec<Books>, until: Instant) -> io::Result<()> {
        let (tx, rx) = mpsc::channel();
        self.jobs.send((books, Box::new(move |r| { let _ = tx.send(r); }))).map_err(|_| io::ErrorKind::BrokenPipe)?;
        rx.recv_timeout(until.saturating_duration_since(Instant::now())).map_err(|_| io::ErrorKind::TimedOut)?
    }
}

#[test]
fn second_writer_sends_without_touching_the_first_writers_file() {
    let dir = std::env::temp_dir().join(format!("record-lock-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let path = dir.join("pending.json");
    std::fs::write(&path, "[]").unwrap();
    let (first, loaded) = Writer::open(path.clone());
    assert!(loaded.is_ok());
    let (mut second, blocked) = Writer::open(path.clone());
    let reason = blocked.unwrap_err().to_string();
    assert_eq!(second.warn_once(Some(reason.clone())), Some(reason.clone()));
    assert_eq!(second.warn_once(Some(reason)), None);
    let (tx, rx) = mpsc::channel();
    second.submit(vec![], move |dispatch| tx.send(dispatch).unwrap());
    assert!(rx.recv_timeout(std::time::Duration::from_secs(2)).unwrap());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "[]");
    drop((first, second));
    std::fs::remove_file(path.with_extension("lock")).unwrap();
    std::fs::remove_file(path).unwrap();
    std::fs::remove_dir(dir).unwrap();
}
