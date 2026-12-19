//! The loopback redirect of the browser sign-in (RFC 8252, section 7.3).
//!
//! The browser returns to a short-lived listener on `127.0.0.1` with a random port, so the public
//! client needs neither a secret nor a fixed port. The listener answers one `GET /callback`,
//! checks the `state` value against the request it belongs to, and shows a short page that sends
//! the user back to the terminal. Other requests (a favicon, a probe) get 404 and the wait goes on.

#![warn(clippy::string_slice, clippy::indexing_slicing)]

use std::time::Duration;

use oauth2::RedirectUrl;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use url::Url;

use cdl_core::{CliError, Result};

const CALLBACK_PATH: &str = "/callback";
const MAX_REQUEST_HEAD_BYTES: usize = 16 * 1024;
const REQUEST_HEAD_TIMEOUT: Duration = Duration::from_secs(5);

const SUCCESS_PAGE: &str = "<!doctype html><html lang=\"en\"><meta charset=\"utf-8\"><title>Signed in</title>\
<body style=\"font-family:system-ui;margin:4rem auto;max-width:32rem\"><h1>You are signed in</h1>\
<p>You can close this tab and go back to the terminal.</p></body></html>";
const FAILURE_PAGE: &str = "<!doctype html><html lang=\"en\"><meta charset=\"utf-8\"><title>Sign-in failed</title>\
<body style=\"font-family:system-ui;margin:4rem auto;max-width:32rem\"><h1>The sign-in failed</h1>\
<p>Go back to the terminal for the details.</p></body></html>";

/// A bound loopback listener and the redirect address that points to it.
#[derive(Debug)]
pub struct CallbackListener {
    listener: TcpListener,
    redirect: RedirectUrl,
}

impl CallbackListener {
    /// Binds `127.0.0.1` on a port that the system picks.
    pub async fn bind() -> Result<Self> {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
        let port = listener.local_addr()?.port();
        let redirect = RedirectUrl::new(format!("http://127.0.0.1:{port}{CALLBACK_PATH}"))
            .map_err(|error| {
                CliError::Auth(format!("cannot build the redirect address: {error}"))
            })?;
        Ok(Self { listener, redirect })
    }

    pub fn redirect_url(&self) -> &RedirectUrl {
        &self.redirect
    }

    /// Waits for the callback and returns its authorization code.
    pub async fn wait_for_code(&self, expected_state: &str, timeout: Duration) -> Result<String> {
        tokio::time::timeout(timeout, self.accept_callback(expected_state)).await.map_err(|_| {
            CliError::Auth(format!(
                "no browser sign-in arrived within {} minutes",
                timeout.as_secs().div_ceil(60)
            ))
        })?
    }

    async fn accept_callback(&self, expected_state: &str) -> Result<String> {
        loop {
            let (mut stream, _) = self.listener.accept().await?;
            // A browser preconnect or a local process may open a connection and send nothing; it
            // must not hold the listener until the sign-in times out.
            let head = tokio::time::timeout(REQUEST_HEAD_TIMEOUT, read_request_target(&mut stream));
            let Ok(Some(target)) = head.await else {
                continue;
            };
            let Ok(url) = Url::parse(&format!("http://127.0.0.1{target}")) else {
                respond(&mut stream, "400 Bad Request", FAILURE_PAGE).await;
                continue;
            };
            if url.path() != CALLBACK_PATH {
                respond(&mut stream, "404 Not Found", "").await;
                continue;
            }
            let outcome = callback_outcome(&url, expected_state);
            let page = if outcome.is_ok() { SUCCESS_PAGE } else { FAILURE_PAGE };
            respond(&mut stream, "200 OK", page).await;
            return outcome;
        }
    }
}

/// The authorization code of a callback address, or the refusal it carries.
fn callback_outcome(url: &Url, expected_state: &str) -> Result<String> {
    let mut code = None;
    let mut state = None;
    let mut error = None;
    let mut description = None;
    for (key, value) in url.query_pairs() {
        match key.as_ref() {
            "code" => code = Some(value.into_owned()),
            "state" => state = Some(value.into_owned()),
            "error" => error = Some(value.into_owned()),
            "error_description" => description = Some(value.into_owned()),
            _ => {}
        }
    }
    if let Some(error) = error {
        let message = match description {
            Some(description) if !description.is_empty() => format!("{error}: {description}"),
            _ => error,
        };
        return Err(CliError::Auth(format!(
            "the identity provider refused the sign-in: {message}"
        )));
    }
    if state.as_deref() != Some(expected_state) {
        return Err(CliError::Auth(
            "the browser redirect carried a wrong state value; start the sign-in again".to_owned(),
        ));
    }
    code.filter(|code| !code.is_empty())
        .ok_or_else(|| CliError::Auth("the browser redirect carried no code".to_owned()))
}

/// Reads the request head and returns the target of a GET request. A connection that sends
/// something else, or nothing, yields `None`.
async fn read_request_target(stream: &mut TcpStream) -> Option<String> {
    let mut head = Vec::with_capacity(1024);
    let mut buffer = [0_u8; 1024];
    while !head.windows(4).any(|window| window == b"\r\n\r\n") {
        if head.len() > MAX_REQUEST_HEAD_BYTES {
            return None;
        }
        let read = stream.read(&mut buffer).await.ok()?;
        if read == 0 {
            return None;
        }
        head.extend_from_slice(buffer.get(..read)?);
    }
    let text = String::from_utf8_lossy(&head);
    let mut parts = text.lines().next()?.split_whitespace();
    match (parts.next(), parts.next()) {
        (Some("GET"), Some(target)) if target.starts_with('/') => Some(target.to_owned()),
        _ => None,
    }
}

async fn respond(stream: &mut TcpStream, status: &str, body: &str) {
    let response = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\n\r\n{body}",
        body.len()
    );
    // The browser may have closed the tab already; the code in the address is what counts.
    if stream.write_all(response.as_bytes()).await.is_ok() {
        let _closed = stream.shutdown().await;
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use url::Url;

    use super::{CallbackListener, callback_outcome};

    fn callback(query: &str) -> Url {
        Url::parse(&format!("http://127.0.0.1/callback?{query}")).unwrap()
    }

    fn outcome(query: &str) -> cdl_core::Result<String> {
        callback_outcome(&callback(query), "s1")
    }

    #[test]
    fn a_matching_state_yields_the_code() {
        assert_eq!(outcome("code=abc&state=s1").unwrap(), "abc");
    }

    #[test]
    fn decodes_percent_encoded_values() {
        assert_eq!(outcome("state=s1&code=a%2Fb%3D").unwrap(), "a/b=");
    }

    #[test]
    fn a_wrong_or_missing_state_is_refused() {
        assert!(outcome("code=abc&state=other").is_err());
        assert!(outcome("code=abc").is_err());
    }

    #[test]
    fn a_missing_code_is_refused() {
        assert!(outcome("state=s1").is_err());
        assert!(outcome("state=s1&code=").is_err());
    }

    #[test]
    fn a_provider_error_is_reported_with_its_description() {
        let error = outcome("error=access_denied&error_description=User+cancelled&state=s1")
            .unwrap_err()
            .to_string();
        assert!(error.contains("access_denied: User cancelled"), "{error}");
    }

    #[tokio::test]
    async fn the_listener_answers_other_paths_and_returns_the_callback_code() {
        let listener = CallbackListener::bind().await.unwrap();
        let redirect = listener.redirect_url().url().clone();
        assert_eq!(redirect.host_str(), Some("127.0.0.1"));
        assert_eq!(redirect.path(), "/callback");

        let browser = tokio::spawn(async move {
            // An idle connection first, as a browser preconnect opens one.
            let address = format!("127.0.0.1:{}", redirect.port().unwrap());
            let _idle = tokio::net::TcpStream::connect(address).await.unwrap();
            let http = reqwest::Client::builder().no_proxy().build().unwrap();
            let mut favicon = redirect.clone();
            favicon.set_path("/favicon.ico");
            let missing = http.get(favicon).send().await.unwrap();
            let mut callback = redirect;
            callback.set_query(Some("code=the-code&state=s1"));
            let answer = http.get(callback).send().await.unwrap();
            (missing.status().as_u16(), answer.status().as_u16(), answer.text().await.unwrap())
        });

        let code = listener.wait_for_code("s1", Duration::from_secs(10)).await.unwrap();
        let (missing, status, page) = browser.await.unwrap();
        assert_eq!(code, "the-code");
        assert_eq!((missing, status), (404, 200));
        assert!(page.contains("You are signed in"));
    }
}
