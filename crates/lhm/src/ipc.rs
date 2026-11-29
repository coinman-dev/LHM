//! Unix socket between the background process and the main window. It also
//! makes sure only one background process runs per user.

use std::fs::File;
use std::io::{self, BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::mpsc::{SyncSender, sync_channel};

use serde::{Deserialize, Serialize};

use crate::engine::{History, Snapshot};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ToDaemon {
    /// The main window wants snapshots.
    Subscribe,
    ResetMinMax,
    ResetPlot,
    /// Config or prefs changed on disk.
    Reload,
    ShowWindow,
    Exit,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ToWindow {
    Snapshot(Snapshot),
    History(History),
    Close,
}

fn runtime_dir() -> io::Result<PathBuf> {
    // Falling back to a shared directory such as /tmp would let other users
    // squat on the socket.
    std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or_else(|| io::Error::other("XDG_RUNTIME_DIR is not set"))
}

fn socket_path() -> io::Result<PathBuf> {
    match std::env::var_os("LHM_SOCKET") {
        Some(path) => Ok(PathBuf::from(path)),
        None => Ok(runtime_dir()?.join("lhm.sock")),
    }
}

pub struct Server {
    listener: UnixListener,
    path: PathBuf,
    /// Held for the lifetime of the process.
    _lock: File,
}

impl Server {
    /// `Ok(None)` means another instance is already running.
    pub fn bind() -> io::Result<Option<Self>> {
        let path = socket_path()?;
        let lock = File::create(path.with_extension("lock"))?;
        match lock.try_lock() {
            Ok(()) => {}
            Err(std::fs::TryLockError::WouldBlock) => return Ok(None),
            Err(std::fs::TryLockError::Error(e)) => return Err(e),
        }
        // We own the lock, so a leftover socket belongs to a dead process.
        let _ = std::fs::remove_file(&path);
        let listener = UnixListener::bind(&path)?;
        Ok(Some(Self { listener, path, _lock: lock }))
    }

    /// Serve clients on background threads. `on_message` receives every
    /// message with a handle for answering; it returns false to stop.
    pub fn serve(self, on_message: impl Fn(ToDaemon, Client) -> bool + Send + Clone + 'static) -> Guard {
        let guard = Guard { path: self.path, _lock: self._lock };
        std::thread::spawn(move || {
            for stream in self.listener.incoming() {
                let Ok(stream) = stream else { continue };
                let on_message = on_message.clone();
                std::thread::spawn(move || serve_client(stream, on_message));
            }
        });
        guard
    }
}

/// Removes the socket when the background process ends.
pub struct Guard {
    path: PathBuf,
    _lock: File,
}

impl Drop for Guard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Sending side of a connected main window.
#[derive(Clone)]
pub struct Client {
    tx: SyncSender<std::sync::Arc<str>>,
}

impl Client {
    /// False when the client is gone or hopelessly behind.
    pub fn send(&self, line: std::sync::Arc<str>) -> bool {
        self.tx.try_send(line).is_ok()
    }
}

/// One message as a newline-terminated line.
pub fn encode<T: Serialize>(message: &T) -> String {
    let mut line = serde_json::to_string(message).unwrap_or_default();
    line.push('\n');
    line
}

fn serve_client(stream: UnixStream, on_message: impl Fn(ToDaemon, Client) -> bool) {
    let Ok(mut writer) = stream.try_clone() else { return };
    let (tx, rx) = sync_channel::<std::sync::Arc<str>>(32);
    std::thread::spawn(move || {
        for line in rx {
            if writer.write_all(line.as_bytes()).is_err() {
                break;
            }
        }
        let _ = writer.shutdown(std::net::Shutdown::Both);
    });
    let client = Client { tx };
    for line in BufReader::new(stream).lines() {
        let Ok(line) = line else { break };
        match serde_json::from_str(&line) {
            Ok(message) => {
                if !on_message(message, client.clone()) {
                    break;
                }
            }
            Err(e) => eprintln!("lhm: bad message: {e}"),
        }
    }
}

/// Connection from the main window (or a second `lhm`) to the daemon.
pub struct Connection {
    stream: UnixStream,
}

impl Connection {
    pub fn open() -> io::Result<Self> {
        Ok(Self { stream: UnixStream::connect(socket_path()?)? })
    }

    pub fn send(&mut self, message: &ToDaemon) -> io::Result<()> {
        self.stream.write_all(encode(message).as_bytes())
    }

    /// Call `on_message` for everything the daemon sends, until it goes away.
    pub fn listen(
        &self,
        mut on_message: impl FnMut(Option<ToWindow>) + Send + 'static,
    ) -> io::Result<()> {
        let reader = BufReader::new(self.stream.try_clone()?);
        std::thread::spawn(move || {
            for line in reader.lines() {
                let Ok(line) = line else { break };
                match serde_json::from_str(&line) {
                    Ok(message) => on_message(Some(message)),
                    Err(e) => eprintln!("lhm: bad message: {e}"),
                }
            }
            on_message(None);
        });
        Ok(())
    }
}
