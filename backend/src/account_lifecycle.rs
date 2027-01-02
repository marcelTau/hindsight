//! Host-local account actions for an explicitly selected, prepared household.
use crate::{
    household_auth::{digest, random_token, wall_seconds},
    owner_adoption::canonical_login,
    owner_enrollment::prepared_options,
};
use sqlx::{ConnectOptions, Connection, SqliteConnection};
use std::path::Path;

const INVITE_SECONDS: i64 = 48 * 60 * 60;
const RESET_SECONDS: i64 = 30 * 60;

pub(crate) enum Operation {
    Invite,
    Reset,
    Disable,
}

#[derive(Clone, Copy)]
pub(crate) enum Action {
    Invite,
    Reset,
}

impl Action {
    fn purpose(self) -> &'static str {
        match self {
            Self::Invite => "invite",
            Self::Reset => "reset",
        }
    }

    fn lifetime(self) -> i64 {
        match self {
            Self::Invite => INVITE_SECONDS,
            Self::Reset => RESET_SECONDS,
        }
    }
}

const INIT_ACTIONS: &str = "
    CREATE TABLE account_actions (
        account_id INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
        purpose TEXT NOT NULL CHECK(purpose IN ('invite', 'reset')),
        token_digest BLOB NOT NULL UNIQUE CHECK(length(token_digest) = 32),
        expires_at INTEGER NOT NULL,
        PRIMARY KEY (account_id, purpose)
    ) STRICT;
    PRAGMA main.user_version = 9;";

pub(crate) async fn operate(
    directory: &Path,
    expected_instance: &str,
    login: &str,
    operation: Operation,
) -> Result<Option<String>, &'static str> {
    let login = canonical_login(login).ok_or("Invalid account login")?;
    let mut db = prepared_options(directory, expected_instance)?
        .connect()
        .await
        .map_err(|_| "Cannot open prepared journal")?;
    let mut tx = db
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(|_| "Cannot begin account operation")?;
    let version: i64 = sqlx::query_scalar("PRAGMA main.user_version")
        .fetch_one(&mut *tx)
        .await
        .map_err(|_| "Cannot verify prepared journal")?;
    if !matches!(version, 8 | 9) {
        return Err("Unsupported prepared journal schema");
    }
    let verified: bool = sqlx::query_scalar(
        "SELECT EXISTS(
             SELECT 1 FROM household_instance AS instance
             JOIN accounts AS owner ON owner.id = instance.owner_id
             WHERE instance.singleton = 1 AND instance.instance_id = ?
               AND owner.role = 'owner' AND owner.state = 'active'
         )",
    )
    .bind(expected_instance)
    .fetch_one(&mut *tx)
    .await
    .map_err(|_| "Cannot verify prepared journal")?;
    if !verified {
        return Err("Prepared journal does not match an enrolled household");
    }
    if version == 8 {
        sqlx::raw_sql(INIT_ACTIONS)
            .execute(&mut *tx)
            .await
            .map_err(|_| "Cannot initialize account actions")?;
    }

    let account: Option<(i64, String, String)> =
        sqlx::query_as("SELECT id, role, state FROM accounts WHERE login = ?")
            .bind(&login)
            .fetch_optional(&mut *tx)
            .await
            .map_err(|_| "Cannot look up account")?;
    let token = match (
        operation,
        account
            .as_ref()
            .map(|(id, role, state)| (*id, role.as_str(), state.as_str())),
    ) {
        (Operation::Invite, None) => {
            let key = random_token().map_err(|_| "Cannot generate account key")?;
            let account = sqlx::query_scalar(
                "INSERT INTO accounts(login, account_key, role, state)
                 VALUES (?, ?, 'member', 'pending') RETURNING id",
            )
            .bind(login)
            .bind(key)
            .fetch_one(&mut *tx)
            .await
            .map_err(|_| "Cannot create member account")?;
            Some(issue(&mut tx, account, Action::Invite).await?)
        }
        (Operation::Invite, Some((account, "member", "pending"))) => {
            Some(issue(&mut tx, account, Action::Invite).await?)
        }
        (Operation::Invite, _) => return Err("Login is already reserved"),
        (Operation::Reset, Some((account, _, "active"))) => {
            Some(issue(&mut tx, account, Action::Reset).await?)
        }
        (Operation::Reset, _) => return Err("Password reset requires an active account"),
        (Operation::Disable, Some((account, "member", "active" | "pending"))) => {
            sqlx::query(
                "UPDATE accounts SET state = 'disabled', password_verifier = NULL,
                     credential_revision = credential_revision + 1 WHERE id = ?",
            )
            .bind(account)
            .execute(&mut *tx)
            .await
            .map_err(|_| "Cannot disable member account")?;
            clear_actions(&mut tx, account)
                .await
                .map_err(|_| "Cannot revoke account actions")?;
            None
        }
        (Operation::Disable, _) => return Err("Only active or pending members can be disabled"),
    };
    tx.commit()
        .await
        .map_err(|_| "Cannot commit account operation")?;
    Ok(token)
}

async fn issue(
    db: &mut SqliteConnection,
    account: i64,
    action: Action,
) -> Result<String, &'static str> {
    let token = random_token().map_err(|_| "Cannot generate account action code")?;
    sqlx::query(
        "INSERT INTO account_actions (account_id, purpose, token_digest, expires_at)
         VALUES (?, ?, ?, ?)
         ON CONFLICT (account_id, purpose) DO UPDATE SET
             token_digest = excluded.token_digest, expires_at = excluded.expires_at",
    )
    .bind(account)
    .bind(action.purpose())
    .bind(digest(&token))
    .bind(wall_seconds() + action.lifetime())
    .execute(db)
    .await
    .map_err(|_| "Cannot issue account action")?;
    Ok(token)
}

async fn clear_actions(db: &mut SqliteConnection, account: i64) -> Result<(), sqlx::Error> {
    sqlx::query("DELETE FROM account_actions WHERE account_id = ?")
        .bind(account)
        .execute(db)
        .await?;
    Ok(())
}

pub(crate) async fn redeem(
    connection: &mut SqliteConnection,
    action: Action,
    token_digest: Vec<u8>,
    verifier: &str,
    now: i64,
) -> Result<bool, sqlx::Error> {
    // Serialize redemption with reissues, disables and other redemptions.
    let mut tx = connection.begin_with("BEGIN IMMEDIATE").await?;
    let version: i64 = sqlx::query_scalar("PRAGMA main.user_version")
        .fetch_one(&mut *tx)
        .await?;
    if version != 9 {
        return Ok(false);
    }
    let purpose = action.purpose();
    // Recheck wall time after obtaining the write lock and preserve the
    // caller's monotonic lower bound if the system clock was set back.
    let account: Option<i64> = sqlx::query_scalar(
        "UPDATE accounts SET password_verifier = ?, state = 'active',
             credential_revision = credential_revision + 1
         WHERE id = (
             SELECT account_id FROM account_actions
             WHERE purpose = ? AND token_digest = ? AND expires_at > max(?, unixepoch())
         ) AND ((? = 'invite' AND role = 'member' AND state = 'pending')
             OR (? = 'reset' AND state = 'active'))
         RETURNING id",
    )
    .bind(verifier)
    .bind(purpose)
    .bind(token_digest)
    .bind(now)
    .bind(purpose)
    .bind(purpose)
    .fetch_optional(&mut *tx)
    .await?;
    let Some(account) = account else {
        return Ok(false);
    };

    if matches!(action, Action::Invite) {
        // Use the same generic defaults as migration 003. Never copy owner rows.
        sqlx::query(
            "INSERT INTO questions (account_id, wording)
             VALUES (?, 'What surprised you?'), (?, 'What would you try again?')",
        )
        .bind(account)
        .bind(account)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "INSERT INTO question_wordings (account_id, question, wording)
             SELECT account_id, id, wording FROM questions WHERE account_id = ?",
        )
        .bind(account)
        .execute(&mut *tx)
        .await?;
    }
    clear_actions(&mut tx, account).await?;
    tx.commit().await?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::owner_adoption;

    async fn prepared() -> (tempfile::TempDir, String) {
        let tmp = tempfile::tempdir().unwrap();
        let backup = tmp.path().join("backup.sqlite");
        let legacy = hindsight::open(&backup).await.unwrap();
        sqlx::query("INSERT INTO days(day, note) VALUES ('2031-04-08', 'Folded a paper bird')")
            .execute(&legacy)
            .await
            .unwrap();
        let wording = "Where did the paper bird land?";
        let question: i64 =
            sqlx::query_scalar("INSERT INTO questions (wording) VALUES (?) RETURNING id")
                .bind(wording)
                .fetch_one(&legacy)
                .await
                .unwrap();
        sqlx::query("INSERT INTO question_wordings (question, wording) VALUES (?, ?)")
            .bind(question)
            .bind(wording)
            .execute(&legacy)
            .await
            .unwrap();
        legacy.close().await;
        let instance = owner_adoption::prepare(&backup, &tmp.path().join("household"), "owner")
            .await
            .unwrap();
        (tmp, instance)
    }

    async fn connect(directory: &Path, instance: &str) -> SqliteConnection {
        prepared_options(directory, instance)
            .unwrap()
            .connect()
            .await
            .unwrap()
    }

    async fn activate_owner(db: &mut SqliteConnection) {
        // These storage tests use opaque stand-ins for the Argon2 verifiers.
        sqlx::query(
            "UPDATE accounts SET state = 'active', password_verifier = 'owner-verifier',
                 credential_revision = 1 WHERE role = 'owner'",
        )
        .execute(db)
        .await
        .unwrap();
    }

    async fn version(db: &mut SqliteConnection) -> i64 {
        sqlx::query_scalar("PRAGMA user_version")
            .fetch_one(db)
            .await
            .unwrap()
    }

    async fn member(db: &mut SqliteConnection) -> (i64, String, String, Option<String>, i64) {
        sqlx::query_as(
            "SELECT id, account_key, state, password_verifier, credential_revision
             FROM accounts WHERE login = 'member'",
        )
        .fetch_one(db)
        .await
        .unwrap()
    }

    async fn code(directory: &Path, instance: &str, login: &str, operation: Operation) -> String {
        operate(directory, instance, login, operation)
            .await
            .unwrap()
            .unwrap()
    }

    #[tokio::test]
    async fn invitation_reissue_expiry_and_redemption_leave_owner_rows_in_place() {
        let (tmp, instance) = prepared().await;
        let directory = tmp.path().join("household");
        let mut db = connect(&directory, &instance).await;
        activate_owner(&mut db).await;
        let original = code(&directory, &instance, "MEMBER", Operation::Invite).await;
        assert_eq!(version(&mut db).await, 9);
        let pending = member(&mut db).await;
        assert_eq!(
            (&pending.2[..], &pending.3, pending.4),
            ("pending", &None, 0)
        );
        let replacement = code(&directory, &instance, "member", Operation::Invite).await;
        assert_ne!(original, replacement);
        assert_eq!(member(&mut db).await, pending);
        let (stored, expiry): (Vec<u8>, i64) =
            sqlx::query_as("SELECT token_digest, expires_at FROM account_actions")
                .fetch_one(&mut db)
                .await
                .unwrap();
        assert_eq!(stored, digest(&replacement));
        assert!(expiry <= wall_seconds() + INVITE_SECONDS);

        for (action, token, now) in [
            (Action::Invite, &original, expiry - 1),
            (Action::Invite, &replacement, expiry),
            (Action::Reset, &replacement, expiry - 1),
        ] {
            assert!(
                !redeem(&mut db, action, digest(token), "member-verifier", now)
                    .await
                    .unwrap()
            );
        }
        assert_eq!(member(&mut db).await, pending);
        let mut other = connect(&directory, &instance).await;
        let now = wall_seconds();
        let (first, second) = tokio::join!(
            redeem(
                &mut db,
                Action::Invite,
                digest(&replacement),
                "member-verifier",
                now
            ),
            redeem(
                &mut other,
                Action::Invite,
                digest(&replacement),
                "member-verifier",
                now
            ),
        );
        assert_ne!(first.unwrap(), second.unwrap());

        let activated = member(&mut db).await;
        assert_eq!(
            activated,
            (
                pending.0,
                pending.1,
                "active".into(),
                Some("member-verifier".into()),
                1
            )
        );
        let questions: Vec<String> = sqlx::query_scalar(
            "SELECT wording FROM question_wordings WHERE account_id = ? ORDER BY wording",
        )
        .bind(activated.0)
        .fetch_all(&mut db)
        .await
        .unwrap();
        assert_eq!(
            questions,
            ["What surprised you?", "What would you try again?"]
        );
        let days: Vec<(String, String)> = sqlx::query_as(
            "SELECT login, note FROM days JOIN accounts ON days.account_id = accounts.id",
        )
        .fetch_all(&mut db)
        .await
        .unwrap();
        assert_eq!(days, [("owner".into(), "Folded a paper bird".into())]);
    }

    #[tokio::test]
    async fn reset_rotates_credentials_and_disabling_keeps_account_identity() {
        let (tmp, instance) = prepared().await;
        let directory = tmp.path().join("household");
        let mut db = connect(&directory, &instance).await;
        activate_owner(&mut db).await;
        let invitation = code(&directory, &instance, "member", Operation::Invite).await;
        assert!(
            redeem(
                &mut db,
                Action::Invite,
                digest(&invitation),
                "member-verifier",
                wall_seconds()
            )
            .await
            .unwrap()
        );
        let active = member(&mut db).await;
        let reset = code(&directory, &instance, "MEMBER", Operation::Reset).await;
        let newer = code(&directory, &instance, "member", Operation::Reset).await;
        assert!(
            !redeem(
                &mut db,
                Action::Reset,
                digest(&reset),
                "superseded",
                wall_seconds()
            )
            .await
            .unwrap()
        );
        assert!(
            redeem(
                &mut db,
                Action::Reset,
                digest(&newer),
                "new-verifier",
                wall_seconds()
            )
            .await
            .unwrap()
        );
        let updated = member(&mut db).await;
        assert_eq!(updated.3.as_deref(), Some("new-verifier"));
        assert_eq!(updated.4, active.4 + 1);
        let outstanding_reset = code(&directory, &instance, "member", Operation::Reset).await;
        assert!(
            operate(&directory, &instance, "member", Operation::Disable)
                .await
                .unwrap()
                .is_none()
        );
        assert!(
            !redeem(
                &mut db,
                Action::Reset,
                digest(&outstanding_reset),
                "replacement",
                wall_seconds()
            )
            .await
            .unwrap()
        );
        assert_eq!(
            member(&mut db).await,
            (active.0, active.1, "disabled".into(), None, updated.4 + 1)
        );
        for operation in [Operation::Invite, Operation::Reset, Operation::Disable] {
            assert!(
                operate(&directory, &instance, "member", operation)
                    .await
                    .is_err()
            );
        }
        let owner_reset = code(&directory, &instance, "OWNER", Operation::Reset).await;
        assert!(
            redeem(
                &mut db,
                Action::Reset,
                digest(&owner_reset),
                "new-owner-verifier",
                wall_seconds()
            )
            .await
            .unwrap()
        );
        let owner: (String, String, i64) = sqlx::query_as(
            "SELECT state, password_verifier, credential_revision FROM accounts WHERE role = 'owner'",
        )
        .fetch_one(&mut db)
        .await
        .unwrap();
        assert_eq!(owner, ("active".into(), "new-owner-verifier".into(), 2));
        assert!(
            operate(&directory, &instance, "owner", Operation::Disable)
                .await
                .is_err()
        );
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM account_actions")
                .fetch_one(&mut db)
                .await
                .unwrap(),
            0
        );
    }

    #[tokio::test]
    async fn rejects_unenrolled_wrong_instance_and_ineligible_operands_without_upgrading() {
        let (tmp, instance) = prepared().await;
        let directory = tmp.path().join("household");
        let mut db = connect(&directory, &instance).await;
        assert!(
            !redeem(
                &mut db,
                Action::Invite,
                vec![0; 32],
                "unused",
                wall_seconds()
            )
            .await
            .unwrap()
        );
        assert!(
            operate(&directory, &instance, "member", Operation::Invite)
                .await
                .is_err()
        );
        assert_eq!(version(&mut db).await, 8);

        activate_owner(&mut db).await;
        assert!(
            operate(&directory, &instance, "owner", Operation::Disable)
                .await
                .is_err()
        );
        assert_eq!(version(&mut db).await, 8);
        let other_instance = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        std::fs::write(directory.join("instance-id"), format!("{other_instance}\n")).unwrap();
        assert!(
            operate(&directory, other_instance, "member", Operation::Invite)
                .await
                .is_err()
        );
        assert_eq!(version(&mut db).await, 8);

        std::fs::write(directory.join("instance-id"), format!("{instance}\n")).unwrap();
        let invite = code(&directory, &instance, "member", Operation::Invite).await;
        assert!(
            operate(&directory, &instance, "member", Operation::Reset)
                .await
                .is_err()
        );
        operate(&directory, &instance, "member", Operation::Disable)
            .await
            .unwrap();
        assert!(
            !redeem(
                &mut db,
                Action::Invite,
                digest(&invite),
                "unused",
                wall_seconds()
            )
            .await
            .unwrap()
        );
        let disabled = member(&mut db).await;
        assert_eq!(
            (&disabled.2[..], &disabled.3, disabled.4),
            ("disabled", &None, 1)
        );
    }
}
