//! Launch switches: which of the new public sections visitors see. The team collects content in the portal before the public sees it, and an admin makes each section live on the portal's Public site screen (`routes::site`), without a redeploy.
//!
//! - Projects: the Projects page and every project page (`/projects/...`), and `GET /api/public/projects*`.
//! - Committees: the Committees page and the committee pages (`/committees/...`), and `GET /api/public/committees*`.
//! - Ticker: the news ticker under the home page hero, and `GET /api/public/ticker`. While it is hidden the home page shows the events strip from before the portal.
//!
//! A section nobody has saved a state for follows the default: `PUBLIC_SECTIONS` when set ([`default_sections`]), otherwise live in local development and on `*.scottylabs.net` previews and hidden everywhere else, production included. A saved state always wins.
//!
//! The service enforces the switches. Visitors who are not signed in to the portal (no session, or a session without a role) get the normal 404 page for a hidden section's pages, and its public API answers 404 (the ticker: an empty list). People signed in to the portal see everything, as visitors will once it is live, and the pages say what is not public yet. Every HTML page carries the state on its `<html>` element ([`mark_page`]), which the site's CSS and `src/lib/site/sections.ts` read before the first paint, so nothing flashes and no inline script is needed.
//!
//! Caching: every answer about a hidden section (the 404s, the empty ticker, an editor's preview) is `private, no-store` ([`private`]), so no browser or CDN keeps it and a flip reaches everyone at once. Other answers keep their cache rules and add `Vary: Cookie` while any section is hidden ([`vary`]). The service's last good copies never keep a private answer (`crate::last_good`), and a flip clears them.

use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use anyhow::bail;
use axum::http::header::{ACCESS_CONTROL_ALLOW_ORIGIN, CACHE_CONTROL, VARY};
use axum::http::{Extensions, HeaderMap, HeaderName, HeaderValue};
use axum::response::{IntoResponse, Response};
use sqlx::PgExecutor;
use url::Url;

use crate::auth::extract::current_viewer;
use crate::auth::session;
use crate::config::may_use_shared_relay;
use crate::error::AppError;
use crate::models::text_enum;
use crate::permissions;
use crate::state::AppState;

text_enum!(
    /// A part of the public site that an admin makes live from the portal.
    PublicSection {
        Projects => "projects",
        Committees => "committees",
        Ticker => "ticker",
    }
);

text_enum!(
    /// Whether visitors see a public section.
    SectionState {
        Live => "live",
        Hidden => "hidden",
    }
);

impl PublicSection {
    /// The section whose pages are at `path`: `/projects` and everything under it, or `/committees` and everything under it. The ticker has no pages of its own; the home page is always public.
    pub fn of_page(path: &str) -> Option<Self> {
        [Self::Projects, Self::Committees]
            .into_iter()
            .find(|section| {
                let base = match section {
                    Self::Projects => "/projects",
                    _ => "/committees",
                };
                path.strip_prefix(base)
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
            })
    }

    /// How activity summaries name it, mid-sentence.
    pub fn label(self) -> &'static str {
        match self {
            Self::Projects => "Projects",
            Self::Committees => "Committees",
            Self::Ticker => "the ticker",
        }
    }

    fn bit(self) -> u8 {
        match self {
            Self::Projects => 1,
            Self::Committees => 2,
            Self::Ticker => 4,
        }
    }
}

/// A set of public sections, such as the live ones.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sections(u8);

impl Sections {
    pub const NONE: Self = Self(0);
    pub const ALL: Self = Self(7);

    pub fn of(sections: &[PublicSection]) -> Self {
        sections
            .iter()
            .fold(Self::NONE, |set, section| set.with(*section))
    }

    pub fn contains(self, section: PublicSection) -> bool {
        self.0 & section.bit() != 0
    }

    pub fn with(self, section: PublicSection) -> Self {
        Self(self.0 | section.bit())
    }

    pub fn without(self, section: PublicSection) -> Self {
        Self(self.0 & !section.bit())
    }

    pub fn is_all(self) -> bool {
        self == Self::ALL
    }

    /// With `section` set to `state`.
    pub fn set(self, section: PublicSection, state: SectionState) -> Self {
        match state {
            SectionState::Live => self.with(section),
            SectionState::Hidden => self.without(section),
        }
    }

    pub fn state_of(self, section: PublicSection) -> SectionState {
        if self.contains(section) {
            SectionState::Live
        } else {
            SectionState::Hidden
        }
    }

    pub fn iter(self) -> impl Iterator<Item = PublicSection> {
        PublicSection::ALL
            .iter()
            .copied()
            .filter(move |section| self.contains(*section))
    }

    /// The sections' names separated by spaces, such as `projects ticker`, for [`LIVE_ATTRIBUTE`] (CSS matches words with `~=`).
    pub fn words(self) -> String {
        self.iter()
            .map(PublicSection::slug)
            .collect::<Vec<_>>()
            .join(" ")
    }
}

/// `PUBLIC_SECTIONS`, the sections that are live before an admin saves a state: their names separated by commas or spaces (`projects,committees,ticker`), `all`, or `none`. Unset, everything is live in local development and on `*.scottylabs.net` previews and staging, so they show everything, and hidden on every other host, production included, so a deploy never shows a section before an admin makes it live.
pub fn default_sections(setting: Option<&str>, app_url: &Url) -> anyhow::Result<Sections> {
    let Some(setting) = setting else {
        return Ok(if may_use_shared_relay(app_url) {
            Sections::ALL
        } else {
            Sections::NONE
        });
    };
    let mut live = Sections::NONE;
    for word in setting
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|word| !word.is_empty())
    {
        let word = word.to_ascii_lowercase();
        match word.as_str() {
            "all" => live = Sections::ALL,
            "none" => {}
            name => match PublicSection::from_slug(name) {
                Some(section) => live = live.with(section),
                None => bail!(
                    "PUBLIC_SECTIONS names {name:?}, which is not a section of the public site. List projects, committees or ticker, separated by commas, or write all or none"
                ),
            },
        }
    }
    Ok(live)
}

/// The sections live once the saved states are applied to `defaults`. Rows naming a section this release does not know (a newer release's, after a rollback) are skipped.
pub fn apply(defaults: Sections, saved: &[(String, String)]) -> Sections {
    saved.iter().fold(defaults, |live, (section, state)| {
        match (
            PublicSection::from_slug(section),
            SectionState::from_slug(state),
        ) {
            (Some(section), Some(state)) => live.set(section, state),
            _ => live,
        }
    })
}

/// The live sections, from the saved states and `defaults`.
pub async fn read_live<'e>(
    db: impl PgExecutor<'e>,
    defaults: Sections,
) -> Result<Sections, sqlx::Error> {
    let saved = sqlx::query_as::<_, (String, String)>("SELECT section, state FROM public_sections")
        .fetch_all(db)
        .await?;
    Ok(apply(defaults, &saved))
}

// ---------------------------------------------------------------------------
// The switches as this process knows them

/// How long the service answers from the switches it read before reading them again. A change saved in this process applies at once; another process sees it within this.
#[cfg(not(test))]
const RECHECK: Duration = Duration::from_secs(5);
/// Shorter in tests, so they can show a change made elsewhere arriving.
#[cfg(test)]
const RECHECK: Duration = Duration::from_millis(300);
/// How long one read may take before requests go on with what the service knew.
const READ_LIMIT: Duration = Duration::from_secs(1);

/// The switches, read from the database at most every [`RECHECK`] and kept in memory, so serving a page costs no query. One read runs at a time.
pub struct Switches {
    defaults: Sections,
    known: Mutex<Known>,
    reading: tokio::sync::Mutex<()>,
}

#[derive(Clone, Copy, Default)]
struct Known {
    /// From the last read that worked.
    live: Option<Sections>,
    /// When a read was last tried, whether or not it worked.
    tried: Option<Instant>,
}

impl Switches {
    pub fn new(defaults: Sections) -> Self {
        Self {
            defaults,
            known: Mutex::default(),
            reading: tokio::sync::Mutex::new(()),
        }
    }

    pub fn defaults(&self) -> Sections {
        self.defaults
    }

    fn lock(&self) -> MutexGuard<'_, Known> {
        self.known.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// What the service knows now: the last read, or the defaults before the first one worked.
    fn known(&self) -> Sections {
        self.lock().live.unwrap_or(self.defaults)
    }

    /// [`Switches::known`], while it is recent enough to answer from.
    fn fresh(&self) -> Option<Sections> {
        let known = *self.lock();
        let recent = known.tried.is_some_and(|at| at.elapsed() < RECHECK);
        recent.then(|| known.live.unwrap_or(self.defaults))
    }

    /// The live sections. While the database is not ready, or a read fails, the last state read, or the defaults before the first read worked: a restart during an outage starts from the deployment's defaults, and a running service keeps what it knew.
    pub async fn live(&self, db: &sqlx::PgPool, ready: bool) -> Sections {
        if let Some(live) = self.fresh() {
            return live;
        }
        if !ready {
            return self.known();
        }
        // One read at a time. Requests that already have an answer go on with it; the first ones after startup wait for the read, so none of them answers from the defaults while a saved state says otherwise.
        let _reading = match self.reading.try_lock() {
            Ok(guard) => guard,
            Err(_) => {
                if let Some(live) = self.lock().live {
                    return live;
                }
                self.reading.lock().await
            }
        };
        if let Some(live) = self.fresh() {
            return live;
        }
        let read = tokio::time::timeout(READ_LIMIT, read_live(db, self.defaults)).await;
        let mut known = self.lock();
        known.tried = Some(Instant::now());
        match read {
            Ok(Ok(live)) => {
                known.live = Some(live);
                live
            }
            Ok(Err(error)) => {
                tracing::warn!(error = %error, "could not read the public site's launch switches; using the last ones known");
                known.live.unwrap_or(self.defaults)
            }
            Err(_) => {
                tracing::warn!(
                    "reading the public site's launch switches took too long; using the last ones known"
                );
                known.live.unwrap_or(self.defaults)
            }
        }
    }

    /// After a change was saved in this process, so it applies here at once.
    pub fn set(&self, live: Sections) {
        let mut known = self.lock();
        known.live = Some(live);
        known.tried = Some(Instant::now());
    }
}

// ---------------------------------------------------------------------------
// Who is asking

/// Who is asking, as far as the switches go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Visitor {
    /// Not signed in, or signed in without a role.
    Public,
    /// Signed in to the portal: sees the hidden sections.
    Editor,
    /// An admin, who can also make them live.
    Admin,
}

/// The switches for one request, and who is asking.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Gate {
    pub live: Sections,
    pub visitor: Visitor,
}

impl Gate {
    /// Whether this request may see `section`: it is live, or the visitor is signed in to the portal.
    pub fn shows(&self, section: PublicSection) -> bool {
        self.live.contains(section) || self.visitor != Visitor::Public
    }

    /// Whether `section` is shown only because the visitor is signed in to the portal.
    pub fn previews(&self, section: PublicSection) -> bool {
        !self.live.contains(section) && self.visitor != Visitor::Public
    }

    /// Whether some section is hidden, so pages and public answers can depend on who asks.
    pub fn varies(&self) -> bool {
        !self.live.is_all()
    }
}

/// The switches and the visitor for a page, whose `<html>` element names both ([`mark_page`]).
pub async fn gate(state: &AppState, extensions: &mut Extensions, headers: &HeaderMap) -> Gate {
    gate_about(state, extensions, headers, Sections::ALL).await
}

/// The switches and the visitor for an answer about the sections in `about`. It looks for a session only while one of them is hidden. A session it cannot check (the database is not ready, or fails) counts as a visitor's, so a hidden section stays hidden.
pub async fn gate_about(
    state: &AppState,
    extensions: &mut Extensions,
    headers: &HeaderMap,
    about: Sections,
) -> Gate {
    let ready = state.database.is_ready();
    let live = state.launch.live(&state.db, ready).await;
    let hidden = about.iter().any(|section| !live.contains(section));
    if !hidden || !ready || session::token_from_headers(headers, &state.config).is_none() {
        return Gate {
            live,
            visitor: Visitor::Public,
        };
    }
    let visitor = match current_viewer(extensions, headers, state).await {
        Ok(Some(viewer)) if permissions::can_change_public_sections(&viewer) => Visitor::Admin,
        Ok(Some(viewer)) if permissions::can_preview_hidden_sections(&viewer) => Visitor::Editor,
        Ok(_) => Visitor::Public,
        Err(error) => {
            tracing::warn!(error = %error, "could not check a session for the public site's hidden sections; answering as for a visitor");
            Visitor::Public
        }
    };
    Gate { live, visitor }
}

// ---------------------------------------------------------------------------
// Answers

/// `Cache-Control` of every answer about a hidden section.
pub const PRIVATE: &str = "private, no-store";
const X_ROBOTS_TAG: HeaderName = HeaderName::from_static("x-robots-tag");

/// An answer about a hidden section: an editor's preview, or a visitor's 404 or empty answer. No browser or CDN keeps it, so a flip reaches everyone at once and nobody gets another person's answer from a cache.
pub fn private(mut response: Response) -> Response {
    response
        .headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static(PRIVATE));
    vary(response)
}

/// While a section is hidden, what pages and public answers hold depends on the session cookie. Caches that keep them must tell the two apart.
pub fn vary(mut response: Response) -> Response {
    let headers = response.headers_mut();
    let named = headers
        .get_all(VARY)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .any(|name| name.trim().eq_ignore_ascii_case("cookie") || name.trim() == "*");
    if !named {
        headers.append(VARY, HeaderValue::from_static("Cookie"));
    }
    response
}

/// A hidden page shown to someone signed in to the portal: search engines may not index it.
pub fn noindex(mut response: Response) -> Response {
    response
        .headers_mut()
        .insert(X_ROBOTS_TAG, HeaderValue::from_static("noindex"));
    response
}

/// What a visitor gets from a hidden section's public endpoint: the API's usual 404, readable from any site like the other public answers, and never cached.
pub fn not_public() -> Response {
    let mut response =
        AppError::NotFound("There is nothing at that address yet.".into()).into_response();
    response
        .headers_mut()
        .insert(ACCESS_CONTROL_ALLOW_ORIGIN, HeaderValue::from_static("*"));
    private(response)
}

// ---------------------------------------------------------------------------
// The state on every page

/// The live sections, on every HTML page's `<html>` element.
pub const LIVE_ATTRIBUTE: &str = "data-sl-live";
/// `admin` or `editor` for someone signed in to the portal while a section is hidden: they see it, with a note that it is not public yet.
pub const VIEWER_ATTRIBUTE: &str = "data-sl-viewer";

/// The page with the switches on its `<html>` element, such as `<html lang="en" data-sl-live="projects ticker" data-sl-viewer="admin">`. The page is the same for everyone otherwise, so the site's CSS and `src/lib/site/sections.ts` decide from these what to show before the first paint. A page without an `<html>` start tag is returned as it is.
pub fn mark_page(html: &str, gate: &Gate) -> String {
    let Some(at) = html_tag_name_end(html) else {
        return html.to_owned();
    };
    let mut attributes = format!(" {LIVE_ATTRIBUTE}=\"{}\"", gate.live.words());
    let viewer = match gate.visitor {
        Visitor::Admin => Some("admin"),
        Visitor::Editor => Some("editor"),
        Visitor::Public => None,
    };
    if let Some(viewer) = viewer.filter(|_| gate.varies()) {
        attributes.push_str(&format!(" {VIEWER_ATTRIBUTE}=\"{viewer}\""));
    }
    format!("{}{attributes}{}", &html[..at], &html[at..])
}

/// Where the first `<html` start tag's name ends, ignoring case.
fn html_tag_name_end(html: &str) -> Option<usize> {
    let lower = html.to_ascii_lowercase();
    let mut from = 0;
    while let Some(found) = lower[from..].find("<html") {
        let end = from + found + "<html".len();
        if lower[end..].starts_with(|c: char| c == '>' || c == '/' || c.is_ascii_whitespace()) {
            return Some(end);
        }
        from = end;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(text: &str) -> Url {
        Url::parse(text).unwrap()
    }

    #[test]
    fn sections_are_a_set() {
        let live = Sections::NONE
            .with(PublicSection::Ticker)
            .with(PublicSection::Projects);
        assert!(live.contains(PublicSection::Projects));
        assert!(!live.contains(PublicSection::Committees));
        assert_eq!(live.words(), "projects ticker");
        assert_eq!(live.without(PublicSection::Projects).words(), "ticker");
        assert!(Sections::ALL.is_all());
        assert_eq!(Sections::NONE.words(), "");
        assert_eq!(
            Sections::ALL.set(PublicSection::Committees, SectionState::Hidden),
            Sections::NONE
                .with(PublicSection::Projects)
                .with(PublicSection::Ticker)
        );
        assert_eq!(live.state_of(PublicSection::Ticker), SectionState::Live);
        assert_eq!(
            live.state_of(PublicSection::Committees),
            SectionState::Hidden
        );
    }

    #[test]
    fn pages_belong_to_their_section() {
        for (path, section) in [
            ("/projects", Some(PublicSection::Projects)),
            ("/projects/", Some(PublicSection::Projects)),
            ("/projects/nova/", Some(PublicSection::Projects)),
            ("/projects/index.html", Some(PublicSection::Projects)),
            ("/committees/", Some(PublicSection::Committees)),
            ("/committees/tech/", Some(PublicSection::Committees)),
            ("/", None),
            ("/projectsx/", None),
            ("/team/", None),
            ("/portal/projects/", None),
        ] {
            assert_eq!(PublicSection::of_page(path), section, "{path}");
        }
    }

    #[test]
    fn defaults_follow_the_setting_then_the_host() {
        let production = url("https://scottylabs.org");
        let preview = url("https://scottylabs-org-site-pr-3.scottylabs.net");
        let local = url("http://localhost:5173");
        assert_eq!(default_sections(None, &production).unwrap(), Sections::NONE);
        assert_eq!(
            default_sections(None, &url("https://www.scottylabs.org")).unwrap(),
            Sections::NONE
        );
        // Any other host is treated as production.
        assert_eq!(
            default_sections(None, &url("https://example.org")).unwrap(),
            Sections::NONE
        );
        assert_eq!(default_sections(None, &preview).unwrap(), Sections::ALL);
        assert_eq!(default_sections(None, &local).unwrap(), Sections::ALL);
        assert_eq!(
            default_sections(None, &url("http://127.0.0.1:8080")).unwrap(),
            Sections::ALL
        );

        assert_eq!(
            default_sections(Some("projects, Ticker"), &production).unwrap(),
            Sections::NONE
                .with(PublicSection::Projects)
                .with(PublicSection::Ticker)
        );
        assert_eq!(
            default_sections(Some("all"), &production).unwrap(),
            Sections::ALL
        );
        assert_eq!(
            default_sections(Some("none"), &local).unwrap(),
            Sections::NONE
        );
        let error = default_sections(Some("projects,news"), &production)
            .unwrap_err()
            .to_string();
        assert!(error.contains("\"news\""), "{error}");
    }

    #[test]
    fn saved_states_win_over_the_defaults() {
        let saved = vec![
            ("projects".to_owned(), "live".to_owned()),
            ("ticker".to_owned(), "hidden".to_owned()),
            // A newer release's section, after a rollback.
            ("events".to_owned(), "live".to_owned()),
        ];
        assert_eq!(
            apply(Sections::NONE, &saved),
            Sections::NONE.with(PublicSection::Projects)
        );
        assert_eq!(
            apply(Sections::ALL, &saved),
            Sections::ALL.without(PublicSection::Ticker)
        );
    }

    #[test]
    fn editors_see_hidden_sections_and_visitors_do_not() {
        let live = Sections::NONE.with(PublicSection::Ticker);
        let visitor = Gate {
            live,
            visitor: Visitor::Public,
        };
        let editor = Gate {
            live,
            visitor: Visitor::Editor,
        };
        assert!(visitor.shows(PublicSection::Ticker));
        assert!(!visitor.shows(PublicSection::Projects));
        assert!(!visitor.previews(PublicSection::Projects));
        assert!(editor.shows(PublicSection::Projects));
        assert!(editor.previews(PublicSection::Projects));
        assert!(!editor.previews(PublicSection::Ticker));
        assert!(editor.varies());
        assert!(
            !Gate {
                live: Sections::ALL,
                visitor: Visitor::Public
            }
            .varies()
        );
    }

    #[test]
    fn pages_carry_the_state_on_their_html_element() {
        let page = "<!doctype html>\n<HTML lang=\"en\">\n<head></head><body></body></html>";
        let visitor = Gate {
            live: Sections::NONE.with(PublicSection::Ticker),
            visitor: Visitor::Public,
        };
        assert_eq!(
            mark_page(page, &visitor),
            "<!doctype html>\n<HTML data-sl-live=\"ticker\" lang=\"en\">\n<head></head><body></body></html>"
        );
        let admin = Gate {
            visitor: Visitor::Admin,
            ..visitor
        };
        assert!(
            mark_page(page, &admin)
                .contains("<HTML data-sl-live=\"ticker\" data-sl-viewer=\"admin\" lang=\"en\">")
        );
        // With everything live, editors get the same page as everyone else.
        let all = Gate {
            live: Sections::ALL,
            visitor: Visitor::Editor,
        };
        assert!(mark_page("<html>", &all) == "<html data-sl-live=\"projects committees ticker\">");
        // Only the element itself: not <htmlx>, and nothing without one.
        assert_eq!(
            mark_page("<htmlx><html>", &visitor),
            "<htmlx><html data-sl-live=\"ticker\">"
        );
        assert_eq!(
            mark_page("<p>no element</p>", &visitor),
            "<p>no element</p>"
        );
    }

    #[test]
    fn private_answers_vary_by_cookie_once() {
        let response = private(vary(().into_response()));
        assert_eq!(response.headers()[CACHE_CONTROL], PRIVATE);
        assert_eq!(response.headers().get_all(VARY).iter().count(), 1);
        assert_eq!(response.headers()[VARY], "Cookie");
    }
}
