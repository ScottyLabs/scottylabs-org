//! What visitors see: GET /api/public/projects and GET /api/public/projects/:slug. Only published projects, read from their published version.
//!
//! The list takes `committee` and `q` (see `search`), each optional. Cards and searches read each project's description once per published version (`search::read`). Searches are limited per visitor and only a few run at once.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::extract::{ConnectInfo, Path, RawQuery, State};
use axum::http::header::{ACCESS_CONTROL_ALLOW_ORIGIN, CACHE_CONTROL, RETRY_AFTER};
use axum::http::{Extensions, HeaderMap, HeaderValue};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Extension, Json, Router};
use chrono::{DateTime, Utc};
use serde::Serialize;
use sqlx::types::Json as JsonColumn;
use sqlx::{FromRow, PgExecutor};
use uuid::Uuid;

use super::doc::{ProjectDoc, ProjectKind, ProjectStatus, check_slug};
use super::search;
use crate::error::{AppError, AppResult};
use crate::launch::{self, Gate, PublicSection, Sections};
use crate::models::{Committee, ImageRef, without_direction_controls};
use crate::ratelimit::{Class, client_ip};
use crate::routes::common::{PUBLIC_CACHE, blocking, query_param};
use crate::state::AppState;

/// How long a search waits for one of the search slots before answering 503.
const SEARCH_WAIT: Duration = Duration::from_secs(2);

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/public/projects", get(list))
        .route("/public/projects/{slug}", get(detail))
}

/// A project on the Projects page and on committee pages. Mirrors `ProjectCard` in types.ts.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectCard {
    pub id: Uuid,
    pub slug: String,
    pub name: String,
    pub summary: String,
    pub excerpt: String,
    pub committee: Committee,
    pub status: ProjectStatus,
    pub kind: ProjectKind,
    pub cover: Option<ImageRef>,
    pub site_url: Option<String>,
    pub repo_url: Option<String>,
    /// For the featured card's "Watch video", which opens the project page at its video.
    pub video_url: Option<String>,
    pub featured: bool,
}

impl ProjectCard {
    /// Reads the description the first time a version is seen (see `search::read`), so callers with many cards build them off the async runtime.
    pub fn new(id: Uuid, slug: String, featured: bool, doc: &ProjectDoc) -> Self {
        Self {
            id,
            slug,
            name: doc.name.clone(),
            summary: doc.summary.clone(),
            excerpt: search::read(id, doc).excerpt.clone(),
            committee: doc.committee,
            status: doc.status,
            kind: doc.kind,
            cover: doc.cover().cloned(),
            site_url: doc.site_url.clone(),
            repo_url: doc.repo_url.clone(),
            video_url: doc.video_url.clone(),
            featured,
        }
    }
}

/// One project page. Mirrors `ProjectDetail` in types.ts. The card brings `videoUrl`.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ProjectDetail {
    #[serde(flatten)]
    card: ProjectCard,
    description: String,
    built_with: Vec<Committee>,
    media: Vec<ImageRef>,
    published_at: DateTime<Utc>,
}

#[derive(Serialize)]
struct PublicProjectsResponse {
    projects: Vec<ProjectCard>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PublicProjectResponse {
    project: Option<ProjectDetail>,
    redirect_to: Option<String>,
}

#[derive(FromRow)]
struct PublishedRow {
    id: Uuid,
    slug: String,
    featured: bool,
    published: JsonColumn<ProjectDoc>,
    published_at: Option<DateTime<Utc>>,
}

impl PublishedRow {
    fn card(&self) -> ProjectCard {
        ProjectCard::new(self.id, self.slug.clone(), self.featured, &self.published)
    }
}

const PUBLISHED_COLUMNS: &str = "id, slug, featured, published, published_at";

/// Published projects, featured first and then by name, optionally only those owned by one committee. For the Projects page and a committee page's projects block.
///
/// The committee is the published version's owner. The `committee` column follows the draft, so a project moved in an unpublished draft stays with its old committee until the move is published.
pub async fn published_cards<'e>(
    db: impl PgExecutor<'e>,
    committee: Option<Committee>,
) -> AppResult<Vec<ProjectCard>> {
    let rows = published_rows(db, committee).await?;
    cards(rows).await
}

/// Cards for `rows`, in their order, built on the blocking pool: a version read for the first time parses its description.
async fn cards(rows: Vec<PublishedRow>) -> AppResult<Vec<ProjectCard>> {
    blocking(move || rows.iter().map(PublishedRow::card).collect()).await
}

async fn published_rows<'e>(
    db: impl PgExecutor<'e>,
    committee: Option<Committee>,
) -> AppResult<Vec<PublishedRow>> {
    let rows = sqlx::query_as::<_, PublishedRow>(&format!(
        "SELECT {PUBLISHED_COLUMNS} FROM projects
         WHERE state = 'published' AND published IS NOT NULL
           AND ($1::text IS NULL OR published->>'committee' = $1)
         ORDER BY featured DESC, lower(published->>'name'), slug"
    ))
    .bind(committee)
    .fetch_all(db)
    .await?;
    Ok(rows)
}

/// The rows that match a search, in their order. Only a few searches run at once; one that waits too long for its turn answers 503.
async fn search_rows(
    state: &AppState,
    q: String,
    rows: Vec<PublishedRow>,
) -> AppResult<Vec<PublishedRow>> {
    let slot = tokio::time::timeout(SEARCH_WAIT, Arc::clone(&state.search_slots).acquire_owned())
        .await
        .map_err(|_| {
            AppError::Unavailable(
                "Many searches are running right now. Try again in a moment.".into(),
            )
        })?
        .map_err(|_| AppError::Internal(anyhow::anyhow!("the search slots were closed")))?;
    // The slot moves into the blocking task, so a visitor who leaves does not free it while the search still runs.
    blocking(move || {
        let texts: Vec<_> = rows
            .iter()
            .map(|row| search::read(row.id, &row.published))
            .collect();
        let hits = search::matches_folded(&q, texts.iter().map(|text| text.folded.as_str()));
        drop(slot);
        rows.into_iter()
            .zip(hits)
            .filter_map(|(row, hit)| hit.then_some(row))
            .collect()
    })
    .await
}

/// Public answers can be cached for a minute and read from any site, errors included.
fn public(result: AppResult<Response>) -> Response {
    let mut response = result.unwrap_or_else(IntoResponse::into_response);
    let success = response.status().is_success();
    let headers = response.headers_mut();
    if success {
        headers.insert(CACHE_CONTROL, HeaderValue::from_static(PUBLIC_CACHE));
    }
    headers.insert(ACCESS_CONTROL_ALLOW_ORIGIN, HeaderValue::from_static("*"));
    response
}

/// Whether this request may see the projects (`crate::launch`), and how its answer may be cached.
async fn projects_gate(state: &AppState, headers: &HeaderMap) -> Gate {
    launch::gate_about(
        state,
        &mut Extensions::new(),
        headers,
        Sections::of(&[PublicSection::Projects]),
    )
    .await
}

/// A public answer about projects, as [`public`] makes it, kept by nobody but the editor who asked while Projects is not live.
fn for_gate(gate: Gate, response: Response) -> Response {
    if gate.previews(PublicSection::Projects) {
        launch::private(response)
    } else {
        response
    }
}

async fn list(
    State(state): State<AppState>,
    peer: Option<Extension<ConnectInfo<SocketAddr>>>,
    headers: HeaderMap,
    RawQuery(query): RawQuery,
) -> Response {
    let gate = projects_gate(&state, &headers).await;
    if !gate.shows(PublicSection::Projects) {
        return launch::not_public();
    }
    let query = query.as_deref();
    if query_param(query, "q").is_some() {
        // Each visitor gets a number of searches a minute (`ratelimit::Class::Search`); the list itself is not limited.
        let peer = peer.map(|Extension(ConnectInfo(peer))| peer.ip());
        let client = client_ip(peer, &headers, state.config.binds_loopback());
        if let Err(wait) = state.limits.check(Class::Search, client, Instant::now()) {
            let mut response = public(Err(AppError::RateLimited));
            response
                .headers_mut()
                .insert(RETRY_AFTER, HeaderValue::from(wait.as_secs().max(1)));
            return for_gate(gate, response);
        }
    }
    for_gate(gate, public(list_projects(&state, query).await))
}

async fn list_projects(state: &AppState, query: Option<&str>) -> AppResult<Response> {
    let committee =
        match query_param(query, "committee") {
            None => None,
            Some(slug) => Some(Committee::from_slug(&slug).ok_or_else(|| {
                AppError::field("committee", "Choose one of the seven committees.")
            })?),
        };
    let q = query_param(query, "q").map(|q| search::capped(&q));
    let mut rows = published_rows(&state.db, committee).await?;
    if let Some(q) = q {
        rows = search_rows(state, q, rows).await?;
    }
    let projects = cards(rows).await?;
    Ok(Json(PublicProjectsResponse { projects }).into_response())
}

async fn detail(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(slug): Path<String>,
) -> Response {
    let gate = projects_gate(&state, &headers).await;
    if !gate.shows(PublicSection::Projects) {
        return launch::not_public();
    }
    for_gate(gate, public(project_page(&state, &slug).await))
}

async fn project_page(state: &AppState, raw_slug: &str) -> AppResult<Response> {
    let not_found = || AppError::NotFound("There is no project at that address.".into());
    let slug = check_slug(raw_slug).map_err(|_| not_found())?;
    if slug != raw_slug {
        return Err(not_found());
    }
    let row = sqlx::query_as::<_, PublishedRow>(&format!(
        "SELECT {PUBLISHED_COLUMNS} FROM projects
         WHERE slug = $1 AND state = 'published' AND published IS NOT NULL"
    ))
    .bind(&slug)
    .fetch_optional(&state.db)
    .await?;
    if let Some(row) = row {
        let doc = &row.published;
        let body = PublicProjectResponse {
            project: Some(ProjectDetail {
                card: row.card(),
                // Saving refuses bidirectional controls in a description; a stored published version that holds some is sent without them.
                description: without_direction_controls(&doc.description),
                built_with: doc.built_with.clone(),
                media: doc.media.iter().cloned().map(ImageRef::readable).collect(),
                published_at: row.published_at.unwrap_or_else(Utc::now),
            }),
            redirect_to: None,
        };
        return Ok(Json(body).into_response());
    }
    let moved: Option<String> = sqlx::query_scalar(
        "SELECT p.slug FROM project_slug_redirects r JOIN projects p ON p.id = r.project_id
         WHERE r.old_slug = $1 AND p.state = 'published' AND p.published IS NOT NULL",
    )
    .bind(&slug)
    .fetch_optional(&state.db)
    .await?;
    match moved {
        Some(new_slug) => Ok(Json(PublicProjectResponse {
            project: None,
            redirect_to: Some(format!("/projects/{new_slug}/")),
        })
        .into_response()),
        None => Err(not_found()),
    }
}
