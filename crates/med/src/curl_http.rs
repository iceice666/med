//! GPUI's HTTP client, by curl: what fetches the images on the web that a
//! Markdown preview shows. GPUI has none of its own, and curl is on every
//! Mac and in the Linux packages' dependencies already.

use anyhow::{Context as _, Result, bail};
use futures::channel::oneshot;
use futures::future::BoxFuture;
use gpui::http_client::http::HeaderValue;
use gpui::http_client::{
    AsyncBody, HttpClient, Method, RedirectPolicy, Request, RequestTimeout, Response, StatusCode,
    Url,
};
use std::process::{Command, Stdio};
use std::time::Duration;

/// How long a request may take, when it does not say.
const TIMEOUT: Duration = Duration::from_secs(60);

/// GET requests, made by running curl. The response has its status and
/// body, and no headers.
pub struct CurlHttpClient;

impl HttpClient for CurlHttpClient {
    fn user_agent(&self) -> Option<&HeaderValue> {
        None
    }

    /// curl takes the proxy from the environment itself.
    fn proxy(&self) -> Option<&Url> {
        None
    }

    fn send(&self, request: Request<AsyncBody>) -> BoxFuture<'static, Result<Response<AsyncBody>>> {
        let args = curl_args(&request);
        let (done, response) = oneshot::channel();
        // curl blocks until it is done: on a thread of its own, not on the
        // executor's.
        let spawned = std::thread::Builder::new()
            .name("curl".into())
            .spawn(move || {
                let _ = done.send(args.and_then(|args| run(&args)));
            });
        Box::pin(async move {
            spawned.context("could not start curl")?;
            response.await.context("curl stopped")?
        })
    }
}

/// The arguments to curl for `request`.
fn curl_args<T>(request: &Request<T>) -> Result<Vec<String>> {
    let uri = request.uri();
    if request.method() != Method::GET {
        bail!("{uri}: only GET is made, not {}", request.method());
    }
    if !matches!(uri.scheme_str(), Some("http" | "https")) {
        bail!("{uri}: only http and https are fetched");
    }
    let timeout = request
        .extensions()
        .get::<RequestTimeout>()
        .map_or(TIMEOUT, |timeout| timeout.0);
    let mut args: Vec<String> = [
        "--silent",
        "--show-error",
        "--globoff",
        "--proto",
        "=http,https",
        "--proto-redir",
        "=http,https",
        "--connect-timeout",
        "10",
        "--max-filesize",
        "50M",
        // The status, after the body: the last line.
        "--write-out",
        "\n%{http_code}",
    ]
    .map(String::from)
    .into();
    args.push("--max-time".into());
    args.push(timeout.as_secs().max(1).to_string());
    match request.extensions().get::<RedirectPolicy>() {
        Some(RedirectPolicy::FollowAll) => args.push("--location".into()),
        Some(RedirectPolicy::FollowLimit(limit)) => {
            args.push("--location".into());
            args.push("--max-redirs".into());
            args.push(limit.to_string());
        }
        Some(RedirectPolicy::NoFollow) | None => {}
    }
    for (name, value) in request.headers() {
        let Ok(value) = value.to_str() else {
            bail!("{uri}: header {name} is not text");
        };
        args.push("--header".into());
        args.push(format!("{name}: {value}"));
    }
    args.push("--url".into());
    args.push(uri.to_string());
    Ok(args)
}

/// Run curl with `args`, for the response it gets.
fn run(args: &[String]) -> Result<Response<AsyncBody>> {
    let output = Command::new("curl")
        .args(args)
        .stdin(Stdio::null())
        .output()
        .context("could not run curl")?;
    if !output.status.success() {
        let said = String::from_utf8_lossy(&output.stderr);
        bail!("curl: {}", said.trim());
    }
    let (body, status) = split_status(output.stdout)?;
    Ok(Response::builder()
        .status(status)
        .body(AsyncBody::from(body))?)
}

/// The body and the status in what curl wrote: the body, then a line with
/// the status.
fn split_status(mut out: Vec<u8>) -> Result<(Vec<u8>, StatusCode)> {
    let newline = out
        .iter()
        .rposition(|&byte| byte == b'\n')
        .context("curl gave no status")?;
    let code: u16 = std::str::from_utf8(&out[newline + 1..])?
        .trim()
        .parse()
        .context("curl gave no status")?;
    out.truncate(newline);
    Ok((out, StatusCode::from_u16(code)?))
}

#[cfg(test)]
mod tests {
    use super::{curl_args, split_status};
    use gpui::http_client::{Method, RedirectPolicy, Request, StatusCode};

    fn get(uri: &str) -> gpui::http_client::http::request::Builder {
        Request::builder().uri(uri)
    }

    #[test]
    fn a_get_is_fetched_from_its_url() {
        let request = get("https://e.com/a.png")
            .extension(RedirectPolicy::FollowAll)
            .header("Accept", "image/*")
            .body(())
            .unwrap();
        let args = curl_args(&request).unwrap();
        assert!(args.contains(&"--location".to_string()));
        assert!(
            args.windows(2)
                .any(|w| w == ["--header", "accept: image/*"])
        );
        assert_eq!(&args[args.len() - 2..], ["--url", "https://e.com/a.png"]);
    }

    #[test]
    fn redirects_are_followed_only_when_asked() {
        let request = get("http://e.com/x").body(()).unwrap();
        assert!(!curl_args(&request).unwrap().contains(&"--location".into()));
        let request = get("http://e.com/x")
            .extension(RedirectPolicy::FollowLimit(3))
            .body(())
            .unwrap();
        let args = curl_args(&request).unwrap();
        assert!(args.windows(2).any(|w| w == ["--max-redirs", "3"]));
    }

    #[test]
    fn only_a_get_over_http_is_made() {
        let post = get("https://e.com/").method(Method::POST).body(()).unwrap();
        assert!(curl_args(&post).is_err());
        let ftp = get("ftp://e.com/x.png").body(()).unwrap();
        assert!(curl_args(&ftp).is_err());
    }

    #[test]
    fn the_status_is_the_last_line() {
        let (body, status) = split_status(b"<svg>\n</svg>\n200".to_vec()).unwrap();
        assert_eq!(body, b"<svg>\n</svg>");
        assert_eq!(status, StatusCode::OK);
        let (body, status) = split_status(b"\n404".to_vec()).unwrap();
        assert!(body.is_empty());
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert!(split_status(b"no status".to_vec()).is_err());
    }
}
