//! One med for every project: the first `med` started listens on a socket
//! in the state directory, and a `med` started after it sends what its
//! command line came to there and exits, for the first to open. With
//! `-w`, it exits once what was opened is closed.
//!
//! Who listens is settled before GPUI starts. The socket can be reached
//! only by this user: what is sent may run code (`-c 'eval …'`).

use crate::cli::Start;
use futures::StreamExt as _;
use futures::channel::{mpsc, oneshot};
use gpui::App;
use serde::{Deserialize, Serialize};
use std::io::{self, BufRead as _, BufReader, Read as _, Write as _};
use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

/// Changed when what is sent changes: a med from before an upgrade, still
/// running, is told so. 2: `wait`, which a med before it would not do.
/// 3: what `-` read from stdin, which it would leave out.
const VERSION: u32 = 3;

/// The longest request read: a command line, and what `-` read.
const MOST: u64 = 64 << 20;

/// How long a `med` waits for the one running to answer. Long enough for
/// one still starting: it answers once its init file ran.
const WAIT: Duration = Duration::from_secs(30);

/// How long a med quitting waits for the answers it owes to be written,
/// for a `med -w` to hear that it is done.
const QUITTING: Duration = Duration::from_secs(1);

/// What a `med` sends: what its command line came to.
#[derive(Serialize, Deserialize, Debug, PartialEq)]
pub struct Request {
    version: u32,
    pub start: Start,
    /// Answer again once what was opened is closed (`-w`).
    #[serde(default)]
    pub wait: bool,
}

impl Request {
    pub fn new(start: Start, wait: bool) -> Self {
        Request {
            version: VERSION,
            start,
            wait,
        }
    }

    /// The line sent, or why it cannot be: it is too long for the med
    /// running to read.
    pub fn line(&self) -> Result<String, String> {
        let mut line = serde_json::to_string(self)
            .map_err(|error| format!("Cannot send the command line to the running med: {error}"))?;
        line.push('\n');
        if line.len() as u64 > MOST {
            return Err(format!(
                "What was read from stdin is over {} MiB, more than med sends to another med: med -n - opens it in a med of its own",
                MOST >> 20
            ));
        }
        Ok(line)
    }
}

/// An answer: that it was opened, or what went wrong; for a request that
/// waits, then another once it was closed.
#[derive(Serialize, Deserialize, Debug, PartialEq, Default)]
struct Reply {
    error: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    done: bool,
}

/// The socket in `state_dir`.
pub fn socket_in(state_dir: &Path) -> PathBuf {
    state_dir.join("med.sock")
}

/// What `connect` found.
pub enum Found {
    /// A med was running, and was sent the request: what it said. Given
    /// none to send, it was left alone.
    Sent(Result<(), String>),
    /// None was: this one listens, and opens the window itself.
    Listen(Listener),
    /// None was, and this one cannot listen, for this reason: it opens
    /// the window itself all the same.
    Alone(String),
}

/// Send `request` to the med listening at `path`, or else listen there.
/// With no request, only listen: a med listening already is left to it.
pub fn connect(path: &Path, request: Option<&Request>) -> Found {
    match UnixStream::connect(path) {
        Ok(stream) => Found::Sent(sent(stream, request)),
        // Not there, or there from a med that is gone.
        Err(error) if gone(&error) => listen(path, request),
        Err(error) => Found::Alone(format!("{}: {error}", path.display())),
    }
}

/// What `reach` found.
pub enum Reached {
    /// A med was running, and was sent the request: what it said.
    Sent(Result<(), String>),
    /// None is running.
    Gone,
    /// What is at `path` cannot be reached, for this reason.
    Unreachable(String),
}

/// Send `request` to the med listening at `path`, if there is one.
pub fn reach(path: &Path, request: &Request) -> Reached {
    match UnixStream::connect(path) {
        Ok(stream) => Reached::Sent(send(stream, request)),
        Err(error) if gone(&error) => Reached::Gone,
        Err(error) => Reached::Unreachable(format!("{}: {error}", path.display())),
    }
}

fn gone(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
    )
}

fn sent(stream: UnixStream, request: Option<&Request>) -> Result<(), String> {
    match request {
        Some(request) => send(stream, request),
        None => Ok(()),
    }
}

fn send(mut stream: UnixStream, request: &Request) -> Result<(), String> {
    let line = request.line()?;
    let failed = |error: io::Error| format!("The running med did not answer: {error}");
    stream.write_all(line.as_bytes()).map_err(failed)?;
    stream.set_read_timeout(Some(WAIT)).map_err(failed)?;
    let mut reader = BufReader::new(stream);
    if read_reply(&mut reader)?.is_none() {
        return Err("The running med closed the connection".to_string());
    }
    if !request.wait {
        return Ok(());
    }
    // As long as the files are open. macOS refuses this once the med
    // is gone, which the read then finds.
    reader.get_ref().set_read_timeout(None).ok();
    match read_reply(&mut reader)? {
        Some(reply) if reply.done => Ok(()),
        _ => Err("The running med stopped before the files were closed".to_string()),
    }
}

/// Read an answer, and what went wrong as the error. `None` if the
/// connection was closed.
fn read_reply(reader: &mut BufReader<UnixStream>) -> Result<Option<Reply>, String> {
    let mut answer = String::new();
    match reader.read_line(&mut answer) {
        Ok(0) => return Ok(None),
        Ok(_) => {}
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
            ) =>
        {
            return Err(format!(
                "The running med did not answer in {} s: med -n starts another",
                WAIT.as_secs()
            ));
        }
        Err(error) => return Err(format!("The running med did not answer: {error}")),
    }
    let reply: Reply = serde_json::from_str(&answer)
        .map_err(|_| "The running med is another version: quit it, or med -n".to_string())?;
    match reply.error {
        Some(error) => Err(error),
        None => Ok(Some(reply)),
    }
}

/// Listen at `path`. The socket is made under another name, closed to
/// other users, and then linked to `path`: a link fails if `path` is
/// there, so of two meds started at once only one listens, and the other
/// sends to it.
fn listen(path: &Path, request: Option<&Request>) -> Found {
    let alone = |error: io::Error| Found::Alone(format!("{}: {error}", path.display()));
    let Some(dir) = path.parent() else {
        return alone(io::ErrorKind::InvalidInput.into());
    };
    if let Err(error) = std::fs::create_dir_all(dir) {
        return alone(error);
    }
    let made = dir.join(format!(".med.{}.sock", std::process::id()));
    std::fs::remove_file(&made).ok();
    let listener = match UnixListener::bind(&made) {
        Ok(listener) => listener,
        Err(error) => return alone(error),
    };
    let linked = std::fs::set_permissions(&made, std::fs::Permissions::from_mode(0o600))
        .and_then(|()| link(&made, path, request));
    std::fs::remove_file(&made).ok();
    match linked {
        Ok(None) => match std::fs::metadata(path) {
            Ok(meta) => Found::Listen(Listener {
                listener,
                path: path.to_path_buf(),
                own: Own {
                    inode: meta.ino(),
                    _pin: pin(path),
                },
            }),
            Err(error) => alone(error),
        },
        Ok(Some(sent)) => Found::Sent(sent),
        Err(error) => alone(error),
    }
}

/// Link the socket `made` to `path`. If another med is listening there,
/// send it `request` instead, and give what it said; if one was and is
/// gone, take its place.
fn link(
    made: &Path,
    path: &Path,
    request: Option<&Request>,
) -> io::Result<Option<Result<(), String>>> {
    for _ in 0..3 {
        match std::fs::hard_link(made, path) {
            Ok(()) => return Ok(None),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
        match UnixStream::connect(path) {
            Ok(stream) => return Ok(Some(sent(stream, request))),
            Err(error) if gone(&error) => {
                std::fs::remove_file(path).ok();
            }
            Err(error) => return Err(error),
        }
    }
    Err(io::ErrorKind::AddrInUse.into())
}

/// The socket this med listens on. Taken away when it quits, unless
/// another med has put its own there since.
pub struct Listener {
    listener: UnixListener,
    path: PathBuf,
    own: Own,
}

/// Which socket file is this med's: its inode, and on Linux a handle on
/// the file that keeps the number from going to another file while med
/// runs. Linux gives a freed inode number out again at once, so the
/// socket another med made in its place could have it.
struct Own {
    inode: u64,
    _pin: Option<std::fs::File>,
}

/// A handle on the file at `path` that opens nothing, `O_PATH`, held for
/// its inode. Other systems do not hand an inode number out again so
/// soon, and have no such handle.
#[cfg(target_os = "linux")]
fn pin(path: &Path) -> Option<std::fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_PATH | libc::O_NOFOLLOW)
        .open(path)
        .ok()
}

#[cfg(not(target_os = "linux"))]
fn pin(_: &Path) -> Option<std::fs::File> {
    None
}

impl Listener {
    pub fn path(&self) -> &Path {
        &self.path
    }

    fn remove(path: &Path, own: &Own) {
        if std::fs::metadata(path).is_ok_and(|meta| meta.ino() == own.inode) {
            std::fs::remove_file(path).ok();
        }
    }
}

/// What was opened, to wait on: answered, or dropped, once it is closed.
pub type Closed = oneshot::Receiver<()>;

/// What to do with a command line sent to this med, and whether the
/// `med` that sent it waits until it is closed: what goes wrong is said
/// to that `med`.
pub type Open = fn(Start, bool, &mut App) -> Result<Option<Closed>, String>;

/// A request read on a connection, and where to say what became of it.
type Handed = (Request, oneshot::Sender<Result<Option<Closed>, String>>);

/// What the connections share: the answers still to be written, for a
/// med quitting to write them first.
#[derive(Default)]
struct Owed {
    /// How many connections have an answer still to write.
    count: Mutex<usize>,
    written: Condvar,
    /// Told when med quits, for each connection waiting until what it
    /// opened is closed; `None` once it is quitting.
    quitting: Mutex<Option<Vec<oneshot::Sender<()>>>>,
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Owed {
    fn new() -> Self {
        Owed {
            quitting: Mutex::new(Some(Vec::new())),
            ..Owed::default()
        }
    }

    /// An answer is owed until what this gives is dropped.
    fn begin(&self) -> Owing<'_> {
        *locked(&self.count) += 1;
        Owing(self)
    }

    /// What is told when med quits; `None` if it is quitting already.
    fn on_quit(&self) -> Option<oneshot::Receiver<()>> {
        let mut quitting = locked(&self.quitting);
        let (tell, told) = oneshot::channel();
        quitting.as_mut()?.push(tell);
        Some(told)
    }

    /// Tell the connections waiting that med is quitting, and wait for
    /// what is owed to be written, for `QUITTING` at most.
    fn quit(&self) {
        for tell in locked(&self.quitting).take().into_iter().flatten() {
            tell.send(()).ok();
        }
        let count = locked(&self.count);
        let _ = self
            .written
            .wait_timeout_while(count, QUITTING, |count| *count > 0);
    }
}

struct Owing<'a>(&'a Owed);

impl Drop for Owing<'_> {
    fn drop(&mut self) {
        *locked(&self.0.count) -= 1;
        self.0.written.notify_all();
    }
}

/// Take command lines from other `med`s, and `open` each, one after
/// another.
/// Begun once the first window is up, if there is one: until then they
/// wait.
pub fn serve(listener: Listener, open: Open, cx: &mut App) {
    let Listener {
        listener,
        path,
        own,
    } = listener;
    let owed = Arc::new(Owed::new());
    cx.on_app_quit({
        let owed = owed.clone();
        move |_| {
            Listener::remove(&path, &own);
            // A `med -w` hears it is done before med is gone.
            owed.quit();
            async {}
        }
    })
    .detach();
    let (requests, mut received) = mpsc::unbounded::<Handed>();
    std::thread::Builder::new()
        .name("med socket".to_string())
        .spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { continue };
                if requests.is_closed() {
                    return;
                }
                // Each on its own: one waited on does not hold up the next.
                let requests = requests.clone();
                let owed = owed.clone();
                std::thread::spawn(move || answer(stream, &requests, &owed).ok());
            }
        })
        .ok();
    cx.spawn(async move |cx| {
        while let Some((request, reply)) = received.next().await {
            let opened = cx.update(|cx| open(request.start, request.wait, cx));
            reply.send(opened).ok();
        }
    })
    .detach();
}

/// Read one request from `stream`, hand it on, and write the answer; for
/// one that waits, write another once what it opened is closed, or med
/// quits.
fn answer(
    stream: UnixStream,
    requests: &mpsc::UnboundedSender<Handed>,
    owed: &Owed,
) -> io::Result<()> {
    // A client that sends nothing does not hold up the next.
    stream.set_read_timeout(Some(WAIT))?;
    let mut line = String::new();
    BufReader::new((&stream).take(MOST)).read_line(&mut line)?;
    // A med only listening, which found this one listening: nothing asked.
    if line.is_empty() {
        return Ok(());
    }
    let _owing = owed.begin();
    let (reply, closed) = match read_request(&line) {
        Ok(request) => {
            let (reply, replied) = oneshot::channel();
            requests
                .unbounded_send((request, reply))
                .map_err(|_| io::Error::from(io::ErrorKind::BrokenPipe))?;
            match futures::executor::block_on(replied) {
                Ok(Ok(closed)) => (Reply::default(), closed),
                Ok(Err(error)) => (said(error), None),
                Err(_) => (said("med is quitting".to_string()), None),
            }
        }
        Err(error) => (said(error), None),
    };
    write_reply(&stream, &reply)?;
    if let Some(closed) = closed {
        if let Some(quit) = owed.on_quit() {
            futures::executor::block_on(futures::future::select(closed, quit));
        }
        let done = Reply {
            error: None,
            done: true,
        };
        write_reply(&stream, &done)?;
    }
    Ok(())
}

fn said(error: String) -> Reply {
    Reply {
        error: Some(error),
        done: false,
    }
}

fn write_reply(stream: &UnixStream, reply: &Reply) -> io::Result<()> {
    let mut text = serde_json::to_string(reply).unwrap_or_default();
    text.push('\n');
    let mut stream = stream;
    stream.write_all(text.as_bytes())
}

fn read_request(line: &str) -> Result<Request, String> {
    #[derive(Deserialize)]
    struct Versioned {
        version: u32,
    }
    let other = || "The running med is another version: quit it, or med -n".to_string();
    let versioned: Versioned = serde_json::from_str(line).map_err(|_| other())?;
    if versioned.version != VERSION {
        return Err(other());
    }
    serde_json::from_str(line).map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::FileArg;

    /// A directory short enough for a socket's path, which may be 104
    /// bytes at most.
    fn short_dir(name: &str) -> PathBuf {
        let dir = PathBuf::from("/tmp").join(format!("med-{}-{name}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn start() -> Start {
        Start {
            root: PathBuf::from("/p"),
            files: vec![FileArg {
                path: PathBuf::from("/p/a.rs"),
                line: Some(3),
                column: None,
            }],
            commands: vec!["vs".to_string()],
            stdin: Some("piped\r\nin\n".to_string()),
        }
    }

    fn request() -> Request {
        Request::new(start(), false)
    }

    /// Wait until nothing listens at `path`. A git another test starts
    /// at the moment a socket is made can hold it open until git exits,
    /// as macOS marks it to close on exec only after making it.
    fn closed(path: &Path) {
        for _ in 0..250 {
            if UnixStream::connect(path).is_err() {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("{} is still listened on", path.display());
    }

    fn listening(found: Found) -> Listener {
        match found {
            Found::Listen(listener) => listener,
            Found::Sent(sent) => panic!("sent instead of listening: {sent:?}"),
            Found::Alone(why) => panic!("not listening: {why}"),
        }
    }

    /// Answer one request on `listener` with `reply`, and give what was
    /// sent.
    fn answer_once(listener: Listener, reply: Option<&str>) -> std::thread::JoinHandle<Start> {
        let reply = reply.map(str::to_string);
        std::thread::spawn(move || {
            let (stream, _) = listener.listener.accept().unwrap();
            let mut line = String::new();
            BufReader::new(&stream).read_line(&mut line).unwrap();
            let request = read_request(&line).unwrap();
            let reply = Reply {
                error: reply,
                done: false,
            };
            write_reply(&stream, &reply).unwrap();
            request.start
        })
    }

    #[test]
    fn the_first_listens_and_the_next_sends() {
        let dir = short_dir("send");
        let path = socket_in(&dir);
        let listener = listening(connect(&path, Some(&request())));
        // Only this user can reach it.
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        assert!(
            !dir.join(format!(".med.{}.sock", std::process::id()))
                .exists()
        );

        let server = answer_once(listener, None);
        assert!(matches!(
            connect(&path, Some(&request())),
            Found::Sent(Ok(()))
        ));
        assert_eq!(server.join().unwrap(), start());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn what_goes_wrong_there_is_said_here() {
        let dir = short_dir("error");
        let path = socket_in(&dir);
        let listener = listening(connect(&path, Some(&request())));
        let server = answer_once(listener, Some("cannot open /p"));
        match connect(&path, Some(&request())) {
            Found::Sent(Err(error)) => assert_eq!(error, "cannot open /p"),
            _ => panic!(),
        }
        server.join().unwrap();
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_socket_left_behind_is_taken_over() {
        let dir = short_dir("stale");
        let path = socket_in(&dir);
        // Listened on, and the med gone without taking it away.
        let listener = listening(connect(&path, Some(&request())));
        drop(listener);
        closed(&path);
        assert!(path.exists());
        let listener = listening(connect(&path, Some(&request())));
        let server = answer_once(listener, None);
        assert!(matches!(
            connect(&path, Some(&request())),
            Found::Sent(Ok(()))
        ));
        server.join().unwrap();
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn only_its_own_socket_is_taken_away() {
        let dir = short_dir("remove");
        let path = socket_in(&dir);
        // Its socket closed, as when it quits, but not yet taken away.
        let Listener {
            listener,
            path: old,
            own,
        } = listening(connect(&path, Some(&request())));
        drop(listener);
        closed(&path);
        // Another med put its own there since.
        std::fs::remove_file(&old).unwrap();
        let other = listening(connect(&path, Some(&request())));
        Listener::remove(&path, &own);
        assert!(path.exists());
        Listener::remove(&path, &other.own);
        assert!(!path.exists());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_path_too_long_for_a_socket_leaves_it_alone() {
        let dir = short_dir("long").join("x".repeat(120));
        assert!(matches!(
            connect(&socket_in(&dir), Some(&request())),
            Found::Alone(_)
        ));
        std::fs::remove_dir_all(short_dir("long")).ok();
    }

    #[test]
    fn another_version_is_told_so() {
        let error = read_request("{\"version\":0,\"start\":null}").unwrap_err();
        assert!(error.contains("another version"), "{error}");
        let line = serde_json::to_string(&request()).unwrap();
        assert_eq!(read_request(&line).unwrap(), request());
        // From a med before `wait`, or before stdin, which it is told it
        // is: it would leave them out.
        for version in [1, 2] {
            let before = line.replace(
                &format!("\"version\":{VERSION}"),
                &format!("\"version\":{version}"),
            );
            assert_ne!(before, line);
            assert!(
                read_request(&before)
                    .unwrap_err()
                    .contains("another version")
            );
        }
    }

    #[test]
    fn stdin_too_long_to_read_is_not_sent() {
        let mut start = start();
        start.stdin = Some("x".repeat(MOST as usize));
        let error = Request::new(start, false).line().unwrap_err();
        assert!(error.contains("med -n -"), "{error}");
        assert!(request().line().is_ok_and(|line| line.ends_with('\n')));
    }

    /// What `answer` writes back for `line`, the request handed on being
    /// answered with `reply`.
    fn answered(line: &str, reply: Option<&str>) -> (Reply, Option<Request>) {
        let (mut client, server) = UnixStream::pair().unwrap();
        let (requests, mut received) = mpsc::unbounded();
        let thread = std::thread::spawn(move || answer(server, &requests, &Owed::new()));
        client.write_all(line.as_bytes()).unwrap();
        // Not handed on, it is answered at once, and the channel closes.
        let handed: Option<Handed> = futures::executor::block_on(received.next());
        let handed = handed.map(|(request, sender)| {
            let opened = match reply {
                Some(error) => Err(error.to_string()),
                None => Ok(None),
            };
            sender.send(opened).unwrap();
            request
        });
        let mut text = String::new();
        BufReader::new(&client).read_line(&mut text).unwrap();
        thread.join().unwrap().unwrap();
        (serde_json::from_str(&text).unwrap(), handed)
    }

    #[test]
    fn a_request_is_handed_on_and_answered() {
        let mut line = serde_json::to_string(&request()).unwrap();
        line.push('\n');
        assert_eq!(answered(&line, None), (Reply::default(), Some(request())));
        let (reply, _) = answered(&line, Some("cannot open /p"));
        assert_eq!(reply.error.as_deref(), Some("cannot open /p"));

        // Not a request, or from another version: answered so, here.
        for line in ["hello\n", "{\"version\":0,\"start\":null}\n"] {
            let (reply, handed) = answered(line, None);
            assert!(handed.is_none());
            let error = reply.error.unwrap();
            assert!(error.contains("another version"), "{error}");
        }
        let (reply, _) = answered(&format!("{{\"version\":{VERSION},\"start\":1}}\n"), None);
        assert!(reply.error.is_some());
    }

    /// A `med -w` sending to a med that hands its request on: the
    /// request, where to say it was opened, what the `med` was told in
    /// the end, and the med's side.
    struct Waiting {
        handed: Handed,
        told: std::sync::mpsc::Receiver<Result<(), String>>,
        owed: Arc<Owed>,
        server: std::thread::JoinHandle<io::Result<()>>,
    }

    fn waiting() -> Waiting {
        let (client, server) = UnixStream::pair().unwrap();
        let (requests, mut received) = mpsc::unbounded();
        let owed = Arc::new(Owed::new());
        let server = std::thread::spawn({
            let owed = owed.clone();
            move || answer(server, &requests, &owed)
        });
        let (tell, told) = std::sync::mpsc::channel();
        std::thread::spawn(move || tell.send(send(client, &Request::new(start(), true))));
        let handed = futures::executor::block_on(received.next()).unwrap();
        Waiting {
            handed,
            told,
            owed,
            server,
        }
    }

    #[test]
    fn a_med_waiting_is_answered_once_what_it_opened_is_closed() {
        let Waiting {
            handed: (request, reply),
            told,
            owed: _owed,
            server,
        } = waiting();
        assert!(request.wait);
        let (closed, done) = oneshot::channel();
        reply.send(Ok(Some(done))).unwrap();
        // Opened, and not closed yet: it waits.
        assert!(told.recv_timeout(Duration::from_millis(200)).is_err());
        closed.send(()).unwrap();
        assert_eq!(told.recv_timeout(Duration::from_secs(5)).unwrap(), Ok(()));
        server.join().unwrap().unwrap();
    }

    #[test]
    fn a_med_quitting_tells_the_ones_waiting_first() {
        let Waiting {
            handed: (_, reply),
            told,
            owed,
            server,
        } = waiting();
        let (_open, done) = oneshot::channel::<()>();
        reply.send(Ok(Some(done))).unwrap();
        assert!(told.recv_timeout(Duration::from_millis(200)).is_err());
        // What is still open stays so: med quits all the same.
        owed.quit();
        assert_eq!(*locked(&owed.count), 0);
        assert_eq!(told.recv_timeout(Duration::from_secs(5)).unwrap(), Ok(()));
        server.join().unwrap().unwrap();
        // One that comes to wait after is not held up.
        assert!(owed.on_quit().is_none());
    }

    #[test]
    fn a_med_gone_before_closing_is_a_failure() {
        let (client, server) = UnixStream::pair().unwrap();
        std::thread::spawn(move || {
            let mut line = String::new();
            BufReader::new(&server).read_line(&mut line).unwrap();
            write_reply(&server, &Reply::default()).unwrap();
            // And gone, without a second answer.
        });
        let error = send(client, &Request::new(start(), true)).unwrap_err();
        assert!(error.contains("stopped before"), "{error}");
    }

    #[test]
    fn a_med_only_listening_leaves_the_one_there_alone() {
        let dir = short_dir("serve");
        let path = socket_in(&dir);
        let listener = listening(connect(&path, Some(&request())));
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.listener.accept().unwrap();
            let mut line = String::new();
            BufReader::new(&stream).read_line(&mut line).unwrap();
            line
        });
        assert!(matches!(connect(&path, None), Found::Sent(Ok(()))));
        assert_eq!(server.join().unwrap(), "");
        std::fs::remove_dir_all(&dir).ok();
    }
}
