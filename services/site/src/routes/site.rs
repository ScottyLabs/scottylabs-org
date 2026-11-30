//! The portal's Public site screen: which sections of the public site visitors see (`crate::launch`). Anyone in the portal can read the switches; only admins change them.
//!
//! - GET `/api/site/sections`: every section's state, whether it still follows the default, who changed it and when, and how ready it is.
//! - PUT `/api/site/sections/:section` with `{ "state": "live" | "hidden" }`: admins. Audited with the state before and after. The change applies in this process at once (the service's last good public answers are dropped too) and in any other within seconds.

#[cfg(test)]
mod tests;

use axum::extract::{Path, State};
use axum::routing::{get, put};
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{FromRow, PgConnection};
use uuid::Uuid;

use super::announcements::MAX_LIVE;
use crate::audit::{self, subject};
use crate::auth::{PortalViewer, Viewer};
use crate::error::{AppError, AppResult};
use crate::json::Json as JsonBody;
use crate::launch::{self, PublicSection, SectionState, Sections};
use crate::models::{Committee, PersonRef};
use crate::permissions;
use crate::state::AppState;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/site/sections", get(list))
        .route("/site/sections/{section}", put(update))
}

/// Mirrors `PublicSectionsResponse` in types.ts.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SectionsResponse {
    sections: Vec<SectionStatus>,
    /// Whether the viewer may make sections live or hide them.
    can_change: bool,
}

/// Mirrors `PublicSectionStatus` in types.ts.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SectionStatus {
    section: PublicSection,
    state: SectionState,
    /// Nobody has saved a state yet, so it follows the deployment's default.
    is_default: bool,
    changed_at: Option<DateTime<Utc>>,
    changed_by: Option<PersonRef>,
    readiness: Readiness,
}

/// How much the section has to show: published projects, published committee pages of seven, or live announcements of the six slots.
#[derive(Serialize)]
struct Readiness {
    count: i64,
    total: Option<i64>,
}

#[derive(Deserialize)]
struct SectionInput {
    state: SectionState,
}

#[derive(FromRow)]
struct SavedRow {
    section: String,
    state: String,
    changed_at: DateTime<Utc>,
    changed_by_id: Option<Uuid>,
    changed_by_andrew_id: Option<String>,
    changed_by_name: Option<String>,
}

#[derive(FromRow)]
struct Counts {
    projects: i64,
    committees: i64,
    ticker: i64,
}

async fn list(
    State(state): State<AppState>,
    viewer: PortalViewer,
) -> AppResult<Json<SectionsResponse>> {
    let mut conn = state.db.acquire().await?;
    Ok(Json(statuses(&mut conn, &state, &viewer).await?))
}

fn not_allowed() -> AppError {
    AppError::Forbidden("Only admins choose what the public site shows.".into())
}

async fn update(
    State(state): State<AppState>,
    viewer: PortalViewer,
    Path(raw): Path<String>,
    JsonBody(input): JsonBody<SectionInput>,
) -> AppResult<Json<SectionsResponse>> {
    let section = PublicSection::from_slug(&raw)
        .ok_or_else(|| AppError::not_found("section of the public site"))?;
    if !permissions::can_change_public_sections(&viewer) {
        return Err(not_allowed());
    }
    let defaults = state.launch.defaults();
    let mut tx = state.db.begin().await?;
    let viewer = permissions::recheck(&mut tx, &viewer).await?;
    if !permissions::can_change_public_sections(&viewer) {
        return Err(not_allowed());
    }
    // Two admins changing the switches at once take turns, so each entry's "before" is what it replaced.
    sqlx::query("SELECT pg_advisory_xact_lock(hashtext('public_sections'))")
        .execute(&mut *tx)
        .await?;
    let saved: Option<String> =
        sqlx::query_scalar("SELECT state FROM public_sections WHERE section = $1")
            .bind(section)
            .fetch_optional(&mut *tx)
            .await?;
    let saved = saved.as_deref().and_then(SectionState::from_slug);
    if saved != Some(input.state) {
        let before = saved.unwrap_or(defaults.state_of(section));
        sqlx::query(
            "INSERT INTO public_sections (section, state, changed_at, changed_by)
             VALUES ($1, $2, now(), $3)
             ON CONFLICT (section) DO UPDATE
             SET state = EXCLUDED.state, changed_at = EXCLUDED.changed_at, changed_by = EXCLUDED.changed_by",
        )
        .bind(section)
        .bind(input.state)
        .bind(viewer.user_id)
        .execute(&mut *tx)
        .await?;
        let (action, summary) = match input.state {
            SectionState::Live => (
                "public_section.live",
                format!("Made {} live on the public site", section.label()),
            ),
            SectionState::Hidden => (
                "public_section.hide",
                format!("Hid {} from the public site", section.label()),
            ),
        };
        audit::record_details(
            &mut tx,
            audit::Entry {
                actor: Some(viewer.user_id),
                action,
                subject_type: subject::PUBLIC_SECTION,
                subject_id: Some(section.slug().to_owned()),
                committee: None,
                summary,
            },
            audit::change(
                json!({ "state": before, "default": saved.is_none() }),
                json!({ "state": input.state, "default": false }),
            ),
        )
        .await?;
    }
    let live = launch::read_live(&mut *tx, defaults).await?;
    tx.commit().await?;
    // Here at once; other processes read it again within seconds. The last good copies may hold answers from before the change: the middleware drops them after every successful write, and so does this, in case that list ever leaves this path out.
    state.launch.set(live);
    state.last_good.clear();
    let mut conn = state.db.acquire().await?;
    Ok(Json(statuses(&mut conn, &state, &viewer).await?))
}

/// Every section's state as the viewer may see it.
async fn statuses(
    conn: &mut PgConnection,
    state: &AppState,
    viewer: &Viewer,
) -> AppResult<SectionsResponse> {
    let saved = sqlx::query_as::<_, SavedRow>(
        "SELECT s.section, s.state, s.changed_at,
                u.id AS changed_by_id, u.andrew_id AS changed_by_andrew_id, u.name AS changed_by_name
         FROM public_sections s LEFT JOIN users u ON u.id = s.changed_by",
    )
    .fetch_all(&mut *conn)
    .await?;
    let counts = sqlx::query_as::<_, Counts>(
        "SELECT
             (SELECT count(*) FROM projects
              WHERE state = 'published' AND published IS NOT NULL) AS projects,
             (SELECT count(*) FROM committee_pages WHERE published IS NOT NULL) AS committees,
             (SELECT count(*) FROM announcements
              WHERE state = 'live' AND ended_at IS NULL AND starts_at <= now() AND expires_at > now())
                 AS ticker",
    )
    .fetch_one(&mut *conn)
    .await?;
    let defaults: Sections = state.launch.defaults();
    let sections = PublicSection::ALL
        .iter()
        .map(|section| {
            let row = saved
                .iter()
                .find(|row| row.section == section.slug())
                .filter(|row| SectionState::from_slug(&row.state).is_some());
            let state = row
                .and_then(|row| SectionState::from_slug(&row.state))
                .unwrap_or(defaults.state_of(*section));
            let changed_by = row.and_then(|row| {
                Some(PersonRef::new(
                    row.changed_by_id?,
                    row.changed_by_andrew_id.clone()?,
                    row.changed_by_name.clone().unwrap_or_default(),
                ))
            });
            SectionStatus {
                section: *section,
                state,
                is_default: row.is_none(),
                changed_at: row.map(|row| row.changed_at),
                changed_by,
                readiness: readiness(*section, &counts),
            }
        })
        .collect();
    Ok(SectionsResponse {
        sections,
        can_change: permissions::can_change_public_sections(viewer),
    })
}

fn readiness(section: PublicSection, counts: &Counts) -> Readiness {
    match section {
        PublicSection::Projects => Readiness {
            count: counts.projects,
            total: None,
        },
        PublicSection::Committees => Readiness {
            count: counts.committees,
            total: i64::try_from(Committee::ALL.len()).ok(),
        },
        PublicSection::Ticker => Readiness {
            count: counts.ticker,
            total: Some(MAX_LIVE),
        },
    }
}
