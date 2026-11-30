//! The content export through the API: who may export, the archive and its password, what it never holds, images from both kinds of storage, the limits, and the files on disk.

use std::collections::BTreeSet;
use std::io::{Cursor, Read};
use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::Router;
use axum::http::StatusCode;
use chrono::NaiveDate;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use uuid::Uuid;

use super::*;
use crate::auth::session::{self, SessionExtras};
use crate::config::{Config, DevLogin, OidcSettings, S3Settings};
use crate::models::{AuthMode, Committee, Role};
use crate::testing::{self, Req, Res, TestUser};

const PASSWORD: &str = "correct horse battery staple";

/// The router over `db` with `config`, and its state, with the seven committees.
async fn app_and_state(db: &PgPool, config: Config) -> (Router, AppState) {
    testing::ensure_committees(db).await;
    let state = AppState::new(db.clone(), Arc::new(config)).await.unwrap();
    (crate::routes::router(state.clone()), state)
}

/// The seeded site (committee pages, projects, the ticker and the personas) and its router.
async fn seeded(db: &PgPool) -> (Router, AppState) {
    crate::seed::run(db, &testing::config()).await.unwrap();
    app_and_state(db, testing::config()).await
}

async fn start(app: &Router, user: &TestUser, options: Value) -> Res {
    let mut body = json!({ "password": PASSWORD });
    if let (Some(body), Some(options)) = (body.as_object_mut(), options.as_object()) {
        body.extend(options.clone());
    }
    Req::post("/api/export")
        .user(user)
        .json(body)
        .send(app)
        .await
}

fn id_of(res: &Res) -> String {
    res.json["id"]
        .as_str()
        .unwrap_or_else(|| panic!("no export in {}", res.text()))
        .to_owned()
}

/// Polls the export's status until it is no longer building.
async fn settled(app: &Router, user: &TestUser, id: &str) -> Value {
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        let res = Req::get(&format!("/api/export/{id}"))
            .user(user)
            .send(app)
            .await;
        assert_eq!(res.status, StatusCode::OK, "{}", res.text());
        if res.json["state"] != "building" {
            return res.json;
        }
        assert!(Instant::now() < deadline, "the export never finished");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// Starts an export, waits until it is ready, and downloads it.
async fn export_and_download(app: &Router, user: &TestUser, options: Value) -> (Value, Res) {
    let started = start(app, user, options).await;
    assert_eq!(started.status, StatusCode::ACCEPTED, "{}", started.text());
    let status = settled(app, user, &id_of(&started)).await;
    assert_eq!(status["state"], "ready", "{status}");
    let download = Req::get(status["downloadUrl"].as_str().unwrap())
        .user(user)
        .send(app)
        .await;
    assert_eq!(download.status, StatusCode::OK, "{}", download.text());
    (status, download)
}

/// Every file in the archive, decrypted with `password`.
fn unzip(bytes: &[u8], password: &str) -> Vec<(String, Vec<u8>)> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes.to_vec())).unwrap();
    (0..archive.len())
        .map(|i| {
            let mut file = archive.by_index_decrypt(i, password.as_bytes()).unwrap();
            let name = file.name().unwrap().into_owned();
            let mut content = Vec::new();
            file.read_to_end(&mut content).unwrap();
            (name, content)
        })
        .collect()
}

fn json_file(files: &[(String, Vec<u8>)], path: &str) -> Value {
    let (_, content) = files
        .iter()
        .find(|(name, _)| name == path)
        .unwrap_or_else(|| panic!("{path} is missing"));
    serde_json::from_slice(content).unwrap()
}

fn names(files: &[(String, Vec<u8>)]) -> BTreeSet<String> {
    files.iter().map(|(name, _)| name.clone()).collect()
}

/// The files of an export without images.
fn data_files(audit: bool) -> BTreeSet<String> {
    let mut list = vec![
        files::README,
        files::MANIFEST,
        files::PROJECTS,
        files::COMMITTEE_PAGES,
        files::ANNOUNCEMENTS,
        files::APPROVALS,
        files::PEOPLE,
        files::ROLES,
        files::GOVERNANCE,
        files::PUBLIC_SECTIONS,
        files::MEDIA,
        files::FEEDBACK,
        files::FEEDBACK_ENTRIES,
    ];
    if audit {
        list.push(files::AUDIT_LOG);
    }
    list.into_iter().map(str::to_owned).collect()
}

fn files_in(dir: &Path) -> Vec<PathBuf> {
    match fs::read_dir(dir) {
        Ok(entries) => entries.map(|entry| entry.unwrap().path()).collect(),
        Err(_) => Vec::new(),
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Removes a test's export directory when the test ends.
struct RemoveOnDrop(PathBuf);

impl Drop for RemoveOnDrop {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Holds a table that exports read and requests do not (the directors governance listed), so that exports started meanwhile stay building until the transaction ends.
async fn hold_exports(db: &PgPool) -> sqlx::Transaction<'static, sqlx::Postgres> {
    let mut tx = db.begin().await.unwrap();
    sqlx::query("LOCK TABLE governance_directors IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *tx)
        .await
        .unwrap();
    tx
}

#[sqlx::test(migrations = "./migrations")]
async fn only_admins_may_export(db: PgPool) {
    let (app, state) = seeded(&db).await;
    let _cleanup = RemoveOnDrop(state.exports.dir().to_owned());
    for andrew_id in ["evanfost", "spchoksh", "newmember"] {
        let user = testing::persona(&db, andrew_id).await;
        let res = Req::get("/api/export/estimate")
            .user(&user)
            .send(&app)
            .await;
        assert_eq!(res.status, StatusCode::FORBIDDEN, "{andrew_id}");
        let res = start(&app, &user, json!({})).await;
        assert_eq!(res.status, StatusCode::FORBIDDEN, "{andrew_id}");
        if andrew_id != "newmember" {
            assert_eq!(res.message(), "Only admins can download a content export.");
        }
    }
    assert_eq!(
        Req::get("/api/export/estimate").send(&app).await.status,
        StatusCode::UNAUTHORIZED
    );
    assert!(files_in(state.exports.dir()).is_empty());

    // An admin's export is theirs alone, even to another admin.
    let thomas = testing::persona(&db, "tkanz").await;
    let other = testing::user(&db, "otheradmin", &[(Role::Admin, None)]).await;
    let started = start(&app, &thomas, json!({})).await;
    let status = settled(&app, &thomas, &id_of(&started)).await;
    let res = Req::get(&format!("/api/export/{}", id_of(&started)))
        .user(&other)
        .send(&app)
        .await;
    assert_eq!(res.status, StatusCode::NOT_FOUND);
    let download = status["downloadUrl"].as_str().unwrap();
    let res = Req::get(download).user(&other).send(&app).await;
    assert_eq!(res.status, StatusCode::NOT_FOUND);
    // An admin who loses the role loses the download too.
    sqlx::query("DELETE FROM role_assignments WHERE user_id = $1")
        .bind(thomas.id)
        .execute(&db)
        .await
        .unwrap();
    testing::grant(&db, thomas.id, Role::Director, Some(Committee::Tech)).await;
    let res = Req::get(download).user(&thomas).send(&app).await;
    assert_eq!(res.status, StatusCode::FORBIDDEN);
}

#[sqlx::test(migrations = "./migrations")]
async fn an_export_opens_with_its_password_once_and_is_then_gone(db: PgPool) {
    let (app, state) = seeded(&db).await;
    let _cleanup = RemoveOnDrop(state.exports.dir().to_owned());
    let thomas = testing::persona(&db, "tkanz").await;

    let estimate = Req::get("/api/export/estimate")
        .user(&thomas)
        .send(&app)
        .await;
    assert_eq!(estimate.status, StatusCode::OK, "{}", estimate.text());
    assert_eq!(estimate.header("cache-control"), Some("no-store"));
    assert_eq!(estimate.json["current"], Value::Null);
    let counts = &estimate.json["counts"];
    assert_eq!(counts["committeePages"], 7);
    assert_eq!(counts["publicSections"], 3);
    assert!(counts["projects"].as_u64().unwrap() >= 10, "{counts}");
    assert!(counts["people"].as_u64().unwrap() >= 5, "{counts}");
    assert!(estimate.json["dataBytes"].as_u64().unwrap() > 10_000);
    assert_eq!(estimate.json["sizes"].as_array().unwrap().len(), 4);

    let (status, download) = export_and_download(&app, &thomas, json!({})).await;
    assert_eq!(download.header("content-type"), Some("application/zip"));
    assert_eq!(download.header("cache-control"), Some("no-store"));
    let disposition = download.header("content-disposition").unwrap();
    assert!(
        disposition.starts_with("attachment; filename=\"scottylabs-org-export-20"),
        "{disposition}"
    );
    assert_eq!(
        download.header("content-length"),
        Some(download.body.len().to_string().as_str())
    );
    assert_eq!(status["bytes"], download.body.len() as u64);

    // Without the password, or with the wrong one, nothing opens.
    let mut archive = zip::ZipArchive::new(Cursor::new(download.body.to_vec())).unwrap();
    for i in 0..archive.len() {
        assert!(archive.by_index(i).is_err());
        assert!(archive.by_index_decrypt(i, b"not the password").is_err());
    }
    let files = unzip(&download.body, PASSWORD);
    assert_eq!(names(&files), data_files(false));

    let projects = json_file(&files, files::PROJECTS);
    let projects = projects.as_array().unwrap();
    assert_eq!(projects.len() as u64, counts["projects"].as_u64().unwrap());
    let nova = projects
        .iter()
        .find(|project| project["slug"] == "nova")
        .expect("Nova is exported");
    assert_eq!(nova["state"], "published");
    assert_eq!(nova["published"]["name"], "Nova");
    assert_eq!(nova["editors"].as_array().unwrap().len(), 1);
    let pages = json_file(&files, files::COMMITTEE_PAGES);
    assert_eq!(pages.as_array().unwrap().len(), 7);
    assert!(pages[0]["published"]["blocks"].is_array());
    let people = json_file(&files, files::PEOPLE);
    let me = people
        .as_array()
        .unwrap()
        .iter()
        .find(|person| person["andrewId"] == "tkanz")
        .unwrap();
    assert!(me["lastSeenAt"].is_string());
    assert!(me.get("keycloakSubject").is_some());
    let manifest = json_file(&files, files::MANIFEST);
    assert_eq!(manifest["site"], "http://localhost:5173");
    assert_eq!(manifest["exportedBy"]["andrewId"], "tkanz");
    assert_eq!(manifest["options"]["includeMedia"], false);
    assert_eq!(manifest["schemaVersion"]["version"], 1101);
    // The demo feedback, with its conversation, and no screenshot files without images.
    let feedback = json_file(&files, files::FEEDBACK);
    let feedback = feedback.as_array().unwrap();
    assert_eq!(feedback.len() as u64, counts["feedback"].as_u64().unwrap());
    assert_eq!(feedback.len(), 2);
    let planned = feedback
        .iter()
        .find(|item| item["status"] == "planned")
        .unwrap();
    assert_eq!(planned["kind"], "bug");
    assert!(planned["description"].as_str().unwrap().contains('\n'));
    assert_eq!(planned["context"]["page"], "/portal/ticker/new/");
    assert_eq!(planned["screenshot"], Value::Null);
    let entries = json_file(&files, files::FEEDBACK_ENTRIES);
    assert_eq!(entries.as_array().unwrap().len(), 2);
    assert!(
        entries
            .as_array()
            .unwrap()
            .iter()
            .all(|entry| entry["itemId"] == planned["id"])
    );
    assert_eq!(manifest["counts"]["feedbackEntries"], 2);
    for listed in manifest["files"].as_array().unwrap() {
        let path = listed["path"].as_str().unwrap();
        let (_, content) = files.iter().find(|(name, _)| name == path).unwrap();
        assert_eq!(listed["bytes"], content.len() as u64, "{path}");
        assert_eq!(listed["sha256"], sha256_hex(content), "{path}");
    }

    // The estimate for these options was within 1%.
    let estimated = estimate.json["sizes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|size| size["includeMedia"] == false && size["includeAudit"] == false)
        .unwrap()["bytes"]
        .as_u64()
        .unwrap();
    let real = download.body.len() as u64;
    assert!(
        real.abs_diff(estimated) * 100 <= real,
        "estimated {estimated}, real {real}"
    );

    // Once.
    let again = Req::get(status["downloadUrl"].as_str().unwrap())
        .user(&thomas)
        .send(&app)
        .await;
    assert_eq!(again.status, StatusCode::CONFLICT);
    assert_eq!(
        again.message(),
        "This export was already downloaded. Start a new one to get another copy."
    );
    assert!(files_in(state.exports.dir()).is_empty());
    let entries: Vec<(String, String, Value)> = sqlx::query_as(
        "SELECT action, summary, details FROM audit_log
         WHERE subject_type = 'content_export' ORDER BY created_at",
    )
    .fetch_all(&db)
    .await
    .unwrap();
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].0, "export.started");
    assert_eq!(entries[0].1, "Started a content export");
    assert_eq!(entries[0].2["options"]["includeAudit"], false);
    assert_eq!(entries[1].0, "export.downloaded");
    assert_eq!(entries[1].2["bytes"], real);
    // Recent activity links an admin to the export screen.
    let activity = Req::get("/api/activity").user(&thomas).send(&app).await;
    assert!(
        activity.json["entries"]
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| entry["href"] == "/portal/export/"),
        "{}",
        activity.text()
    );
}

/// Every key anywhere in a JSON value.
fn keys(value: &Value, into: &mut BTreeSet<String>) {
    match value {
        Value::Object(map) => {
            for (key, value) in map {
                into.insert(key.clone());
                keys(value, into);
            }
        }
        Value::Array(items) => items.iter().for_each(|item| keys(item, into)),
        _ => {}
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn the_archive_never_holds_secrets_or_session_material(db: PgPool) {
    const MARKERS: [&str; 10] = [
        "refresh-token-marker-7c1f",
        "id-token-marker-7c1f",
        "legacy-csrf-marker-7c1f",
        "attempt-csrf-marker-7c1f",
        "pkce-verifier-marker-7c1f",
        "nonce-marker-7c1f",
        "oidc-client-secret-marker-7c1f",
        "s3-secret-key-marker-7c1f",
        "s3-access-key-marker-7c1f",
        "dev-login-key-marker-7c1f",
    ];
    crate::seed::run(&db, &testing::config()).await.unwrap();
    let config = Config {
        oidc: Some(OidcSettings {
            keycloak_url: "http://127.0.0.1:9".into(),
            keycloak_realm: "scottylabs".into(),
            client_id: "scottylabs-org".into(),
            client_secret: MARKERS[6].into(),
            oauth_relay_url: "http://localhost:5173/api/auth/callback".into(),
            project_group: "/projects/scottylabs-org".into(),
            project_admin_group: "/projects/scottylabs-org/admins".into(),
            andrew_id_claim: None,
        }),
        s3: Some(S3Settings {
            endpoint: url::Url::parse("http://127.0.0.1:9").unwrap(),
            region: "garage".into(),
            access_key: MARKERS[8].into(),
            secret_key: MARKERS[7].into(),
            bucket: "media".into(),
        }),
        dev_login: DevLogin::Keyed(MARKERS[9].into()),
        ..testing::config()
    };
    let (app, state) = app_and_state(&db, config).await;
    let _cleanup = RemoveOnDrop(state.exports.dir().to_owned());

    // The admin signs in with Keycloak, so the session keeps its tokens; another session has a CSRF token from before 0701; a sign-in is half done.
    let thomas_id: Uuid = sqlx::query_scalar("SELECT id FROM users WHERE andrew_id = 'tkanz'")
        .fetch_one(&db)
        .await
        .unwrap();
    let mut conn = db.acquire().await.unwrap();
    let created = session::create_with(
        &mut conn,
        thomas_id,
        AuthMode::Oidc,
        SessionExtras {
            refresh_token: Some(MARKERS[0].into()),
            id_token: Some(MARKERS[1].into()),
            dev_key_fingerprint: None,
        },
    )
    .await
    .unwrap();
    drop(conn);
    let thomas = TestUser {
        id: thomas_id,
        andrew_id: "tkanz".into(),
        cookie: format!("sl_session={}", created.token),
        csrf: created.csrf_token.clone(),
    };
    let evan = testing::persona(&db, "evanfost").await;
    sqlx::query("UPDATE sessions SET legacy_csrf_token = $1 WHERE user_id = $2")
        .bind(MARKERS[2])
        .bind(evan.id)
        .execute(&db)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO auth_attempts (csrf, pkce_verifier, nonce, return_to)
         VALUES ($1, $2, $3, '/portal/')",
    )
    .bind(MARKERS[3])
    .bind(MARKERS[4])
    .bind(MARKERS[5])
    .execute(&db)
    .await
    .unwrap();
    let stored_csrf: Vec<String> = sqlx::query_scalar("SELECT csrf_token FROM sessions")
        .fetch_all(&db)
        .await
        .unwrap();

    let (_, download) = export_and_download(
        &app,
        &thomas,
        json!({ "includeMedia": true, "includeAudit": true }),
    )
    .await;
    let files = unzip(&download.body, PASSWORD);
    // Only the files the export names: nothing about sessions or sign-in.
    assert_eq!(names(&files), data_files(true));

    let mut hidden: Vec<String> = MARKERS.iter().map(|marker| (*marker).to_owned()).collect();
    hidden.push(PASSWORD.to_owned());
    hidden.push(created.token.clone());
    hidden.push(thomas.csrf.clone());
    hidden.push(evan.cookie.trim_start_matches("sl_session=").to_owned());
    hidden.push(evan.csrf.clone());
    hidden.extend(stored_csrf);
    for (name, content) in &files {
        let text = String::from_utf8_lossy(content);
        for secret in &hidden {
            assert!(!text.contains(secret.as_str()), "{name} holds {secret}");
        }
    }
    let forbidden = [
        "tokenHash",
        "token_hash",
        "csrfToken",
        "csrf_token",
        "legacyCsrfToken",
        "csrf",
        "refreshToken",
        "refresh_token",
        "idToken",
        "id_token",
        "devKeyFingerprint",
        "dev_key_fingerprint",
        "pkceVerifier",
        "pkce_verifier",
        "nonce",
        "returnTo",
        "password",
        "clientSecret",
        "secretKey",
        "accessKey",
        "validationRetryAt",
        "authMode",
    ];
    for (name, content) in &files {
        if !name.ends_with(".json") {
            continue;
        }
        let mut found = BTreeSet::new();
        keys(&serde_json::from_slice(content).unwrap(), &mut found);
        for key in forbidden {
            assert!(!found.contains(key), "{name} has a {key} field");
        }
    }
    // The audit log has the export's entries without the password.
    let leaked: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM audit_log
         WHERE strpos(summary, $1) > 0 OR strpos(coalesce(details::text, ''), $1) > 0",
    )
    .bind(PASSWORD)
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(leaked, 0);
}

#[sqlx::test(migrations = "./migrations")]
async fn passwords_are_checked_by_length_only(db: PgPool) {
    let (app, state) = seeded(&db).await;
    let _cleanup = RemoveOnDrop(state.exports.dir().to_owned());
    let thomas = testing::persona(&db, "tkanz").await;
    let short = "Use a password of at least 12 characters.";
    for (password, message) in [
        ("short pass1".to_owned(), short),
        // Characters count, not bytes: ten bytes, five characters.
        ("\u{e9}".repeat(5), short),
        (
            "x".repeat(1025),
            "Use a password of 1,024 characters or fewer.",
        ),
    ] {
        let res = Req::post("/api/export")
            .user(&thomas)
            .json(json!({ "password": password }))
            .send(&app)
            .await;
        assert_eq!(res.status, StatusCode::UNPROCESSABLE_ENTITY, "{password}");
        assert_eq!(res.json["error"]["fields"]["password"], message);
        assert!(!res.text().contains(&password));
    }
    // No composition rules: twelve of one accented letter will do.
    let res = Req::post("/api/export")
        .user(&thomas)
        .json(json!({ "password": "\u{e9}".repeat(12) }))
        .send(&app)
        .await;
    assert_eq!(res.status, StatusCode::ACCEPTED, "{}", res.text());
    assert!(!res.text().contains(&"\u{e9}".repeat(12)));
    settled(&app, &thomas, &id_of(&res)).await;

    // Writes need the CSRF token, and the body must be JSON.
    let res = Req::post("/api/export")
        .cookie(&thomas)
        .json(json!({ "password": PASSWORD }))
        .send(&app)
        .await;
    assert_eq!(res.status, StatusCode::FORBIDDEN);
    let res = Req::post("/api/export")
        .user(&thomas)
        .body("text/plain", PASSWORD.as_bytes().to_vec())
        .send(&app)
        .await;
    assert_eq!(res.status, StatusCode::UNSUPPORTED_MEDIA_TYPE);
    // A body that does not parse says nothing about what it held.
    let res = Req::post("/api/export")
        .user(&thomas)
        .json(json!({ "password": 123_456_789_012_345_u64 }))
        .send(&app)
        .await;
    assert_eq!(res.status, StatusCode::BAD_REQUEST);
    assert!(!res.text().contains("123456789012345"));
    // Only the export that started has a file.
    assert_eq!(files_in(state.exports.dir()).len(), 1);
}

#[sqlx::test(migrations = "./migrations")]
async fn one_export_at_a_time_two_at_once_and_five_an_hour(db: PgPool) {
    let (app, state) = seeded(&db).await;
    let _cleanup = RemoveOnDrop(state.exports.dir().to_owned());
    let thomas = testing::persona(&db, "tkanz").await;
    let ann = testing::user(&db, "annadmin", &[(Role::Admin, None)]).await;
    let cy = testing::user(&db, "cyadmin", &[(Role::Admin, None)]).await;

    // While Thomas's export and Ann's are building, Thomas's next one waits, and so does anyone else's.
    let held = hold_exports(&db).await;
    let first = start(&app, &thomas, json!({})).await;
    assert_eq!(first.status, StatusCode::ACCEPTED);
    assert_eq!(first.json["state"], "building");
    let second = start(&app, &thomas, json!({})).await;
    assert_eq!(second.status, StatusCode::CONFLICT);
    assert_eq!(
        second.message(),
        "Your last export is still being prepared. Wait for it to finish, then start another."
    );
    let anns = start(&app, &ann, json!({})).await;
    assert_eq!(anns.status, StatusCode::ACCEPTED);
    let cys = start(&app, &cy, json!({})).await;
    assert_eq!(cys.status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(
        cys.message(),
        "Two exports are being prepared right now, the most at once. Try again in a few minutes."
    );
    held.commit().await.unwrap();
    let first_status = settled(&app, &thomas, &id_of(&first)).await;
    assert_eq!(first_status["state"], "ready", "{first_status}");
    settled(&app, &ann, &id_of(&anns)).await;

    // A new one replaces one that was never downloaded.
    let replacing = start(&app, &thomas, json!({})).await;
    assert_eq!(replacing.status, StatusCode::ACCEPTED);
    let replaced = Req::get(&format!("/api/export/{}", id_of(&first)))
        .user(&thomas)
        .send(&app)
        .await;
    assert_eq!(replaced.json["state"], "expired");
    let res = Req::get(first_status["downloadUrl"].as_str().unwrap())
        .user(&thomas)
        .send(&app)
        .await;
    assert_eq!(res.status, StatusCode::NOT_FOUND);
    settled(&app, &thomas, &id_of(&replacing)).await;

    // Two started this hour; three more, then the sixth is refused.
    for _ in 2..PER_HOUR {
        let res = start(&app, &thomas, json!({})).await;
        assert_eq!(res.status, StatusCode::ACCEPTED, "{}", res.text());
        settled(&app, &thomas, &id_of(&res)).await;
    }
    let refused = start(&app, &thomas, json!({})).await;
    assert_eq!(refused.status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(refused.code(), "rate_limited");
    assert!(
        refused.message().starts_with(
            "You have started 5 exports in the last hour, the most allowed. Try again in "
        ),
        "{}",
        refused.message()
    );
    let wait: u64 = refused.header("retry-after").unwrap().parse().unwrap();
    assert!(wait > 3000 && wait <= 3600, "{wait}");
    // Thomas's latest export and Ann's wait to be downloaded; the replaced ones' files are gone.
    assert_eq!(files_in(state.exports.dir()).len(), 2);
}

fn reserve(exports: &Exports, owner: Uuid, now: Instant) -> Result<Uuid, Refusal> {
    let moment = Moment {
        at: Utc::now(),
        local: NaiveDate::from_ymd_opt(2026, 11, 29)
            .unwrap()
            .and_hms_opt(10, 0, 0)
            .unwrap(),
    };
    exports
        .reserve(
            owner,
            Options::default(),
            PathBuf::from("/nowhere"),
            moment,
            now,
        )
        .map(|(id, ..)| id)
}

fn ready(exports: &Exports, id: Uuid, now: Instant) {
    exports.finish(
        id,
        Phase::Ready {
            bytes: 100,
            at: Utc::now(),
        },
        now,
    );
}

#[test]
fn the_limits_hold_for_each_admin_and_across_them() {
    let exports = Exports::new(PathBuf::from("/nowhere"));
    let (ann, bob, cy) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
    let at = Instant::now();
    let first = reserve(&exports, ann, at).unwrap();
    assert_eq!(reserve(&exports, ann, at), Err(Refusal::YoursIsBuilding));
    let second = reserve(&exports, bob, at).unwrap();
    // Two are building: a third admin waits.
    assert_eq!(reserve(&exports, cy, at), Err(Refusal::Busy));
    ready(&exports, first, at);
    exports.finish(second, Phase::Failed { reason: "x" }, at);
    let third = reserve(&exports, cy, at).unwrap();
    ready(&exports, third, at);

    // Five an hour for each admin, counted from the first.
    for minute in 1..PER_HOUR as u64 {
        let now = at + Duration::from_secs(60 * minute);
        let id = reserve(&exports, ann, now).unwrap();
        ready(&exports, id, now);
    }
    let later = at + Duration::from_secs(10 * 60);
    assert_eq!(
        reserve(&exports, ann, later),
        Err(Refusal::TooMany {
            retry_after: Duration::from_secs(50 * 60)
        })
    );
    assert!(reserve(&exports, ann, at + HOUR).is_ok());
    // Bob has used one of his five.
    assert!(reserve(&exports, bob, later).is_ok());
}

#[test]
fn unfetched_exports_expire_and_finished_ones_are_forgotten() {
    let exports = Exports::new(PathBuf::from("/nowhere"));
    let owner = Uuid::now_v7();
    let at = Instant::now();
    let waiting = reserve(&exports, owner, at).unwrap();
    ready(&exports, waiting, at);
    assert!(
        exports
            .sweep(at + KEEP_FOR - Duration::from_secs(1))
            .0
            .is_empty()
    );
    let (dropped, _) = exports.sweep(at + KEEP_FOR);
    assert_eq!(dropped.len(), 1);
    assert_eq!(dropped[0].id, waiting);
    assert_eq!(
        exports.status(waiting, owner).unwrap().state,
        State::Expired
    );
    assert_eq!(
        exports.take(waiting, owner, at).unwrap_err(),
        NotReady::Expired
    );
    // Fifteen minutes after it expired, it is forgotten.
    assert!(exports.sweep(at + KEEP_FOR * 2).0.is_empty());
    assert!(exports.status(waiting, owner).is_none());
    assert_eq!(
        exports.take(waiting, owner, at).unwrap_err(),
        NotReady::Unknown
    );
}

#[test]
fn a_build_that_never_reports_back_fails_after_its_limit() {
    let exports = Exports::new(PathBuf::from("/nowhere"));
    let owner = Uuid::now_v7();
    let at = Instant::now();
    let id = reserve(&exports, owner, at).unwrap();
    let (_, stuck) = exports.sweep(at + MAX_BUILD_TIME);
    assert!(stuck.is_empty());
    let (_, stuck) = exports.sweep(at + MAX_BUILD_TIME + SWEEP_GRACE);
    assert_eq!(stuck, [PathBuf::from("/nowhere")]);
    let status = exports.status(id, owner).unwrap();
    assert_eq!(status.state, State::Failed);
    assert!(status.failure.unwrap().contains("30 minutes"));
    // The admin may start another.
    assert!(reserve(&exports, owner, at + MAX_BUILD_TIME + SWEEP_GRACE).is_ok());
}

#[test]
fn a_download_is_taken_once_and_given_back_if_it_cannot_be_recorded() {
    let exports = Exports::new(PathBuf::from("/nowhere"));
    let owner = Uuid::now_v7();
    let at = Instant::now();
    let id = reserve(&exports, owner, at).unwrap();
    assert_eq!(exports.take(id, owner, at).unwrap_err(), NotReady::Building);
    ready(&exports, id, at);
    assert_eq!(
        exports.take(id, Uuid::now_v7(), at).unwrap_err(),
        NotReady::Unknown
    );
    assert!(exports.peek(id, owner).is_ok());
    let taken = exports.take(id, owner, at).unwrap();
    assert_eq!(taken.bytes, 100);
    assert_eq!(
        exports.take(id, owner, at).unwrap_err(),
        NotReady::Downloaded
    );
    exports.untake(id, Utc::now());
    assert!(exports.take(id, owner, at).is_ok());
}

#[sqlx::test(migrations = "./migrations")]
async fn exports_nobody_downloads_are_deleted_after_fifteen_minutes(db: PgPool) {
    let (app, state) = seeded(&db).await;
    let _cleanup = RemoveOnDrop(state.exports.dir().to_owned());
    let thomas = testing::persona(&db, "tkanz").await;
    let res = start(&app, &thomas, json!({ "includeAudit": true })).await;
    let id = id_of(&res);
    let status = settled(&app, &thomas, &id).await;
    assert_eq!(status["state"], "ready");
    assert!(status["expiresAt"].is_string());
    assert_eq!(files_in(state.exports.dir()).len(), 1);
    // A HEAD does not use up the download.
    let head = Req::head(status["downloadUrl"].as_str().unwrap())
        .user(&thomas)
        .send(&app)
        .await;
    assert_eq!(head.status, StatusCode::OK);
    assert_eq!(head.header("content-type"), Some("application/zip"));
    let estimate = Req::get("/api/export/estimate")
        .user(&thomas)
        .send(&app)
        .await;
    assert_eq!(estimate.json["current"]["id"], id.as_str());
    assert_eq!(estimate.json["current"]["state"], "ready");

    sweep(&state, Instant::now() + KEEP_FOR).await;
    assert!(files_in(state.exports.dir()).is_empty());
    let res = Req::get(status["downloadUrl"].as_str().unwrap())
        .user(&thomas)
        .send(&app)
        .await;
    assert_eq!(res.status, StatusCode::NOT_FOUND);
    assert_eq!(
        res.message(),
        "This export was deleted because it wasn't downloaded within 15 minutes. Start a new one."
    );
    let expired: Vec<Value> = sqlx::query_scalar(
        "SELECT details FROM audit_log WHERE action = 'export.expired' AND subject_id = $1",
    )
    .bind(&id)
    .fetch_all(&db)
    .await
    .unwrap();
    assert_eq!(expired.len(), 1);
    assert_eq!(expired[0]["options"]["includeAudit"], true);
}

#[test]
fn leftovers_are_deleted_and_the_directory_kept_private() {
    let dir = std::env::temp_dir()
        .join("sl-site-test-exports")
        .join(Uuid::now_v7().simple().to_string());
    fs::create_dir_all(&dir).unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
    fs::write(dir.join("0123.zip"), b"left from an earlier run").unwrap();
    fs::write(dir.join("4567.zip"), b"and another").unwrap();
    let exports = Exports::new(dir.clone());
    assert_eq!(exports.prepare().unwrap(), 2);
    assert!(files_in(&dir).is_empty());
    let mode = fs::metadata(&dir).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o700);

    // New files are the owner's alone, under random names.
    let (_, first) = private_file(&dir).unwrap();
    let (_, second) = private_file(&dir).unwrap();
    assert_ne!(first, second);
    let mode = fs::metadata(&first).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);

    // A link in place of the directory is refused.
    let link = dir.with_extension("link");
    std::os::unix::fs::symlink(&dir, &link).unwrap();
    assert!(Exports::new(link.clone()).prepare().is_err());
    fs::remove_file(&link).unwrap();
    fs::remove_dir_all(&dir).unwrap();
}

#[sqlx::test(migrations = "./migrations")]
async fn images_come_from_whichever_storage_holds_them(db: PgPool) {
    let config = Config {
        s3: Some(crate::media::tests::fake_s3(Duration::ZERO).await),
        ..testing::config()
    };
    crate::seed::run(&db, &testing::config()).await.unwrap();
    let (app, state) = app_and_state(&db, config).await;
    let _cleanup = RemoveOnDrop(state.exports.dir().to_owned());
    let thomas = testing::persona(&db, "tkanz").await;

    // One upload goes to S3 through the API.
    let jpeg = crate::media::process::tests::jpeg(600, 400);
    let uploaded = Req::post("/api/media")
        .user(&thomas)
        .multipart(&[("file", Some("photo.jpg"), "image/jpeg", &jpeg)])
        .send(&app)
        .await;
    assert_eq!(uploaded.status, StatusCode::CREATED, "{}", uploaded.text());
    let in_s3 = Uuid::parse_str(uploaded.json["id"].as_str().unwrap()).unwrap();
    // Another was stored in Postgres before S3 was set up.
    let in_postgres = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO media (id, content_type, width, height, variants, bytes, storage, uploaded_by)
         VALUES ($1, 'image/png', 960, 640, '{480,960}', 17, 'database', $2)",
    )
    .bind(in_postgres)
    .bind(thomas.id)
    .execute(&db)
    .await
    .unwrap();
    for (width, data) in [(480, &b"small"[..]), (960, &b"largest copy"[..])] {
        sqlx::query("INSERT INTO media_blobs (media_id, width, data) VALUES ($1, $2, $3)")
            .bind(in_postgres)
            .bind(width)
            .bind(data)
            .execute(&db)
            .await
            .unwrap();
    }

    let estimate = Req::get("/api/export/estimate")
        .user(&thomas)
        .send(&app)
        .await;
    assert_eq!(estimate.json["counts"]["media"], 2);
    let (_, download) = export_and_download(&app, &thomas, json!({ "includeMedia": true })).await;
    let files = unzip(&download.body, PASSWORD);
    let s3_copy = state.media.open(in_s3, None).await.unwrap().unwrap();
    let s3_bytes = {
        use http_body_util::BodyExt;
        s3_copy.body.collect().await.unwrap().to_bytes()
    };
    let (_, from_s3) = files
        .iter()
        .find(|(name, _)| *name == format!("media/{in_s3}.jpg"))
        .unwrap();
    assert_eq!(from_s3.as_slice(), s3_bytes.as_ref());
    let (_, from_postgres) = files
        .iter()
        .find(|(name, _)| *name == format!("media/{in_postgres}.png"))
        .unwrap();
    assert_eq!(from_postgres.as_slice(), b"largest copy");
    let media = json_file(&files, files::MEDIA);
    assert!(
        media
            .as_array()
            .unwrap()
            .iter()
            .all(|image| image["inArchive"] == true)
    );
    // The estimate measured the copy in Postgres and worked out the one in S3 from its share of the stored bytes.
    let media_bytes = estimate.json["mediaBytes"].as_u64().unwrap();
    let real = (from_s3.len() + from_postgres.len()) as u64;
    assert!(
        media_bytes.abs_diff(real) * 2 <= real,
        "{media_bytes} against {real}"
    );
    // Seed images come with the site, not uploads, so the archive has none.
    assert!(names(&files).iter().all(|name| !name.contains("seed")));
}

#[sqlx::test(migrations = "./migrations")]
async fn feedback_screenshots_come_with_the_images(db: PgPool) {
    let (app, state) = seeded(&db).await;
    let _cleanup = RemoveOnDrop(state.exports.dir().to_owned());
    let thomas = testing::persona(&db, "tkanz").await;
    let item: Uuid = sqlx::query_scalar("SELECT id FROM feedback_items WHERE status = 'planned'")
        .fetch_one(&db)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO feedback_screenshots (item_id, content_type, width, height, data)
         VALUES ($1, 'image/png', 3, 2, '\\x89504e470d0a1a0a')",
    )
    .bind(item)
    .execute(&db)
    .await
    .unwrap();

    let estimate = Req::get("/api/export/estimate")
        .user(&thomas)
        .send(&app)
        .await;
    assert_eq!(estimate.json["counts"]["feedbackScreenshotFiles"], 1);
    assert_eq!(estimate.json["counts"]["mediaFiles"], 0);

    let path = format!("media/feedback/{item}.png");
    let (_, download) = export_and_download(&app, &thomas, json!({ "includeMedia": true })).await;
    let files = unzip(&download.body, PASSWORD);
    let (_, shot) = files.iter().find(|(name, _)| *name == path).unwrap();
    assert_eq!(shot.as_slice(), b"\x89PNG\r\n\x1a\n");
    let feedback = json_file(&files, files::FEEDBACK);
    let with = feedback
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["id"] == item.to_string())
        .unwrap();
    assert_eq!(with["screenshot"]["file"], path);
    assert_eq!(with["screenshot"]["inArchive"], true);
    assert_eq!(with["screenshot"]["bytes"], 8);
    let readme = String::from_utf8(
        files
            .iter()
            .find(|(name, _)| name == files::README)
            .unwrap()
            .1
            .clone(),
    )
    .unwrap();
    assert!(readme.contains("media/feedback/ holds the screenshots"));
    assert!(readme.contains("data/feedback.json"));

    // Without images the screenshot is described but not included.
    let (_, download) = export_and_download(&app, &thomas, json!({})).await;
    let files = unzip(&download.body, PASSWORD);
    assert!(!names(&files).contains(&path));
    let feedback = json_file(&files, files::FEEDBACK);
    let with = feedback
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["id"] == item.to_string())
        .unwrap();
    assert_eq!(with["screenshot"]["inArchive"], false);
}
