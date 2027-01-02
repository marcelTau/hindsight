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

const LOGO: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32">
  <rect width="32" height="32" rx="9" fill="#165649"/>
  <path d="M6 22h20M8 18a8 8 0 0 1 16 0M12 18a4 4 0 0 1 8 0" fill="none" stroke="#fff9dc" stroke-width="2"/>
</svg>"##;

const PAGE: &str = r##"<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width, initial-scale=1">
  <link rel="icon" type="image/svg+xml" sizes="any" href="/favicon.svg">
  <title>Hindsight household sign-in</title>
  <link rel="stylesheet" href="/auth.css">
  <script type="module" src="/auth-preview.js"></script>
</head>
<body>
  <header>
    <svg class="landscape" aria-hidden="true" viewBox="0 0 800 1000" preserveAspectRatio="xMidYMid slice">
      <defs>
        <linearGradient id="sky" x2="0" y2="1">
          <stop stop-color="#a7c7bf"/><stop offset=".32" stop-color="#f8e2b7"/>
          <stop offset=".55" stop-color="#efa978"/>
        </linearGradient>
        <linearGradient id="lake" x2="0" y2="1">
          <stop stop-color="#ffdc9d"/><stop offset=".55" stop-color="#72a39a"/>
          <stop offset="1" stop-color="#366f6d"/>
        </linearGradient>
        <filter id="grain">
          <feTurbulence type="fractalNoise" baseFrequency=".58" numOctaves="3" stitchTiles="stitch"/>
          <feColorMatrix type="saturate" values="0"/>
        </filter>
        <path id="pine" d="M0 0l-5 28 3-2-8 26 5-4-10 30 6-4-11 27 18-4v13h4V97l16 4-10-29 6 5-9-29 5 4-8-27 3 4Z"/>
        <g id="grove">
          <use href="#pine" transform="translate(0 36) scale(.7)"/>
          <use href="#pine" x="18"/><use href="#pine" transform="translate(35 25) scale(.8)"/>
          <use href="#pine" transform="translate(51 50) scale(.55)"/>
        </g>
        <path id="bird" d="M0 0q9-3 15 5Q19-5 30-6Q21-2 16 9Q9 1 0 0"/>
      </defs>
      <path fill="url(#sky)" d="M0 0H800V600H0Z"/>
      <circle cx="467" cy="365" r="87" fill="#fff7ce"/>
      <g fill="#28534d">
        <use href="#bird" x="276" y="284"/>
        <use href="#bird" transform="translate(331 260) scale(.7)"/>
        <use href="#bird" transform="translate(320 298) scale(.55)"/>
      </g>
      <path fill="#d2a67d" d="M0 330L170 390 268 355 295 367 312 364 423 419 490 434 579 394 610 397 800 299V570H0Z"/>
      <path fill="#9b9f83" d="M0 424L102 391 239 447 356 412 389 418 526 476 672 402 800 355V580H0Z"/>
      <path fill="#688b7b" d="M0 316Q86 351 145 413T314 476L440 524 580 541 0 572ZM800 391L733 406 663 450Q593 461 529 498L387 539H800Z"/>
      <path fill="#42756b" d="M800 436Q724 444 666 488T452 549L800 569ZM0 423L91 450 175 499 367 545 0 579Z"/>
      <path fill="url(#lake)" d="M0 549H800V1000H0Z"/>
      <path fill="#fff2bb" d="M393 551h147l-110 4 91 3-65 3 34 3-72 2 43-4-56-4 54-3Zm24 21h106l-93 3Zm23 9h57l-28 3Zm-28 14h70l-35 2Zm35 13h71l-58 2Zm-19 25h60l-32 2Z"/>
      <g fill="#255b54">
        <path d="M0 452Q78 488 142 527T338 569L0 581ZM800 471Q729 514 682 540T551 581L800 592Z"/>
        <use href="#grove" transform="translate(65 451) scale(.62)"/>
        <use href="#grove" transform="translate(105 481) scale(.45)"/>
        <use href="#grove" transform="translate(146 505) scale(.38)"/>
        <use href="#grove" transform="translate(700 479) scale(.55)"/>
        <use href="#grove" transform="translate(656 516) scale(.36)"/>
      </g>
      <path fill="#326963" opacity=".45" d="M0 578l336-9-131 17 61 3-163 16 61 6L0 635ZM800 590l-247-9 114 21-43 4 176 24Z"/>
      <path stroke="#f9e6b6" opacity=".7" d="M158 615h164m43 0h52m95 30h138m-416 32h101m62 38h98m-232 28h67m156 16h77"/>
      <g fill="#153f3d">
        <path d="M325 668q37 7 82-1l-12 9h-59Z"/>
        <circle cx="360" cy="652" r="4"/><path d="M354 672l3-15h6l5 15Z"/>
        <path stroke="#153f3d" stroke-width="2" d="M350 653l31 27"/>
        <path opacity=".45" d="M333 679h66l-52 3 36 3h-23Z"/>
      </g>
      <g fill="#184942">
        <path d="M0 622Q92 655 200 750T506 899L800 732V1000H0Z"/>
        <use href="#grove" transform="translate(102 543) scale(2)"/>
        <use href="#grove" transform="translate(202 678) scale(1.45)"/>
        <use href="#grove" transform="translate(583 706) scale(1.55)"/>
        <use href="#grove" transform="translate(685 558) scale(2.3)"/>
      </g>
      <g fill="#0d3532">
        <path d="M0 737Q330 917 531 848T800 727V1000H0Z"/>
        <use href="#grove" transform="translate(42 446) scale(3.5)"/>
        <use href="#grove" transform="translate(613 614) scale(2.4)"/>
      </g>
      <path d="M0 0H800V1000H0Z" filter="url(#grain)" opacity=".16"/>
    </svg>
    <strong>
      <img src="/favicon.svg" width="40" height="40" alt="">
      Hindsight
    </strong>
    <p>One day at a time.</p>
  </header>
  <main>
    <h1>Welcome back</h1>
    <p id="intro">Sign in to your private journal.</p>
    <p id="status" role="status">Checking sign-in…</p>
    <noscript><p>Enable JavaScript and reload to sign in.</p></noscript>
    <form id="signin" method="post" hidden>
      <p><label for="login">Username</label>
      <input id="login" autocomplete="username" autocapitalize="none" required></p>
      <p><label for="password">Password</label>
      <input id="password" type="password" autocomplete="current-password" required></p>
      <button type="submit">Sign in</button>
    </form>
    <!-- journal links -->
    <button id="signout" type="button" hidden>Sign out</button>
  </main>
</body>
</html>
"##;

const CHOICES: &str = r#"
    <nav aria-label="Account options" hidden>
      <button type="button" aria-controls="signin">Back to sign in</button>
      <button type="button" aria-controls="reset">Forgot your password?</button>
      <p>Have an invitation? <button type="button" aria-controls="invite">Create account</button></p>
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
body {
  margin: 0; min-height: 100vh; min-height: 100svh; display: grid;
  grid-template-columns: 48% 1fr; background: var(--surface); color: var(--ink);
}
header { position: relative; overflow: hidden; background: #bdd2c7; }
.landscape { position: absolute; width: 100%; height: 100%; inset: 0; }
strong {
  position: absolute; top: 6%; left: 9%; display: flex; gap: .65rem; align-items: center;
  color: #103e36; font-size: 1.5rem; letter-spacing: -.05em;
}
header p {
  text-shadow: 0 1px 6px #103e36;
  position: absolute; bottom: 6%; width: 100%; margin: 0; text-align: center;
  color: #fffae9; font: italic clamp(1.6rem, 3vw, 3.5rem) Georgia, serif;
}
main { align-self: center; width: min(80%, 25rem); margin: 3rem auto; overflow-wrap: anywhere; }
h1 { margin: 0; font: 500 clamp(2.3rem, 4vw, 3.25rem)/1.15 Georgia, serif; letter-spacing: -.045em; }
h2 { font-size: 1.15rem; margin: 2rem 0 0; border-top: 1px solid var(--edge); padding-top: 1.5rem; }
p { color: var(--muted); margin: .65rem 0 2rem; }
p:empty { margin: 0; }
[role=status]:not(:empty) { background: var(--paper); border-left: 3px solid var(--accent); padding: .8rem 1rem; }
form p:has(input) { margin: 0 0 1.25rem; }
label, button, a { color: var(--ink); font: 600 .925rem/1.5 system-ui, sans-serif; }
input, form button, a, #signout {
  display: block; width: 100%; padding: .85rem 1rem; border-radius: .55rem;
  background: var(--surface); border: 1px solid var(--edge); color: var(--ink);
}
[hidden] { display: none !important; }
input { border-color: var(--muted); font: inherit; margin-top: .45rem; }
input:focus { border-color: var(--accent); }
button, a { text-align: center; cursor: pointer; text-decoration: none; }
button:disabled { opacity: .65; cursor: wait; }
form button, #journal-link {
  margin-top: 1.75rem; background: var(--accent); border-color: var(--accent);
  color: var(--contrast); font-size: 1rem;
}
form button::after, #journal-link::after { content: " →"; margin-left: .4rem; }
a, #signout { margin-top: .75rem; }
nav { text-align: center; margin-top: .6rem; }
nav p { margin: 1.35rem 0 0; padding-top: 1.25rem; border-top: 1px solid var(--edge); font-size: .925rem; }
nav button { color: var(--accent); border: none; background: none; padding: .65rem .15rem; }
nav button:hover { text-decoration: underline; }
form button:hover, a:hover, #signout:hover { filter: brightness(.9); }
:focus-visible { outline: 3px solid #bb6124; outline-offset: 3px; }
@media (max-width: 48rem) {
  body { display: block; }
  header { height: clamp(8rem, 23svh, 14rem); }
  .landscape { height: 125vw; top: calc(50% - 51vw); }
  header p { display: none; }
  header::after { content: ""; position: absolute; inset: 0; background: linear-gradient(145deg, #fff5dcaa, transparent 55%); }
  strong { z-index: 1; top: 1rem; left: 6%; font-size: 1.3rem; }
  strong img { width: 2rem; height: 2rem; }
  main { width: min(88%, 25rem); margin: 2rem auto; }
}
"#;

const ACCOUNT_FORMS: &str = r#"
    <section aria-label="Account access">
      <p id="account-status" role="status"></p>
      <form id="invite" method="post" hidden>
        <p>Use the invitation code from your household owner within 48 hours.</p>
        <p><label for="invite-code">Invitation code</label>
        <input id="invite-code" name="code" type="password" autocomplete="off" required></p>
        <p><label for="invite-password">Choose a password (at least 15 characters)</label>
        <input id="invite-password" name="password" type="password" autocomplete="new-password" minlength="15" required></p>
        <button type="submit">Create account</button>
      </form>
      <form id="reset" method="post" hidden>
        <p>Ask the household owner for a recovery code. It expires after 30 minutes.</p>
        <p><label for="recovery-code">Recovery code</label>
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
    if matches!(preview, Preview::SignIn) {
        return Cow::Borrowed(PAGE);
    }
    let links = if preview.shows_journal() {
        r#"<a id="journal-link" href="/journal" hidden>Open journal</a>
    <a id="health-link" href="/health-setup" hidden>Apple Health setup</a>"#
    } else {
        ""
    };
    Cow::Owned(
        PAGE.replace("<!-- journal links -->", links)
            .replace("  </main>", &format!("{ACCOUNT_FORMS}{CHOICES}  </main>")),
    )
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
  document.querySelector("h1").textContent = {
    signin: "Welcome back", invite: "Create account", reset: "Recover access",
  }[id];
  document.querySelector("#intro").hidden = id !== "signin";
  for (const option of options) {
    const target = option.getAttribute("aria-controls");
    const control = option.closest("p") || option;
    control.hidden = target === "signin" ? id === "signin" : id !== "signin";
    document.getElementById(target).hidden = target !== id;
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
    success: "Account created. Sign in with the username from your household owner and your new password.",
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
  if (choices) choices.hidden = Boolean(session);
  if (session) {
    document.querySelector("h1").textContent = "Your account";
    document.querySelector("#intro").hidden = true;
  } else {
    selectForm(selected);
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
    let logo = request.uri().path() == "/favicon.svg";
    let mut response = if valid {
        next.run(request).await
    } else {
        Response::builder()
            .status(StatusCode::FORBIDDEN)
            .body(Body::empty())
            .unwrap()
    };
    // Firefox needs to retain the static icon for bookmarked pages.
    let cache = if logo && response.status() == StatusCode::OK {
        "private, max-age=86400"
    } else {
        "no-store"
    };
    let headers = response.headers_mut();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static(cache));
    let policy = if state.journal {
        "default-src 'none'; script-src 'self'; connect-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; form-action 'none'; base-uri 'none'; frame-ancestors 'none'"
    } else {
        "default-src 'none'; script-src 'self'; connect-src 'self'; style-src 'self'; img-src 'self'; form-action 'none'; base-uri 'none'; frame-ancestors 'none'"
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
    let app = app.route(
        "/favicon.svg",
        get(|| async { ([(header::CONTENT_TYPE, "image/svg+xml")], LOGO) }),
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
    fn account_options_match_the_enabled_forms() {
        assert_eq!(page(Preview::SignIn), PAGE);
        assert!(!PAGE.contains("<nav"));
        for mode in [Preview::Accounts, Preview::Journal, Preview::Pilot] {
            let accounts = page(mode);
            assert_eq!(accounts.contains("Open journal"), mode.shows_journal());
            assert!(accounts.contains("Back to sign in"));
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
    async fn signed_out_pages_offer_the_household_logo() {
        let host = "127.0.0.1:4000";
        let app = browser(Router::new(), host.to_owned(), Preview::SignIn).unwrap();
        assert!(
            PAGE.contains(r#"rel="icon" type="image/svg+xml" sizes="any" href="/favicon.svg""#)
        );
        let request = Request::builder()
            .uri("/favicon.svg")
            .header(header::HOST, host)
            .body(Body::empty())
            .unwrap();
        let response = app.oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()[header::CONTENT_TYPE], "image/svg+xml");
        assert_eq!(
            response.headers()[header::CACHE_CONTROL],
            "private, max-age=86400"
        );
        let bytes = axum::body::to_bytes(response.into_body(), 1024)
            .await
            .unwrap();
        assert_eq!(bytes, LOGO);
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
