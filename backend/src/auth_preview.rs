//! An opt-in browser surface for an explicitly selected household journal.
use axum::{
    body::Body,
    extract::{Request, State},
    http::{HeaderValue, StatusCode, header},
    middleware::{self, Next},
    response::{Html, Response},
    routing::get,
    serve::Listener,
};
use std::path::Path;

const PAGE: &str = r#"<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width, initial-scale=1">
  <title>Hindsight household sign-in</title>
  <script type="module" src="/auth-preview.js"></script>
</head>
<body>
  <main>
    <h1>Hindsight household sign-in</h1>
    <p id="status" role="status">Checking sign-in…</p>
    <noscript><p>Enable JavaScript and reload to sign in.</p></noscript>
    <form id="signin" method="post" hidden>
      <p><label for="login">Login</label>
      <input id="login" autocomplete="username" autocapitalize="none" required></p>
      <p><label for="password">Password</label>
      <input id="password" type="password" autocomplete="current-password" required></p>
      <button type="submit">Sign in</button>
    </form>
    <button id="signout" type="button" hidden>Sign out</button>
  </main>
</body>
</html>
"#;

const SCRIPT: &str = r##"
"use strict";

const status = document.querySelector("#status");
const form = document.querySelector("#signin");
const login = document.querySelector("#login");
const password = document.querySelector("#password");
const signIn = form.querySelector("button");
const signOut = document.querySelector("#signout");

let binding;
let operation = 0;
let busy = false;

function setBusy(value) {
  busy = value;
  signIn.disabled = value;
  signOut.disabled = value;
}

function show(session, message) {
  binding = session?.binding;
  form.hidden = Boolean(session);
  signOut.hidden = !session;
  setBusy(false);
  status.textContent = session ? `Signed in as ${session.login}.` : message;
}

function request(path, options) {
  // Keep the exact Origin header on POSTs while the document omits referrers.
  return fetch(path, {
    credentials: "same-origin",
    redirect: "error",
    referrerPolicy: "same-origin",
    ...options,
  });
}

async function checkSession() {
  const current = ++operation;
  setBusy(true);
  try {
    const response = await request("/auth/session");
    const session = response.ok ? await response.json() : undefined;
    if (current !== operation) return;
    show(session, response.status === 401 ? "Ready to sign in." : "Could not check sign-in. Reload to try again.");
  } catch {
    if (current === operation) show(undefined, "Could not check sign-in. Reload to try again.");
  }
}

window.addEventListener("pageshow", checkSession);
document.addEventListener("visibilitychange", () => {
  if (document.visibilityState === "visible" && !busy) checkSession();
});
window.addEventListener("pagehide", () => {
  ++operation;
  binding = undefined;
  setBusy(false);
  form.reset();
  form.hidden = true;
  signOut.hidden = true;
  status.textContent = "Checking sign-in…";
});

form.addEventListener("submit", async (event) => {
  event.preventDefault();
  if (busy) return;
  const current = ++operation;
  setBusy(true);
  status.textContent = "Signing in…";
  const body = JSON.stringify({ login: login.value, password: password.value });
  password.value = "";
  try {
    const response = await request("/auth/login", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body,
    });
    const session = response.ok ? await response.json() : undefined;
    if (current !== operation) return;
    let message = "Could not sign in. Try again.";
    if (response.status === 401) message = "The login or password is incorrect.";
    if (response.status === 429) message = "Too many attempts. Wait before trying again.";
    if (session) form.reset();
    show(session, message);
  } catch {
    if (current === operation) show(undefined, "Could not sign in. Try again.");
  }
});

signOut.addEventListener("click", async () => {
  if (busy || !binding) return;
  const current = ++operation;
  setBusy(true);
  status.textContent = "Signing out…";
  try {
    const response = await request("/auth/logout", {
      method: "POST",
      headers: { "X-Hindsight-Session": binding },
    });
    if (current !== operation) return;
    if (response.ok) {
      show(undefined, "Signed out.");
      login.focus();
      return;
    }
    if (response.status === 401) {
      await checkSession();
      return;
    }
  } catch {
    if (current !== operation) return;
  }
  setBusy(false);
  status.textContent = "Could not sign out. Try again or reload.";
});
"##;

async fn browser_headers(State(host): State<String>, request: Request, next: Next) -> Response {
    let mut hosts = request.headers().get_all(header::HOST).iter();
    let valid = hosts.next().is_some_and(|value| value == host.as_str())
        && hosts.next().is_none()
        && request
            .uri()
            .authority()
            .is_none_or(|authority| authority.as_str() == host);
    let mut response = if valid {
        next.run(request).await
    } else {
        Response::builder()
            .status(StatusCode::FORBIDDEN)
            .body(Body::empty())
            .unwrap()
    };
    let headers = response.headers_mut();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(
            "default-src 'none'; script-src 'self'; connect-src 'self'; form-action 'none'; base-uri 'none'; frame-ancestors 'none'",
        ),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    response
}

pub async fn serve(
    directory: &Path,
    instance: &str,
    chain: &Path,
    key: &Path,
) -> Result<(), &'static str> {
    let listener = crate::upload_tls::listen_preview(chain, key).await?;
    let host = listener
        .local_addr()
        .map_err(|_| "Cannot read sign-in preview address")?
        .to_string();
    let origin = format!("https://{host}");
    let app = crate::household_auth::router(directory, instance, origin.clone())
        .await?
        .route("/", get(|| async { Html(PAGE) }))
        .route(
            "/auth-preview.js",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
                    SCRIPT,
                )
            }),
        )
        .layer(middleware::from_fn_with_state(host, browser_headers));
    println!("{origin}");
    axum::serve(listener, app)
        .await
        .map_err(|_| "Sign-in preview server failed")
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::Router;
    use tower::ServiceExt;

    #[tokio::test]
    async fn preview_requires_the_exact_host() {
        let host = "127.0.0.1:4000";
        let app = Router::new()
            .route("/", get(|| async { Html(PAGE) }))
            .layer(middleware::from_fn_with_state(
                host.to_owned(),
                browser_headers,
            ));
        for (uri, hosts, expected) in [
            ("/", vec![host], StatusCode::OK),
            ("/", vec![], StatusCode::FORBIDDEN),
            ("/", vec!["localhost:4000"], StatusCode::FORBIDDEN),
            ("/", vec!["127.0.0.1:4001"], StatusCode::FORBIDDEN),
            ("/", vec![host, host], StatusCode::FORBIDDEN),
            ("https://localhost:4000/", vec![host], StatusCode::FORBIDDEN),
        ] {
            let mut request = Request::builder().uri(uri).body(Body::empty()).unwrap();
            for host in hosts {
                request
                    .headers_mut()
                    .append(header::HOST, HeaderValue::from_static(host));
            }
            let response = app.clone().oneshot(request).await.unwrap();
            assert_eq!(response.status(), expected);
            assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
            assert!(
                response
                    .headers()
                    .contains_key(header::CONTENT_SECURITY_POLICY)
            );
        }
    }
}
