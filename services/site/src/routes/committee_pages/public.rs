//! What visitors see: the Committees index and one page per committee, from published versions only.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::header::{ACCESS_CONTROL_ALLOW_ORIGIN, CACHE_CONTROL};
use axum::http::{Extensions, HeaderMap, HeaderValue};
use axum::response::{IntoResponse, Response};
use chrono::{DateTime, Utc};
use serde::Serialize;

use super::{PageRow, all_pages, committee_from_slug, one_page, published_for_reading};
use crate::blocks::{Block, CommitteePageDoc, CommitteeSettings};
use crate::error::{AppError, AppResult};
use crate::launch::{self, PublicSection, Sections};
use crate::models::{Committee, ImageRef};
use crate::routes::projects::public::{ProjectCard, published_cards};
use crate::state::AppState;

/// Mirrors `CommitteeSummary` in types.ts.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CommitteeSummary {
    #[serde(flatten)]
    settings: CommitteeSettings,
    slug: Committee,
    name: String,
    color: String,
    tint: String,
    tagline: String,
    cover: Option<ImageRef>,
}

impl CommitteeSummary {
    fn new(row: &PageRow, published: &CommitteePageDoc) -> Self {
        let cover = published.cover();
        Self {
            settings: published.settings.clone(),
            slug: row.committee,
            name: row.name.clone(),
            color: row.color.clone(),
            tint: row.tint.clone(),
            tagline: cover.map(|c| c.tagline.clone()).unwrap_or_default(),
            cover: cover.and_then(|c| c.image.clone()),
        }
    }
}

#[derive(Serialize)]
struct PublicCommitteesResponse {
    committees: Vec<CommitteeSummary>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PublicCommitteePageResponse {
    committee: CommitteeSummary,
    blocks: Vec<Block>,
    projects: Vec<ProjectCard>,
    published_at: Option<DateTime<Utc>>,
}

/// Cached briefly by browsers and the CDN, so a publish shows within about a minute, and readable from any site. While the service fails, caches may keep serving it for a day, and the service serves its last good copy (`crate::last_good`).
fn public_json(body: impl Serialize) -> Response {
    let mut response = Json(body).into_response();
    let headers = response.headers_mut();
    headers.insert(
        CACHE_CONTROL,
        HeaderValue::from_static(crate::routes::common::PUBLIC_CACHE),
    );
    headers.insert(ACCESS_CONTROL_ALLOW_ORIGIN, HeaderValue::from_static("*"));
    response
}

/// GET /api/public/committees: every committee with a published page, in the site's order. While Committees is not live (`crate::launch`), a 404 for visitors.
pub(super) async fn list(State(state): State<AppState>, headers: HeaderMap) -> AppResult<Response> {
    let gate = launch::gate_about(
        &state,
        &mut Extensions::new(),
        &headers,
        Sections::of(&[PublicSection::Committees]),
    )
    .await;
    if !gate.shows(PublicSection::Committees) {
        return Ok(launch::not_public());
    }
    let committees = all_pages(&state.db)
        .await?
        .iter()
        .filter_map(|row| {
            row.published
                .as_ref()
                .map(|published| CommitteeSummary::new(row, &published.0))
        })
        .collect();
    let response = public_json(PublicCommitteesResponse { committees });
    Ok(if gate.previews(PublicSection::Committees) {
        launch::private(response)
    } else {
        response
    })
}

/// GET /api/public/committees/:slug: the published blocks and the committee's published projects, the same cards as the Projects page. 404 until the page is published, and for visitors while Committees is not live (`crate::launch`).
///
/// While Projects is not live, visitors get the page without its projects, so the page leaves out its projects block instead of linking to project pages they cannot open; that answer is cached like any other, apart from people signed in to the portal (`Vary: Cookie`), who get the projects in an answer nobody else keeps.
pub(super) async fn page(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(slug): Path<String>,
) -> AppResult<Response> {
    let gate = launch::gate_about(
        &state,
        &mut Extensions::new(),
        &headers,
        Sections::of(&[PublicSection::Committees, PublicSection::Projects]),
    )
    .await;
    if !gate.shows(PublicSection::Committees) {
        return Ok(launch::not_public());
    }
    let committee = committee_from_slug(&slug)?;
    let mut conn = state.db.acquire().await?;
    let row = one_page(&mut conn, committee).await?;
    let Some(published) = row.published.as_ref().map(|json| &json.0) else {
        return Err(AppError::not_found("committee page"));
    };
    let projects = if gate.shows(PublicSection::Projects) {
        published_cards(&mut *conn, Some(committee)).await?
    } else {
        Vec::new()
    };
    drop(conn);
    let blocks = published_for_reading(committee, published.clone())
        .await?
        .blocks;
    let response = public_json(PublicCommitteePageResponse {
        committee: CommitteeSummary::new(&row, published),
        blocks,
        projects,
        published_at: row.published_at,
    });
    Ok(
        if gate.previews(PublicSection::Committees) || gate.previews(PublicSection::Projects) {
            launch::private(response)
        } else if !gate.live.contains(PublicSection::Projects) {
            launch::vary(response)
        } else {
            response
        },
    )
}
