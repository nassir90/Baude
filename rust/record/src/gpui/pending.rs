//! One FIFO for pending snapshots. Never send a revision before its file is durable.
use super::hosted::Books;
use std::{fs::File, io, path::PathBuf, sync::mpsc, time::Instant};

type Job = (Vec<Books>, Box<dyn FnOnce(io::Result<()>) + Send>);

pub(super) struct Writer {
    jobs: mpsc::Sender<Job>,
    failures: mpsc::Receiver<String>,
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
        (Self { jobs, failures }, restored)
    }

    pub fn submit(&self, books: Vec<Books>, complete: impl FnOnce(bool) + Send + 'static) {
        if let Err(e) = self.jobs.send((books, Box::new(move |r| complete(r.is_ok())))) {
            (e.0.1)(Err(io::ErrorKind::BrokenPipe.into()));
        }
    }

    pub fn failure(&self) -> Option<String> {
        self.failures.try_iter().last()
    }

    pub fn finish(&self, books: Vec<Books>, until: Instant) -> io::Result<()> {
        let (tx, rx) = mpsc::channel();
        self.jobs.send((books, Box::new(move |r| { let _ = tx.send(r); }))).map_err(|_| io::ErrorKind::BrokenPipe)?;
        rx.recv_timeout(until.saturating_duration_since(Instant::now())).map_err(|_| io::ErrorKind::TimedOut)?
    }
}
