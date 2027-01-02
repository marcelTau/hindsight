//! An opt-in browser surface for an explicitly selected household journal.
use crate::household_auth::Preview;
use axum::{
    Router,
    body::Body,
    extract::{Request, State},
    http::{HeaderValue, StatusCode, header},
    middleware::{self, Next},
    response::{Html, Response},
    routing::get,
    serve::Listener,
};
use std::{borrow::Cow, path::Path};

const PAGE: &str = r#"<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width, initial-scale=1">
  <title>Hindsight household sign-in</title>
  <link rel="stylesheet" href="/auth.css">
  <script type="module" src="/auth-preview.js"></script>
</head>
<body>
  <main>
    <h1>Hindsight</h1>
    <p class="subtitle">Your private household journal</p>
    <!-- account choices -->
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

const CHOICES: &str = r#"
    <nav aria-label="Account options" hidden>
      <button type="button" aria-controls="signin">Sign in</button>
      <button type="button" aria-controls="invite">Create account</button>
      <button type="button" aria-controls="reset">Recover access</button>
    </nav>
"#;

const STYLE: &str = r#"
:root {
  color-scheme: light dark;
  font: 100%/1.5 system-ui, sans-serif;
  --paper: #f7f7f1; --surface: white; --ink: #233832; --edge: #ccd5cf;
  --accent: #165649; --contrast: white; --muted: #54645f;
}
@media (prefers-color-scheme: dark) {
  :root {
    --paper: #111b18; --surface: #192722; --ink: #edf2e8; --edge: #48625a;
    --accent: #8bd8ba; --contrast: #102e24; --muted: #aec2b9;
  }
}
* { box-sizing: border-box; }
body { margin: 0; padding: 6vh 1rem; background: var(--paper); color: var(--ink); }
main {
  max-width: 29rem; margin: auto; padding: clamp(1rem, 5vw, 2rem);
  background: var(--surface); border: 1px solid var(--edge); border-radius: 1rem;
  overflow-wrap: anywhere;
}
h1 { margin: 0; letter-spacing: -.04em; color: var(--accent); }
.subtitle { margin: 0 0 1.5rem; color: var(--muted); }
h2 { font-size: 1.15rem; margin-top: 2rem; }
p:empty { margin: 0; }
input, button, a {
  font: inherit; color: inherit; padding: .7rem; border-radius: .45rem;
  background: var(--surface); border: 1px solid var(--edge);
}
input { width: 100%; margin-top: .3rem; }
button, a { cursor: pointer; font-weight: 600; }
button:disabled { opacity: .65; cursor: wait; }
a { text-align: center; text-decoration: none; }
a:not([hidden]) { display: block; }
form button, #journal-link { width: 100%; background: var(--accent); color: var(--contrast); }
nav:not([hidden]) { display: flex; flex-wrap: wrap; gap: .25rem; border-bottom: 1px solid var(--edge); }
nav button { flex: auto; font-size: .9rem; padding: .75rem .25rem; border: none; color: var(--muted); }
nav [aria-pressed=true] { color: var(--accent); box-shadow: inset 0 -3px; border-radius: 0; }
button:hover, a:hover { text-decoration: underline; }
:focus-visible { outline: 3px solid #bb6124; outline-offset: 2px; }
"#;

const ACCOUNT_FORMS: &str = r#"
    <section aria-label="Account access">
      <p id="account-status" role="status"></p>
      <form id="invite" method="post" hidden>
        <p>Ask the household owner for your login and a one-time invitation code. The code expires after 48 hours.</p>
        <p><label for="invite-code">Paste invitation code</label>
        <input id="invite-code" name="code" type="password" autocomplete="off" required></p>
        <p><label for="invite-password">Choose a password (at least 15 characters)</label>
        <input id="invite-password" name="password" type="password" autocomplete="new-password" minlength="15" required></p>
        <button type="submit">Create account</button>
      </form>
      <form id="reset" method="post" hidden>
        <p>Ask the household owner for a recovery code. It expires after 30 minutes.</p>
        <p><label for="recovery-code">Paste recovery code</label>
        <input id="recovery-code" name="code" type="password" autocomplete="off" required></p>
        <p><label for="recovery-password">Choose a new password (at least 15 characters)</label>
        <input id="recovery-password" name="password" type="password" autocomplete="new-password" minlength="15" required></p>
        <button type="submit">Reset password</button>
      </form>
      <form id="change-password" method="post" hidden>
        <h2>Change your password</h2>
        <p><label for="current-password">Current password</label>
        <input id="current-password" name="current_password" type="password" autocomplete="current-password" required></p>
        <p><label for="new-password">New password (at least 15 characters)</label>
        <input id="new-password" name="new_password" type="password" autocomplete="new-password" minlength="15" required></p>
        <button type="submit">Change password</button>
      </form>
    </section>
"#;

fn page(preview: Preview) -> Cow<'static, str> {
    match preview {
        Preview::SignIn => Cow::Borrowed(PAGE),
        Preview::Accounts => Cow::Owned(PAGE.replace("<!-- account choices -->", CHOICES).replacen("  </main>", &format!("{ACCOUNT_FORMS}  </main>"), 1)),
        Preview::Journal | Preview::Pilot => Cow::Owned(PAGE.replace("<!-- account choices -->", CHOICES).replacen(
            "  </main>",
            &format!("    <p><a id=\"journal-link\" href=\"/journal\" hidden>Open journal</a></p>\n    <p><a id=\"health-link\" href=\"/health-setup\" hidden>Apple Health setup</a></p>\n{ACCOUNT_FORMS}  </main>"),
            1,
        )),
    }
}

const SCRIPT: &str = r##"
"use strict";

const status = document.querySelector("#status");
const form = document.querySelector("#signin");
const login = document.querySelector("#login");
const password = document.querySelector("#password");
const signIn = form.querySelector("button");
const signOut = document.querySelector("#signout");
const journalLink = document.querySelector("#journal-link");
const healthLink = document.querySelector("#health-link");

function signalSessionChange() {
  try {
    localStorage.setItem("hindsight.session-changed", crypto.randomUUID());
  } catch {}
}

const choices = document.querySelector("nav");
const options = document.querySelectorAll("nav button");
let selected = "signin";

function selectForm(id) {
  selected = id;
  for (const option of options) {
    const active = option.getAttribute("aria-controls") === id;
    option.setAttribute("aria-pressed", String(active));
    document.getElementById(option.getAttribute("aria-controls")).hidden = !active;
  }
}

for (const option of options) {
  option.addEventListener("click", () => {
    if (busy || binding) return;
    const id = option.getAttribute("aria-controls");
    if (id !== selected) {
      form.reset();
      clearAccountFields();
      status.textContent = "";
      accountStatus.textContent = "";
      selectForm(id);
    }
    document.querySelector("#" + id + " input").focus();
  });
}

const accountStatus = document.querySelector("#account-status");
const accountActions = [
  {
    form: document.querySelector("#invite"),
    path: "/auth/invite",
    success: "Account created. Sign in with the login from your household owner and your new password.",
    failure: "Could not accept the invitation. Check the password or ask the owner for a fresh code.",
  },
  {
    form: document.querySelector("#reset"),
    path: "/auth/reset",
    success: "Password reset. Sign in with your new password.",
    failure: "Could not reset the password. Check the password or ask the owner for a fresh code.",
  },
  {
    form: document.querySelector("#change-password"),
    path: "/auth/password",
    success: "Password changed. Sign in again.",
    failure: "Could not change the password. Try again.",
    requiresSession: true,
  },
].filter(({ form }) => form !== null);

function clearAccountFields() {
  for (const { form } of accountActions) form.reset();
}

let binding;
let operation = 0;
let busy = false;

function setBusy(value) {
  busy = value;
  for (const option of options) option.disabled = value;
  signIn.disabled = value;
  signOut.disabled = value;
  for (const action of accountActions) action.form.querySelector("button").disabled = value;
}

function show(session, message) {
  if (binding !== session?.binding && accountStatus) {
    selected = "signin";
    form.reset();
    clearAccountFields();
    accountStatus.textContent = "";
  }
  binding = session?.binding;
  form.hidden = Boolean(session);
  signOut.hidden = !session;
  if (journalLink) journalLink.hidden = !session;
  if (healthLink) healthLink.hidden = !session?.health_setup;
  for (const action of accountActions) {
    action.form.hidden = Boolean(action.requiresSession) !== Boolean(session);
  }
  if (choices) {
    choices.hidden = Boolean(session);
    if (!session) selectForm(selected);
  }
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

async function checkSession(accountMessage = "") {
  const current = ++operation;
  setBusy(true);
  try {
    const response = await request("/auth/session");
    const session = response.ok ? await response.json() : undefined;
    if (current !== operation) return;
    show(session, response.status === 401 ? "" : "Could not check sign-in. Reload to try again.");
    if (accountMessage) accountStatus.textContent = accountMessage;
  } catch {
    if (current === operation) show(undefined, "Could not check sign-in. Reload to try again.");
  }
}

window.addEventListener("pageshow", () => checkSession());
document.addEventListener("visibilitychange", () => {
  if (document.visibilityState === "hidden" && accountStatus) {
    password.value = "";
    clearAccountFields();
  }
  if (document.visibilityState === "visible" && !busy) checkSession();
});
window.addEventListener("pagehide", () => {
  ++operation;
  binding = undefined;
  selected = "signin";
  if (choices) choices.hidden = true;
  setBusy(false);
  form.reset();
  clearAccountFields();
  for (const action of accountActions) action.form.hidden = true;
  if (accountStatus) accountStatus.textContent = "";
  form.hidden = true;
  signOut.hidden = true;
  if (journalLink) journalLink.hidden = true;
  if (healthLink) healthLink.hidden = true;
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
    if (session) {
      signalSessionChange();
      form.reset();
    }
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
      signalSessionChange();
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

for (const action of accountActions) {
  action.form.addEventListener("submit", async (event) => {
    event.preventDefault();
    if (busy || (action.requiresSession && !binding)) return;

    const current = ++operation;
    setBusy(true);
    accountStatus.textContent = "";
    const headers = { "Content-Type": "application/json" };
    if (action.requiresSession) headers["X-Hindsight-Session"] = binding;
    const fields = Object.fromEntries(new FormData(action.form));
    if (!action.requiresSession) fields.code = fields.code.trim();
    const body = JSON.stringify(fields);
    action.form.reset();
    try {
      const response = await request(action.path, { method: "POST", headers, body });
      if (current !== operation) return;

      if (response.status === 204) {
        signalSessionChange();
        selected = "signin";
        show(undefined, action.success);
        login.focus();
        return;
      }
      if (action.requiresSession && response.status === 401) {
        await checkSession("Could not verify your current password or session. Try again.");
        return;
      }
      let message = action.failure;
      if (action.requiresSession && response.status === 400) {
        message = "Choose a different password with at least 15 characters.";
      }
      if (action.requiresSession && response.status === 403) {
        message = "Could not verify this session. Reload and try again.";
      }
      if (response.status === 429) {
        message = "Too many attempts. Wait before trying again.";
      }
      accountStatus.textContent = message;
    } catch {
      if (current !== operation) return;
      accountStatus.textContent = action.failure;
    }
    setBusy(false);
  });
}
"##;

#[derive(Clone)]
struct BrowserHeaders {
    host: String,
    journal: bool,
}

async fn browser_headers(
    State(state): State<BrowserHeaders>,
    request: Request,
    next: Next,
) -> Response {
    let host = state.host;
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
    let policy = if state.journal {
        "default-src 'none'; script-src 'self'; connect-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; form-action 'none'; base-uri 'none'; frame-ancestors 'none'"
    } else {
        "default-src 'none'; script-src 'self'; connect-src 'self'; style-src 'self'; form-action 'none'; base-uri 'none'; frame-ancestors 'none'"
    };
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(policy),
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
    preview: Preview,
) -> Result<(), &'static str> {
    let listener = crate::upload_tls::listen_preview(chain, key).await?;
    let host = listener
        .local_addr()
        .map_err(|_| "Cannot read sign-in preview address")?
        .to_string();
    let origin = format!("https://{host}");
    let app = crate::household_auth::router(directory, instance, origin.clone(), preview).await?;
    let app = browser(app, host, preview)?;
    println!("{origin}");
    axum::serve(listener, app)
        .await
        .map_err(|_| "Sign-in preview server failed")
}

pub async fn serve_pilot(
    directory: &Path,
    instance: &str,
    cert: (&Path, &Path),
    addresses: (&str, &str, &str),
) -> Result<(), &'static str> {
    let (browser_listener, upload_listener) =
        crate::upload_tls::listen_pilot(addresses.0, addresses.1, addresses.2, cert.0, cert.1)
            .await?;
    let host = browser_listener
        .local_addr()
        .map_err(|_| "Cannot read journal address")?
        .to_string();
    let upload_host = upload_listener
        .local_addr()
        .map_err(|_| "Cannot read upload address")?
        .to_string();
    let origin = format!("https://{host}");
    let endpoint = format!("https://{upload_host}/imports/v1/health");
    let (app, uploads) =
        crate::household_auth::pilot_routers(directory, instance, origin.clone(), endpoint.clone())
            .await?;
    let app = browser(crate::health_page::routes(app), host, Preview::Pilot)?;
    let uploads = uploads.layer(middleware::from_fn_with_state(
        BrowserHeaders {
            host: upload_host,
            journal: false,
        },
        browser_headers,
    ));
    println!("{origin}");
    println!("{endpoint}");
    tokio::select! {
        result = axum::serve(browser_listener, app) => result.map_err(|_| "Pilot journal server failed"),
        result = axum::serve(upload_listener, uploads) => result.map_err(|_| "Pilot upload server failed"),
    }
}

fn browser(app: Router, host: String, preview: Preview) -> Result<Router, &'static str> {
    let page = page(preview);
    let app = app.route("/", get(move || async { Html(page) })).route(
        "/auth-preview.js",
        get(|| async {
            (
                [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
                SCRIPT,
            )
        }),
    );
    let app = app.route(
        "/auth.css",
        get(|| async { ([(header::CONTENT_TYPE, "text/css; charset=utf-8")], STYLE) }),
    );
    let journal = preview.shows_journal();
    let app = if journal {
        crate::frontend_at(app, "/journal").map_err(|_| "Build frontend/dist before launch")?
    } else {
        app
    };
    Ok(app.layer(middleware::from_fn_with_state(
        BrowserHeaders { host, journal },
        browser_headers,
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::Router;
    use tower::ServiceExt;

    #[test]
    fn account_forms_are_only_in_the_accounts_preview() {
        assert_eq!(page(Preview::SignIn), PAGE);
        assert!(!PAGE.contains("<nav"));
        for mode in [Preview::Accounts, Preview::Journal, Preview::Pilot] {
            let accounts = page(mode);
            for id in ["signin", "invite", "reset"] {
                assert!(accounts.contains(&format!(r#"aria-controls="{id}""#)));
                assert!(accounts.contains(&format!(r#"<form id="{id}" method="post" hidden>"#)));
            }
        }
        let accounts = page(Preview::Accounts);
        for form in ["signin", "invite", "reset", "change-password"] {
            assert!(accounts.contains(&format!("id=\"{form}\"")));
        }
    }

    #[tokio::test]
    async fn preview_requires_the_exact_host() {
        let host = "127.0.0.1:4000";
        let app = Router::new()
            .route("/", get(|| async { Html(PAGE) }))
            .layer(middleware::from_fn_with_state(
                BrowserHeaders {
                    host: host.to_owned(),
                    journal: false,
                },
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
