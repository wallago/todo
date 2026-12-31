//! The daily digest: once a day, at `[ntfy] at`, the agenda (open todos due
//! today or overdue) goes to an ntfy topic as one notification. Nothing is
//! sent when nothing is due. It sounds louder when something is late.

use std::time::Duration;

use chrono::{DateTime, Local, NaiveTime, TimeZone};
use reqwest::Client;
use serde::Serialize;

use super::{agenda::Agenda, todos::today};
use crate::{app::AppState, config::ntfy::NtfyConfig, prelude::*};

/// Seconds an ntfy request may take.
const TIMEOUT: Duration = Duration::from_secs(10);
/// Tries at sending one digest before giving up until the next day.
const TRIES: u32 = 10;
/// Wait between two tries.
const RETRY: Duration = Duration::from_secs(60);

/// ntfy's priorities: `High` sounds and pops up.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(into = "u8")]
enum Priority {
    /// ntfy's default.
    Default,
    /// Sounds and pops up.
    High,
}

impl From<Priority> for u8 {
    fn from(priority: Priority) -> Self {
        match priority {
            Priority::Default => 3,
            Priority::High => 4,
        }
    }
}

/// One message to the topic.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Message {
    /// Its title.
    title: String,
    /// Its text, one line per todo.
    text: String,
    /// How loudly it arrives.
    priority: Priority,
    /// ntfy tag, shown as an emoji.
    tag: &'static str,
}

impl Message {
    /// The digest of `agenda`; none when nothing is due.
    fn digest(agenda: &Agenda) -> Option<Self> {
        let mut parts = Vec::new();
        if agenda.today > 0 {
            parts.push(format!("{} due today", agenda.today));
        }
        if agenda.overdue > 0 {
            parts.push(format!("{} late", agenda.overdue));
        }
        if parts.is_empty() {
            return None;
        }
        let late = agenda.overdue > 0;
        Some(Self {
            title: format!("Todos: {}", parts.join(", ")),
            text: agenda.text.clone(),
            priority: if late {
                Priority::High
            } else {
                Priority::Default
            },
            tag: if late { "warning" } else { "memo" },
        })
    }
}

/// What ntfy's JSON publishing takes.
#[derive(Debug, Serialize)]
struct Publish<'a> {
    /// Topic it goes to.
    topic: &'a str,
    /// Its title.
    title: &'a str,
    /// Its text.
    message: &'a str,
    /// How loudly it arrives.
    priority: Priority,
    /// Emoji tags.
    tags: [&'a str; 1],
    /// Page opened on a tap.
    #[serde(skip_serializing_if = "Option::is_none")]
    click: Option<&'a str>,
}

/// Where and how the digest goes.
#[derive(Debug)]
pub(super) struct Sender {
    /// HTTP client, reused across days.
    client: Client,
    /// The ntfy server, without a trailing `/`.
    url: String,
    /// Topic the digest goes to.
    topic: String,
    /// Access token, if there is one.
    token: Option<String>,
    /// Page opened on a tap.
    click: Option<String>,
    /// Time of day it is sent.
    at: NaiveTime,
}

impl Sender {
    /// A sender to the topic `config` names; a tap opens `click`, or
    /// `public_url` without one.
    ///
    /// # Errors
    ///
    /// Returns an error if the token can't be read or the HTTP client can't
    /// be built.
    pub(super) fn new(config: &NtfyConfig, public_url: Option<&str>) -> Result<Self> {
        Ok(Self {
            client: Client::builder()
                .timeout(TIMEOUT)
                .build()
                .map_err(|error| Error::Config(format!("ntfy client: {error}")))?,
            url: config.url.trim_end_matches('/').to_owned(),
            topic: config.topic.clone(),
            token: config.token()?,
            click: config
                .click
                .clone()
                .or_else(|| public_url.map(str::to_owned)),
            at: config.at,
        })
    }

    /// Publishes `message`.
    async fn send(&self, message: &Message) -> std::result::Result<(), reqwest::Error> {
        let mut request = self.client.post(&self.url).json(&Publish {
            topic: &self.topic,
            title: &message.title,
            message: &message.text,
            priority: message.priority,
            tags: [message.tag],
            click: self.click.as_deref(),
        });
        if let Some(token) = &self.token {
            request = request.bearer_auth(token);
        }
        request.send().await?.error_for_status()?;
        Ok(())
    }

    /// Sends today's digest, if anything is due, trying again every minute
    /// for a while if ntfy is out of reach.
    async fn send_today(&self, state: &AppState) {
        let todos = match state.list_todos(None, None) {
            Ok(todos) => todos,
            Err(error) => {
                tracing::warn!("No digest today: can't list todos: {error:?}");
                return;
            }
        };
        let Some(message) = Message::digest(&Agenda::build(todos, today())) else {
            tracing::info!("Nothing due: no digest today");
            return;
        };
        for attempt in 1..=TRIES {
            match self.send(&message).await {
                Ok(()) => {
                    tracing::info!("Sent digest: {}", message.title);
                    return;
                }
                Err(error) if attempt < TRIES => {
                    tracing::warn!("Could not send the digest to ntfy, trying again: {error}");
                    tokio::time::sleep(RETRY).await;
                }
                Err(error) => tracing::warn!("Gave up on today's digest: {error}"),
            }
        }
    }

    /// Sends the digest every day at `at`, until the process stops.
    pub(super) async fn run(self, state: AppState) {
        tracing::info!("Daily digest to ntfy at {}", self.at.format("%H:%M"));
        loop {
            let now = Local::now();
            let wait = (next_run(&now, self.at) - now).to_std().unwrap_or_default();
            tokio::time::sleep(wait).await;
            self.send_today(&state).await;
        }
    }
}

/// The first `at` strictly after `now`: today's, or else tomorrow's. A day
/// whose `at` falls in a clock change's gap is skipped.
fn next_run<Tz: TimeZone>(now: &DateTime<Tz>, at: NaiveTime) -> DateTime<Tz> {
    let timezone = now.timezone();
    let mut day = now.date_naive();
    loop {
        if let Some(run) = day
            .and_time(at)
            .and_local_timezone(timezone.clone())
            .earliest()
            .filter(|run| run > now)
        {
            return run;
        }
        day = day.succ_opt().unwrap_or(day);
    }
}

#[cfg(test)]
mod tests {
    use chrono::{FixedOffset, Utc};
    use pretty_assertions::assert_eq;

    use super::*;

    /// 9 in the morning.
    fn nine() -> NaiveTime {
        NaiveTime::from_hms_opt(9, 0, 0).expect("time")
    }

    /// `y-m-d h:m` UTC.
    fn utc(text: &str) -> DateTime<Utc> {
        chrono::NaiveDateTime::parse_from_str(text, "%Y-%m-%d %H:%M")
            .expect("date")
            .and_utc()
    }

    #[test]
    fn next_run_is_today_before_at_and_tomorrow_after() {
        assert_eq!(
            next_run(&utc("2026-12-28 08:59"), nine()),
            utc("2026-12-28 09:00")
        );
        assert_eq!(
            next_run(&utc("2026-12-28 09:00"), nine()),
            utc("2026-12-29 09:00")
        );
        assert_eq!(
            next_run(&utc("2026-12-31 23:00"), nine()),
            utc("2027-01-01 09:00")
        );
    }

    #[test]
    fn next_run_is_in_the_local_time_zone() {
        let paris = FixedOffset::east_opt(3600).expect("offset");
        let now = utc("2026-12-28 07:30").with_timezone(&paris);
        assert_eq!(
            next_run(&now, nine()).with_timezone(&Utc),
            utc("2026-12-28 08:00")
        );
    }

    /// An agenda with this text and these counts.
    fn agenda(text: &str, today: usize, overdue: usize) -> Agenda {
        let mut agenda = Agenda::build(Vec::new(), chrono::NaiveDate::MIN);
        agenda.text = text.to_owned();
        agenda.today = today;
        agenda.overdue = overdue;
        agenda
    }

    #[test]
    fn nothing_due_sends_nothing() {
        assert_eq!(
            Message::digest(&Agenda::build(Vec::new(), chrono::NaiveDate::MIN)),
            None
        );
    }

    #[test]
    fn late_todos_make_it_loud() {
        assert_eq!(
            Message::digest(&agenda("• a\n• b", 2, 0)),
            Some(Message {
                title: "Todos: 2 due today".to_owned(),
                text: "• a\n• b".to_owned(),
                priority: Priority::Default,
                tag: "memo",
            })
        );
        assert_eq!(
            Message::digest(&agenda("⚠ a (3d late)\n• b", 1, 1)),
            Some(Message {
                title: "Todos: 1 due today, 1 late".to_owned(),
                text: "⚠ a (3d late)\n• b".to_owned(),
                priority: Priority::High,
                tag: "warning",
            })
        );
    }

    #[test]
    fn publishes_ntfy_json() {
        let json = serde_json::to_value(Publish {
            topic: "todo",
            title: "Todos: 1 late",
            message: "⚠ a (3d late)",
            priority: Priority::High,
            tags: ["warning"],
            click: Some("https://todo.example.com"),
        })
        .expect("json");
        assert_eq!(
            json,
            serde_json::json!({
                "topic": "todo",
                "title": "Todos: 1 late",
                "message": "⚠ a (3d late)",
                "priority": 4,
                "tags": ["warning"],
                "click": "https://todo.example.com",
            })
        );
    }

    /// What a stand-in ntfy received: each request's `authorization` and body.
    type Seen = std::sync::Arc<tokio::sync::Mutex<Vec<(Option<String>, serde_json::Value)>>>;

    /// A stand-in ntfy, keeping what it receives.
    async fn ntfy(
        axum::extract::State(seen): axum::extract::State<Seen>,
        headers: axum::http::HeaderMap,
        axum::Json(body): axum::Json<serde_json::Value>,
    ) {
        let auth = headers
            .get("authorization")
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
        seen.lock().await.push((auth, body));
    }

    #[tokio::test]
    async fn sends_todays_digest_with_the_token() {
        let seen = Seen::default();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let address = listener.local_addr().expect("address");
        let app = axum::Router::new()
            .route("/", axum::routing::post(ntfy))
            .with_state(seen.clone());
        tokio::spawn(async move { axum::serve(listener, app).await });
        let token = tempfile::NamedTempFile::new().expect("temp file");
        std::fs::write(token.path(), "tk_test\n").expect("write token");
        let config = NtfyConfig {
            url: format!("http://{address}/"),
            topic: "todo".to_owned(),
            token_file: Some(token.path().to_owned()),
            click: None,
            at: nine(),
        };
        let sender = Sender::new(&config, Some("https://todo.example.com")).expect("sender");
        let due = format!("- [ ] call the bank 📅 {} ^aaaaaa\n", today());
        let (state, _app) = crate::server::test_app(&due);
        sender.send_today(&state).await;
        let (empty, _app) = crate::server::test_app("- [ ] no date ^bbbbbb\n");
        sender.send_today(&empty).await;

        let seen = seen.lock().await.clone();
        assert_eq!(seen.len(), 1, "one digest, none for the empty list");
        let (auth, body) = seen.first().cloned().unwrap_or_default();
        assert_eq!(auth.as_deref(), Some("Bearer tk_test"));
        assert_eq!(body["topic"], "todo");
        assert_eq!(body["title"], "Todos: 1 due today");
        assert_eq!(body["message"], "• call the bank");
        assert_eq!(body["priority"], 3);
        assert_eq!(body["click"], "https://todo.example.com");
    }
}
