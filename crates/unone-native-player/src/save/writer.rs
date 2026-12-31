//! Writes the save on a thread of its own. A synced write takes longer than a frame has left, so no tick waits for one:
//! the thread writes the newest it was given, and what it could not write is told to the tick that asks next.
use std::{
    fs, io::Write,
    path::{Path, PathBuf},
    sync::mpsc::{Receiver, Sender, SyncSender, channel, sync_channel},
    thread::JoinHandle,
};

enum Task {
    Write(String),
    /// Answered once everything given before is written.
    Tell(SyncSender<()>),
}

pub(super) struct Writer {
    path: PathBuf,
    /// None once the thread is told to end.
    tasks: Option<Sender<Task>>,
    failures: Receiver<String>,
    thread: Option<JoinHandle<()>>,
}

impl Writer {
    pub(super) fn new(path: PathBuf) -> Self {
        let (tasks, given) = channel();
        let (tell, failures) = channel();
        let to = path.clone();
        let thread = std::thread::Builder::new().name("unone-save".into()).spawn(move || write_all_given(&to, &given, &tell)).ok();
        Self { path, tasks: thread.is_some().then_some(tasks), failures, thread }
    }

    /// Has `text` written. The error is of an earlier write, which this one makes up for when it succeeds.
    pub(super) fn write(&self, text: &str) -> Result<(), String> {
        match &self.tasks {
            Some(tasks) if tasks.send(Task::Write(text.to_owned())).is_ok() => self.failure(),
            _ => write_atomic(&self.path, text),
        }
    }

    /// What could not be written since this was last asked.
    pub(super) fn failure(&self) -> Result<(), String> {
        self.failures.try_iter().last().map_or(Ok(()), Err)
    }

    /// Waits until everything given is written.
    pub(super) fn settle(&self) -> Result<(), String> {
        let (tell, told) = sync_channel(1);
        if self.tasks.as_ref().is_some_and(|tasks| tasks.send(Task::Tell(tell)).is_ok()) {
            let _ = told.recv();
        }
        self.failure()
    }
}

impl Drop for Writer {
    /// The last save is written before the game is gone.
    fn drop(&mut self) {
        self.tasks = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        if let Err(error) = self.failure() {
            eprintln!("{error}");
        }
    }
}

fn write_all_given(path: &Path, given: &Receiver<Task>, tell: &Sender<String>) {
    while let Ok(first) = given.recv() {
        // A newer save makes the ones before it needless.
        let (mut newest, mut asked) = (None, Vec::new());
        for task in std::iter::once(first).chain(given.try_iter()) {
            match task {
                Task::Write(text) => newest = Some(text),
                Task::Tell(answer) => asked.push(answer),
            }
        }
        if let Some(Err(error)) = newest.map(|text| write_atomic(path, &text)) {
            let _ = tell.send(error);
        }
        for answer in asked {
            let _ = answer.send(());
        }
    }
}

fn write_atomic(path: &Path, text: &str) -> Result<(), String> {
    let fail = |error: std::io::Error| format!("NATIVE_SAVE_WRITE_FAILED: {}: {error}", path.display());
    if let Some(dir) = path.parent().filter(|dir| !dir.as_os_str().is_empty()) {
        fs::create_dir_all(dir).map_err(fail)?;
    }
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".tmp");
    let temp = path.with_file_name(name);
    let mut file = fs::File::create(&temp).map_err(fail)?;
    file.write_all(text.as_bytes()).and_then(|()| file.sync_all()).map_err(fail)?;
    drop(file);
    fs::rename(&temp, path).map_err(fail)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_newest_is_on_disk_once_settled_or_gone_and_failures_are_told_once() {
        let dir = std::env::temp_dir().join(format!("unone-save-writer-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let path = dir.join("nested/save.json");
        let writer = Writer::new(path.clone());
        for turn in 0..50 {
            writer.write(&turn.to_string()).unwrap();
        }
        writer.settle().unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "49");
        writer.write("last").unwrap();
        drop(writer);
        assert_eq!(fs::read_to_string(&path).unwrap(), "last");
        assert!(!dir.join("nested/save.json.tmp").exists());
        // A folder is in the way.
        let writer = Writer::new(dir.join("nested"));
        writer.write("x").unwrap();
        assert!(writer.settle().unwrap_err().starts_with("NATIVE_SAVE_WRITE_FAILED"));
        assert_eq!(writer.failure(), Ok(()));
        drop(writer);
        fs::remove_dir_all(dir).unwrap();
    }
}
