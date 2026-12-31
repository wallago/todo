//! Request functions: one per server route.

use std::{fmt, time::Duration};

use reqwest::{Method, RequestBuilder, Response, StatusCode};
use serde::de::DeserializeOwned;

use crate::{
    Changes, ErrorBody, Id, NewTodo, SyncQuery, Todo, TodoPatch, TodoQuery, TopicInfo, TopicPatch,
};

/// What can go wrong when calling the server.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The server couldn't be reached, or its answer couldn't be read.
    #[error("request failed: {0}")]
    Http(#[from] reqwest::Error),
    /// The server answered with an error.
    #[error("{status}: {message}")]
    Api {
        /// HTTP status, e.g. 404.
        status: StatusCode,
        /// The server's message.
        message: String,
    },
}

impl Error {
    /// `true` if the server has no todo with this id.
    #[must_use]
    pub fn is_not_found(&self) -> bool {
        matches!(self, Self::Api { status, .. } if *status == StatusCode::NOT_FOUND)
    }

    /// `true` if the server refused the request itself, so sending it
    /// again won't help: a 4xx other than a missing or wrong token, or
    /// "try later". Anything else (down, timeout, 5xx) may pass next time.
    #[must_use]
    pub fn is_refused(&self) -> bool {
        matches!(self, Self::Api { status, .. } if status.is_client_error()
            && ![
                StatusCode::UNAUTHORIZED,
                StatusCode::FORBIDDEN,
                StatusCode::REQUEST_TIMEOUT,
                StatusCode::TOO_MANY_REQUESTS,
            ]
            .contains(status))
    }
}

/// Shorthand for the client's results.
pub type Result<T> = std::result::Result<T, Error>;

/// Talks to a todo server.
#[derive(Clone)]
pub struct Client {
    /// Keeps connections open between calls.
    http: reqwest::Client,
    /// e.g. `http://127.0.0.1:3000`, without a trailing `/`.
    base: String,
    /// Sent as `Authorization: Bearer`, if set.
    token: Option<String>,
}

// By hand, so the token never ends up in logs.
impl fmt::Debug for Client {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Client")
            .field("base", &self.base)
            .field("token", &self.token.as_ref().map(|_| "***"))
            .finish_non_exhaustive()
    }
}

// Every call fails the same way: see `Error`.
#[allow(clippy::missing_errors_doc)]
impl Client {
    /// A client for the server at `base`, e.g. `http://127.0.0.1:3000`.
    #[must_use]
    pub fn new(base: &str) -> Self {
        Self {
            // Bounded, so an offline client finds out quickly.
            http: reqwest::Client::builder()
                .connect_timeout(Duration::from_secs(5))
                .timeout(Duration::from_secs(15))
                .build()
                .unwrap_or_default(),
            base: base.trim_end_matches('/').to_owned(),
            token: None,
        }
    }

    /// Sends `token` on every call, for a server with a `token_file`.
    #[must_use]
    pub fn with_token(mut self, token: &str) -> Self {
        self.token = Some(token.to_owned());
        self
    }

    /// Every todo.
    pub async fn list(&self) -> Result<Vec<Todo>> {
        send(self.request(Method::GET, None)).await
    }

    /// The todos of one topic, like `travel/japan`.
    pub async fn list_topic(&self, topic: &str) -> Result<Vec<Todo>> {
        let query = TodoQuery {
            topic: Some(topic.to_owned()),
            subtopic: None,
        };
        send(self.request(Method::GET, None).query(&query)).await
    }

    /// Every topic, with its tags and subtopics.
    pub async fn topics(&self) -> Result<Vec<TopicInfo>> {
        send(self.call(Method::GET, "/api/topics")).await
    }

    /// Changes a topic's tags or name. Returns it as saved.
    pub async fn update_topic(&self, name: &str, patch: &TopicPatch) -> Result<TopicInfo> {
        let url = format!("/api/topics/{name}");
        send(self.call(Method::PATCH, &url).json(patch)).await
    }

    /// Every topic and todo changed since `since`, deleted ones included.
    /// Pass 0 the first time, then the `cursor` of the last answer.
    pub async fn sync(&self, since: u64) -> Result<Changes> {
        send(
            self.call(Method::GET, "/api/sync")
                .query(&SyncQuery { since }),
        )
        .await
    }

    /// One todo.
    pub async fn get(&self, id: &Id) -> Result<Todo> {
        send(self.request(Method::GET, Some(id))).await
    }

    /// Adds a todo to `new.topic`. Returns it with its
    /// new id.
    pub async fn add(&self, new: &NewTodo) -> Result<Todo> {
        send(self.request(Method::POST, None).json(new)).await
    }

    /// Changes the fields set in `patch`.
    pub async fn update(&self, id: &Id, patch: &TodoPatch) -> Result<Todo> {
        send(self.request(Method::PATCH, Some(id)).json(patch)).await
    }

    /// Ticks a todo. Safe to retry.
    pub async fn complete(&self, id: &Id) -> Result<Todo> {
        send(self.call(Method::POST, &format!("/api/todos/{}/complete", id.0))).await
    }

    /// Removes a todo. Removing one already removed is fine.
    pub async fn remove(&self, id: &Id) -> Result<()> {
        check(self.request(Method::DELETE, Some(id)).send().await?).await?;
        Ok(())
    }

    /// A request to `/api/todos`, or `/api/todos/{id}`.
    fn request(&self, method: Method, id: Option<&Id>) -> RequestBuilder {
        match id {
            Some(id) => self.call(method, &format!("/api/todos/{}", id.0)),
            None => self.call(method, "/api/todos"),
        }
    }

    /// A request to `path`, with the token if there is one.
    fn call(&self, method: Method, path: &str) -> RequestBuilder {
        let request = self.http.request(method, format!("{}{path}", self.base));
        match &self.token {
            Some(token) => request.bearer_auth(token),
            None => request,
        }
    }
}

/// Sends a request and reads the JSON answer.
async fn send<T: DeserializeOwned>(request: RequestBuilder) -> Result<T> {
    Ok(check(request.send().await?).await?.json().await?)
}

/// Turns an error status into [`Error::Api`], keeping the server's message.
async fn check(response: Response) -> Result<Response> {
    let status = response.status();
    if status.is_success() {
        return Ok(response);
    }
    let message = match response.json::<ErrorBody>().await {
        Ok(body) => body.error,
        Err(_) => status.canonical_reason().unwrap_or("error").to_owned(),
    };
    Err(Error::Api { status, message })
}
