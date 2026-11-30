//! Feedback from inside the portal: bug reports, feature requests and comments, the conversation about each, and the admins' inbox. See "Feedback" in docs/implementation/contract.md.
//!
//! - GET `/api/feedback?view=mine|all&kind=&status=&before=`: the viewer's items, or everyone's for admins (`view=all`), newest first, [`PAGE`] at a time.
//! - POST `/api/feedback`: a multipart form with `item` (JSON, `model::Input`) and, for bug reports, an optional `screenshot` file. `201` with the item.
//! - GET `/api/feedback/:id`: the item, what was attached to it and its conversation.
//! - POST `/api/feedback/:id/replies` with `{ "body" }`: its sender or an admin. `201`.
//! - PUT `/api/feedback/:id/status` with `{ "status" }`: admins.
//! - POST `/api/feedback/:id/withdraw`: its sender, while it is new.
//! - GET `/api/feedback/:id/screenshot`: the screenshot, for its sender and admins only, `private, no-store`.
//!
//! Everyone signed in may send feedback, with or without a role (`permissions::can_send_feedback`); every other rule is in `crate::permissions` too. Each person may send [`ITEMS_PER_HOUR`] items and [`REPLIES_PER_HOUR`] replies in any hour and attach [`SCREENSHOTS_PER_DAY`] screenshots in any 24 hours, counted in the database under a lock per person, on top of the per-address limits on writes and uploads.
//!
//! Screenshots go through the upload pipeline (`crate::media::process`: decoded with its limits, metadata dropped, re-encoded) into one copy at most [`SCREENSHOT_WIDTH`] pixels wide, kept in `feedback_screenshots`, never in `media` and never under `/media/`.

mod model;
#[cfg(test)]
mod tests;

use anyhow::anyhow;
use axum::extract::multipart::MultipartRejection;
use axum::extract::{DefaultBodyLimit, Multipart, Path, RawQuery, State};
use axum::handler::Handler;
use axum::http::header::{
    CACHE_CONTROL, CONTENT_DISPOSITION, CONTENT_LENGTH, CONTENT_TYPE, RETRY_AFTER,
};
use axum::http::{HeaderName, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use bytes::Bytes;
use chrono::{DateTime, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{FromRow, PgConnection};
use uuid::Uuid;

use self::model::{Context, EntryKind, Input, MAX_TEXT_CHARS};
use super::UPLOAD_BODY_LIMIT;
use super::common::{parse_id, query_param};
use super::media::{multipart_error, read_field};
use crate::audit::{self, subject};
use crate::auth::Viewer;
use crate::error::{AppError, AppResult};
use crate::json::Json as JsonBody;
use crate::media::{MAX_UPLOAD_BYTES, ProcessError};
use crate::models::{FeedbackKind, FeedbackStatus, PersonRef, check_text};
use crate::permissions;
use crate::state::AppState;

/// Items one person may send in any hour.
pub const ITEMS_PER_HOUR: i64 = 10;
/// Replies one person may write in any hour.
pub const REPLIES_PER_HOUR: i64 = 60;
/// Screenshots one person may attach in any 24 hours.
pub const SCREENSHOTS_PER_DAY: i64 = 20;
/// Screenshots are kept at most this wide, as the widest copy of an upload is.
pub const SCREENSHOT_WIDTH: u32 = 1920;
/// The most a re-encoded screenshot may take in the database. A very tall capture with transparency could be larger.
const MAX_STORED_SCREENSHOT: usize = 8 * 1024 * 1024;
/// The `item` part of the form at most, in bytes: the description, in any script, and the context.
const MAX_ITEM_BYTES: usize = 64 * 1024;
/// Items listed at once.
pub const PAGE: i64 = 50;
/// Held per person while their items and replies are counted and recorded, so two at once cannot both take the last place.
const QUOTA_LOCK: i32 = 724_650;

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/feedback",
            // Sending may carry a screenshot, so it takes the upload body limit; everything else keeps the JSON limit.
            get(list).post(create.layer(DefaultBodyLimit::max(UPLOAD_BODY_LIMIT))),
        )
        .route("/feedback/{id}", get(show))
        .route("/feedback/{id}/replies", post(reply))
        .route("/feedback/{id}/status", put(set_status))
        .route("/feedback/{id}/withdraw", post(withdraw))
        .route("/feedback/{id}/screenshot", get(screenshot))
}

fn not_found() -> AppError {
    AppError::not_found("feedback")
}

// ---------------------------------------------------------------------------
// Shapes sent to the browser

/// One row of the list. Mirrors `FeedbackSummary` in types.ts.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Summary {
    id: Uuid,
    kind: FeedbackKind,
    status: FeedbackStatus,
    title: String,
    /// Who sent it; null once they were deleted.
    author: Option<PersonRef>,
    /// Whether the viewer sent it.
    mine: bool,
    created_at: DateTime<Utc>,
    last_activity_at: DateTime<Utc>,
    replies: i64,
    has_screenshot: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum View {
    Mine,
    All,
}

/// Mirrors `FeedbackListResponse` in types.ts.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ListResponse {
    items: Vec<Summary>,
    view: View,
    /// Whether the viewer sees everyone's feedback and changes its status.
    can_triage: bool,
    /// For admins, how many items, everyone's, are still new; null for everyone else.
    new_count: Option<i64>,
    /// The `before` that lists the next page, or null on the last one.
    next_before: Option<String>,
}

/// The screenshot sent with an item, served by `url`.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ScreenshotRef {
    url: String,
    width: i32,
    height: i32,
}

/// One line of the conversation. Mirrors `FeedbackEntry` in types.ts.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct EntryDto {
    id: Uuid,
    kind: EntryKind,
    author: Option<PersonRef>,
    /// Whether the viewer wrote it.
    mine: bool,
    /// Whether the item's sender wrote it; anyone else is the portal team.
    by_sender: bool,
    /// The reply, as text.
    body: Option<String>,
    /// A change of status: from and to.
    from: Option<FeedbackStatus>,
    to: Option<FeedbackStatus>,
    created_at: DateTime<Utc>,
}

/// An item with everything about it. Mirrors `FeedbackItem` in types.ts.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ItemDto {
    id: Uuid,
    kind: FeedbackKind,
    status: FeedbackStatus,
    title: String,
    description: String,
    author: Option<PersonRef>,
    mine: bool,
    created_at: DateTime<Utc>,
    last_activity_at: DateTime<Utc>,
    withdrawn_at: Option<DateTime<Utc>>,
    context: Context,
    screenshot: Option<ScreenshotRef>,
    entries: Vec<EntryDto>,
    can_reply: bool,
    can_withdraw: bool,
    can_change_status: bool,
}

/// Mirrors `FeedbackItemResponse` in types.ts.
#[derive(Serialize)]
struct ItemResponse {
    item: ItemDto,
}

fn person(id: Option<Uuid>, andrew_id: Option<String>, name: Option<String>) -> Option<PersonRef> {
    Some(PersonRef::new(id?, andrew_id?, name.unwrap_or_default()))
}

// ---------------------------------------------------------------------------
// Listing

/// Where a page of the list ends: when its last item was sent, and its id for ties. Sent as `<RFC 3339 time>_<id>`; the web passes it back as it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Cursor {
    at: DateTime<Utc>,
    id: Uuid,
}

impl Cursor {
    fn parse(raw: &str) -> Option<Self> {
        let (at, id) = raw.split_once('_')?;
        Some(Self {
            at: DateTime::parse_from_rfc3339(at).ok()?.to_utc(),
            id: Uuid::parse_str(id).ok()?,
        })
    }

    /// Microseconds, as Postgres stores them, so the next page starts exactly after this row.
    fn encode(self) -> String {
        format!(
            "{}_{}",
            self.at.to_rfc3339_opts(SecondsFormat::Micros, true),
            self.id
        )
    }
}

struct Filters {
    view: View,
    kind: Option<FeedbackKind>,
    status: Option<FeedbackStatus>,
    before: Option<Cursor>,
}

impl Filters {
    fn parse(query: Option<&str>) -> AppResult<Self> {
        let view = match query_param(query, "view").as_deref() {
            None | Some("mine") => View::Mine,
            Some("all") => View::All,
            Some(_) => {
                return Err(AppError::field(
                    "view",
                    "Choose your own feedback or everyone\u{2019}s.",
                ));
            }
        };
        let kind = query_param(query, "kind")
            .map(|raw| {
                FeedbackKind::from_slug(&raw).ok_or_else(|| {
                    AppError::field("kind", "Choose bug reports, feature requests or comments.")
                })
            })
            .transpose()?;
        let status = query_param(query, "status")
            .map(|raw| {
                FeedbackStatus::from_slug(&raw).ok_or_else(|| {
                    AppError::field(
                        "status",
                        "Choose New, Planned, In progress, Done, Won\u{2019}t do or Withdrawn.",
                    )
                })
            })
            .transpose()?;
        let before = query_param(query, "before")
            .map(|raw| {
                Cursor::parse(&raw).ok_or_else(|| {
                    AppError::field(
                        "before",
                        "We couldn\u{2019}t find where the list stopped. Reload the page to start again.",
                    )
                })
            })
            .transpose()?;
        Ok(Self {
            view,
            kind,
            status,
            before,
        })
    }
}

#[derive(FromRow)]
struct SummaryRow {
    id: Uuid,
    kind: FeedbackKind,
    status: FeedbackStatus,
    title: String,
    created_at: DateTime<Utc>,
    last_activity_at: DateTime<Utc>,
    author_id: Option<Uuid>,
    author_andrew_id: Option<String>,
    author_name: Option<String>,
    replies: i64,
    has_screenshot: bool,
}

/// `$1` everyone's (admins asking for all), `$2` the viewer, `$3` and `$4` the kind and status filters, `$5` and `$6` the cursor, `$7` the page size.
const LIST: &str = "SELECT f.id, f.kind, f.status, f.title, f.created_at, f.last_activity_at,
        f.author_id, u.andrew_id AS author_andrew_id, u.name AS author_name,
        (SELECT count(*) FROM feedback_entries e WHERE e.item_id = f.id AND e.kind = 'reply')
            AS replies,
        EXISTS (SELECT 1 FROM feedback_screenshots s WHERE s.item_id = f.id) AS has_screenshot
    FROM feedback_items f LEFT JOIN users u ON u.id = f.author_id
    WHERE ($1 OR f.author_id = $2)
      AND ($3::text IS NULL OR f.kind = $3)
      AND ($4::text IS NULL OR f.status = $4)
      AND ($5::timestamptz IS NULL OR (f.created_at, f.id) < ($5, $6))
    ORDER BY f.created_at DESC, f.id DESC
    LIMIT $7";

async fn list(
    State(state): State<AppState>,
    viewer: Viewer,
    RawQuery(query): RawQuery,
) -> AppResult<Json<ListResponse>> {
    if !permissions::can_send_feedback(&viewer) {
        return Err(AppError::Forbidden(
            "Your account can\u{2019}t send feedback.".into(),
        ));
    }
    let filters = Filters::parse(query.as_deref())?;
    let can_triage = permissions::can_triage_feedback(&viewer);
    if filters.view == View::All && !can_triage {
        return Err(AppError::Forbidden(
            "Only admins see everyone\u{2019}s feedback. Your own is under Mine.".into(),
        ));
    }
    let mut conn = state.db.acquire().await?;
    let mut rows = sqlx::query_as::<_, SummaryRow>(LIST)
        .bind(filters.view == View::All)
        .bind(viewer.user_id)
        .bind(filters.kind)
        .bind(filters.status)
        .bind(filters.before.map(|cursor| cursor.at))
        .bind(filters.before.map(|cursor| cursor.id))
        .bind(PAGE + 1)
        .fetch_all(&mut *conn)
        .await?;
    let more = rows.len() as i64 > PAGE;
    rows.truncate(usize::try_from(PAGE).unwrap_or(0));
    let next_before = more.then(|| rows.last()).flatten().map(|row| {
        Cursor {
            at: row.created_at,
            id: row.id,
        }
        .encode()
    });
    let new_count = if can_triage {
        Some(
            sqlx::query_scalar::<_, i64>(
                "SELECT count(*) FROM feedback_items WHERE status = 'new'",
            )
            .fetch_one(&mut *conn)
            .await?,
        )
    } else {
        None
    };
    let items = rows
        .into_iter()
        .map(|row| Summary {
            mine: row.author_id == Some(viewer.user_id),
            author: person(row.author_id, row.author_andrew_id, row.author_name),
            id: row.id,
            kind: row.kind,
            status: row.status,
            title: row.title,
            created_at: row.created_at,
            last_activity_at: row.last_activity_at,
            replies: row.replies,
            has_screenshot: row.has_screenshot,
        })
        .collect();
    Ok(Json(ListResponse {
        items,
        view: filters.view,
        can_triage,
        new_count,
        next_before,
    }))
}

// ---------------------------------------------------------------------------
// One item

#[derive(FromRow)]
struct ItemRow {
    id: Uuid,
    kind: FeedbackKind,
    status: FeedbackStatus,
    title: String,
    body: String,
    context: serde_json::Value,
    created_at: DateTime<Utc>,
    last_activity_at: DateTime<Utc>,
    withdrawn_at: Option<DateTime<Utc>>,
    author_id: Option<Uuid>,
    author_andrew_id: Option<String>,
    author_name: Option<String>,
    screenshot_width: Option<i32>,
    screenshot_height: Option<i32>,
}

#[derive(FromRow)]
struct EntryRow {
    id: Uuid,
    kind: EntryKind,
    body: Option<String>,
    status_from: Option<FeedbackStatus>,
    status_to: Option<FeedbackStatus>,
    created_at: DateTime<Utc>,
    author_id: Option<Uuid>,
    author_andrew_id: Option<String>,
    author_name: Option<String>,
}

/// The item as the viewer may see it, or `None` when it does not exist or is not theirs to open.
async fn load(conn: &mut PgConnection, viewer: &Viewer, id: Uuid) -> AppResult<Option<ItemDto>> {
    let Some(row) = sqlx::query_as::<_, ItemRow>(
        "SELECT f.id, f.kind, f.status, f.title, f.body, f.context, f.created_at,
                f.last_activity_at, f.withdrawn_at,
                f.author_id, u.andrew_id AS author_andrew_id, u.name AS author_name,
                s.width AS screenshot_width, s.height AS screenshot_height
         FROM feedback_items f
         LEFT JOIN users u ON u.id = f.author_id
         LEFT JOIN feedback_screenshots s ON s.item_id = f.id
         WHERE f.id = $1",
    )
    .bind(id)
    .fetch_optional(&mut *conn)
    .await?
    else {
        return Ok(None);
    };
    if !permissions::can_view_feedback(viewer, row.author_id) {
        return Ok(None);
    }
    let entries = sqlx::query_as::<_, EntryRow>(
        "SELECT e.id, e.kind, e.body, e.status_from, e.status_to, e.created_at,
                e.author_id, u.andrew_id AS author_andrew_id, u.name AS author_name
         FROM feedback_entries e LEFT JOIN users u ON u.id = e.author_id
         WHERE e.item_id = $1
         ORDER BY e.created_at, e.id",
    )
    .bind(id)
    .fetch_all(&mut *conn)
    .await?
    .into_iter()
    .map(|entry| EntryDto {
        mine: entry.author_id == Some(viewer.user_id),
        by_sender: entry.author_id.is_some() && entry.author_id == row.author_id,
        author: person(entry.author_id, entry.author_andrew_id, entry.author_name),
        id: entry.id,
        kind: entry.kind,
        body: entry.body,
        from: entry.status_from,
        to: entry.status_to,
        created_at: entry.created_at,
    })
    .collect();
    // Stored by this module; anything unreadable shows as nothing attached rather than failing the page.
    let context = serde_json::from_value(row.context).unwrap_or_default();
    let screenshot = match (row.screenshot_width, row.screenshot_height) {
        (Some(width), Some(height)) => Some(ScreenshotRef {
            url: format!("/api/feedback/{}/screenshot", row.id),
            width,
            height,
        }),
        _ => None,
    };
    Ok(Some(ItemDto {
        mine: row.author_id == Some(viewer.user_id),
        can_reply: permissions::can_reply_to_feedback(viewer, row.author_id, row.status),
        can_withdraw: permissions::can_withdraw_feedback(viewer, row.author_id, row.status),
        can_change_status: permissions::can_change_feedback_status(viewer, row.status),
        author: person(row.author_id, row.author_andrew_id, row.author_name),
        id: row.id,
        kind: row.kind,
        status: row.status,
        title: row.title,
        description: row.body,
        created_at: row.created_at,
        last_activity_at: row.last_activity_at,
        withdrawn_at: row.withdrawn_at,
        context,
        screenshot,
        entries,
    }))
}

async fn show(
    State(state): State<AppState>,
    viewer: Viewer,
    Path(raw): Path<String>,
) -> AppResult<Json<ItemResponse>> {
    let id = parse_id(&raw, "feedback")?;
    let mut conn = state.db.acquire().await?;
    let item = load(&mut conn, &viewer, id).await?.ok_or_else(not_found)?;
    Ok(Json(ItemResponse { item }))
}

/// The item after a write, for its answer.
async fn answer(
    state: &AppState,
    viewer: &Viewer,
    id: Uuid,
    status: StatusCode,
) -> AppResult<Response> {
    let mut conn = state.db.acquire().await?;
    let item = load(&mut conn, viewer, id)
        .await?
        .ok_or_else(|| AppError::Internal(anyhow!("feedback {id} is gone right after a write")))?;
    Ok((status, Json(ItemResponse { item })).into_response())
}

// ---------------------------------------------------------------------------
// Limits per person

/// A `429 rate_limited` in the API's error shape, with `Retry-After`.
fn rate_limited(message: String, retry_after: i64) -> Response {
    let mut response = (
        StatusCode::TOO_MANY_REQUESTS,
        Json(json!({ "error": { "code": "rate_limited", "message": message } })),
    )
        .into_response();
    let headers = response.headers_mut();
    headers.insert(RETRY_AFTER, HeaderValue::from(retry_after.max(1)));
    headers.insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

/// Seconds until the oldest counted event leaves a window of `window_hours`.
fn seconds_until(oldest: Option<DateTime<Utc>>, window_hours: i64) -> i64 {
    oldest
        .map(|oldest| (oldest + chrono::TimeDelta::hours(window_hours) - Utc::now()).num_seconds())
        .unwrap_or(60)
        .max(1)
}

/// "in 1 minute", "in 12 minutes".
fn in_minutes(seconds: i64) -> String {
    let minutes = (seconds + 59) / 60;
    if minutes <= 1 {
        "in a minute".into()
    } else {
        format!("in {minutes} minutes")
    }
}

/// Takes the person's lock for the rest of the transaction.
async fn lock_person(conn: &mut PgConnection, person: Uuid) -> AppResult<()> {
    sqlx::query("SELECT pg_advisory_xact_lock($1, hashtext($2::text))")
        .bind(QUOTA_LOCK)
        .bind(person)
        .execute(conn)
        .await?;
    Ok(())
}

/// The 429 to send instead of recording another item: [`ITEMS_PER_HOUR`] were sent in the last hour, or [`SCREENSHOTS_PER_DAY`] screenshots attached in the last 24 hours and this one has another.
async fn item_refusal(
    conn: &mut PgConnection,
    person: Uuid,
    with_screenshot: bool,
) -> AppResult<Option<Response>> {
    let (count, oldest): (i64, Option<DateTime<Utc>>) = sqlx::query_as(
        "SELECT count(*), min(created_at) FROM feedback_items
         WHERE author_id = $1 AND created_at > now() - interval '1 hour'",
    )
    .bind(person)
    .fetch_one(&mut *conn)
    .await?;
    if count >= ITEMS_PER_HOUR {
        let wait = seconds_until(oldest, 1);
        return Ok(Some(rate_limited(
            format!(
                "You\u{2019}ve sent {ITEMS_PER_HOUR} pieces of feedback in the last hour, the most allowed. Try again {}.",
                in_minutes(wait)
            ),
            wait,
        )));
    }
    if !with_screenshot {
        return Ok(None);
    }
    let (count, oldest): (i64, Option<DateTime<Utc>>) = sqlx::query_as(
        "SELECT count(*), min(s.created_at)
         FROM feedback_screenshots s JOIN feedback_items f ON f.id = s.item_id
         WHERE f.author_id = $1 AND s.created_at > now() - interval '24 hours'",
    )
    .bind(person)
    .fetch_one(&mut *conn)
    .await?;
    if count >= SCREENSHOTS_PER_DAY {
        return Ok(Some(rate_limited(
            format!(
                "You\u{2019}ve attached {SCREENSHOTS_PER_DAY} screenshots in the last 24 hours, the most allowed. Remove the screenshot to send this now, or try again tomorrow."
            ),
            seconds_until(oldest, 24),
        )));
    }
    Ok(None)
}

/// The 429 to send instead of recording another reply: [`REPLIES_PER_HOUR`] were written in the last hour.
async fn reply_refusal(conn: &mut PgConnection, person: Uuid) -> AppResult<Option<Response>> {
    let (count, oldest): (i64, Option<DateTime<Utc>>) = sqlx::query_as(
        "SELECT count(*), min(created_at) FROM feedback_entries
         WHERE author_id = $1 AND kind = 'reply' AND created_at > now() - interval '1 hour'",
    )
    .bind(person)
    .fetch_one(&mut *conn)
    .await?;
    if count < REPLIES_PER_HOUR {
        return Ok(None);
    }
    let wait = seconds_until(oldest, 1);
    Ok(Some(rate_limited(
        format!(
            "You\u{2019}ve written {REPLIES_PER_HOUR} replies in the last hour, the most allowed. Try again {}.",
            in_minutes(wait)
        ),
        wait,
    )))
}

// ---------------------------------------------------------------------------
// Sending

/// A screenshot ready to store.
struct Screenshot {
    content_type: &'static str,
    width: i32,
    height: i32,
    data: Vec<u8>,
}

fn screenshot_too_large() -> AppError {
    AppError::PayloadTooLarge("Choose a screenshot of 5 MB or less.".into())
}

fn screenshot_error(error: ProcessError) -> AppError {
    match error {
        ProcessError::Unsupported => AppError::UnsupportedMediaType(
            "Attach the screenshot as a PNG, JPEG or WebP image.".into(),
        ),
        ProcessError::TooLarge => AppError::PayloadTooLarge(
            "That screenshot has too many pixels. Crop it or make it smaller, and try again."
                .into(),
        ),
        ProcessError::TooMuchData => AppError::PayloadTooLarge(
            "That screenshot holds too much data to process. Save it as a JPEG and try again."
                .into(),
        ),
        ProcessError::Busy => AppError::Unavailable(
            "Many images are being processed right now. Try again in a few seconds.".into(),
        ),
        ProcessError::Unreadable(cause) => {
            tracing::debug!(cause, "a feedback screenshot could not be decoded");
            AppError::field(
                "screenshot",
                "We couldn\u{2019}t read that image. Save the screenshot again as a PNG or JPEG and try once more.",
            )
        }
        ProcessError::Encode(cause) => AppError::Internal(anyhow!(cause)),
    }
}

/// Decodes, cleans and shrinks a screenshot with the upload pipeline, into one copy.
async fn prepare_screenshot(state: &AppState, bytes: Bytes) -> AppResult<Screenshot> {
    let processed = state
        .media
        .process_single(bytes, SCREENSHOT_WIDTH)
        .await
        .map_err(screenshot_error)?;
    let content_type = processed.format.content_type();
    let copy = processed
        .variants
        .into_iter()
        .next_back()
        .ok_or_else(|| AppError::Internal(anyhow!("a screenshot produced no image")))?;
    if copy.bytes.len() > MAX_STORED_SCREENSHOT {
        return Err(AppError::PayloadTooLarge(
            "That screenshot is too large to keep. Crop it, or save it as a JPEG, and try again."
                .into(),
        ));
    }
    Ok(Screenshot {
        content_type,
        width: i32::try_from(copy.width).unwrap_or(i32::MAX),
        height: i32::try_from(copy.height).unwrap_or(i32::MAX),
        data: copy.bytes,
    })
}

fn not_a_form() -> AppError {
    AppError::BadRequest(
        "Send the feedback as a multipart form with an item field. Reload the page and try again."
            .into(),
    )
}

/// The `item` and `screenshot` parts of the form.
async fn read_form(
    multipart: Result<Multipart, MultipartRejection>,
) -> AppResult<(Input, Option<Bytes>)> {
    let mut multipart = multipart.map_err(|_| not_a_form())?;
    let mut item: Option<Input> = None;
    let mut screenshot: Option<Bytes> = None;
    while let Some(mut field) = multipart
        .next_field()
        .await
        .map_err(|error| multipart_error(&error))?
    {
        match field.name() {
            Some("item") if item.is_some() => return Err(not_a_form()),
            Some("item") => {
                let raw = read_field(&mut field, MAX_ITEM_BYTES)
                    .await?
                    .ok_or_else(|| {
                        AppError::PayloadTooLarge(
                            "That is too long to send. Shorten the description and try again."
                                .into(),
                        )
                    })?;
                item = Some(serde_json::from_slice(&raw).map_err(|error| {
                    tracing::debug!(error = %error, "rejected a feedback item");
                    AppError::BadRequest(
                        "Some of the details sent are missing or not valid. Reload the page and try again."
                            .into(),
                    )
                })?);
            }
            Some("screenshot") if screenshot.is_some() => {
                return Err(AppError::field("screenshot", "Attach one screenshot."));
            }
            Some("screenshot") => {
                let bytes = read_field(&mut field, MAX_UPLOAD_BYTES)
                    .await?
                    .ok_or_else(screenshot_too_large)?;
                if !bytes.is_empty() {
                    screenshot = Some(bytes);
                }
            }
            _ => {}
        }
    }
    Ok((item.ok_or_else(not_a_form)?, screenshot))
}

fn sent_summary(kind: FeedbackKind) -> &'static str {
    match kind {
        FeedbackKind::Bug => "Reported a bug",
        FeedbackKind::Feature => "Requested a feature",
        FeedbackKind::Comment => "Left a comment",
    }
}

async fn create(
    State(state): State<AppState>,
    viewer: Viewer,
    multipart: Result<Multipart, MultipartRejection>,
) -> AppResult<Response> {
    if !permissions::can_send_feedback(&viewer) {
        return Err(AppError::Forbidden(
            "Your account can\u{2019}t send feedback.".into(),
        ));
    }
    let (input, screenshot) = read_form(multipart).await?;
    let valid = input.check(screenshot.is_some())?;
    // Checked before decoding too, so someone over a limit costs no work.
    if let Some(refusal) = item_refusal(
        &mut *state.db.acquire().await?,
        viewer.user_id,
        screenshot.is_some(),
    )
    .await?
    {
        return Ok(refusal);
    }
    let image = match screenshot {
        Some(bytes) => Some(prepare_screenshot(&state, bytes).await?),
        None => None,
    };

    let id = Uuid::now_v7();
    let mut tx = state.db.begin().await?;
    lock_person(&mut tx, viewer.user_id).await?;
    if let Some(refusal) = item_refusal(&mut tx, viewer.user_id, image.is_some()).await? {
        return Ok(refusal);
    }
    sqlx::query(
        "INSERT INTO feedback_items (id, kind, title, body, context, author_id)
         VALUES ($1, $2, $3, $4, $5, $6)",
    )
    .bind(id)
    .bind(valid.kind)
    .bind(&valid.title)
    .bind(&valid.description)
    .bind(serde_json::to_value(&valid.context)?)
    .bind(viewer.user_id)
    .execute(&mut *tx)
    .await?;
    if let Some(image) = &image {
        sqlx::query(
            "INSERT INTO feedback_screenshots (item_id, content_type, width, height, data)
             VALUES ($1, $2, $3, $4, $5)",
        )
        .bind(id)
        .bind(image.content_type)
        .bind(image.width)
        .bind(image.height)
        .bind(&image.data)
        .execute(&mut *tx)
        .await?;
    }
    // The sentence and the names of what was attached; never the text itself.
    audit::record_details(
        &mut tx,
        audit::Entry {
            actor: Some(viewer.user_id),
            action: "feedback.create",
            subject_type: subject::FEEDBACK,
            subject_id: Some(id.to_string()),
            committee: None,
            summary: sent_summary(valid.kind).into(),
        },
        json!({
            "after": {
                "kind": valid.kind,
                "status": FeedbackStatus::New,
                "screenshot": image.is_some(),
                "attached": valid.context.attached(),
            }
        }),
    )
    .await?;
    tx.commit().await?;
    answer(&state, &viewer, id, StatusCode::CREATED).await
}

// ---------------------------------------------------------------------------
// Replies, status and withdrawing

/// What a write needs to know about an item, read under its row lock.
#[derive(FromRow)]
struct Locked {
    kind: FeedbackKind,
    status: FeedbackStatus,
    author_id: Option<Uuid>,
}

/// Locks the item for the rest of the transaction. An item that does not exist and one the viewer may not open both answer 404, so nobody learns which ids exist.
async fn lock_item(conn: &mut PgConnection, viewer: &Viewer, id: Uuid) -> AppResult<Locked> {
    sqlx::query_as::<_, Locked>(
        "SELECT kind, status, author_id FROM feedback_items WHERE id = $1 FOR UPDATE",
    )
    .bind(id)
    .fetch_optional(conn)
    .await?
    .filter(|item| permissions::can_view_feedback(viewer, item.author_id))
    .ok_or_else(not_found)
}

#[derive(Deserialize)]
struct ReplyInput {
    #[serde(default)]
    body: String,
}

async fn reply(
    State(state): State<AppState>,
    viewer: Viewer,
    Path(raw): Path<String>,
    JsonBody(input): JsonBody<ReplyInput>,
) -> AppResult<Response> {
    let id = parse_id(&raw, "feedback")?;
    let body = check_text(&input.body, 1, MAX_TEXT_CHARS, "your reply")
        .map_err(|message| AppError::field("body", message))?;
    let mut tx = state.db.begin().await?;
    let viewer = permissions::recheck(&mut tx, &viewer).await?;
    lock_person(&mut tx, viewer.user_id).await?;
    if let Some(refusal) = reply_refusal(&mut tx, viewer.user_id).await? {
        return Ok(refusal);
    }
    let item = lock_item(&mut tx, &viewer, id).await?;
    if !permissions::can_reply_to_feedback(&viewer, item.author_id, item.status) {
        return Err(AppError::Conflict(
            "This was withdrawn, so it can\u{2019}t take replies. Send new feedback instead."
                .into(),
        ));
    }
    sqlx::query(
        "INSERT INTO feedback_entries (id, item_id, kind, author_id, body)
         VALUES ($1, $2, 'reply', $3, $4)",
    )
    .bind(Uuid::now_v7())
    .bind(id)
    .bind(viewer.user_id)
    .bind(&body)
    .execute(&mut *tx)
    .await?;
    sqlx::query("UPDATE feedback_items SET last_activity_at = now() WHERE id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    answer(&state, &viewer, id, StatusCode::CREATED).await
}

#[derive(Deserialize)]
struct StatusInput {
    status: FeedbackStatus,
}

fn only_admins_set_status() -> AppError {
    AppError::Forbidden("Only admins change the status of feedback.".into())
}

/// Records a change of status in the item, its conversation and the audit log.
async fn change_status(
    conn: &mut PgConnection,
    viewer: &Viewer,
    id: Uuid,
    item: &Locked,
    to: FeedbackStatus,
    action: &str,
    summary: String,
) -> AppResult<()> {
    sqlx::query(
        "UPDATE feedback_items
         SET status = $2, last_activity_at = now(),
             withdrawn_at = CASE WHEN $2 = 'withdrawn' THEN now() END
         WHERE id = $1",
    )
    .bind(id)
    .bind(to)
    .execute(&mut *conn)
    .await?;
    sqlx::query(
        "INSERT INTO feedback_entries (id, item_id, kind, author_id, status_from, status_to)
         VALUES ($1, $2, 'status', $3, $4, $5)",
    )
    .bind(Uuid::now_v7())
    .bind(id)
    .bind(viewer.user_id)
    .bind(item.status)
    .bind(to)
    .execute(&mut *conn)
    .await?;
    audit::record_details(
        conn,
        audit::Entry {
            actor: Some(viewer.user_id),
            action,
            subject_type: subject::FEEDBACK,
            subject_id: Some(id.to_string()),
            committee: None,
            summary,
        },
        audit::change(
            json!({ "kind": item.kind, "status": item.status }),
            json!({ "kind": item.kind, "status": to }),
        ),
    )
    .await
}

async fn set_status(
    State(state): State<AppState>,
    viewer: Viewer,
    Path(raw): Path<String>,
    JsonBody(input): JsonBody<StatusInput>,
) -> AppResult<Response> {
    let id = parse_id(&raw, "feedback")?;
    if !permissions::can_triage_feedback(&viewer) {
        return Err(only_admins_set_status());
    }
    if input.status == FeedbackStatus::Withdrawn {
        return Err(AppError::field(
            "status",
            "Choose New, Planned, In progress, Done or Won\u{2019}t do. Only the person who sent it can withdraw it.",
        ));
    }
    let mut tx = state.db.begin().await?;
    let viewer = permissions::recheck(&mut tx, &viewer).await?;
    if !permissions::can_triage_feedback(&viewer) {
        return Err(only_admins_set_status());
    }
    let item = lock_item(&mut tx, &viewer, id).await?;
    if !permissions::can_change_feedback_status(&viewer, item.status) {
        return Err(AppError::Conflict(
            "The person who sent it withdrew it, so its status can\u{2019}t change.".into(),
        ));
    }
    if item.status != input.status {
        let summary = format!("Marked {} as {}", item.kind.noun(), input.status.label());
        change_status(
            &mut tx,
            &viewer,
            id,
            &item,
            input.status,
            "feedback.status",
            summary,
        )
        .await?;
    }
    tx.commit().await?;
    answer(&state, &viewer, id, StatusCode::OK).await
}

async fn withdraw(
    State(state): State<AppState>,
    viewer: Viewer,
    Path(raw): Path<String>,
) -> AppResult<Response> {
    let id = parse_id(&raw, "feedback")?;
    let mut tx = state.db.begin().await?;
    let item = lock_item(&mut tx, &viewer, id).await?;
    if item.author_id != Some(viewer.user_id) {
        return Err(AppError::Forbidden(
            "Only the person who sent it can withdraw it.".into(),
        ));
    }
    if !permissions::can_withdraw_feedback(&viewer, item.author_id, item.status) {
        return Err(AppError::Conflict(
            "It can only be withdrawn while it\u{2019}s new. Reply instead to say what changed."
                .into(),
        ));
    }
    let summary = format!("Withdrew {}", item.kind.noun());
    change_status(
        &mut tx,
        &viewer,
        id,
        &item,
        FeedbackStatus::Withdrawn,
        "feedback.withdraw",
        summary,
    )
    .await?;
    tx.commit().await?;
    answer(&state, &viewer, id, StatusCode::OK).await
}

// ---------------------------------------------------------------------------
// The screenshot

async fn screenshot(
    State(state): State<AppState>,
    viewer: Viewer,
    Path(raw): Path<String>,
) -> AppResult<Response> {
    let id = parse_id(&raw, "screenshot")?;
    let mut conn = state.db.acquire().await?;
    // Who may see it first; the image is read only for them.
    let found: Option<(Option<Uuid>, String)> = sqlx::query_as(
        "SELECT f.author_id, s.content_type
         FROM feedback_screenshots s JOIN feedback_items f ON f.id = s.item_id
         WHERE s.item_id = $1",
    )
    .bind(id)
    .fetch_optional(&mut *conn)
    .await?;
    let Some((_, content_type)) =
        found.filter(|(author, _)| permissions::can_view_feedback(&viewer, *author))
    else {
        return Err(AppError::not_found("screenshot"));
    };
    let data: Option<Vec<u8>> =
        sqlx::query_scalar("SELECT data FROM feedback_screenshots WHERE item_id = $1")
            .bind(id)
            .fetch_optional(&mut *conn)
            .await?;
    let data = data.ok_or_else(|| AppError::not_found("screenshot"))?;
    let extension = if content_type == "image/png" {
        "png"
    } else {
        "jpg"
    };
    let length = data.len();
    let mut response = data.into_response();
    let headers = response.headers_mut();
    headers.insert(
        CONTENT_TYPE,
        HeaderValue::from_str(&content_type)
            .unwrap_or_else(|_| HeaderValue::from_static("application/octet-stream")),
    );
    headers.insert(CONTENT_LENGTH, HeaderValue::from(length));
    // Only the sender and admins may see it: no browser or proxy keeps a copy.
    headers.insert(CACHE_CONTROL, HeaderValue::from_static("private, no-store"));
    if let Ok(value) = HeaderValue::from_str(&format!(
        "inline; filename=\"feedback-screenshot.{extension}\""
    )) {
        headers.insert(CONTENT_DISPOSITION, value);
    }
    headers.insert(
        HeaderName::from_static("cross-origin-resource-policy"),
        HeaderValue::from_static("same-origin"),
    );
    Ok(response)
}
