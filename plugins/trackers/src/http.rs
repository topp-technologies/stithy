//! The few parts of reqwest the trackers use, over a [`Transport`]: in a
//! plugin the host's `http.fetch` (which only reaches the hosts the plugin
//! was granted), in tests a plain client. Requests answer at once, so the
//! `async` methods never wait.

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

pub use ::http::{Method, StatusCode};
use base64::Engine as _;
use serde::Serialize;
use serde::de::DeserializeOwned;

/// A request as the host's `http.fetch` takes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<Vec<u8>>,
}

/// An answer as `http.fetch` gives it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answer {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

/// Makes requests: the host in a plugin.
pub trait Transport: Send + Sync {
    /// The error is why the request couldn't be made (not an error status).
    fn fetch(&self, request: Request) -> Result<Answer, String>;
}

/// Why a request failed, or its answer couldn't be read.
#[derive(Debug)]
pub struct Error(String);

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

/// Makes requests through its transport; cheap to clone.
#[derive(Clone)]
pub struct Client {
    transport: Arc<dyn Transport>,
}

impl Client {
    pub fn new(transport: Arc<dyn Transport>) -> Self {
        Self { transport }
    }

    pub fn request(&self, method: Method, url: impl Into<String>) -> RequestBuilder {
        RequestBuilder {
            transport: self.transport.clone(),
            request: Ok(Request {
                method: method.as_str().to_owned(),
                url: url.into(),
                headers: Vec::new(),
                body: None,
            }),
        }
    }

    pub fn get(&self, url: impl Into<String>) -> RequestBuilder {
        self.request(Method::GET, url)
    }

    pub fn post(&self, url: impl Into<String>) -> RequestBuilder {
        self.request(Method::POST, url)
    }
}

/// A request being put together; an error in a part shows when it is sent.
pub struct RequestBuilder {
    transport: Arc<dyn Transport>,
    request: Result<Request, String>,
}

impl RequestBuilder {
    fn with(mut self, f: impl FnOnce(&mut Request) -> Result<(), String>) -> Self {
        if let Ok(request) = &mut self.request
            && let Err(e) = f(request)
        {
            self.request = Err(e);
        }
        self
    }

    pub fn header(self, name: impl Into<String>, value: impl Into<String>) -> Self {
        let (name, value) = (name.into(), value.into());
        self.with(|r| {
            r.headers.push((name, value));
            Ok(())
        })
    }

    pub fn bearer_auth(self, token: impl fmt::Display) -> Self {
        self.header("authorization", format!("Bearer {token}"))
    }

    pub fn basic_auth(self, user: impl fmt::Display, password: Option<impl fmt::Display>) -> Self {
        let pair = match password {
            Some(p) => format!("{user}:{p}"),
            None => format!("{user}:"),
        };
        let encoded = base64::engine::general_purpose::STANDARD.encode(pair);
        self.header("authorization", format!("Basic {encoded}"))
    }

    /// Adds the pairs to the URL's query.
    pub fn query<T: Serialize + ?Sized>(self, query: &T) -> Self {
        let encoded = serde_urlencoded::to_string(query).map_err(|e| e.to_string());
        self.with(|r| {
            let encoded = encoded?;
            if !encoded.is_empty() {
                let (base, fragment) = match r.url.split_once('#') {
                    Some((base, fragment)) => (base.to_owned(), Some(fragment.to_owned())),
                    None => (r.url.clone(), None),
                };
                let joiner = if base.contains('?') { '&' } else { '?' };
                r.url = format!("{base}{joiner}{encoded}");
                if let Some(fragment) = fragment {
                    r.url.push('#');
                    r.url.push_str(&fragment);
                }
            }
            Ok(())
        })
    }

    pub fn json<T: Serialize + ?Sized>(self, body: &T) -> Self {
        let bytes = serde_json::to_vec(body).map_err(|e| e.to_string());
        self.with(|r| {
            r.body = Some(bytes?);
            r.headers.push(("content-type".into(), "application/json".into()));
            Ok(())
        })
    }

    /// The host bounds each request's time itself.
    pub fn timeout(self, _: Duration) -> Self {
        self
    }

    pub async fn send(self) -> Result<Response, Error> {
        let request = self.request.map_err(Error)?;
        let answer = self.transport.fetch(request).map_err(Error)?;
        Ok(Response {
            status: StatusCode::from_u16(answer.status).map_err(|e| Error(e.to_string()))?,
            headers: answer.headers,
            body: answer.body,
        })
    }
}

/// An answer, read at once.
pub struct Response {
    status: StatusCode,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Response {
    pub fn status(&self) -> StatusCode {
        self.status
    }

    /// The first header of that name, in any case.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    pub async fn json<T: DeserializeOwned>(self) -> Result<T, Error> {
        serde_json::from_slice(&self.body).map_err(|e| Error(e.to_string()))
    }

    pub async fn text(self) -> Result<String, Error> {
        Ok(String::from_utf8_lossy(&self.body).into_owned())
    }

    pub async fn bytes(self) -> Result<Vec<u8>, Error> {
        Ok(self.body)
    }
}
