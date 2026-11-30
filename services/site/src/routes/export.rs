//! The content export (`crate::export`), for admins:
//!
//! - GET `/api/export/estimate`: what an export holds and how large each combination of options makes it, and the admin's export that is building or ready.
//! - POST `/api/export` with `{ "password", "includeMedia", "includeAudit" }`: starts one (202, `ExportStatus`). The password is checked by length only and is never logged, stored or echoed.
//! - GET `/api/export/:id`: its status, for the admin who started it.
//! - GET `/api/export/:id/download`: the encrypted archive as an attachment, once, for that admin.

use std::time::Instant;

use axum::body::{Body, Bytes};
use axum::extract::{FromRequest, Path, Request, State};
use axum::http::header::{CACHE_CONTROL, CONTENT_DISPOSITION, CONTENT_LENGTH, CONTENT_TYPE};
use axum::http::{HeaderValue, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use tokio::io::AsyncReadExt;
use zeroize::{Zeroize, Zeroizing};

use super::common::{no_store, parse_id};
use super::overview::when;
use crate::auth::PortalViewer;
use crate::error::{AppError, AppResult};
use crate::export::{self, Download, Estimate, Moment, Options, StartError, Status};
use crate::permissions;
use crate::state::AppState;

/// The download is read from its file in pieces of this size.
const DOWNLOAD_CHUNK: usize = 64 * 1024;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/export", post(start))
        .route("/export/estimate", get(estimate))
        .route("/export/{id}", get(status))
        .route("/export/{id}/download", get(download))
}

fn now() -> Moment {
    let at = Utc::now();
    Moment {
        at,
        local: when::eastern(at),
    }
}

fn check(viewer: &PortalViewer) -> AppResult<()> {
    if permissions::can_export_content(viewer) {
        Ok(())
    } else {
        Err(export::not_allowed())
    }
}

/// Mirrors `ExportEstimateResponse` in types.ts.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct EstimateResponse {
    #[serde(flatten)]
    estimate: Estimate,
    /// The admin's export that is building or waiting to be downloaded.
    current: Option<Status>,
}

async fn estimate(State(state): State<AppState>, viewer: PortalViewer) -> AppResult<Response> {
    check(&viewer)?;
    let estimate = export::estimate(&state, &viewer, now()).await?;
    let current = state.exports.current(viewer.user_id);
    Ok(no_store(
        Json(EstimateResponse { estimate, current }).into_response(),
    ))
}

/// `ExportStartInput` in types.ts. Deliberately not `Debug`: it holds the password.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct StartInput {
    password: String,
    #[serde(default)]
    include_media: bool,
    #[serde(default)]
    include_audit: bool,
}

/// The start request's body: read like `crate::json::Json`, except that nothing about a body that does not parse is logged (it may hold the password), and the bytes read are wiped.
struct StartBody {
    password: Zeroizing<String>,
    options: Options,
}

impl<S: Send + Sync> FromRequest<S> for StartBody {
    type Rejection = AppError;

    async fn from_request(request: Request, state: &S) -> Result<Self, Self::Rejection> {
        let json = request
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| {
                value
                    .split(';')
                    .next()
                    .is_some_and(|kind| kind.trim().eq_ignore_ascii_case("application/json"))
            });
        if !json {
            return Err(AppError::UnsupportedMediaType(
                "Send the request body as JSON with Content-Type: application/json.".into(),
            ));
        }
        let bytes = Bytes::from_request(request, state)
            .await
            .map_err(|rejection| {
                if rejection.status() == StatusCode::PAYLOAD_TOO_LARGE {
                    AppError::PayloadTooLarge("That request is too large.".into())
                } else {
                    AppError::BadRequest("The request body could not be read. Try again.".into())
                }
            })?;
        let parsed = serde_json::from_slice::<StartInput>(&bytes);
        if let Ok(mut owned) = bytes.try_into_mut() {
            owned.as_mut().zeroize();
        }
        let input = parsed.map_err(|_| {
            AppError::BadRequest(
                "Some of the details sent are missing or not valid. Reload the page and try again."
                    .into(),
            )
        })?;
        Ok(Self {
            password: Zeroizing::new(input.password),
            options: Options {
                include_media: input.include_media,
                include_audit: input.include_audit,
            },
        })
    }
}

async fn start(
    State(state): State<AppState>,
    viewer: PortalViewer,
    body: StartBody,
) -> AppResult<Response> {
    check(&viewer)?;
    match export::start(&state, &viewer, body.options, body.password, now()).await {
        Ok(status) => Ok(no_store(
            (StatusCode::ACCEPTED, Json(status)).into_response(),
        )),
        Err(StartError::Refused(refusal)) => Ok(export::refused(refusal)),
        Err(StartError::Failed(error)) => Err(error),
    }
}

async fn status(
    State(state): State<AppState>,
    viewer: PortalViewer,
    Path(raw): Path<String>,
) -> AppResult<Response> {
    check(&viewer)?;
    let id = parse_id(&raw, "export")?;
    let status = state
        .exports
        .status(id, viewer.user_id)
        .ok_or_else(|| AppError::not_found("export"))?;
    Ok(no_store(Json(status).into_response()))
}

/// The archive, streamed from its file. The file is deleted before the first byte is sent; the open handle keeps it readable until the response ends. `HEAD` answers the same headers without using up the download.
async fn download(
    State(state): State<AppState>,
    viewer: PortalViewer,
    method: Method,
    Path(raw): Path<String>,
) -> AppResult<Response> {
    check(&viewer)?;
    let id = parse_id(&raw, "export")?;
    if method == Method::HEAD {
        let download = state.exports.peek(id, viewer.user_id)?;
        return Ok(attachment(&download, Body::empty()));
    }
    let download = state.exports.take(id, viewer.user_id, Instant::now())?;
    let opened = tokio::fs::File::open(&download.file).await;
    let file = match opened {
        Ok(file) => file,
        Err(error) => {
            tracing::error!(export = %id, error = %error, "could not open a finished export");
            return Err(AppError::Internal(anyhow::anyhow!(
                "opening a finished export: {error}"
            )));
        }
    };
    if let Err(error) = export::record_download(&state, &viewer, id, &download).await {
        state.exports.untake(id, Utc::now());
        return Err(error);
    }
    if let Err(error) = tokio::fs::remove_file(&download.file).await {
        tracing::warn!(export = %id, error = %error, "could not delete a downloaded export's file");
    }
    let chunks = futures::stream::try_unfold(file, |mut file| async move {
        let mut buffer = vec![0; DOWNLOAD_CHUNK];
        let read = file.read(&mut buffer).await?;
        if read == 0 {
            return Ok::<_, std::io::Error>(None);
        }
        buffer.truncate(read);
        Ok(Some((Bytes::from(buffer), file)))
    });
    Ok(attachment(&download, Body::from_stream(chunks)))
}

fn attachment(download: &Download, body: Body) -> Response {
    let name = format!(
        "attachment; filename=\"scottylabs-org-export-{}.zip\"",
        download.day.format("%Y-%m-%d")
    );
    let mut response = (StatusCode::OK, body).into_response();
    let headers = response.headers_mut();
    headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/zip"));
    headers.insert(CONTENT_LENGTH, HeaderValue::from(download.bytes));
    headers.insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    if let Ok(value) = HeaderValue::from_str(&name) {
        headers.insert(CONTENT_DISPOSITION, value);
    }
    response
}
