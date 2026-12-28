use std::path::PathBuf;

use chrono::NaiveTime;
use serde::{Deserialize, Deserializer, de::Error as _};

use crate::prelude::*;

/// Environment variable read for the token when no `token_file` is set.
const TOKEN_ENV: &str = "TODO_NTFY_TOKEN";

/// A daily digest of what is due, sent to an ntfy topic.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct NtfyConfig {
    /// The ntfy server, such as `https://ntfy.sh` or `http://127.0.0.1:5507`.
    pub(crate) url: String,
    /// Topic the digest is published to.
    pub(crate) topic: String,
    /// File holding an access token (`tk_…`) allowed to write to the topic;
    /// without it, the token comes from `$TODO_NTFY_TOKEN`, and with
    /// neither, the digest goes out without one. Read at start, never logged.
    pub(crate) token_file: Option<PathBuf>,
    /// Page opened when the digest is tapped; `[server] public_url` if unset.
    pub(crate) click: Option<String>,
    /// Time of day the digest is sent, `HH:MM` in the server's time zone.
    #[serde(default = "default_at", deserialize_with = "hh_mm")]
    pub(crate) at: NaiveTime,
}

/// 9 in the morning.
fn default_at() -> NaiveTime {
    NaiveTime::from_hms_opt(9, 0, 0).unwrap_or_default()
}

/// Reads `HH:MM`.
fn hh_mm<'de, D: Deserializer<'de>>(deserializer: D) -> std::result::Result<NaiveTime, D::Error> {
    let text = String::deserialize(deserializer)?;
    NaiveTime::parse_from_str(&text, "%H:%M")
        .map_err(|_| D::Error::custom(format!("`at` is `HH:MM`, like \"09:00\", not {text:?}")))
}

impl NtfyConfig {
    /// The token: the content of `token_file`, else `$TODO_NTFY_TOKEN`;
    /// none if neither gives one.
    ///
    /// # Errors
    ///
    /// Returns an error if `token_file` is set but can't be read or is empty.
    pub(crate) fn token(&self) -> Result<Option<String>> {
        let token = match &self.token_file {
            Some(path) => {
                let token = std::fs::read_to_string(path)
                    .map_err(|error| Error::Config(format!("{}: {error}", path.display())))?;
                if token.trim().is_empty() {
                    return Err(Error::Config(format!(
                        "{}: empty ntfy token",
                        path.display()
                    )));
                }
                token
            }
            None => std::env::var(TOKEN_ENV).unwrap_or_default(),
        };
        let token = token.trim();
        Ok((!token.is_empty()).then(|| token.to_owned()))
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    /// A config sending to `topic`, with this token file.
    fn config(token_file: Option<PathBuf>) -> NtfyConfig {
        NtfyConfig {
            url: "http://ntfy".to_owned(),
            topic: "todo".to_owned(),
            token_file,
            click: None,
            at: default_at(),
        }
    }

    #[test]
    fn needs_only_a_url_and_a_topic() {
        let config = toml::from_str::<NtfyConfig>(
            r#"
            url   = "http://127.0.0.1:5507"
            topic = "todo"
            "#,
        )
        .expect("valid config");
        assert_eq!(config.at, NaiveTime::from_hms_opt(9, 0, 0).expect("time"));
        assert_eq!(config.click, None);
        assert_eq!(config.token_file, None);
    }

    #[test]
    fn reads_the_time_of_day() {
        let config = toml::from_str::<NtfyConfig>(
            r#"
            url   = "http://ntfy"
            topic = "todo"
            at    = "07:30"
            "#,
        )
        .expect("valid config");
        assert_eq!(config.at, NaiveTime::from_hms_opt(7, 30, 0).expect("time"));
        assert!(toml::from_str::<NtfyConfig>("url = \"u\"\ntopic = \"t\"\nat = \"9am\"").is_err());
    }

    #[test]
    fn reads_the_token_file() {
        let file = tempfile::NamedTempFile::new().expect("temp file");
        std::fs::write(file.path(), "tk_secret\n").expect("write token");
        let config = config(Some(file.path().to_owned()));
        assert_eq!(config.token().ok().flatten().as_deref(), Some("tk_secret"));
    }

    #[test]
    fn a_missing_token_file_is_an_error() {
        let config = config(Some(PathBuf::from("/nonexistent/ntfy-token")));
        assert!(matches!(config.token(), Err(Error::Config(_))));
    }
}
