//! Sends the requests, on a thread of their own, and reads the responses.

use std::io::{self, BufRead, BufReader, Read};
use std::thread;
use std::time::Duration;

use futures::channel::oneshot;
use serde_json::Value;
use ureq::http::{HeaderValue, Response};
use ureq::{Agent, Body, RequestBuilder, Timeout};

use crate::keys::Key;
use crate::{Error, ErrorKind, Provider};

/// The most that is read of an answer, and of anything else. Far more than
/// the longest there is, so only for a server that does not stop.
const MAX_ANSWER: u64 = 128 * 1024 * 1024;
const MAX_OTHER: u64 = 4 * 1024 * 1024;

/// How long to wait. There is no limit on the whole: a long text takes a
/// while, and the user can see it is being worked on and leave.
#[derive(Clone, Copy)]
pub(crate) struct Limits {
    /// For finding the server, and again for connecting to it.
    connect: Duration,
    /// For the server to say anything at all.
    silence: Duration,
}

impl Limits {
    /// Models think before the first word, longer about a longer text. Both
    /// providers send something at the start, and Claude also while it thinks.
    pub(crate) const ANSWER: Self = Self {
        connect: Duration::from_secs(10),
        silence: Duration::from_secs(90),
    };
    pub(crate) const LIST: Self = Self {
        connect: Duration::from_secs(10),
        silence: Duration::from_secs(20),
    };

    fn agent(self) -> Agent {
        let config = Agent::config_builder()
            // The local server of the tests has no certificate.
            .https_only(!cfg!(test))
            // Would send the key and the text on to somewhere else.
            .max_redirects(0)
            // What the provider says about a failure is in the body.
            .http_status_as_error(false)
            .timeout_resolve(Some(self.connect))
            .timeout_connect(Some(self.connect))
            .timeout_per_read(Some(self.silence))
            .timeout_per_write(Some(self.silence))
            .build();
        Agent::new_with_config(config)
    }
}

/// Closes the connections of its agent when dropped, also those in use.
struct CloseOnDrop(Option<Agent>);

impl Drop for CloseOnDrop {
    fn drop(&mut self) {
        if let Some(agent) = self.0.take() {
            agent.shutdown();
        }
    }
}

/// Runs `work`, which blocks, on a thread of its own, as waiting for an answer
/// would hold up others for long. Dropping this closes its connections, which
/// ends it.
pub(crate) async fn run<T: Send + 'static>(
    provider: Provider,
    limits: Limits,
    work: impl FnOnce(&Agent) -> Result<T, Error> + Send + 'static,
) -> Result<T, Error> {
    let agent = limits.agent();
    let _close = CloseOnDrop(Some(agent.clone()));
    let (sender, receiver) = oneshot::channel();
    thread::Builder::new()
        .name("ai-request".to_owned())
        .spawn(move || {
            // Nobody is waiting any more when this fails.
            let _ = sender.send(work(&agent));
        })
        .map_err(|_| Error::new(provider, ErrorKind::Other))?;
    receiver
        .await
        .unwrap_or_else(|_| Err(Error::new(provider, ErrorKind::Other)))
}

/// Reads all of `url`.
pub(crate) fn get(
    provider: Provider,
    agent: &Agent,
    url: &str,
    key: &Key,
) -> Result<String, Error> {
    let request = with_headers(provider, agent.get(url), key);
    let response = check(provider, key, request.call())?;
    read_all(response).map_err(|error| broken_off(provider, error))
}

/// Sends `body` to `url`, and gives the events of the response as they come.
pub(crate) fn post(
    provider: Provider,
    agent: &Agent,
    url: &str,
    key: &Key,
    body: &Value,
) -> Result<impl Iterator<Item = Result<String, Error>> + use<>, Error> {
    let request = with_headers(provider, agent.post(url), key)
        .header("content-type", "application/json")
        .send(body.to_string());
    let response = check(provider, key, request)?;
    let reader = response.into_body().into_reader().take(MAX_ANSWER);
    Ok(Events(BufReader::new(reader))
        .map(move |event| event.map_err(|error| broken_off(provider, error))))
}

fn with_headers<B>(provider: Provider, request: RequestBuilder<B>, key: &Key) -> RequestBuilder<B> {
    let headers = provider.headers(key);
    headers.into_iter().fold(request, |request, (name, value)| {
        match HeaderValue::try_from(value) {
            Ok(mut value) => {
                // Keeps it out of what may be logged of the request.
                value.set_sensitive(true);
                request.header(name, value)
            }
            // A key has only characters that a header can have.
            Err(_) => request,
        }
    })
}

/// Reads why it failed when `response` is not a success.
fn check(
    provider: Provider,
    key: &Key,
    response: Result<Response<Body>, ureq::Error>,
) -> Result<Response<Body>, Error> {
    let response = response.map_err(|error| not_sent(provider, &error))?;
    let status = response.status();
    if status.is_success() {
        return Ok(response);
    }
    // Without the body the status still says something.
    let body = read_all(response).unwrap_or_default();
    // Nothing should repeat the key, but this ends up on screen.
    Err(provider.failure(status.as_u16(), &body.replace(key.as_str(), "…")))
}

fn read_all(response: Response<Body>) -> io::Result<String> {
    let mut text = String::new();
    response
        .into_body()
        .into_reader()
        .take(MAX_OTHER)
        .read_to_string(&mut text)?;
    Ok(text)
}

/// Explains why there is no response.
fn not_sent(provider: Provider, error: &ureq::Error) -> Error {
    let kind = match error {
        ureq::Error::Timeout(Timeout::Resolve | Timeout::Connect) => ErrorKind::NoConnection,
        ureq::Error::Timeout(_) => ErrorKind::TimedOut,
        ureq::Error::Io(_)
        | ureq::Error::HostNotFound
        | ureq::Error::ConnectionFailed
        | ureq::Error::ConnectProxyFailed(_)
        | ureq::Error::Tls(_)
        | ureq::Error::Rustls(_) => ErrorKind::NoConnection,
        _ => ErrorKind::Other,
    };
    // Says what went wrong with the connection, and nothing of what was sent.
    tracing::info!(provider = provider.id(), "no response from the AI: {error}");
    Error::new(provider, kind)
}

/// Explains why the response stopped.
fn broken_off(provider: Provider, error: io::Error) -> Error {
    let kind = match ureq::Error::from(error) {
        ureq::Error::Timeout(_) => ErrorKind::TimedOut,
        _ => ErrorKind::Incomplete,
    };
    Error::new(provider, kind)
}

/// The data of each server-sent event in a stream. What else there is to an
/// event, such as its name, is in the data too for both providers.
///
/// See <https://html.spec.whatwg.org/multipage/server-sent-events.html>.
struct Events<R>(R);

impl<R: BufRead> Iterator for Events<R> {
    type Item = io::Result<String>;

    fn next(&mut self) -> Option<Self::Item> {
        let mut data: Option<String> = None;
        let mut line = String::new();
        loop {
            line.clear();
            match self.0.read_line(&mut line) {
                // An event without the empty line at its end was cut off.
                Ok(0) => return None,
                Ok(_) => {}
                Err(error) => return Some(Err(error)),
            }
            let line = line.trim_end_matches(['\r', '\n']);
            if line.is_empty() {
                if let Some(data) = data.take() {
                    return Some(Ok(data));
                }
            } else if let Some(value) = line.strip_prefix("data:") {
                let value = value.strip_prefix(' ').unwrap_or(value);
                match &mut data {
                    Some(data) => {
                        data.push('\n');
                        data.push_str(value);
                    }
                    None => data = Some(value.to_owned()),
                }
            }
        }
    }
}

/// A server on this computer that answers one request, in place of a
/// provider.
#[cfg(test)]
pub(crate) mod test_server {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::{SocketAddr, TcpListener};
    use std::sync::mpsc::{Receiver, channel};
    use std::thread;
    use std::time::Duration;

    pub(crate) struct Server {
        address: SocketAddr,
        requests: Receiver<String>,
        closed: Receiver<()>,
    }

    /// A response with a stream of these events.
    pub(crate) fn sse(events: &[&str]) -> String {
        let mut response =
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n"
                .to_owned();
        for event in events {
            response.push_str(&format!("event: name\ndata: {event}\n\n"));
        }
        response
    }

    /// A response with this status and body.
    pub(crate) fn response(status: u16, headers: &str, body: &str) -> String {
        let length = body.len();
        format!("HTTP/1.1 {status} X\r\n{headers}Content-Length: {length}\r\n\r\n{body}")
    }

    impl Server {
        /// Sends `response` and closes the connection.
        pub(crate) fn answering(response: String) -> Self {
            Self::start(vec![response], Duration::ZERO, false)
        }

        /// Sends `response`, and then nothing until the other side leaves.
        pub(crate) fn stalling(response: String) -> Self {
            Self::start(vec![response], Duration::ZERO, true)
        }

        /// Sends `parts` with a pause before each, and closes the connection.
        pub(crate) fn slow(parts: Vec<String>, pause: Duration) -> Self {
            Self::start(parts, pause, false)
        }

        fn start(parts: Vec<String>, pause: Duration, stall: bool) -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let address = listener.local_addr().unwrap();
            let (send_request, requests) = channel();
            let (send_closed, closed) = channel();
            thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut request = String::new();
                while !request.ends_with("\r\n\r\n") {
                    if reader.read_line(&mut request).unwrap() == 0 {
                        return;
                    }
                }
                let length = request
                    .lines()
                    .find_map(|line| {
                        let (name, value) = line.split_once(':')?;
                        name.eq_ignore_ascii_case("content-length")
                            .then(|| value.trim().parse().unwrap())
                    })
                    .unwrap_or(0);
                let mut body = vec![0; length];
                reader.read_exact(&mut body).unwrap();
                request.push_str(&String::from_utf8(body).unwrap());
                let _ = send_request.send(request);

                for part in parts {
                    thread::sleep(pause);
                    if stream.write_all(part.as_bytes()).is_err() {
                        return;
                    }
                }
                if stall {
                    // Ends when the other side closes the connection.
                    let _ = reader.read(&mut [0]);
                    let _ = send_closed.send(());
                }
            });
            Self {
                address,
                requests,
                closed,
            }
        }

        pub(crate) fn url(&self) -> String {
            format!("http://{}", self.address)
        }

        /// The request, once it is there.
        pub(crate) fn request(&self) -> String {
            self.requests.recv_timeout(Duration::from_secs(5)).unwrap()
        }

        pub(crate) fn has_request(&self) -> bool {
            self.requests.try_recv().is_ok()
        }

        /// Whether the other side closes the connection in this time.
        pub(crate) fn was_closed_within(&self, time: Duration) -> bool {
            self.closed.recv_timeout(time).is_ok()
        }
    }
}

#[cfg(test)]
mod tests {
    use std::net::TcpListener;

    use super::test_server::{Server, response, sse};
    use super::*;
    use crate::{Question, Settings};

    const SHORT: Limits = Limits {
        connect: Duration::from_secs(5),
        silence: Duration::from_millis(500),
    };

    /// Asks `provider`, at `url`, with the key `sk-test`.
    fn ask(provider: Provider, url: &str) -> Result<String, Error> {
        let mut settings = Settings::default();
        settings.set_provider(provider);
        let question = Question::new(&settings, "Fix it.", "Teh text.");
        let key = Key::parse("sk-test").unwrap();
        provider.ask(&SHORT.agent(), url, &key, &question)
    }

    fn list(provider: Provider, url: &str) -> Result<Vec<crate::Model>, Error> {
        provider.models(&SHORT.agent(), url, &Key::parse("sk-test").unwrap())
    }

    fn kind<T: std::fmt::Debug>(result: Result<T, Error>) -> ErrorKind {
        result.unwrap_err().kind()
    }

    fn events(stream: &str) -> Vec<String> {
        Events(stream.as_bytes()).map(Result::unwrap).collect()
    }

    const PING: &str = r#"{"type":"ping"}"#;

    #[test]
    fn reads_the_data_of_events() {
        assert_eq!(
            events(
                ": comment\n\nevent: a\ndata: 1\n\ndata:2\r\nid: 5\r\n\r\ndata: 3\ndata: 4\n\n\n"
            ),
            ["1", "2", "3\n4"]
        );
        // The last one was cut off.
        assert_eq!(events("data: 1\n\ndata: 2\n"), ["1"]);
        assert_eq!(events(""), [""; 0]);
    }

    #[test]
    fn sends_what_claude_expects() {
        let server = Server::answering(sse(&[]));
        assert_eq!(
            kind(ask(Provider::Claude, &server.url())),
            ErrorKind::Incomplete
        );
        let request = server.request();
        assert!(request.starts_with("POST /v1/messages HTTP/1.1\r\n"));
        for header in [
            "x-api-key: sk-test\r\n",
            "anthropic-version: 2026-10-21\r\n",
            "content-type: application/json\r\n",
        ] {
            assert!(request.contains(header), "{request}");
        }
    }

    #[test]
    fn sends_what_openai_expects() {
        let server = Server::answering(sse(&[
            r#"{"type":"response.completed","response":{"status":"completed","output":[{"type":"message","content":[{"type":"output_text","text":"The text."}]}]}}"#,
        ]));
        assert_eq!(ask(Provider::OpenAi, &server.url()).unwrap(), "The text.");
        let request = server.request();
        assert!(request.starts_with("POST /v1/responses HTTP/1.1\r\n"));
        assert!(request.contains("authorization: Bearer sk-test\r\n"));
        assert!(!request.contains("x-api-key"));
    }

    #[test]
    fn lists_models() {
        let server = Server::answering(response(200, "", r#"{"data":[{"id":"gpt-6-luna"}]}"#));
        assert_eq!(
            list(Provider::OpenAi, &server.url()).unwrap(),
            [crate::Model::new("gpt-6-luna", "GPT-6 Luna")]
        );
        assert!(server.request().starts_with("GET /v1/models?limit=1000 "));

        let server = Server::answering(response(200, "", "<html>"));
        assert_eq!(
            kind(list(Provider::Claude, &server.url())),
            ErrorKind::Other
        );
    }

    #[test]
    fn a_failure_is_read_without_the_key() {
        let body = r#"{"type":"error","error":{"type":"authentication_error","message":"Bad key sk-test."}}"#;
        let server = Server::answering(response(401, "", body));
        let error = ask(Provider::Claude, &server.url()).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::KeyRejected);
        assert_eq!(error.detail(), Some("Bad key …."));
    }

    #[test]
    fn an_answer_of_only_space_is_empty() {
        let server = Server::answering(sse(&[
            r#"{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":" \n"}}"#,
            r#"{"type":"message_delta","delta":{"stop_reason":"end_turn"}}"#,
            r#"{"type":"message_stop"}"#,
        ]));
        assert_eq!(kind(ask(Provider::Claude, &server.url())), ErrorKind::Empty);
    }

    #[test]
    fn the_key_does_not_follow_a_redirect() {
        let elsewhere = Server::answering(sse(&[]));
        for status in [301, 302, 307, 308] {
            let location = format!("Location: {}/v1/messages\r\n", elsewhere.url());
            let server = Server::answering(response(status, &location, ""));
            assert_eq!(kind(ask(Provider::Claude, &server.url())), ErrorKind::Other);
        }
        assert!(!elsewhere.has_request());
    }

    #[test]
    fn a_server_that_goes_silent_times_out() {
        // Before it answers, and halfway.
        for start in [String::new(), sse(&[PING])] {
            let server = Server::stalling(start);
            assert_eq!(
                kind(ask(Provider::Claude, &server.url())),
                ErrorKind::TimedOut
            );
            assert!(server.was_closed_within(Duration::from_secs(5)));
        }
    }

    #[test]
    fn a_slow_answer_does_not_time_out() {
        let mut parts = vec![sse(&[])];
        parts.extend((0..8).map(|_| format!("data: {PING}\n\n")));
        parts.push(
            [
                r#"{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Done"}}"#,
                r#"{"type":"message_delta","delta":{"stop_reason":"end_turn"}}"#,
                r#"{"type":"message_stop"}"#,
            ]
            .map(|event| format!("data: {event}\n\n"))
            .concat(),
        );
        // Longer than the limit altogether.
        let server = Server::slow(parts, SHORT.silence / 5);
        assert_eq!(ask(Provider::Claude, &server.url()).unwrap(), "Done");
    }

    #[test]
    fn a_response_that_breaks_off_is_incomplete() {
        let server = Server::answering(
            "HTTP/1.1 200 OK\r\nContent-Length: 1000\r\n\r\ndata: {\"type\":\"ping\"}\n\n".into(),
        );
        assert_eq!(
            kind(ask(Provider::Claude, &server.url())),
            ErrorKind::Incomplete
        );
    }

    #[test]
    fn a_server_that_is_not_there_is_no_connection() {
        // A port that was free a moment ago.
        let address = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap();
        assert_eq!(
            kind(ask(Provider::Claude, &format!("http://{address}"))),
            ErrorKind::NoConnection
        );
    }
}
