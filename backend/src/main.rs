mod account_lifecycle;
mod auth_preview;
mod health_page;
mod household_auth;
mod household_backup;
mod owner_adoption;
mod owner_enrollment;
mod upload_tls;

use axum::{
    Router,
    body::Bytes,
    extract::Request,
    http::{StatusCode, header},
    middleware::{self, Next},
    response::Response,
    routing::get,
};
use std::{env, fs, os::unix::fs::DirBuilderExt, path::PathBuf};

fn database_path() -> std::io::Result<PathBuf> {
    let home = PathBuf::from(env::var_os("HOME").ok_or(std::io::ErrorKind::NotFound)?);
    let checkout = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .to_owned();
    let dir = home.join(".local/share/hindsight");
    if !home.is_absolute() {
        return Err(std::io::ErrorKind::InvalidInput.into());
    }
    for path in dir.ancestors() {
        if path.try_exists()? && path.canonicalize()?.starts_with(&checkout) {
            return Err(std::io::ErrorKind::PermissionDenied.into());
        }
    }
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)?;
    let file = dir.join("journal.sqlite");
    if file.is_symlink() {
        return Err(std::io::ErrorKind::PermissionDenied.into());
    }
    Ok(file)
}

// Read the Vite entry point and its JS and CSS once. Requests never supply
// filesystem paths, and no other files under the checkout are routed.
fn frontend_at(mut app: Router, path: &'static str) -> std::io::Result<Router> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("frontend/dist");
    let read = |name: &str| {
        let path = root.join(name);
        if path.canonicalize()? != path || !path.is_file() {
            return Err(std::io::ErrorKind::PermissionDenied.into());
        }
        fs::read(path)
    };
    let html =
        String::from_utf8(read("index.html")?).map_err(|_| std::io::ErrorKind::InvalidData)?;
    for url in html.split('"').filter(|url| url.starts_with("/assets/")) {
        let name = &url["/assets/".len()..];
        let (stem, extension) = name
            .rsplit_once('.')
            .ok_or(std::io::ErrorKind::InvalidData)?;
        if !stem
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
        {
            return Err(std::io::ErrorKind::InvalidData.into());
        }
        let mime = match extension {
            "js" => "text/javascript",
            "css" => "text/css",
            _ => return Err(std::io::ErrorKind::InvalidData.into()),
        };
        let body = Bytes::from(read(&url[1..])?);
        app = app.route(
            url,
            get(move || async move { ([(header::CONTENT_TYPE, mime)], body) }),
        );
    }
    Ok(app.route(path, get(move || async move { axum::response::Html(html) })))
}

fn listeners() -> Result<((&'static str, u16), bool), &'static str> {
    let args: Vec<_> = env::args().skip(1).collect();
    match args.as_slice() {
        [] => Ok((("127.0.0.1", 3000), false)),
        // Docker forwards connections to the container's network interface.
        // Compose restricts the published host port to loopback.
        [flag] if flag == "--container" => Ok((("0.0.0.0", 3000), false)),
        [flag, mode] if flag == "--container" && mode == "--https-imports" => {
            Ok((("0.0.0.0", 3000), true))
        }
        [flag, value] if flag == "--port" => Ok((
            ("127.0.0.1", value.parse().map_err(|_| "Invalid port")?),
            false,
        )),
        _ => Err("Usage: hindsight [--port PORT]"),
    }
}

// Run in a separate process, without opening listeners or migrating the source.
async fn snapshot(directory: &std::path::Path) -> Result<(), Box<dyn std::error::Error>> {
    use sqlx::{ConnectOptions, sqlite::SqliteConnectOptions};
    use std::os::unix::fs::PermissionsExt;

    let source = database_path()?;
    let checkout = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .to_owned();
    if !directory.is_absolute()
        || directory
            .parent()
            .ok_or("missing parent")?
            .canonicalize()?
            .starts_with(checkout)
    {
        return Err("invalid destination".into());
    }
    let mut db = SqliteConnectOptions::new()
        .filename(source)
        .read_only(true)
        .connect()
        .await?;
    let version: i64 = sqlx::query_scalar("PRAGMA user_version")
        .fetch_one(&mut db)
        .await?;
    if version != 7 {
        return Err("unexpected schema".into());
    }
    fs::DirBuilder::new().mode(0o700).create(directory)?;
    let path = directory.join("journal.sqlite");
    sqlx::query("VACUUM INTO ?")
        .bind(path.to_str().ok_or("invalid path")?)
        .execute(&mut db)
        .await?;
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
    let mut copy = SqliteConnectOptions::new()
        .filename(&path)
        .read_only(true)
        .connect()
        .await?;
    let checks: Vec<String> = sqlx::query_scalar("PRAGMA integrity_check")
        .fetch_all(&mut copy)
        .await?;
    if checks != ["ok"]
        || sqlx::query("PRAGMA foreign_key_check")
            .fetch_optional(&mut copy)
            .await?
            .is_some()
    {
        return Err("invalid snapshot".into());
    }
    Ok(())
}

async fn manage_device(flag: &str, args: &[std::ffi::OsString]) -> Result<(), &'static str> {
    use hindsight::imports::{adopt_device, provision_device, revoke_device};
    use std::{
        io::{IsTerminal, Read},
        path::Path,
    };
    use zeroize::Zeroizing;

    let [_, directory, instance, login, device, rest @ ..] = args else {
        return Err(
            "Provide PREPARED_DIRECTORY INSTANCE_ID LOGIN DEVICE and a PROFILE for issuance",
        );
    };
    let profile = match (flag, rest) {
        ("--revoke-household-device", []) => None,
        ("--issue-household-device" | "--adopt-household-device", [path]) => Some(Path::new(path)),
        _ => return Err("Provide a private PROFILE file for issuance or adoption only"),
    };
    let login = owner_adoption::canonical_login(login.to_str().ok_or("Invalid login")?)
        .ok_or("Invalid login")?;
    let device = device.to_str().ok_or("Invalid device")?;
    let pool = household_auth::operator_pool(
        Path::new(directory),
        instance.to_str().ok_or("Invalid instance ID")?,
    )
    .await?;
    match profile {
        None => revoke_device(&pool, &login, device).await,
        Some(profile) if flag == "--issue-household-device" => {
            let token = Zeroizing::new(
                household_auth::random_token().map_err(|_| "Cannot create device token")?,
            );
            provision_device(&pool, &login, device, profile, &token).await?;
            println!("{}", token.as_str());
            Ok(())
        }
        Some(profile) => {
            let stdin = std::io::stdin();
            if stdin.is_terminal() {
                return Err("Supply the existing owner's token via protected standard input");
            }
            let mut input = Zeroizing::new(String::new());
            stdin
                .lock()
                .take(66)
                .read_to_string(&mut input)
                .map_err(|_| "Cannot read token")?;
            let token = input.strip_suffix('\n').unwrap_or(&input);
            adopt_device(&pool, &login, device, profile, token).await
        }
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), &'static str> {
    let args = env::args_os().skip(1).collect::<Vec<_>>();
    if let [flag, destination] = args.as_slice()
        && flag == "--snapshot"
    {
        return snapshot(std::path::Path::new(destination))
            .await
            .map_err(|_| "Cannot create verified snapshot");
    }
    if args
        .first()
        .is_some_and(|flag| flag == "--prepare-owner-journal")
    {
        let [_, source, destination, owner] = args.as_slice() else {
            return Err(
                "Usage: hindsight --prepare-owner-journal SNAPSHOT NEW_DIRECTORY OWNER_LOGIN",
            );
        };
        let instance = owner_adoption::prepare(
            std::path::Path::new(source),
            std::path::Path::new(destination),
            owner.to_str().ok_or("Invalid owner login")?,
        )
        .await?;
        println!("Prepared household journal. Instance ID: {instance}");
        return Ok(());
    }
    if args
        .first()
        .is_some_and(|flag| flag == "--enroll-owner-journal")
    {
        let [_, directory, instance] = args.as_slice() else {
            return Err("Usage: hindsight --enroll-owner-journal PREPARED_DIRECTORY INSTANCE_ID");
        };
        owner_enrollment::enroll(
            std::path::Path::new(directory),
            instance.to_str().ok_or("Invalid instance ID")?,
        )
        .await?;
        println!("Owner password enrolled.");
        return Ok(());
    }
    let flag = args.first().and_then(|flag| flag.to_str());
    if flag == Some("--snapshot-household") {
        let [_, directory, instance, destination] = args.as_slice() else {
            return Err(
                "Provide PREPARED_DIRECTORY INSTANCE_ID NEW_DIRECTORY to snapshot household",
            );
        };
        household_backup::snapshot(
            std::path::Path::new(directory),
            instance.to_str().ok_or("Invalid instance ID")?,
            std::path::Path::new(destination),
        )
        .await?;
        println!("Verified household snapshot created.");
        return Ok(());
    }
    if let Some(
        flag @ ("--issue-household-device"
        | "--revoke-household-device"
        | "--adopt-household-device"),
    ) = flag
    {
        return manage_device(flag, &args).await;
    }
    if flag == Some("--household-pilot") {
        let [
            _,
            directory,
            instance,
            cert,
            key,
            browser,
            upload_port,
            peers,
        ] = args.as_slice()
        else {
            return Err(
                "Provide PREPARED_DIRECTORY INSTANCE_ID CERT_PEM KEY_PEM BROWSER_IPV4:PORT UPLOAD_PORT PEER_IPV4S",
            );
        };
        return auth_preview::serve_pilot(
            std::path::Path::new(directory),
            instance.to_str().ok_or("Invalid instance ID")?,
            (std::path::Path::new(cert), std::path::Path::new(key)),
            (
                browser.to_str().ok_or("Invalid browser address")?,
                upload_port.to_str().ok_or("Invalid upload port")?,
                peers.to_str().ok_or("Invalid IPv4 peers")?,
            ),
        )
        .await;
    }
    let operation = match flag {
        Some("--issue-household-invite") => Some(account_lifecycle::Operation::Invite),
        Some("--issue-household-reset") => Some(account_lifecycle::Operation::Reset),
        Some("--disable-household-member") => Some(account_lifecycle::Operation::Disable),
        _ => None,
    };
    if let Some(operation) = operation {
        let [_, directory, instance, login] = args.as_slice() else {
            return Err("Provide PREPARED_DIRECTORY INSTANCE_ID LOGIN to the account command");
        };
        let code = account_lifecycle::operate(
            std::path::Path::new(directory),
            instance.to_str().ok_or("Invalid instance ID")?,
            login.to_str().ok_or("Invalid login")?,
            operation,
        )
        .await?;
        if let Some(code) = code {
            println!("{code}");
        } else {
            println!("Household member disabled.");
        }
        return Ok(());
    }
    let preview = match flag {
        Some("--household-signin-preview") => Some(household_auth::Preview::SignIn),
        Some("--household-account-preview") => Some(household_auth::Preview::Accounts),
        Some("--household-journal-preview") => Some(household_auth::Preview::Journal),
        _ => None,
    };
    if let Some(preview) = preview {
        let [_, directory, instance, cert, key] = args.as_slice() else {
            return Err("Provide PREPARED_DIRECTORY INSTANCE_ID CERT_PEM KEY_PEM to the preview");
        };
        return auth_preview::serve(
            std::path::Path::new(directory),
            instance.to_str().ok_or("Invalid instance ID")?,
            std::path::Path::new(cert),
            std::path::Path::new(key),
            preview,
        )
        .await;
    }
    let (bind, https) = listeners()?;
    let path = database_path().map_err(|_| "Cannot prepare local storage")?;
    let pool = hindsight::open(&path)
        .await
        .map_err(|_| "Cannot open journal")?;
    let uploads = if https {
        let router =
            hindsight::imports::router(pool.clone(), std::path::Path::new("/run/profiles.json"))
                .ok_or("Invalid private import configuration")?;
        Some((upload_tls::listen().await?, router))
    } else {
        None
    };
    let imports = match env::var_os("HINDSIGHT_IMPORT_CONFIG") {
        Some(_) if https => return Err("Cannot combine HTTP and HTTPS import configurations"),
        None => None,
        Some(file) => {
            let router = hindsight::imports::router(pool.clone(), &PathBuf::from(file))
                .ok_or("Invalid private import configuration")?;
            let listener = tokio::net::TcpListener::bind(("127.0.0.1", 3001))
                .await
                .map_err(|_| "Cannot bind import listener")?;
            Some((listener, router))
        }
    };
    let app = frontend_at(hindsight::router(pool), "/")
        .map_err(|_| "Build frontend/dist before launch")?;
    let listener = tokio::net::TcpListener::bind(bind)
        .await
        .map_err(|_| "Cannot bind listener")?;
    let address = listener
        .local_addr()
        .map_err(|_| "Cannot read listener address")?;
    let host = format!("127.0.0.1:{}", address.port());
    let url = format!("http://{host}");
    let app = app.layer(middleware::from_fn(move |request: Request, next: Next| {
        let local = request
            .headers()
            .get(header::HOST)
            .is_some_and(|h| h == host.as_str());
        async move {
            if !local {
                return Err(StatusCode::FORBIDDEN);
            }
            let mut response: Response = next.run(request).await;
            response
                .headers_mut()
                .insert(header::CACHE_CONTROL, "no-store".parse().unwrap());
            Ok(response)
        }
    }));
    println!("{url}");
    let journal = axum::serve(listener, app);
    if let Some((listener, router)) = uploads {
        tokio::select! {
            result = journal => result.map_err(|_| "Server failed"),
            result = axum::serve(listener,router) => result.map_err(|_| "HTTPS upload server failed"),
        }
    } else if let Some((listener, router)) = imports {
        tokio::select! {
            result = journal => result.map_err(|_| "Server failed"),
            result = axum::serve(listener, router) => result.map_err(|_| "Import server failed"),
        }
    } else {
        journal.await.map_err(|_| "Server failed")
    }
}
