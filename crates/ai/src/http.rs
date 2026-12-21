//! Calls the API of a provider.

use std::thread;
use std::time::Duration;

use futures::channel::oneshot;
use serde_json::Value;
use ureq::http::HeaderValue;

use crate::{Error, Provider};

/// How long an answer may take. A sentence takes seconds; some pages of text
/// take a minute or more.
pub(crate) const ANSWER_TIMEOUT: Duration = Duration::from_secs(180);

/// How long the list of models may take.
pub(crate) const LIST_TIMEOUT: Duration = Duration::from_secs(15);

/// What to ask of an API: a GET, or a POST when there is a body.
pub(crate) struct Call {
    pub url: String,
    /// Any of them may hold the key.
    pub headers: Vec<(&'static str, String)>,
    pub body: Option<Value>,
}

/// What an API said.
#[derive(Debug)]
pub(crate) struct Reply {
    pub status: u16,
    /// `Null` when it is not JSON.
    pub body: Value,
}

/// Makes `call` to `provider`, unless `timeout` is over first.
///
/// On a thread of its own, since it blocks. Dropping the future does not take
/// back what was sent: the provider still works on it.
pub(crate) async fn send(
    provider: Provider,
    call: Call,
    timeout: Duration,
) -> Result<Reply, Error> {
    let (sender, receiver) = oneshot::channel();
    let thread = thread::Builder::new()
        .name("hermit-ai".into())
        .spawn(move || {
            // Nobody listens any more when the user went back.
            sender.send(send_blocking(call, timeout)).ok();
        });
    if let Err(error) = thread {
        tracing::error!("could not start a thread to ask {}: {error}", provider.id());
        return Err(Error::Failed(provider, None));
    }
    match receiver.await {
        Ok(Ok(reply)) => Ok(reply),
        Ok(Err(error @ ureq::Error::Timeout(_))) => {
            tracing::warn!("{} took too long: {error}", provider.id());
            Err(Error::TimedOut(provider))
        }
        Ok(Err(error)) => {
            tracing::warn!("could not reach {}: {error}", provider.id());
            Err(Error::NotReached(provider))
        }
        Err(oneshot::Canceled) => Err(Error::Failed(provider, None)),
    }
}

fn send_blocking(call: Call, timeout: Duration) -> Result<Reply, ureq::Error> {
    let agent = ureq::Agent::new_with_config(
        ureq::Agent::config_builder()
            .timeout_global(Some(timeout))
            // What went wrong is in the body.
            .http_status_as_error(false)
            // The key is for this address only.
            .max_redirects(0)
            .build(),
    );
    let headers = call
        .headers
        .into_iter()
        .map(|(name, value)| {
            let mut value = HeaderValue::try_from(value).map_err(ureq::http::Error::from)?;
            // Left out of what ureq logs.
            value.set_sensitive(true);
            Ok((name, value))
        })
        .collect::<Result<Vec<_>, ureq::Error>>()?;
    let mut response = match call.body {
        Some(body) => {
            let mut request = agent.post(&call.url);
            for (name, value) in headers {
                request = request.header(name, value);
            }
            request
                .content_type("application/json")
                .send(body.to_string())?
        }
        None => {
            let mut request = agent.get(&call.url);
            for (name, value) in headers {
                request = request.header(name, value);
            }
            request.call()?
        }
    };
    Ok(Reply {
        status: response.status().as_u16(),
        body: serde_json::from_str(&response.body_mut().read_to_string()?).unwrap_or_default(),
    })
}

#[cfg(test)]
mod tests {
    use std::io::{Read as _, Write as _};
    use std::net::TcpListener;
    use std::thread::{self, JoinHandle};
    use std::time::Duration;

    use futures::executor::block_on;
    use serde_json::{Value, json};

    use super::{Call, send};
    use crate::{Error, Provider};

    /// Answers one request with `reply`, and gives its address and what it read
    /// up to a body of `length`.
    fn server(reply: &'static str, length: usize) -> (String, JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/v1/ask", listener.local_addr().unwrap());
        let heard = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut heard = Vec::new();
            let mut buffer = [0; 1024];
            loop {
                let count = stream.read(&mut buffer).unwrap();
                heard.extend_from_slice(&buffer[..count]);
                let text = String::from_utf8_lossy(&heard);
                let is_whole = text
                    .split_once("\r\n\r\n")
                    .is_some_and(|(_, body)| body.len() >= length);
                if count == 0 || is_whole {
                    break;
                }
            }
            stream.write_all(reply.as_bytes()).unwrap();
            String::from_utf8(heard).unwrap()
        });
        (url, heard)
    }

    fn call(url: String, body: Option<Value>) -> Call {
        Call {
            url,
            headers: vec![("x-api-key", "sk-test".into())],
            body,
        }
    }

    const TIMEOUT: Duration = Duration::from_secs(10);

    #[test]
    fn a_question_arrives_whole_and_is_answered() {
        let body = json!({ "text": "“é”\n" });
        let (url, heard) = server(
            "HTTP/1.1 200 OK\r\ncontent-length: 11\r\n\r\n{\"ok\":true}",
            body.to_string().len(),
        );
        let reply = block_on(send(
            Provider::Claude,
            call(url, Some(body.clone())),
            TIMEOUT,
        ))
        .unwrap();
        assert_eq!((reply.status, reply.body), (200, json!({ "ok": true })));

        let heard = heard.join().unwrap();
        let (head, sent) = heard.split_once("\r\n\r\n").unwrap();
        assert!(head.starts_with("POST /v1/ask "), "{head}");
        assert!(head.contains("x-api-key: sk-test"), "{head}");
        assert!(head.contains("content-type: application/json"), "{head}");
        assert_eq!(serde_json::from_str::<Value>(sent).unwrap(), body);
    }

    #[test]
    fn a_refusal_is_a_reply_and_the_key_follows_no_redirect() {
        let refusal = "HTTP/1.1 401 No\r\ncontent-length: 2\r\n\r\nno";
        let (url, _) = server(refusal, 0);
        let reply = block_on(send(Provider::Claude, call(url, None), TIMEOUT)).unwrap();
        assert_eq!((reply.status, reply.body), (401, Value::Null));

        let redirect =
            "HTTP/1.1 302 Found\r\nlocation: http://127.0.0.1:1/\r\ncontent-length: 0\r\n\r\n";
        let (url, _) = server(redirect, 0);
        let reply = block_on(send(Provider::Claude, call(url, None), TIMEOUT)).unwrap();
        assert_eq!(reply.status, 302);
    }

    #[test]
    fn silence_and_nobody_there_are_told_apart() {
        // Listens, but never answers.
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        let timeout = Duration::from_millis(100);
        assert_eq!(
            block_on(send(Provider::OpenAi, call(url.clone(), None), timeout)).unwrap_err(),
            Error::TimedOut(Provider::OpenAi)
        );
        drop(listener);
        assert_eq!(
            block_on(send(Provider::OpenAi, call(url, None), TIMEOUT)).unwrap_err(),
            Error::NotReached(Provider::OpenAi)
        );
    }
}
