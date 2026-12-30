use std::{os::unix::fs::PermissionsExt, process::Command};

#[tokio::test]
async fn snapshot_restores_committed_entries_twice_and_refuses_replacement() {
    let home = tempfile::tempdir().unwrap();
    let source = home.path().join(".local/share/hindsight");
    let destination = home.path().join("snapshot");
    let backup = || {
        Command::new(env!("CARGO_BIN_EXE_hindsight"))
            .env("HOME", home.path())
            .arg("--snapshot")
            .arg(&destination)
            .output()
            .unwrap()
    };
    assert!(!backup().status.success());
    let file = source.join("journal.sqlite");
    assert!(!file.exists());
    let live = hindsight::open(&file).await.unwrap();
    sqlx::query("INSERT INTO days(day,note) VALUES('2026-01-12','Paper stars')")
        .execute(&live)
        .await
        .unwrap();
    let mut pending = live.begin().await.unwrap();
    sqlx::query("DELETE FROM days")
        .execute(&mut *pending)
        .await
        .unwrap();
    let result = backup();
    assert!(result.status.success(), "{result:?}");
    assert!(result.stdout.is_empty());
    pending.commit().await.unwrap();
    assert!(!backup().status.success());
    let recovered = destination.join("journal.sqlite");
    for (path, mode) in [(&destination, 0o700), (&recovered, 0o600)] {
        assert_eq!(path.metadata().unwrap().permissions().mode() & 0o777, mode);
    }
    for _ in 0..2 {
        let copy = hindsight::open(&recovered).await.unwrap();
        let notes: Vec<String> = sqlx::query_scalar("SELECT note FROM days")
            .fetch_all(&copy)
            .await
            .unwrap();
        assert_eq!(notes, ["Paper stars"]);
        copy.close().await;
    }
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM days")
            .fetch_one(&live)
            .await
            .unwrap(),
        0
    );
}
