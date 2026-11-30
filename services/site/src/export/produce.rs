//! The async half of an export: reads the database and the uploaded images a page at a time and sends them to the archive writer as [`Piece`]s through a bounded channel, so neither side holds more than a few pages and one image.
//!
//! The data files come from one read-only transaction (`REPEATABLE READ`), so they agree with each other. The images are read first, from wherever each one is stored, and `data/media.json` says which of them made it into the archive.
//!
//! Nothing here reads sessions, sign-in attempts, tokens, dev sign-in keys or the configuration's secrets: each file names the columns it exports.
//!
//! Feedback screenshots are private to their sender and admins in the portal; the export is for admins, so it carries them under `media/feedback/` when images are included.

use std::collections::{HashMap, HashSet};

use bytes::Bytes;
use chrono::{DateTime, Utc};
use futures::StreamExt;
use serde::Serialize;
use serde_json::Value;
use sqlx::postgres::PgRow;
use sqlx::{Connection, FromRow, PgConnection};
use tokio::sync::mpsc::Sender;
use uuid::Uuid;

use super::archive::{Kind, Schema};
use super::files;
use crate::error::AppError;
use crate::launch::{PublicSection, SectionState};
use crate::state::AppState;

/// Pieces waiting for the archive writer at most.
pub const PIECES_IN_FLIGHT: usize = 8;
/// Data is sent in pieces of about this size.
const CHUNK: usize = 64 * 1024;
/// Rows read at once from tables whose rows hold whole documents (projects, approvals).
const DOCUMENT_PAGE: i64 = 50;
/// Rows read at once from the other tables.
const PAGE: i64 = 500;

/// One step of an export, from the reader to the archive writer.
#[derive(Debug)]
pub enum Piece {
    /// Sent first: the database's schema version, for the README and the manifest.
    Begin(Schema),
    /// A new file in the archive.
    Start {
        path: String,
        kind: Kind,
    },
    Data(Bytes),
    /// The file is complete and holds this many records.
    End {
        records: u64,
    },
    /// Estimates only: an image of this size, which is not read.
    Placeholder {
        path: String,
        bytes: u64,
    },
    /// Everything was sent.
    Done,
}

/// What a run reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// An export with these options: images are read when they are included.
    Build(super::Options),
    /// Everything, for the estimate, with images as placeholders of their size.
    Estimate,
}

impl Mode {
    fn includes_media(self) -> bool {
        match self {
            Self::Build(options) => options.include_media,
            Self::Estimate => true,
        }
    }

    fn includes_audit(self) -> bool {
        match self {
            Self::Build(options) => options.include_audit,
            Self::Estimate => true,
        }
    }
}

/// Why an export could not be built. [`BuildError::reason`] says it for people; the error itself is for the log and never holds the password.
#[derive(Debug, thiserror::Error)]
pub enum BuildError {
    #[error("reading the database: {0}")]
    Database(#[from] sqlx::Error),
    #[error("reading an uploaded image: {0:#}")]
    Media(#[source] AppError),
    #[error("writing the archive: {0}")]
    Write(#[from] std::io::Error),
    #[error("writing the archive: {0}")]
    Zip(#[from] zip::result::ZipError),
    #[error("writing JSON: {0}")]
    Json(#[from] serde_json::Error),
    /// The other half stopped first; its error says why.
    #[error("the other half of the export stopped")]
    Stopped,
    #[error("the export took longer than its limit")]
    TooLong,
    #[error("{0:#}")]
    Internal(anyhow::Error),
}

impl BuildError {
    /// What went wrong, in a sentence an admin can act on.
    pub fn reason(&self) -> &'static str {
        const DATABASE: &str = "The database stopped answering while the export was being prepared. Try again in a few minutes.";
        const FULL: &str = "The server ran out of room for the export. Try again later, or leave out uploaded images.";
        match self {
            Self::Database(error) if crate::db::is_unavailable(error) => DATABASE,
            Self::Media(error) if error.code() == "unavailable" => DATABASE,
            Self::Media(_) => {
                "An uploaded image couldn't be read from storage. Try again, or leave out uploaded images."
            }
            Self::Write(error) if error.kind() == std::io::ErrorKind::StorageFull => FULL,
            Self::Zip(zip::result::ZipError::Io(error))
                if error.kind() == std::io::ErrorKind::StorageFull =>
            {
                FULL
            }
            Self::TooLong => {
                "The export took longer than 30 minutes and was stopped. Try again, or leave out uploaded images or the audit log."
            }
            _ => "Something went wrong while preparing the export. Try again in a few minutes.",
        }
    }
}

impl From<BuildError> for AppError {
    fn from(error: BuildError) -> Self {
        match error {
            BuildError::Database(error) => error.into(),
            BuildError::Media(error) => error,
            other => AppError::Internal(anyhow::Error::new(other)),
        }
    }
}

/// The sending end, which fails with [`BuildError::Stopped`] once the writer has gone.
struct Out(Sender<Piece>);

impl Out {
    async fn send(&self, piece: Piece) -> Result<(), BuildError> {
        self.0.send(piece).await.map_err(|_| BuildError::Stopped)
    }
}

/// Reads everything `mode` includes and sends it to `out`, ending with [`Piece::Done`].
pub async fn produce(state: AppState, mode: Mode, out: Sender<Piece>) -> Result<(), BuildError> {
    let out = Out(out);
    let schema = sqlx::query_as::<_, (i64, String)>(
        "SELECT version, description FROM _sqlx_migrations
         WHERE success ORDER BY version DESC LIMIT 1",
    )
    .fetch_optional(&state.db)
    .await?
    .map(|(version, description)| Schema {
        version,
        description,
    })
    .unwrap_or(Schema {
        version: 0,
        description: "none".into(),
    });
    out.send(Piece::Begin(schema)).await?;

    let in_archive = media_files(&state, mode, &out).await?;
    let screenshots_in_archive = screenshot_files(&state, mode, &out).await?;

    let mut conn = state.db.acquire().await?;
    let mut tx = conn.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
        .execute(&mut *tx)
        .await?;
    // The writer may hold the next page back for a moment while it compresses; the transaction stays open meanwhile.
    sqlx::query("SET LOCAL idle_in_transaction_session_timeout = '300s'")
        .execute(&mut *tx)
        .await?;
    projects(&mut tx, &out).await?;
    committee_pages(&mut tx, &out).await?;
    table::<Announcement>(&mut tx, &out, files::ANNOUNCEMENTS, ANNOUNCEMENTS, PAGE).await?;
    table::<Approval>(&mut tx, &out, files::APPROVALS, APPROVALS, DOCUMENT_PAGE).await?;
    table::<Person>(&mut tx, &out, files::PEOPLE, PEOPLE, PAGE).await?;
    table::<RoleRow>(&mut tx, &out, files::ROLES, ROLES, PAGE).await?;
    governance(&mut tx, &out).await?;
    public_sections(&mut tx, &state, &out).await?;
    media_list(&mut tx, &out, &in_archive).await?;
    feedback(&mut tx, &out, &screenshots_in_archive).await?;
    table::<FeedbackEntry>(
        &mut tx,
        &out,
        files::FEEDBACK_ENTRIES,
        FEEDBACK_ENTRIES,
        PAGE,
    )
    .await?;
    if mode.includes_audit() {
        table::<AuditRow>(&mut tx, &out, files::AUDIT_LOG, AUDIT_LOG, PAGE).await?;
    }
    tx.rollback().await?;
    out.send(Piece::Done).await
}

/// A JSON array written a page at a time, one object per line.
struct JsonArray {
    buf: Vec<u8>,
    records: u64,
}

impl JsonArray {
    async fn start(out: &Out, path: &str, kind: Kind) -> Result<Self, BuildError> {
        out.send(Piece::Start {
            path: path.to_owned(),
            kind,
        })
        .await?;
        Ok(Self {
            buf: b"[".to_vec(),
            records: 0,
        })
    }

    fn push(&mut self, row: &impl Serialize) -> Result<(), BuildError> {
        self.buf
            .extend_from_slice(if self.records == 0 { b"\n" } else { b",\n" });
        serde_json::to_writer(&mut self.buf, row)?;
        self.records += 1;
        Ok(())
    }

    async fn flush(&mut self, out: &Out) -> Result<(), BuildError> {
        if self.buf.len() >= CHUNK {
            out.send(Piece::Data(Bytes::from(std::mem::take(&mut self.buf))))
                .await?;
        }
        Ok(())
    }

    async fn finish(mut self, out: &Out) -> Result<(), BuildError> {
        self.buf
            .extend_from_slice(if self.records == 0 { b"]\n" } else { b"\n]\n" });
        out.send(Piece::Data(Bytes::from(self.buf))).await?;
        out.send(Piece::End {
            records: self.records,
        })
        .await
    }
}

/// A row read by id, a page at a time.
trait Keyed: Serialize + for<'r> FromRow<'r, PgRow> + Send + Unpin {
    fn key(&self) -> Uuid;
}

/// Reads `sql`, which takes the last id read (`$1`) and a page size (`$2`) and orders by id, into one JSON array file.
async fn table<T: Keyed>(
    conn: &mut PgConnection,
    out: &Out,
    path: &str,
    sql: &'static str,
    page: i64,
) -> Result<(), BuildError> {
    let kind = if path == files::AUDIT_LOG {
        Kind::Audit
    } else {
        Kind::Data
    };
    let mut file = JsonArray::start(out, path, kind).await?;
    let mut after = Uuid::nil();
    loop {
        let rows: Vec<T> = sqlx::query_as(sql)
            .bind(after)
            .bind(page)
            .fetch_all(&mut *conn)
            .await?;
        let Some(last) = rows.last() else { break };
        after = last.key();
        for row in &rows {
            file.push(row)?;
        }
        file.flush(out).await?;
        if (rows.len() as i64) < page {
            break;
        }
    }
    file.finish(out).await
}

// ---------------------------------------------------------------------------
// Uploaded images

#[derive(FromRow)]
struct StoredImage {
    id: Uuid,
    content_type: String,
    storage: String,
    variants: Vec<i32>,
    bytes: i64,
    /// The size of the largest copy, for images kept in Postgres.
    largest: Option<i64>,
}

impl StoredImage {
    /// The size of the largest stored copy: exact for images in Postgres; for images in S3, the share of every copy's bytes that its pixels take (copies have the same proportions, so area goes with the square of the width).
    fn largest_bytes(&self) -> u64 {
        if let Some(largest) = self.largest {
            return u64::try_from(largest).unwrap_or(0);
        }
        let squares: Vec<f64> = self
            .variants
            .iter()
            .map(|width| f64::from(*width).powi(2))
            .collect();
        let total: f64 = squares.iter().sum();
        let widest = squares.iter().copied().fold(0.0, f64::max);
        if total <= 0.0 {
            return u64::try_from(self.bytes).unwrap_or(0);
        }
        (self.bytes.max(0) as f64 * widest / total).round() as u64
    }
}

fn extension(content_type: &str) -> &'static str {
    match content_type {
        "image/jpeg" => "jpg",
        "image/png" => "png",
        "image/webp" => "webp",
        _ => "bin",
    }
}

/// Where an image's largest copy goes in the archive.
pub fn media_path(id: Uuid, content_type: &str) -> String {
    format!("media/{id}.{}", extension(content_type))
}

/// Where the screenshot sent with feedback item `id` goes in the archive.
pub fn screenshot_path(id: Uuid, content_type: &str) -> String {
    format!(
        "{}{id}.{}",
        files::FEEDBACK_SCREENSHOTS,
        extension(content_type)
    )
}

const STORED_IMAGES: &str = "SELECT m.id, m.content_type, m.storage, m.variants, m.bytes,
            (SELECT octet_length(b.data)::bigint FROM media_blobs b
             WHERE b.media_id = m.id ORDER BY b.width DESC LIMIT 1) AS largest
     FROM media m WHERE m.id > $1 ORDER BY m.id LIMIT $2";

/// Sends the largest copy of every uploaded image, when `mode` includes them, and returns the ids sent. An image deleted since it was listed is left out.
async fn media_files(state: &AppState, mode: Mode, out: &Out) -> Result<HashSet<Uuid>, BuildError> {
    let mut sent = HashSet::new();
    if !mode.includes_media() {
        return Ok(sent);
    }
    let mut after = Uuid::nil();
    loop {
        let images: Vec<StoredImage> = sqlx::query_as(STORED_IMAGES)
            .bind(after)
            .bind(PAGE)
            .fetch_all(&state.db)
            .await?;
        let Some(last) = images.last() else { break };
        after = last.id;
        for image in &images {
            let path = media_path(image.id, &image.content_type);
            if mode == Mode::Estimate {
                out.send(Piece::Placeholder {
                    path,
                    bytes: image.largest_bytes(),
                })
                .await?;
                sent.insert(image.id);
                continue;
            }
            let Some(stored) = state
                .media
                .open(image.id, None)
                .await
                .map_err(BuildError::Media)?
            else {
                tracing::info!(media = %image.id, "an image was deleted while the export read it; leaving it out");
                continue;
            };
            out.send(Piece::Start {
                path,
                kind: Kind::Media,
            })
            .await?;
            let mut chunks = stored.body.into_data_stream();
            while let Some(chunk) = chunks.next().await {
                let chunk = chunk.map_err(|error| {
                    BuildError::Media(AppError::Internal(anyhow::anyhow!(
                        "reading media {} ({}): {error}",
                        image.id,
                        image.storage
                    )))
                })?;
                out.send(Piece::Data(chunk)).await?;
            }
            out.send(Piece::End { records: 1 }).await?;
            sent.insert(image.id);
        }
        if (images.len() as i64) < PAGE {
            break;
        }
    }
    Ok(sent)
}

#[derive(FromRow, Serialize)]
#[serde(rename_all = "camelCase")]
struct MediaItem {
    id: Uuid,
    content_type: String,
    width: i32,
    height: i32,
    variants: Vec<i32>,
    #[serde(rename = "storedBytes")]
    bytes: i64,
    storage: String,
    uploaded_by: Option<Uuid>,
    created_at: DateTime<Utc>,
    unreferenced_since: Option<DateTime<Utc>>,
    #[sqlx(skip)]
    file: String,
    #[sqlx(skip)]
    in_archive: bool,
}

async fn media_list(
    conn: &mut PgConnection,
    out: &Out,
    in_archive: &HashSet<Uuid>,
) -> Result<(), BuildError> {
    let mut file = JsonArray::start(out, files::MEDIA, Kind::Data).await?;
    let mut after = Uuid::nil();
    loop {
        let mut rows: Vec<MediaItem> = sqlx::query_as(
            "SELECT id, content_type, width, height, variants, bytes, storage, uploaded_by,
                    created_at, unreferenced_since
             FROM media WHERE id > $1 ORDER BY id LIMIT $2",
        )
        .bind(after)
        .bind(PAGE)
        .fetch_all(&mut *conn)
        .await?;
        let Some(last) = rows.last() else { break };
        after = last.id;
        for row in &mut rows {
            row.file = media_path(row.id, &row.content_type);
            row.in_archive = in_archive.contains(&row.id);
            file.push(row)?;
        }
        file.flush(out).await?;
        if (rows.len() as i64) < PAGE {
            break;
        }
    }
    file.finish(out).await
}

// ---------------------------------------------------------------------------
// Feedback sent from the portal, its conversations and screenshots

#[derive(FromRow)]
struct StoredScreenshot {
    item_id: Uuid,
    content_type: String,
    bytes: i64,
}

/// Sends every feedback screenshot, when `mode` includes images, and returns the ids of the items whose screenshot was sent. Each is read on its own, so memory holds one at a time; one deleted since it was listed is left out.
async fn screenshot_files(
    state: &AppState,
    mode: Mode,
    out: &Out,
) -> Result<HashSet<Uuid>, BuildError> {
    let mut sent = HashSet::new();
    if !mode.includes_media() {
        return Ok(sent);
    }
    let mut after = Uuid::nil();
    loop {
        let shots: Vec<StoredScreenshot> = sqlx::query_as(
            "SELECT item_id, content_type, octet_length(data)::bigint AS bytes
             FROM feedback_screenshots WHERE item_id > $1 ORDER BY item_id LIMIT $2",
        )
        .bind(after)
        .bind(PAGE)
        .fetch_all(&state.db)
        .await?;
        let Some(last) = shots.last() else { break };
        after = last.item_id;
        for shot in &shots {
            let path = screenshot_path(shot.item_id, &shot.content_type);
            if mode == Mode::Estimate {
                out.send(Piece::Placeholder {
                    path,
                    bytes: u64::try_from(shot.bytes).unwrap_or(0),
                })
                .await?;
                sent.insert(shot.item_id);
                continue;
            }
            let data: Option<Vec<u8>> =
                sqlx::query_scalar("SELECT data FROM feedback_screenshots WHERE item_id = $1")
                    .bind(shot.item_id)
                    .fetch_optional(&state.db)
                    .await?;
            let Some(data) = data else {
                continue;
            };
            out.send(Piece::Start {
                path,
                kind: Kind::Media,
            })
            .await?;
            let data = Bytes::from(data);
            let mut start = 0;
            while start < data.len() {
                let end = (start + CHUNK).min(data.len());
                out.send(Piece::Data(data.slice(start..end))).await?;
                start = end;
            }
            out.send(Piece::End { records: 1 }).await?;
            sent.insert(shot.item_id);
        }
        if (shots.len() as i64) < PAGE {
            break;
        }
    }
    Ok(sent)
}

#[derive(FromRow, Serialize)]
#[serde(rename_all = "camelCase")]
struct FeedbackItem {
    id: Uuid,
    kind: String,
    status: String,
    title: String,
    #[serde(rename = "description")]
    body: String,
    context: Value,
    author_id: Option<Uuid>,
    created_at: DateTime<Utc>,
    last_activity_at: DateTime<Utc>,
    withdrawn_at: Option<DateTime<Utc>>,
    #[sqlx(skip)]
    screenshot: Option<ScreenshotFile>,
    #[serde(skip)]
    screenshot_type: Option<String>,
    #[serde(skip)]
    screenshot_width: Option<i32>,
    #[serde(skip)]
    screenshot_height: Option<i32>,
    #[serde(skip)]
    screenshot_bytes: Option<i64>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ScreenshotFile {
    content_type: String,
    width: i32,
    height: i32,
    bytes: i64,
    file: String,
    in_archive: bool,
}

async fn feedback(
    conn: &mut PgConnection,
    out: &Out,
    in_archive: &HashSet<Uuid>,
) -> Result<(), BuildError> {
    let mut file = JsonArray::start(out, files::FEEDBACK, Kind::Data).await?;
    let mut after = Uuid::nil();
    loop {
        let mut rows: Vec<FeedbackItem> = sqlx::query_as(
            "SELECT f.id, f.kind, f.status, f.title, f.body, f.context, f.author_id,
                    f.created_at, f.last_activity_at, f.withdrawn_at,
                    s.content_type AS screenshot_type, s.width AS screenshot_width,
                    s.height AS screenshot_height,
                    octet_length(s.data)::bigint AS screenshot_bytes
             FROM feedback_items f LEFT JOIN feedback_screenshots s ON s.item_id = f.id
             WHERE f.id > $1 ORDER BY f.id LIMIT $2",
        )
        .bind(after)
        .bind(PAGE)
        .fetch_all(&mut *conn)
        .await?;
        let Some(last) = rows.last() else { break };
        after = last.id;
        for row in &mut rows {
            row.screenshot = match (
                row.screenshot_type.take(),
                row.screenshot_width,
                row.screenshot_height,
                row.screenshot_bytes,
            ) {
                (Some(content_type), Some(width), Some(height), Some(bytes)) => {
                    Some(ScreenshotFile {
                        file: screenshot_path(row.id, &content_type),
                        in_archive: in_archive.contains(&row.id),
                        content_type,
                        width,
                        height,
                        bytes,
                    })
                }
                _ => None,
            };
            file.push(row)?;
        }
        file.flush(out).await?;
        if (rows.len() as i64) < PAGE {
            break;
        }
    }
    file.finish(out).await
}

const FEEDBACK_ENTRIES: &str =
    "SELECT id, item_id, kind, author_id, body, status_from, status_to, created_at
     FROM feedback_entries WHERE id > $1 ORDER BY id LIMIT $2";

#[derive(FromRow, Serialize)]
#[serde(rename_all = "camelCase")]
struct FeedbackEntry {
    id: Uuid,
    item_id: Uuid,
    kind: String,
    author_id: Option<Uuid>,
    body: Option<String>,
    status_from: Option<String>,
    status_to: Option<String>,
    created_at: DateTime<Utc>,
}

impl Keyed for FeedbackEntry {
    fn key(&self) -> Uuid {
        self.id
    }
}

// ---------------------------------------------------------------------------
// Projects, with their editors and old slugs

#[derive(FromRow, Serialize)]
#[serde(rename_all = "camelCase")]
struct Project {
    id: Uuid,
    slug: String,
    committee: String,
    state: String,
    featured: bool,
    draft: Value,
    published: Option<Value>,
    created_by: Option<Uuid>,
    created_at: DateTime<Utc>,
    updated_by: Option<Uuid>,
    updated_at: DateTime<Utc>,
    published_by: Option<Uuid>,
    published_at: Option<DateTime<Utc>>,
    #[sqlx(skip)]
    editors: Vec<Editor>,
    #[sqlx(skip)]
    redirects: Vec<String>,
}

#[derive(FromRow, Serialize)]
#[serde(rename_all = "camelCase")]
struct Editor {
    #[serde(skip)]
    project_id: Uuid,
    user_id: Uuid,
    added_by: Option<Uuid>,
    added_at: DateTime<Utc>,
}

async fn projects(conn: &mut PgConnection, out: &Out) -> Result<(), BuildError> {
    let mut file = JsonArray::start(out, files::PROJECTS, Kind::Data).await?;
    let mut after = Uuid::nil();
    loop {
        let mut rows: Vec<Project> = sqlx::query_as(
            "SELECT id, slug, committee, state, featured, draft, published, created_by, created_at,
                    updated_by, updated_at, published_by, published_at
             FROM projects WHERE id > $1 ORDER BY id LIMIT $2",
        )
        .bind(after)
        .bind(DOCUMENT_PAGE)
        .fetch_all(&mut *conn)
        .await?;
        let Some(last) = rows.last() else { break };
        after = last.id;
        let ids: Vec<Uuid> = rows.iter().map(|row| row.id).collect();
        let editors: Vec<Editor> = sqlx::query_as(
            "SELECT project_id, user_id, added_by, added_at FROM project_editors
             WHERE project_id = ANY($1) ORDER BY project_id, added_at, user_id",
        )
        .bind(&ids)
        .fetch_all(&mut *conn)
        .await?;
        let redirects: Vec<(Uuid, String)> = sqlx::query_as(
            "SELECT project_id, old_slug FROM project_slug_redirects
             WHERE project_id = ANY($1) ORDER BY project_id, old_slug",
        )
        .bind(&ids)
        .fetch_all(&mut *conn)
        .await?;
        let mut editors_of: HashMap<Uuid, Vec<Editor>> = HashMap::new();
        for editor in editors {
            editors_of
                .entry(editor.project_id)
                .or_default()
                .push(editor);
        }
        let mut redirects_of: HashMap<Uuid, Vec<String>> = HashMap::new();
        for (project, slug) in redirects {
            redirects_of.entry(project).or_default().push(slug);
        }
        for row in &mut rows {
            row.editors = editors_of.remove(&row.id).unwrap_or_default();
            row.redirects = redirects_of.remove(&row.id).unwrap_or_default();
            file.push(row)?;
        }
        file.flush(out).await?;
        if (rows.len() as i64) < DOCUMENT_PAGE {
            break;
        }
    }
    file.finish(out).await
}

// ---------------------------------------------------------------------------
// Committee pages

#[derive(FromRow, Serialize)]
#[serde(rename_all = "camelCase")]
struct CommitteePage {
    committee: String,
    name: String,
    sort_order: i32,
    color: String,
    tint: String,
    draft: Option<Value>,
    published: Option<Value>,
    draft_version: Option<i32>,
    draft_updated_at: Option<DateTime<Utc>>,
    draft_updated_by: Option<Uuid>,
    published_at: Option<DateTime<Utc>>,
    published_by: Option<Uuid>,
}

async fn committee_pages(conn: &mut PgConnection, out: &Out) -> Result<(), BuildError> {
    let rows: Vec<CommitteePage> = sqlx::query_as(
        "SELECT c.slug AS committee, c.name, c.sort_order, c.color, c.tint,
                p.draft, p.published, p.draft_version, p.draft_updated_at, p.draft_updated_by,
                p.published_at, p.published_by
         FROM committees c LEFT JOIN committee_pages p ON p.committee = c.slug
         ORDER BY c.sort_order, c.slug",
    )
    .fetch_all(&mut *conn)
    .await?;
    let mut file = JsonArray::start(out, files::COMMITTEE_PAGES, Kind::Data).await?;
    for row in &rows {
        file.push(row)?;
        file.flush(out).await?;
    }
    file.finish(out).await
}

// ---------------------------------------------------------------------------
// Announcements, approvals, people, roles and the audit log

const ANNOUNCEMENTS: &str =
    "SELECT id, kind, committee, message, link_url, state, starts_at, expires_at, ended_at,
            position, created_by, approved_by, created_at, updated_at
     FROM announcements WHERE id > $1 ORDER BY id LIMIT $2";

#[derive(FromRow, Serialize)]
#[serde(rename_all = "camelCase")]
struct Announcement {
    id: Uuid,
    kind: String,
    committee: String,
    message: String,
    link_url: Option<String>,
    state: String,
    starts_at: Option<DateTime<Utc>>,
    expires_at: DateTime<Utc>,
    ended_at: Option<DateTime<Utc>>,
    position: i32,
    created_by: Option<Uuid>,
    approved_by: Option<Uuid>,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

impl Keyed for Announcement {
    fn key(&self) -> Uuid {
        self.id
    }
}

const APPROVALS: &str =
    "SELECT id, subject_type, subject_id, committee, submitted_by, snapshot, status, note,
            decided_by, decided_at, created_at
     FROM approvals WHERE id > $1 ORDER BY id LIMIT $2";

#[derive(FromRow, Serialize)]
#[serde(rename_all = "camelCase")]
struct Approval {
    id: Uuid,
    subject_type: String,
    subject_id: Uuid,
    committee: String,
    submitted_by: Option<Uuid>,
    snapshot: Value,
    status: String,
    note: Option<String>,
    decided_by: Option<Uuid>,
    decided_at: Option<DateTime<Utc>>,
    created_at: DateTime<Utc>,
}

impl Keyed for Approval {
    fn key(&self) -> Uuid {
        self.id
    }
}

const PEOPLE: &str =
    "SELECT id, andrew_id, name, email, keycloak_sub, created_at, last_seen_at, keycloak_linked_at
     FROM users WHERE id > $1 ORDER BY id LIMIT $2";

#[derive(FromRow, Serialize)]
#[serde(rename_all = "camelCase")]
struct Person {
    id: Uuid,
    andrew_id: String,
    name: String,
    email: Option<String>,
    #[serde(rename = "keycloakSubject")]
    keycloak_sub: Option<String>,
    created_at: DateTime<Utc>,
    last_seen_at: Option<DateTime<Utc>>,
    keycloak_linked_at: Option<DateTime<Utc>>,
}

impl Keyed for Person {
    fn key(&self) -> Uuid {
        self.id
    }
}

const ROLES: &str =
    "SELECT id, user_id, role, committee, can_post_ticker, source, appointed_by, created_at,
            updated_at, updated_by
     FROM role_assignments WHERE id > $1 ORDER BY id LIMIT $2";

#[derive(FromRow, Serialize)]
#[serde(rename_all = "camelCase")]
struct RoleRow {
    id: Uuid,
    user_id: Uuid,
    role: String,
    committee: Option<String>,
    can_post_ticker: bool,
    source: String,
    appointed_by: Option<Uuid>,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
    updated_by: Option<Uuid>,
}

impl Keyed for RoleRow {
    fn key(&self) -> Uuid {
        self.id
    }
}

const AUDIT_LOG: &str =
    "SELECT id, created_at AS at, actor_id, action, subject_type, subject_id, committee, summary,
            details
     FROM audit_log WHERE id > $1 ORDER BY id LIMIT $2";

#[derive(FromRow, Serialize)]
#[serde(rename_all = "camelCase")]
struct AuditRow {
    id: Uuid,
    at: DateTime<Utc>,
    actor_id: Option<Uuid>,
    action: String,
    subject_type: String,
    subject_id: Option<String>,
    committee: Option<String>,
    summary: String,
    details: Option<Value>,
}

impl Keyed for AuditRow {
    fn key(&self) -> Uuid {
        self.id
    }
}

// ---------------------------------------------------------------------------
// Governance and the public sections

#[derive(FromRow, Serialize)]
#[serde(rename_all = "camelCase")]
struct OptOut {
    user_id: Uuid,
    committee: String,
    role: String,
    created_at: DateTime<Utc>,
}

#[derive(FromRow, Serialize)]
#[serde(rename_all = "camelCase")]
struct AdminGroupOptOut {
    user_id: Uuid,
    created_by: Option<Uuid>,
    created_at: DateTime<Utc>,
}

#[derive(FromRow, Serialize)]
#[serde(rename_all = "camelCase")]
struct Listed {
    committee: String,
    user_id: Uuid,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Governance {
    opt_outs: Vec<OptOut>,
    admin_group_opt_outs: Vec<AdminGroupOptOut>,
    heads: Vec<Listed>,
    directors: Vec<Listed>,
}

async fn governance(conn: &mut PgConnection, out: &Out) -> Result<(), BuildError> {
    let governance = Governance {
        opt_outs: sqlx::query_as(
            "SELECT user_id, committee, role, created_at FROM governance_opt_outs
             ORDER BY committee, user_id",
        )
        .fetch_all(&mut *conn)
        .await?,
        admin_group_opt_outs: sqlx::query_as(
            "SELECT user_id, created_by, created_at FROM admin_group_opt_outs ORDER BY user_id",
        )
        .fetch_all(&mut *conn)
        .await?,
        heads: sqlx::query_as(
            "SELECT committee, user_id FROM governance_heads ORDER BY committee, user_id",
        )
        .fetch_all(&mut *conn)
        .await?,
        directors: sqlx::query_as(
            "SELECT committee, user_id FROM governance_directors ORDER BY committee",
        )
        .fetch_all(&mut *conn)
        .await?,
    };
    let records = governance.opt_outs.len()
        + governance.admin_group_opt_outs.len()
        + governance.heads.len()
        + governance.directors.len();
    let mut bytes = serde_json::to_vec_pretty(&governance)?;
    bytes.push(b'\n');
    out.send(Piece::Start {
        path: files::GOVERNANCE.into(),
        kind: Kind::Data,
    })
    .await?;
    out.send(Piece::Data(Bytes::from(bytes))).await?;
    out.send(Piece::End {
        records: records as u64,
    })
    .await
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SectionRow {
    section: PublicSection,
    state: SectionState,
    follows_default: bool,
    changed_at: Option<DateTime<Utc>>,
    changed_by: Option<Uuid>,
}

async fn public_sections(
    conn: &mut PgConnection,
    state: &AppState,
    out: &Out,
) -> Result<(), BuildError> {
    let saved: Vec<(String, String, DateTime<Utc>, Option<Uuid>)> =
        sqlx::query_as("SELECT section, state, changed_at, changed_by FROM public_sections")
            .fetch_all(&mut *conn)
            .await?;
    let defaults = state.launch.defaults();
    let mut file = JsonArray::start(out, files::PUBLIC_SECTIONS, Kind::Data).await?;
    for section in PublicSection::ALL {
        let row = saved.iter().find(|(name, state, ..)| {
            name == section.slug() && SectionState::from_slug(state).is_some()
        });
        file.push(&match row {
            Some((_, state, changed_at, changed_by)) => SectionRow {
                section: *section,
                state: SectionState::from_slug(state).unwrap_or(SectionState::Hidden),
                follows_default: false,
                changed_at: Some(*changed_at),
                changed_by: *changed_by,
            },
            None => SectionRow {
                section: *section,
                state: defaults.state_of(*section),
                follows_default: true,
                changed_at: None,
                changed_by: None,
            },
        })?;
    }
    file.finish(out).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image(storage: &str, variants: Vec<i32>, bytes: i64, largest: Option<i64>) -> StoredImage {
        StoredImage {
            id: Uuid::nil(),
            content_type: "image/jpeg".into(),
            storage: storage.into(),
            variants,
            bytes,
            largest,
        }
    }

    #[test]
    fn the_largest_copy_is_measured_or_worked_out_from_its_share() {
        assert_eq!(
            image("database", vec![480, 960], 5000, Some(4000)).largest_bytes(),
            4000
        );
        // 480, 960 and 1920 pixels wide: the widest has 16 of every 21 pixels.
        assert_eq!(
            image("s3", vec![480, 960, 1920], 21_000, None).largest_bytes(),
            16_000
        );
        assert_eq!(image("s3", vec![1200], 9000, None).largest_bytes(), 9000);
        assert_eq!(image("s3", vec![], 9000, None).largest_bytes(), 9000);
    }

    #[test]
    fn images_are_named_after_their_id() {
        let id = Uuid::nil();
        assert_eq!(media_path(id, "image/jpeg"), format!("media/{id}.jpg"));
        assert_eq!(media_path(id, "image/png"), format!("media/{id}.png"));
        assert_eq!(media_path(id, "text/plain"), format!("media/{id}.bin"));
    }

    #[test]
    fn reasons_are_plain() {
        let full = BuildError::Write(std::io::Error::from(std::io::ErrorKind::StorageFull));
        assert!(full.reason().starts_with("The server ran out of room"));
        assert!(BuildError::TooLong.reason().contains("30 minutes"));
        assert!(
            BuildError::Database(sqlx::Error::PoolTimedOut)
                .reason()
                .starts_with("The database stopped answering")
        );
        assert!(
            BuildError::Stopped
                .reason()
                .starts_with("Something went wrong")
        );
    }
}
