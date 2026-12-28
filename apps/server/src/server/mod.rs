//! Server core.

use std::path::Path;

use axum::{
    Router,
    http::{HeaderValue, Method, StatusCode, header},
    middleware,
    routing::get,
    serve,
};
use tower_http::cors::CorsLayer;

use crate::{
    app::AppState,
    config::{Config, mcp::McpConfig},
    prelude::*,
};

/// `/api/agenda`.
mod agenda;
/// Errors answered as JSON.
mod api_error;
/// Bearer token.
mod auth;
/// The daily digest sent to ntfy.
mod digest;
/// `/mcp`.
mod mcp;
/// OAuth login for claude.ai connectors.
mod oauth;
/// `/api/todos`.
mod todos;
/// The web app at `/`.
mod web;

/// Liveness probe: answers as long as the server is up.
async fn health() -> StatusCode {
    StatusCode::OK
}

/// Origins of the Tauri app's page: `tauri://localhost` on Linux and macOS,
/// `http://tauri.localhost` on Android and Windows (`https` with
/// `useHttpsScheme`). The browser build is served from here: same origin.
const APP_ORIGINS: [&str; 3] = [
    "tauri://localhost",
    "http://tauri.localhost",
    "https://tauri.localhost",
];

/// Lets the Tauri app call the API from its own origin. Outermost, so a
/// preflight is answered before the token check, which it carries no token for.
fn cors() -> CorsLayer {
    CorsLayer::new()
        .allow_origin(APP_ORIGINS.map(HeaderValue::from_static))
        .allow_methods([Method::GET, Method::POST, Method::PATCH, Method::DELETE])
        .allow_headers([header::AUTHORIZATION, header::CONTENT_TYPE])
}

/// Global server routes. With `tokens`, `/api` and `/mcp` need the main
/// token (or an OAuth access token); `/api/agenda` also takes the read-only one.
/// With OAuth on, its login routes are served too. With `web`, the web app
/// in that folder answers every other path; it needs no token, its API calls do.
fn routes(
    state: AppState,
    mcp_config: &McpConfig,
    tokens: Option<auth::Tokens>,
    web: Option<&Path>,
) -> Router {
    let protected = Router::new()
        .merge(todos::routes())
        .nest_service("/mcp", mcp::service(state.clone(), mcp_config));
    let readable = agenda::routes();
    let mut router = Router::new().route("/health", get(health));
    if let Some(issuer) = tokens.as_ref().and_then(|tokens| tokens.oauth.clone()) {
        router = router.merge(oauth::routes(issuer));
    }
    let (protected, readable) = match tokens {
        Some(tokens) => (
            protected.layer(middleware::from_fn_with_state(
                tokens.clone(),
                auth::require,
            )),
            readable.layer(middleware::from_fn_with_state(tokens, auth::require_read)),
        ),
        None => (protected, readable),
    };
    if let Some(dir) = web {
        router = router.merge(web::routes(dir));
    }
    router
        .merge(protected)
        .merge(readable)
        .layer(cors())
        .with_state(state)
}

/// Start web services, and the daily digest with `[ntfy]`. Returns on
/// Ctrl-C or SIGTERM (systemd stop).
pub(super) async fn start(config: &Config, state: AppState) -> Result<()> {
    let web = config.web.dir.as_deref();
    let mcp_config = &config.mcp;
    let digest = config
        .ntfy
        .as_ref()
        .map(|ntfy| digest::Sender::new(ntfy, config.server.public_url.as_deref()))
        .transpose()?;
    let config = &config.server;
    let read = config
        .read_token_file
        .as_deref()
        .map(auth::Token::read)
        .transpose()?;
    let tokens = match (config.token_file.as_deref(), read) {
        (Some(main), read) => {
            let main = auth::Token::read(main)?;
            let oauth = config
                .public_url
                .as_deref()
                .map(|url| oauth::Issuer::new(url, main.clone()));
            Some(auth::Tokens { main, read, oauth })
        }
        (None, Some(_)) => {
            return Err(Error::Config(
                "`read_token_file` needs a `token_file` too".to_owned(),
            ));
        }
        (None, None) if config.public_url.is_some() => {
            return Err(Error::Config(
                "`public_url` turns on OAuth, which needs a `token_file`".to_owned(),
            ));
        }
        (None, None) => {
            tracing::warn!("no `token_file`: /api and /mcp are open to anyone who can reach them");
            None
        }
    };
    let listener =
        tokio::net::TcpListener::bind(format!("{}:{}", config.address, config.port)).await?;
    tracing::info!("Server running on {}", listener.local_addr()?);
    let digest = async {
        match digest {
            Some(sender) => sender.run(state.clone()).await,
            None => std::future::pending().await,
        }
    };
    let server = serve(listener, routes(state.clone(), mcp_config, tokens, web))
        .with_graceful_shutdown(shutdown());
    tokio::select! {
        result = server => result?,
        () = digest => {}
    }
    Ok(())
}

/// Resolves on the first Ctrl-C or SIGTERM.
async fn shutdown() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let term = async {
        if let Ok(mut signal) =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            signal.recv().await;
        }
    };
    #[cfg(not(unix))]
    let term = std::future::pending::<()>();
    tokio::select! {
        () = ctrl_c => {},
        () = term => {},
    }
}

/// A router over a database in memory, filled by importing `md` (Obsidian
/// Tasks lines) as `todo.md`, imported as topic `todo`. Without a token.
#[cfg(test)]
fn test_app(md: &str) -> (AppState, Router) {
    test_router(md, None)
}

/// Same as [`test_app`], with these tokens.
#[cfg(test)]
fn test_router(md: &str, tokens: Option<auth::Tokens>) -> (AppState, Router) {
    let dir = tempfile::tempdir().expect("temp dir");
    std::fs::write(dir.path().join("todo.md"), md).expect("write note");
    let mut store = todo_store::Store::open_in_memory().expect("store");
    store.import_vault(dir.path()).expect("import");
    let state = AppState::new(store);
    (
        state.clone(),
        routes(state, &McpConfig::default(), tokens, None),
    )
}

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use axum::http::Request;
    use tower::ServiceExt;

    use super::*;

    #[tokio::test]
    async fn health_is_ok() {
        let (_state, app) = test_app("");
        let request = Request::get("/health")
            .body(Body::empty())
            .expect("valid request");
        let response = app.oneshot(request).await.expect("infallible");
        assert_eq!(response.status(), StatusCode::OK);
    }

    /// `GET path` on a router serving the web app in `dir`, behind a token.
    async fn get_web(dir: &Path, path: &str) -> axum::response::Response {
        let mut store = todo_store::Store::open_in_memory().expect("store");
        store.import_vault(dir).expect("import");
        let tokens = auth::Tokens {
            main: auth::Token::from_static("secret"),
            read: None,
            oauth: None,
        };
        let app = routes(
            AppState::new(store),
            &McpConfig::default(),
            Some(tokens),
            Some(dir),
        );
        let request = Request::get(path)
            .body(Body::empty())
            .expect("valid request");
        app.oneshot(request).await.expect("infallible")
    }

    /// A CORS preflight for `GET /api/todos` from `origin`, behind a token.
    async fn preflight(origin: &str) -> axum::response::Response {
        let tokens = auth::Tokens {
            main: auth::Token::from_static("secret"),
            read: None,
            oauth: None,
        };
        let (_state, app) = test_router("", Some(tokens));
        let request = Request::options("/api/todos")
            .header(header::ORIGIN, origin)
            .header(header::ACCESS_CONTROL_REQUEST_METHOD, "GET")
            .header(header::ACCESS_CONTROL_REQUEST_HEADERS, "authorization")
            .body(Body::empty())
            .expect("valid request");
        app.oneshot(request).await.expect("infallible")
    }

    #[tokio::test]
    async fn lets_the_tauri_app_call_the_api() {
        for origin in APP_ORIGINS {
            let response = preflight(origin).await;
            assert_eq!(response.status(), StatusCode::OK, "{origin}");
            assert_eq!(
                response.headers()[header::ACCESS_CONTROL_ALLOW_ORIGIN],
                origin,
                "{origin}"
            );
        }
    }

    #[tokio::test]
    async fn other_sites_get_no_cors_headers() {
        let response = preflight("https://example.com").await;
        assert!(
            !response
                .headers()
                .contains_key(header::ACCESS_CONTROL_ALLOW_ORIGIN)
        );
    }

    #[tokio::test]
    async fn serves_the_web_app_without_a_token() {
        let dir = tempfile::tempdir().expect("temp dir");
        std::fs::write(dir.path().join("index.html"), "<p>todo</p>").expect("write");
        std::fs::create_dir(dir.path().join("assets")).expect("mkdir");
        std::fs::write(dir.path().join("assets/index-abc.js"), "1").expect("write");

        let page = get_web(dir.path(), "/").await;
        assert_eq!(page.status(), StatusCode::OK);
        assert_eq!(page.headers()["cache-control"], "no-cache");
        let asset = get_web(dir.path(), "/assets/index-abc.js").await;
        assert_eq!(asset.status(), StatusCode::OK);
        assert_eq!(
            asset.headers()["cache-control"],
            "public, max-age=31536000, immutable"
        );
        // The API still wants its token.
        let api = get_web(dir.path(), "/api/todos").await;
        assert_eq!(api.status(), StatusCode::UNAUTHORIZED);
    }
}
