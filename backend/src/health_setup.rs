//! Signed-in setup for a device that can only upload Apple Health readings.
use crate::{
    Error,
    imports::{disconnect_phone, phone_status, provision_phone},
    journal_access::{Journal, JournalContext, Scope, random_token},
};
use axum::{Extension, Json, Router, http::StatusCode, routing::get};
use qrcode::{Color, QrCode};
use serde_json::{Value, json};
use std::sync::Arc;
use zeroize::Zeroizing;

struct Setup {
    endpoint: String,
    qr: Vec<Vec<bool>>,
}

pub(super) fn routes(
    browser_origin: &str,
    endpoint: String,
) -> Result<Router<Journal>, &'static str> {
    // This contains the address of the signed-in page and no upload credential.
    let qr = QrCode::new(format!("{browser_origin}/health-setup"))
        .map_err(|_| "Cannot encode the phone setup address")?;
    let qr = (0..qr.width())
        .map(|y| (0..qr.width()).map(|x| qr[(x, y)] == Color::Dark).collect())
        .collect();
    Ok(Router::new()
        .route(
            "/api/v1/health-setup",
            get(status).post(connect).delete(disconnect),
        )
        .layer(Extension(Arc::new(Setup { endpoint, qr }))))
}

fn account(scope: Scope) -> Result<i64, Error> {
    match scope {
        Scope::Household(id) => Ok(id),
        Scope::Legacy => Err(Error(StatusCode::NOT_FOUND, "endpoint".into(), "not_found")),
    }
}

async fn status(context: JournalContext, Extension(setup): Extension<Arc<Setup>>) -> crate::Reply {
    let (mut tx, scope) = context.read().await?;
    let (connected, last_received_at) = phone_status(&mut tx, account(scope)?).await?;
    tx.commit().await?;
    Ok(Json(json!({
        "endpoint": setup.endpoint, "qr": setup.qr, "connected": connected,
        "last_received_at": last_received_at,
    })))
}

async fn connect(context: JournalContext) -> Result<Json<Value>, Error> {
    let token = Zeroizing::new(random_token().map_err(|_| {
        Error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "server".into(),
            "credential_error",
        )
    })?);
    let (mut tx, scope) = context.write().await?;
    provision_phone(&mut tx, account(scope)?, &token).await?;
    tx.commit().await?;
    Ok(Json(json!({"token": token.as_str()})))
}

async fn disconnect(context: JournalContext) -> Result<StatusCode, Error> {
    let (mut tx, scope) = context.write().await?;
    disconnect_phone(&mut tx, account(scope)?).await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}
