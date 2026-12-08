//! One med for every project: the first `med` started listens on a socket
//! in the state directory, and a `med` started after it sends what its
//! command line came to there and exits, for the first to open.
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
use std::time::Duration;

/// Changed when what is sent changes: a med from before an upgrade, still
/// running, is told so.
const VERSION: u32 = 1;

/// The longest request read: a command line, not a file.
const MOST: u64 = 1 << 20;

/// How long a `med` waits for the one running to answer. Long enough for
/// one still starting: it answers once its init file ran.
const WAIT: Duration = Duration::from_secs(30);

#[derive(Serialize, Deserialize)]
struct Request {
    version: u32,
    start: Start,
}

#[derive(Serialize, Deserialize, Debug, PartialEq, Default)]
struct Reply {
    error: Option<String>,
}

/// The socket in `state_dir`.
pub fn socket_in(state_dir: &Path) -> PathBuf {
    state_dir.join("med.sock")
}

/// What `connect` found.
pub enum Found {
    /// A med was running, and was sent the command line: what it said.
    Sent(Result<(), String>),
    /// None was: this one listens, and opens the window itself.
    Listen(Listener),
    /// None was, and this one cannot listen, for this reason: it opens
    /// the window itself all the same.
    Alone(String),
}

/// Send `start` to the med listening at `path`, or else listen there.
pub fn connect(path: &Path, start: &Start) -> Found {
    match UnixStream::connect(path) {
        Ok(stream) => Found::Sent(send(stream, start)),
        // Not there, or there from a med that is gone.
        Err(error) if gone(&error) => listen(path, start),
        Err(error) => Found::Alone(format!("{}: {error}", path.display())),
    }
}

fn gone(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
    )
}

fn send(mut stream: UnixStream, start: &Start) -> Result<(), String> {
    let request = Request {
        version: VERSION,
        start: start.clone(),
    };
    let mut line = serde_json::to_string(&request)
        .map_err(|error| format!("Cannot send the command line to the running med: {error}"))?;
    line.push('\n');
    let failed = |error: io::Error| format!("The running med did not answer: {error}");
    stream.write_all(line.as_bytes()).map_err(failed)?;
    stream.set_read_timeout(Some(WAIT)).map_err(failed)?;
    let mut answer = String::new();
    match BufReader::new(stream).read_line(&mut answer) {
        Ok(0) => return Err("The running med closed the connection".to_string()),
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
        Err(error) => return Err(failed(error)),
    }
    let reply: Reply = serde_json::from_str(&answer)
        .map_err(|_| "The running med is another version: quit it, or med -n".to_string())?;
    match reply.error {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

/// Listen at `path`. The socket is made under another name, closed to
/// other users, and then linked to `path`: a link fails if `path` is
/// there, so of two meds started at once only one listens, and the other
/// sends to it.
fn listen(path: &Path, start: &Start) -> Found {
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
        .and_then(|()| link(&made, path, start));
    std::fs::remove_file(&made).ok();
    match linked {
        Ok(None) => match std::fs::metadata(path) {
            Ok(meta) => Found::Listen(Listener {
                listener,
                path: path.to_path_buf(),
                inode: meta.ino(),
            }),
            Err(error) => alone(error),
        },
        Ok(Some(sent)) => Found::Sent(sent),
        Err(error) => alone(error),
    }
}

/// Link the socket `made` to `path`. If another med is listening there,
/// send it `start` instead, and give what it said; if one was and is
/// gone, take its place.
fn link(made: &Path, path: &Path, start: &Start) -> io::Result<Option<Result<(), String>>> {
    for _ in 0..3 {
        match std::fs::hard_link(made, path) {
            Ok(()) => return Ok(None),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
        match UnixStream::connect(path) {
            Ok(stream) => return Ok(Some(send(stream, start))),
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
    inode: u64,
}

impl Listener {
    pub fn path(&self) -> &Path {
        &self.path
    }

    fn remove(path: &Path, inode: u64) {
        if std::fs::metadata(path).is_ok_and(|meta| meta.ino() == inode) {
            std::fs::remove_file(path).ok();
        }
    }
}

/// What to do with a command line sent to this med: what goes wrong is
/// said to the `med` that sent it.
pub type Open = fn(Start, &mut App) -> Result<(), String>;

/// Take command lines from other `med`s, and `open` each, one after
/// another.
/// Begun once the first window is up: until then they wait.
pub fn serve(listener: Listener, open: Open, cx: &mut App) {
    let Listener {
        listener,
        path,
        inode,
    } = listener;
    cx.on_app_quit(move |_| {
        Listener::remove(&path, inode);
        async {}
    })
    .detach();
    let (requests, mut received) = mpsc::unbounded::<(Start, oneshot::Sender<Reply>)>();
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
                std::thread::spawn(move || answer(stream, &requests).ok());
            }
        })
        .ok();
    cx.spawn(async move |cx| {
        while let Some((start, reply)) = received.next().await {
            let opened = cx.update(|cx| open(start, cx));
            reply
                .send(Reply {
                    error: opened.err(),
                })
                .ok();
        }
    })
    .detach();
}

/// Read one request from `stream`, hand it on, and write the answer.
fn answer(
    stream: UnixStream,
    requests: &mpsc::UnboundedSender<(Start, oneshot::Sender<Reply>)>,
) -> io::Result<()> {
    // A client that sends nothing does not hold up the next.
    stream.set_read_timeout(Some(WAIT))?;
    let mut line = String::new();
    BufReader::new((&stream).take(MOST)).read_line(&mut line)?;
    let reply = match read_request(&line) {
        Ok(start) => {
            let (reply, replied) = oneshot::channel();
            requests
                .unbounded_send((start, reply))
                .map_err(|_| io::Error::from(io::ErrorKind::BrokenPipe))?;
            futures::executor::block_on(replied).unwrap_or(Reply {
                error: Some("med is quitting".to_string()),
            })
        }
        Err(error) => Reply { error: Some(error) },
    };
    let mut text = serde_json::to_string(&reply).unwrap_or_default();
    text.push('\n');
    (&stream).write_all(text.as_bytes())
}

fn read_request(line: &str) -> Result<Start, String> {
    #[derive(Deserialize)]
    struct Versioned {
        version: u32,
    }
    let other = || "The running med is another version: quit it, or med -n".to_string();
    let versioned: Versioned = serde_json::from_str(line).map_err(|_| other())?;
    if versioned.version != VERSION {
        return Err(other());
    }
    let request: Request = serde_json::from_str(line).map_err(|error| error.to_string())?;
    Ok(request.start)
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
        }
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
            let start = read_request(&line).unwrap();
            let reply = Reply { error: reply };
            let mut text = serde_json::to_string(&reply).unwrap();
            text.push('\n');
            (&stream).write_all(text.as_bytes()).unwrap();
            start
        })
    }

    #[test]
    fn the_first_listens_and_the_next_sends() {
        let dir = short_dir("send");
        let path = socket_in(&dir);
        let listener = listening(connect(&path, &start()));
        // Only this user can reach it.
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        assert!(
            !dir.join(format!(".med.{}.sock", std::process::id()))
                .exists()
        );

        let server = answer_once(listener, None);
        assert!(matches!(connect(&path, &start()), Found::Sent(Ok(()))));
        assert_eq!(server.join().unwrap(), start());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn what_goes_wrong_there_is_said_here() {
        let dir = short_dir("error");
        let path = socket_in(&dir);
        let listener = listening(connect(&path, &start()));
        let server = answer_once(listener, Some("cannot open /p"));
        match connect(&path, &start()) {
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
        let listener = listening(connect(&path, &start()));
        drop(listener);
        closed(&path);
        assert!(path.exists());
        let listener = listening(connect(&path, &start()));
        let server = answer_once(listener, None);
        assert!(matches!(connect(&path, &start()), Found::Sent(Ok(()))));
        server.join().unwrap();
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn only_its_own_socket_is_taken_away() {
        let dir = short_dir("remove");
        let path = socket_in(&dir);
        let listener = listening(connect(&path, &start()));
        let (old, inode) = (listener.path().to_path_buf(), listener.inode);
        drop(listener);
        closed(&path);
        // Another med put its own there since.
        std::fs::remove_file(&old).unwrap();
        let other = listening(connect(&path, &start()));
        Listener::remove(&path, inode);
        assert!(path.exists());
        Listener::remove(&path, other.inode);
        assert!(!path.exists());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_path_too_long_for_a_socket_leaves_it_alone() {
        let dir = short_dir("long").join("x".repeat(120));
        assert!(matches!(
            connect(&socket_in(&dir), &start()),
            Found::Alone(_)
        ));
        std::fs::remove_dir_all(short_dir("long")).ok();
    }

    #[test]
    fn another_version_is_told_so() {
        let error = read_request("{\"version\":0,\"start\":null}").unwrap_err();
        assert!(error.contains("another version"), "{error}");
        let line = serde_json::to_string(&Request {
            version: VERSION,
            start: start(),
        })
        .unwrap();
        assert_eq!(read_request(&line).unwrap(), start());
    }

    /// What `answer` writes back for `line`, the request handed on being
    /// answered with `reply`.
    fn answered(line: &str, reply: Option<&str>) -> (Reply, Option<Start>) {
        let (mut client, server) = UnixStream::pair().unwrap();
        let (requests, mut received) = mpsc::unbounded();
        let thread = std::thread::spawn(move || answer(server, &requests));
        client.write_all(line.as_bytes()).unwrap();
        // Not handed on, it is answered at once, and the channel closes.
        let handed: Option<(Start, oneshot::Sender<Reply>)> =
            futures::executor::block_on(received.next());
        let handed = handed.map(|(start, sender)| {
            let error = reply.map(str::to_string);
            sender.send(Reply { error }).unwrap();
            start
        });
        let mut text = String::new();
        BufReader::new(&client).read_line(&mut text).unwrap();
        thread.join().unwrap().unwrap();
        (serde_json::from_str(&text).unwrap(), handed)
    }

    #[test]
    fn a_request_is_handed_on_and_answered() {
        let mut line = serde_json::to_string(&Request {
            version: VERSION,
            start: start(),
        })
        .unwrap();
        line.push('\n');
        assert_eq!(answered(&line, None), (Reply::default(), Some(start())));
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
}
