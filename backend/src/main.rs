//! From backend/ run `cargo run --locked`. The API listens at 127.0.0.1:3000.
//! To back up, stop the server, ensure no hot journal remains and copy
//! ~/.local/share/hindsight/journal.sqlite to private storage. For restore,
//! with the server stopped, move the current directory aside, recreate it
//! with mode 0700, copy the backup to the original filename and restart.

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

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), &'static str> {
    let path = database_path().map_err(|_| "Cannot prepare local storage")?;
    let pool = hindsight::open(&path)
        .await
        .map_err(|_| "Cannot open journal")?;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:3000")
        .await
        .map_err(|_| "Cannot bind listener")?;
    axum::serve(listener, hindsight::router(pool))
        .await
        .map_err(|_| "Server failed")
}
