//! The launch switches (`crate::launch`) end to end: the Public site endpoints, what visitors, members without a role, leads and admins get from hidden and live sections' pages and public answers, how those may be cached, the service's last good copies, and the defaults on production and preview hosts.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;
use url::Url;

use crate::config::Config;
use crate::db;
use crate::launch::{Sections, default_sections};
use crate::routes::common::PUBLIC_CACHE;
use crate::state::AppState;
use crate::testing::{self, Req, Res, TestUser};

const PRIVATE: &str = "private, no-store";
const PRODUCTION: &str = "https://scottylabs.org";
const PREVIEW: &str = "https://scottylabs-org-site-pr-7.scottylabs.net";
/// A socket directory that does not exist: a database that never answers.
const NOWHERE: &str = "postgresql:///nowhere?host=/nonexistent/sl-site-test";

const SHELL: &str = "<!doctype html>\n<html lang=\"en\">\n  <head><script>start()</script></head>\n  <body><div id=\"app\"></div></body>\n</html>\n";
const HOME: &str = "<!doctype html>\n<html lang=\"en\">\n  <head><script>start()</script></head>\n  <body>Home with the events strip and the ticker</body>\n</html>\n";

/// A build with the pages each section has, removed when dropped.
struct Build(PathBuf);

impl Build {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("site-launch-{}", uuid::Uuid::now_v7()));
        let write = |path: &str, body: &str| {
            let file = root.join(path);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, body).unwrap();
        };
        write("200.html", SHELL);
        write("index.html", HOME);
        write("team/index.html", &HOME.replace("Home", "Team"));
        write("projects/index.html", &HOME.replace("Home", "All projects"));
        write(
            "committees/index.html",
            &HOME.replace("Home", "All committees"),
        );
        write(
            "committees/tech/index.html",
            &HOME.replace("Home", "The Tech committee"),
        );
        // The home page's pictures live under /projects/ too, and the home page is always public.
        write("projects/cmu-maps/icon.png", "not really a png");
        Self(root)
    }
}

impl Drop for Build {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The testing configuration on `app_url`, with that host's default switches and dev sign-in still on, so the personas' sessions work.
fn config_on(app_url: &str, build: Option<&Build>) -> Config {
    let app_url = Url::parse(app_url).unwrap();
    Config {
        public_sections: default_sections(None, &app_url).unwrap(),
        app_url,
        static_dir: build.map(|build| build.0.clone()),
        ..testing::config()
    }
}

/// The seeded site: committees with published pages, published projects, the CollegeCart announcement and the personas.
async fn seeded(db: &PgPool) {
    testing::ensure_committees(db).await;
    crate::seed::run(db, &testing::config()).await.unwrap();
}

/// A persona's session on an https site, where the cookie has the `__Host-` prefix.
async fn persona(db: &PgPool, andrew_id: &str) -> TestUser {
    let mut user = testing::persona(db, andrew_id).await;
    user.cookie = user.cookie.replacen("sl_session=", "__Host-sl_session=", 1);
    user
}

struct People {
    member: TestUser,
    lead: TestUser,
    director: TestUser,
    admin: TestUser,
}

async fn people(db: &PgPool) -> People {
    People {
        member: persona(db, "newmember").await,
        lead: persona(db, "spchoksh").await,
        director: persona(db, "evanfost").await,
        admin: persona(db, "tkanz").await,
    }
}

async fn send(app: &Router, path: &str, user: Option<&TestUser>) -> Res {
    let req = Req::get(path);
    match user {
        Some(user) => req.cookie(user).send(app).await,
        None => req.send(app).await,
    }
}

async fn set(app: &Router, admin: &TestUser, section: &str, state: &str) -> Res {
    let res = Req::put(&format!("/api/site/sections/{section}"))
        .user(admin)
        .json(json!({ "state": state }))
        .send(app)
        .await;
    assert_eq!(res.status, StatusCode::OK, "{}", res.text());
    res
}

fn section<'a>(body: &'a Value, name: &str) -> &'a Value {
    body["sections"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["section"] == name)
        .unwrap()
}

#[test]
fn the_setting_decides_the_defaults_before_the_host() {
    let on = |url: &str, extra: &[(&str, &str)]| {
        let mut pairs: Vec<(String, String)> = vec![
            ("DATABASE_URL".into(), "postgresql:///site".into()),
            ("APP_URL".into(), url.into()),
        ];
        pairs.extend(
            extra
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned())),
        );
        Config::from_vars(move |name| {
            pairs
                .iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.clone())
        })
    };
    assert_eq!(on(PRODUCTION, &[]).unwrap().public_sections, Sections::NONE);
    assert_eq!(
        on("https://www.scottylabs.org", &[])
            .unwrap()
            .public_sections,
        Sections::NONE
    );
    assert_eq!(on(PREVIEW, &[]).unwrap().public_sections, Sections::ALL);
    assert_eq!(
        on("http://localhost:5173", &[]).unwrap().public_sections,
        Sections::ALL
    );
    let launched = on(
        PRODUCTION,
        &[("PUBLIC_SECTIONS", "projects,committees,ticker")],
    )
    .unwrap();
    assert_eq!(launched.public_sections, Sections::ALL);
    assert_eq!(
        launched.describe_public_sections(),
        "projects committees ticker"
    );
    let none = on(PREVIEW, &[("PUBLIC_SECTIONS", "none")]).unwrap();
    assert_eq!(none.describe_public_sections(), "none");
    let error = on(PRODUCTION, &[("PUBLIC_SECTIONS", "projects,blog")])
        .unwrap_err()
        .to_string();
    assert!(error.contains("PUBLIC_SECTIONS"), "{error}");
}

#[sqlx::test(migrations = "./migrations")]
async fn production_starts_hidden_and_previews_start_live(db: PgPool) {
    seeded(&db).await;
    let admin = persona(&db, "tkanz").await;

    let production = testing::app_with(db.clone(), config_on(PRODUCTION, None)).await;
    let res = send(&production, "/api/site/sections", Some(&admin)).await;
    assert_eq!(res.status, StatusCode::OK, "{}", res.text());
    assert_eq!(res.json["canChange"], true);
    for name in ["projects", "committees", "ticker"] {
        let entry = section(&res.json, name);
        assert_eq!(entry["state"], "hidden", "{name}");
        assert_eq!(entry["isDefault"], true, "{name}");
        assert!(entry["changedAt"].is_null(), "{name}");
        assert!(entry["changedBy"].is_null(), "{name}");
    }
    assert_eq!(section(&res.json, "committees")["readiness"]["total"], 7);
    assert_eq!(section(&res.json, "committees")["readiness"]["count"], 7);
    assert_eq!(section(&res.json, "ticker")["readiness"]["total"], 6);
    assert!(section(&res.json, "ticker")["readiness"]["count"].as_i64() >= Some(1));
    assert!(section(&res.json, "projects")["readiness"]["total"].is_null());
    assert!(section(&res.json, "projects")["readiness"]["count"].as_i64() > Some(0));
    for path in [
        "/api/public/projects",
        "/api/public/projects/cmu-maps",
        "/api/public/committees",
        "/api/public/committees/tech",
    ] {
        let res = send(&production, path, None).await;
        assert_eq!(res.status, StatusCode::NOT_FOUND, "{path}");
        assert_eq!(res.code(), "not_found", "{path}");
        assert_eq!(res.header("cache-control"), Some(PRIVATE), "{path}");
    }
    let ticker = send(&production, "/api/public/ticker", None).await;
    assert_eq!(ticker.status, StatusCode::OK);
    assert_eq!(ticker.json, json!({ "announcements": [] }));
    assert_eq!(ticker.header("cache-control"), Some(PRIVATE));

    let preview = testing::app_with(db.clone(), config_on(PREVIEW, None)).await;
    let res = send(&preview, "/api/site/sections", Some(&admin)).await;
    for name in ["projects", "committees", "ticker"] {
        let entry = section(&res.json, name);
        assert_eq!(entry["state"], "live", "{name}");
        assert_eq!(entry["isDefault"], true, "{name}");
    }
    for path in [
        "/api/public/projects",
        "/api/public/committees/tech",
        "/api/public/ticker",
    ] {
        let res = send(&preview, path, None).await;
        assert_eq!(res.status, StatusCode::OK, "{path}");
        assert_eq!(res.header("cache-control"), Some(PUBLIC_CACHE), "{path}");
        assert_eq!(res.header("vary"), None, "{path}");
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn only_admins_change_the_switches_and_every_change_is_audited(db: PgPool) {
    seeded(&db).await;
    let app = testing::app_with(db.clone(), config_on(PRODUCTION, None)).await;
    let People {
        member,
        lead,
        director,
        admin,
    } = people(&db).await;

    // Reading is for everyone in the portal.
    assert_eq!(
        send(&app, "/api/site/sections", None).await.status,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        send(&app, "/api/site/sections", Some(&member)).await.status,
        StatusCode::FORBIDDEN
    );
    for user in [&lead, &director] {
        let res = send(&app, "/api/site/sections", Some(user)).await;
        assert_eq!(res.status, StatusCode::OK);
        assert_eq!(res.json["canChange"], false);
    }

    // Changing is for admins, with the CSRF token.
    for user in [&member, &lead, &director] {
        let res = Req::put("/api/site/sections/projects")
            .user(user)
            .json(json!({ "state": "live" }))
            .send(&app)
            .await;
        assert_eq!(res.status, StatusCode::FORBIDDEN, "{}", user.andrew_id);
    }
    let res = Req::put("/api/site/sections/projects")
        .json(json!({ "state": "live" }))
        .send(&app)
        .await;
    assert_eq!(res.status, StatusCode::UNAUTHORIZED);
    let res = Req::put("/api/site/sections/projects")
        .cookie(&admin)
        .json(json!({ "state": "live" }))
        .send(&app)
        .await;
    assert_eq!(res.status, StatusCode::FORBIDDEN);
    let res = Req::put("/api/site/sections/blog")
        .user(&admin)
        .json(json!({ "state": "live" }))
        .send(&app)
        .await;
    assert_eq!(res.status, StatusCode::NOT_FOUND);
    let res = Req::put("/api/site/sections/projects")
        .user(&admin)
        .json(json!({ "state": "public" }))
        .send(&app)
        .await;
    assert_eq!(res.status, StatusCode::BAD_REQUEST);
    let saved: i64 = sqlx::query_scalar("SELECT count(*) FROM public_sections")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(saved, 0);
    assert_eq!(
        send(&app, "/api/public/projects", None).await.status,
        StatusCode::NOT_FOUND
    );

    let res = set(&app, &admin, "projects", "live").await;
    let projects = section(&res.json, "projects");
    assert_eq!(projects["state"], "live");
    assert_eq!(projects["isDefault"], false);
    assert_eq!(projects["changedBy"]["andrewId"], "tkanz");
    assert!(projects["changedAt"].is_string());
    assert_eq!(section(&res.json, "ticker")["isDefault"], true);
    assert_eq!(
        send(&app, "/api/public/projects", None).await.status,
        StatusCode::OK
    );
    // Saving the same state again changes nothing and logs nothing.
    set(&app, &admin, "projects", "live").await;
    set(&app, &admin, "projects", "hidden").await;
    // Saving the default pins it: the setting no longer decides that section.
    set(&app, &admin, "ticker", "hidden").await;

    let entries = sqlx::query_as::<_, (String, String, Option<String>, Value)>(
        "SELECT action, summary, subject_id, details FROM audit_log
         WHERE subject_type = 'public_section' ORDER BY created_at, id",
    )
    .fetch_all(&db)
    .await
    .unwrap();
    let summaries: Vec<&str> = entries.iter().map(|entry| entry.1.as_str()).collect();
    assert_eq!(
        summaries,
        [
            "Made Projects live on the public site",
            "Hid Projects from the public site",
            "Hid the ticker from the public site",
        ]
    );
    assert_eq!(entries[0].0, "public_section.live");
    assert_eq!(entries[0].2.as_deref(), Some("projects"));
    assert_eq!(
        entries[0].3,
        json!({
            "before": { "state": "hidden", "default": true },
            "after": { "state": "live", "default": false },
        })
    );
    assert_eq!(entries[1].0, "public_section.hide");
    assert_eq!(
        entries[1].3["before"],
        json!({ "state": "live", "default": false })
    );
    assert_eq!(
        entries[2].3["before"],
        json!({ "state": "hidden", "default": true })
    );

    // Admins see the entries in Recent activity with a link to the screen; directors do not.
    let (_, activity) = testing::get(&app, "/api/activity", Some(&admin)).await;
    let first = &activity["entries"][0];
    assert_eq!(first["summary"], "Hid the ticker from the public site");
    assert_eq!(first["href"], "/portal/site/");
    let (_, activity) = testing::get(&app, "/api/activity", Some(&director)).await;
    assert!(!activity.to_string().contains("public site"), "{activity}");
}

#[sqlx::test(migrations = "./migrations")]
async fn hidden_public_answers_are_for_the_portal_only(db: PgPool) {
    seeded(&db).await;
    let app = testing::app_with(db.clone(), config_on(PRODUCTION, None)).await;
    let People {
        member,
        lead,
        director: _,
        admin,
    } = people(&db).await;

    let paths = [
        "/api/public/projects",
        "/api/public/projects?committee=tech",
        "/api/public/projects?q=maps",
        "/api/public/projects/cmu-maps",
        "/api/public/committees",
        "/api/public/committees/tech",
    ];
    // Visitors and members without a role: 404, kept by nobody, so going live reaches them at once.
    for user in [None, Some(&member)] {
        for path in paths {
            let res = send(&app, path, user).await;
            assert_eq!(res.status, StatusCode::NOT_FOUND, "{path}");
            assert_eq!(res.header("cache-control"), Some(PRIVATE), "{path}");
            assert_eq!(res.header("vary"), Some("Cookie"), "{path}");
            assert_eq!(
                res.header("access-control-allow-origin"),
                Some("*"),
                "{path}"
            );
        }
        let ticker = send(&app, "/api/public/ticker", user).await;
        assert_eq!(ticker.json["announcements"], json!([]));
        assert_eq!(ticker.header("cache-control"), Some(PRIVATE));
    }
    // Everyone in the portal: the content, as visitors will see it, kept by nobody else.
    for user in [&lead, &admin] {
        for path in paths {
            let res = send(&app, path, Some(user)).await;
            assert_eq!(res.status, StatusCode::OK, "{path}: {}", res.text());
            assert_eq!(res.header("cache-control"), Some(PRIVATE), "{path}");
            assert_eq!(res.header("vary"), Some("Cookie"), "{path}");
        }
        let ticker = send(&app, "/api/public/ticker", Some(user)).await;
        assert_eq!(ticker.header("cache-control"), Some(PRIVATE));
        assert!(
            ticker.json["announcements"][0]["message"]
                .as_str()
                .unwrap()
                .contains("CollegeCart")
        );
        let tech = send(&app, "/api/public/committees/tech", Some(user)).await;
        assert!(!tech.json["projects"].as_array().unwrap().is_empty());
    }

    // Live: public again, cached as before.
    set(&app, &admin, "projects", "live").await;
    set(&app, &admin, "committees", "live").await;
    set(&app, &admin, "ticker", "live").await;
    for path in paths {
        for user in [None, Some(&lead)] {
            let res = send(&app, path, user).await;
            assert_eq!(res.status, StatusCode::OK, "{path}");
            if !path.contains("q=") {
                assert_eq!(res.header("cache-control"), Some(PUBLIC_CACHE), "{path}");
            }
            assert_eq!(res.header("vary"), None, "{path}");
        }
    }
    let ticker = send(&app, "/api/public/ticker", None).await;
    assert!(!ticker.json["announcements"].as_array().unwrap().is_empty());
    assert_eq!(ticker.header("cache-control"), Some(PUBLIC_CACHE));
}

#[sqlx::test(migrations = "./migrations")]
async fn live_committee_pages_leave_out_hidden_projects(db: PgPool) {
    seeded(&db).await;
    let app = testing::app_with(db.clone(), config_on(PRODUCTION, None)).await;
    let People {
        member,
        lead,
        director: _,
        admin,
    } = people(&db).await;
    set(&app, &admin, "committees", "live").await;

    // Visitors get the page without its projects block, cached as usual apart from editors.
    for user in [None, Some(&member)] {
        let res = send(&app, "/api/public/committees/tech", user).await;
        assert_eq!(res.status, StatusCode::OK);
        assert_eq!(res.json["projects"], json!([]));
        assert!(!res.text().contains("cmu-maps"));
        assert_eq!(res.header("cache-control"), Some(PUBLIC_CACHE));
        assert_eq!(res.header("vary"), Some("Cookie"));
        let index = send(&app, "/api/public/committees", user).await;
        assert_eq!(index.status, StatusCode::OK);
        assert_eq!(index.header("cache-control"), Some(PUBLIC_CACHE));
    }
    // Editors get the projects too, privately.
    let res = send(&app, "/api/public/committees/tech", Some(&lead)).await;
    assert!(res.text().contains("cmu-maps"));
    assert_eq!(res.header("cache-control"), Some(PRIVATE));

    set(&app, &admin, "projects", "live").await;
    let res = send(&app, "/api/public/committees/tech", None).await;
    assert!(res.text().contains("cmu-maps"));
    assert_eq!(res.header("vary"), None);
}

#[sqlx::test(migrations = "./migrations")]
async fn hidden_pages_are_404_for_visitors_and_previews_for_editors(db: PgPool) {
    seeded(&db).await;
    let build = Build::new();
    let app = testing::app_with(db.clone(), config_on(PRODUCTION, Some(&build))).await;
    let People {
        member,
        lead,
        director: _,
        admin,
    } = people(&db).await;
    sqlx::query(
        "INSERT INTO project_slug_redirects (old_slug, project_id)
         SELECT 'old-maps', id FROM projects WHERE slug = 'cmu-maps'",
    )
    .execute(&db)
    .await
    .unwrap();

    let pages = [
        "/projects/",
        "/projects/index.html",
        "/projects/cmu-maps/",
        "/projects/old-maps/",
        "/projects/no-such-project/",
        "/committees/",
        "/committees/tech/",
        "/committees/tech/index.html",
    ];
    let hidden_shell = SHELL.replace("<html lang", "<html data-sl-live=\"\" lang");
    for user in [None, Some(&member)] {
        for path in pages {
            let res = send(&app, path, user).await;
            assert_eq!(res.status, StatusCode::NOT_FOUND, "{path}");
            // The normal 404 shell, saying nothing about the section: not a project's name, nor where a renamed one went.
            assert_eq!(res.text(), hidden_shell, "{path}");
            assert_eq!(res.header("cache-control"), Some(PRIVATE), "{path}");
            assert_eq!(res.header("x-robots-tag"), None, "{path}");
            assert!(
                res.header("content-security-policy")
                    .unwrap()
                    .contains("'sha256-"),
                "{path}"
            );
        }

        // The home page is public: the events strip instead of the ticker, and no Projects or Committees links, decided by the page's CSS from the state.
        let home = send(&app, "/", user).await;
        assert_eq!(home.status, StatusCode::OK);
        assert!(home.text().contains("<html data-sl-live=\"\" lang=\"en\">"));
        assert!(!home.text().contains("data-sl-viewer"));
        assert_eq!(home.header("cache-control"), Some("no-cache"));
        assert_eq!(home.header("vary"), Some("Cookie"));
        // So are its pictures, some of which live under /projects/.
        let picture = send(&app, "/projects/cmu-maps/icon.png", user).await;
        assert_eq!(picture.status, StatusCode::OK);
        assert_eq!(
            picture.header("cache-control"),
            Some("public, max-age=3600")
        );
    }

    for (user, viewer) in [(&lead, "editor"), (&admin, "admin")] {
        for (path, shows) in [
            ("/projects/", "All projects"),
            ("/projects/cmu-maps/", "CMU Maps - ScottyLabs"),
            ("/committees/", "All committees"),
            ("/committees/tech/", "The Tech committee"),
        ] {
            let res = send(&app, path, Some(user)).await;
            assert_eq!(res.status, StatusCode::OK, "{path}");
            let html = res.text();
            assert!(html.contains(shows), "{path}: {html}");
            assert!(
                html.contains(&format!(
                    "<html data-sl-live=\"\" data-sl-viewer=\"{viewer}\" lang=\"en\">"
                )),
                "{path}: {html}"
            );
            assert_eq!(res.header("cache-control"), Some(PRIVATE), "{path}");
            assert_eq!(res.header("x-robots-tag"), Some("noindex"), "{path}");
            assert_eq!(res.header("vary"), Some("Cookie"), "{path}");
        }
        let renamed = send(&app, "/projects/old-maps/", Some(user)).await;
        assert_eq!(renamed.status, StatusCode::PERMANENT_REDIRECT);
        assert_eq!(renamed.header("cache-control"), Some(PRIVATE));
        // Other pages show editors the hidden sections' links, so they are theirs alone, but they are public pages.
        for path in ["/", "/team/", "/portal/"] {
            let res = send(&app, path, Some(user)).await;
            assert_eq!(res.status, StatusCode::OK, "{path}");
            assert!(res.text().contains(&format!("data-sl-viewer=\"{viewer}\"")));
            assert_eq!(res.header("cache-control"), Some(PRIVATE), "{path}");
            assert_eq!(res.header("x-robots-tag"), None, "{path}");
        }
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn a_flip_reaches_visitors_on_their_next_page_load(db: PgPool) {
    seeded(&db).await;
    let build = Build::new();
    let app = testing::app_with(db.clone(), config_on(PRODUCTION, Some(&build))).await;
    let admin = persona(&db, "tkanz").await;

    let home = send(&app, "/", None).await;
    let etag = home.header("etag").unwrap().to_owned();
    let again = Req::get("/")
        .header("if-none-match", &etag)
        .send(&app)
        .await;
    assert_eq!(again.status, StatusCode::NOT_MODIFIED);

    set(&app, &admin, "ticker", "live").await;
    set(&app, &admin, "projects", "live").await;
    // The validator covers the state, so a page from before the flip is not reused.
    let after = Req::get("/")
        .header("if-none-match", &etag)
        .send(&app)
        .await;
    assert_eq!(after.status, StatusCode::OK);
    assert!(
        after
            .text()
            .contains("<html data-sl-live=\"projects ticker\" lang=\"en\">")
    );
    let projects = send(&app, "/projects/", None).await;
    assert_eq!(projects.status, StatusCode::OK);
    assert!(projects.text().contains("All projects"));
    assert_eq!(projects.header("cache-control"), Some("no-cache"));
    assert_eq!(projects.header("x-robots-tag"), None);
    let project = send(&app, "/projects/cmu-maps/", None).await;
    assert_eq!(project.status, StatusCode::OK);
    assert!(project.text().contains("og:title"));
    assert_eq!(
        send(&app, "/committees/tech/", None).await.status,
        StatusCode::NOT_FOUND
    );

    // With everything live, everyone gets the same page, and sessions are not even looked up.
    set(&app, &admin, "committees", "live").await;
    for user in [None, Some(&admin)] {
        let res = send(&app, "/committees/tech/", user).await;
        assert_eq!(res.status, StatusCode::OK);
        assert_eq!(res.header("cache-control"), Some("no-cache"));
        assert_eq!(res.header("vary"), None);
        assert!(!res.text().contains("data-sl-viewer"));
        assert!(
            res.text()
                .contains("data-sl-live=\"projects committees ticker\"")
        );
    }

    // Hiding again: visitors get the 404 at once.
    set(&app, &admin, "projects", "hidden").await;
    assert_eq!(
        send(&app, "/projects/", None).await.status,
        StatusCode::NOT_FOUND
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn last_good_copies_never_show_a_hidden_section_to_visitors(db: PgPool) {
    seeded(&db).await;
    let admin = persona(&db, "tkanz").await;
    let pool = db::request_pool((*db.connect_options()).clone(), 2);
    let state = AppState::new(pool.clone(), Arc::new(config_on(PRODUCTION, None)))
        .await
        .unwrap();
    let app = crate::routes::router(state);

    set(&app, &admin, "projects", "live").await;
    for path in ["/api/public/projects", "/api/public/projects/cmu-maps"] {
        assert_eq!(send(&app, path, None).await.status, StatusCode::OK);
    }
    // Hiding drops every copy, and what editors get while it is hidden is never kept.
    set(&app, &admin, "projects", "hidden").await;
    for path in ["/api/public/projects", "/api/public/projects/cmu-maps"] {
        let res = send(&app, path, Some(&admin)).await;
        assert_eq!(res.status, StatusCode::OK, "{path}");
    }

    pool.close().await;
    // Visitors, and editors whose session cannot be checked now, get the 404, never a copy.
    for user in [None, Some(&admin)] {
        for path in ["/api/public/projects", "/api/public/projects/cmu-maps"] {
            let res = send(&app, path, user).await;
            assert_eq!(res.status, StatusCode::NOT_FOUND, "{path}");
            assert_eq!(res.header("x-content-stale"), None, "{path}");
        }
    }
}

#[tokio::test]
async fn before_the_database_answers_pages_follow_the_defaults() {
    let build = Build::new();
    let starting = |public_sections: Sections| {
        let config = Config {
            public_sections,
            ..config_on(PRODUCTION, Some(&build))
        };
        async move {
            let pool = db::request_pool(db::connect_options(NOWHERE).unwrap(), 2);
            let state = AppState::starting(pool, Arc::new(config)).await.unwrap();
            crate::routes::router(state)
        }
    };

    let hidden = starting(Sections::NONE).await;
    let res = send(&hidden, "/projects/", None).await;
    assert_eq!(res.status, StatusCode::NOT_FOUND);
    let home = send(&hidden, "/", None).await;
    assert_eq!(home.status, StatusCode::OK);
    assert!(home.text().contains("data-sl-live=\"\""));

    let launched = starting(Sections::ALL).await;
    let res = send(&launched, "/projects/", None).await;
    assert_eq!(res.status, StatusCode::OK);
    assert!(res.text().contains("All projects"));
}

#[sqlx::test(migrations = "./migrations")]
async fn admins_are_told_what_is_still_hidden(db: PgPool) {
    seeded(&db).await;
    let app = testing::app_with(db.clone(), config_on(PRODUCTION, None)).await;
    let director = persona(&db, "evanfost").await;
    let admin = persona(&db, "tkanz").await;
    let hidden = |body: &Value| {
        body["attention"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["kind"] == "hidden_sections")
            .cloned()
    };

    let (_, overview) = testing::get(&app, "/api/overview", Some(&admin)).await;
    let item = hidden(&overview).unwrap();
    assert_eq!(
        item["title"],
        "The Projects pages, the committee pages, and the ticker aren\u{2019}t on the public site yet"
    );
    assert_eq!(item["action"]["href"], "/portal/site/");
    assert_eq!(item["severity"], "info");
    let (_, overview) = testing::get(&app, "/api/overview", Some(&director)).await;
    assert!(hidden(&overview).is_none());

    set(&app, &admin, "projects", "live").await;
    set(&app, &admin, "committees", "live").await;
    let (_, overview) = testing::get(&app, "/api/overview", Some(&admin)).await;
    assert_eq!(
        hidden(&overview).unwrap()["title"],
        "The ticker isn\u{2019}t on the public site yet"
    );
    set(&app, &admin, "ticker", "live").await;
    let (_, overview) = testing::get(&app, "/api/overview", Some(&admin)).await;
    assert!(hidden(&overview).is_none());
}

#[sqlx::test(migrations = "./migrations")]
async fn a_change_made_elsewhere_arrives_within_seconds(db: PgPool) {
    seeded(&db).await;
    let app = testing::app_with(db.clone(), config_on(PREVIEW, None)).await;
    assert_eq!(
        send(&app, "/api/public/projects", None).await.status,
        StatusCode::OK
    );
    // Another process of the service, or someone in the database, hides Projects. This one reads the switches again after a few seconds (a moment, in tests).
    sqlx::query("INSERT INTO public_sections (section, state) VALUES ('projects', 'hidden')")
        .execute(&db)
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(
        send(&app, "/api/public/projects", None).await.status,
        StatusCode::NOT_FOUND
    );
}
