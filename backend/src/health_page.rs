//! The phone handoff stays in a signed-in browser. The QR opens this page.
use axum::{Router, http::header, response::Html, routing::get};

const PAGE: &str = r#"<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width, initial-scale=1">
  <link rel="icon" type="image/svg+xml" sizes="any" href="/favicon.svg">
  <title>Apple Health setup · Hindsight</title>
  <script type="module" src="/health-setup.js"></script>
</head>
<body>
<main>
  <a href="/journal">Back to journal</a>
  <h1>Apple Health setup</h1>
  <p id="status" role="status">Checking sign-in…</p>
  <section id="setup" hidden>
    <h2 id="account"></h2>
    <p>Open this page on your iPhone. Scan the QR code or open the same address in Safari, then sign in to your journal.</p>
    <canvas id="qr" aria-label="QR code for the phone setup page" role="img"></canvas>
    <p><code id="page-address"></code></p>
    <ol>
      <li>Install Health Auto Export and grant access to the measurements you want to sync.</li>
      <li>On your iPhone, create the connection below. Review the selected metrics and preferred sources in Health Auto Export. Day grouping sends daily totals and average weight.</li>
      <li>Run a manual upload while your phone is unlocked and Hindsight is running on your home network. Check this page and Track for the result.</li>
    </ol>
    <p>Scheduled uploads are optional. iOS may delay background runs, and a sleeping host cannot receive them.</p>
    <p id="receipt"></p>
    <button id="check" type="button">Check last sync</button>
    <button id="connect" type="button">Create iPhone connection</button>
    <button id="disconnect" type="button" hidden>Disconnect</button>
    <div id="handoff" hidden>
      <p>Keep the connection details private. They can upload measurements to this journal.</p>
      <button id="open" type="button">Open Health Auto Export</button>
      <details>
        <summary>Set up manually</summary>
        <p>Create a REST API automation for Health Metrics. Choose JSON version 2, turn on summaries with Day grouping and leave Batch Requests off.</p>
        <p>Destination <code id="endpoint"></code></p>
        <p>Authorization header value <code id="authorization"></code></p>
        <p>Choose Step Count, Dietary Energy, Protein, Caffeine and Weight &amp; Body Mass as applicable. Review the sources before saving.</p>
      </details>
    </div>
  </section>
</main>
</body>
</html>"#;

const SCRIPT: &str = r##"
const byId = id => document.getElementById(id);
const setup = byId("setup");
const status = byId("status");
const connect = byId("connect");
const disconnect = byId("disconnect");
const check = byId("check");

let session;
let details;
let token;
let busy = false;
let revision = 0;
let secretTimeout;

function eraseHandoff() {
  clearTimeout(secretTimeout);
  token = undefined;
  byId("handoff").hidden = true;
  byId("authorization").textContent = "";
  byId("endpoint").textContent = "";
}

function request(path, options = {}) {
  return fetch(path, {
    cache: "no-store",
    credentials: "same-origin",
    redirect: "error",
    referrerPolicy: "same-origin",
    headers: session ? { "X-Hindsight-Session": session.binding } : {},
    ...options,
  });
}

function leave() {
  ++revision;
  session = undefined;
  details = undefined;
  eraseHandoff();
  setup.hidden = true;
  location.replace("/?setup=health");
}

function draw(matrix) {
  const canvas = byId("qr");
  const cell = 5;
  canvas.width = canvas.height = cell * (matrix.length + 8);
  const context = canvas.getContext("2d");
  context.fillStyle = "#fff";
  context.fillRect(0, 0, canvas.width, canvas.height);
  context.fillStyle = "#000";
  matrix.forEach((line, y) => line.forEach((dark, x) => {
    if (dark) context.fillRect((x + 4) * cell, (y + 4) * cell, cell, cell);
  }));
}

function show(data) {
  details = data;
  byId("account").textContent = "Journal for " + session.login;
  byId("page-address").textContent = location.origin + "/health-setup";
  draw(data.qr);
  connect.textContent = data.connected ? "Replace iPhone connection" : "Create iPhone connection";
  disconnect.hidden = !data.connected;
  byId("receipt").textContent = data.connected
    ? data.last_received_at === null ? "Connected. Waiting for the first reading."
      : "Last upload with readings: " + new Date(data.last_received_at * 1000).toLocaleString()
    : "No phone connected.";
  setup.hidden = false;
  status.textContent = "";
}

async function verify(background = false) {
  if (document.hidden || busy) return;
  const current = ++revision;
  if (!background || !details) {
    setup.hidden = true;
    status.textContent = "Checking sign-in…";
  }
  try {
    const response = await request("/auth/session");
    if (current !== revision) return;
    if (response.status === 401) return leave();
    if (!response.ok) throw new Error();
    const next = await response.json();
    if (current !== revision || document.hidden) return;
    if (!next.health_setup || (session && next.binding !== session.binding)) return leave();
    session = next;
    // A passive session check must not count as journal activity.
    if (background) return;
    const view = await request("/api/v1/health-setup");
    if (current !== revision) return;
    if (view.status === 401 || view.status === 403) return leave();
    if (!view.ok) throw new Error();
    const data = await view.json();
    if (current === revision && !document.hidden) show(data);
  } catch {
    if (current === revision) {
      eraseHandoff();
      setup.hidden = true;
      status.textContent = "Could not check Apple Health setup. Reload to try again.";
    }
  }
}

async function change(method) {
  if (!session || !details || busy || setup.hidden) return;
  if (details.connected && !confirm(method === "DELETE"
    ? "Disconnect this iPhone? Existing readings will stay in your journal."
    : "Replace this iPhone connection? The existing automation will stop uploading.")) return;
  busy = true;
  connect.disabled = disconnect.disabled = check.disabled = true;
  eraseHandoff();
  const current = ++revision;
  try {
    const response = await request("/api/v1/health-setup", { method });
    if (current !== revision) return;
    if (response.status === 401 || response.status === 403) return leave();
    if (!response.ok) throw new Error();
    const secret = method === "POST" ? (await response.json()).token : undefined;
    if (current !== revision || document.hidden) return;
    const next = await request("/api/v1/health-setup");
    if (current !== revision) return;
    if (next.status === 401 || next.status === 403) return leave();
    if (!next.ok) throw new Error();
    const data = await next.json();
    if (current !== revision || document.hidden) return;
    show(data);
    if (secret) {
      token = secret;
      byId("authorization").textContent = "Bearer " + token;
      byId("endpoint").textContent = details.endpoint;
      byId("handoff").hidden = false;
      secretTimeout = setTimeout(eraseHandoff, 5 * 60 * 1000);
    }
  } catch {
    if (current === revision) status.textContent = "Could not update the connection. Check its status before trying again.";
  } finally {
    busy = false;
    connect.disabled = disconnect.disabled = check.disabled = false;
    if (current !== revision && !document.hidden) void verify();
  }
}

byId("open").addEventListener("click", () => {
  if (!token || !details || setup.hidden) return;
  const url = "com.HealthExport://automation?url=" + encodeURIComponent(details.endpoint)
    + "&name=Hindsight%20Daily&enabled=false&datatype=healthMetrics&format=json&exportversion=v2"
    + "&metrics=" + ["Step Count", "Dietary Energy", "Protein", "Caffeine", "Weight & Body Mass"].map(encodeURIComponent).join(",")
    + "&aggregatedata=true&interval=days&batchrequests=false"
    + "&headers=Authorization,Bearer%20" + token;
  location.href = url;
});

connect.addEventListener("click", () => change("POST"));
disconnect.addEventListener("click", () => change("DELETE"));
check.addEventListener("click", () => verify());

function hide() {
  ++revision;
  eraseHandoff();
  setup.hidden = true;
}

window.addEventListener("pagehide", hide);
window.addEventListener("pageshow", () => verify());
window.addEventListener("storage", event => {
  if (event.key !== "hindsight.session-changed") return;
  hide();
  verify();
});
document.addEventListener("visibilitychange", () => {
  if (document.hidden) hide();
  else verify();
});
window.setInterval(() => { if (session) void verify(true); }, 30_000);
"##;

pub fn routes(app: Router) -> Router {
    app.route("/health-setup", get(|| async { Html(PAGE) }))
        .route(
            "/health-setup.js",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
                    SCRIPT,
                )
            }),
        )
}
