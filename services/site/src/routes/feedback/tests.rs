//! Feedback through the API: who may send, read, reply, triage and withdraw; the rules and limits; the private screenshot; the audit log, Recent activity and the overview.

use axum::Router;
use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use super::{ITEMS_PER_HOUR, PAGE, REPLIES_PER_HOUR, SCREENSHOT_WIDTH, SCREENSHOTS_PER_DAY};
use crate::media::process::tests::{jpeg, png};
use crate::models::{Committee, Role};
use crate::testing::{self, Req, Res, TestUser};

/// `POST /api/feedback` with `item` and, when given, a screenshot.
async fn send(app: &Router, user: &TestUser, item: Value, screenshot: Option<&[u8]>) -> Res {
    let item = item.to_string();
    let mut parts: Vec<(&str, Option<&str>, &str, &[u8])> =
        vec![("item", None, "application/json", item.as_bytes())];
    if let Some(bytes) = screenshot {
        parts.push(("screenshot", Some("screenshot.png"), "image/png", bytes));
    }
    Req::post("/api/feedback")
        .user(user)
        .multipart(&parts)
        .send(app)
        .await
}

fn item(kind: &str, title: &str) -> Value {
    json!({
        "kind": kind,
        "title": title,
        "description": "What happened.\nWhat I expected.",
        "context": {
            "page": "/portal/projects/?q=nova",
            "browser": "Firefox 140",
            "os": "Windows",
            "screen": { "width": 1920, "height": 1080 },
            "window": { "width": 1280, "height": 900 },
            "build": "1764518400000"
        }
    })
}

/// Sends an item of `kind` and returns its id.
async fn sent(app: &Router, user: &TestUser, kind: &str, title: &str) -> String {
    let res = send(app, user, item(kind, title), None).await;
    assert_eq!(res.status, StatusCode::CREATED, "{}", res.text());
    res.json["item"]["id"].as_str().unwrap().to_owned()
}

/// An admin, the Tech director, an Events lead and a member without a role.
async fn people(db: &PgPool) -> (TestUser, TestUser, TestUser, TestUser) {
    let admin = testing::user(db, "fbadmin", &[(Role::Admin, None)]).await;
    let director =
        testing::user(db, "fbdirector", &[(Role::Director, Some(Committee::Tech))]).await;
    let lead = testing::user(db, "fblead", &[(Role::Lead, Some(Committee::Events))]).await;
    let member = testing::user(db, "fbmember", &[]).await;
    (admin, director, lead, member)
}

fn ids(res: &Res) -> Vec<String> {
    res.json["items"]
        .as_array()
        .unwrap_or_else(|| panic!("no items in {}", res.text()))
        .iter()
        .map(|item| item["id"].as_str().unwrap().to_owned())
        .collect()
}

async fn audit(db: &PgPool) -> Vec<(String, String, Option<Value>)> {
    sqlx::query_as(
        "SELECT action, summary, details FROM audit_log
         WHERE subject_type = 'feedback' ORDER BY created_at, id",
    )
    .fetch_all(db)
    .await
    .unwrap()
}

#[sqlx::test(migrations = "./migrations")]
async fn anyone_signed_in_sends_feedback_and_follows_only_their_own(db: PgPool) {
    let app = testing::app(db.clone()).await;
    let (admin, director, lead, member) = people(&db).await;

    // Someone without a role can send it too.
    let res = send(
        &app,
        &member,
        item("comment", "Love the new overview"),
        None,
    )
    .await;
    assert_eq!(res.status, StatusCode::CREATED, "{}", res.text());
    let mine = &res.json["item"];
    let id = mine["id"].as_str().unwrap().to_owned();
    assert_eq!(mine["kind"], "comment");
    assert_eq!(mine["status"], "new");
    assert_eq!(mine["title"], "Love the new overview");
    assert_eq!(mine["description"], "What happened.\nWhat I expected.");
    assert_eq!(mine["mine"], true);
    assert_eq!(mine["author"]["andrewId"], "fbmember");
    assert_eq!(mine["canWithdraw"], true);
    assert_eq!(mine["canReply"], true);
    assert_eq!(mine["canChangeStatus"], false);
    assert_eq!(mine["screenshot"], Value::Null);
    assert_eq!(mine["entries"], json!([]));
    // The page keeps its path, never its query string.
    assert_eq!(mine["context"]["page"], "/portal/projects/");
    assert_eq!(mine["context"]["browser"], "Firefox 140");
    assert_eq!(
        mine["context"]["screen"],
        json!({ "width": 1920, "height": 1080 })
    );

    let lead_item = sent(&app, &lead, "bug", "Save does nothing").await;

    // My feedback lists only one's own, newest first.
    let list = Req::get("/api/feedback").user(&member).send(&app).await;
    assert_eq!(list.status, StatusCode::OK, "{}", list.text());
    assert_eq!(ids(&list), [id.as_str()]);
    assert_eq!(list.json["view"], "mine");
    assert_eq!(list.json["canTriage"], false);
    assert_eq!(list.json["newCount"], Value::Null);
    assert_eq!(list.json["items"][0]["replies"], 0);
    assert_eq!(list.json["items"][0]["hasScreenshot"], false);
    let list = Req::get("/api/feedback").user(&lead).send(&app).await;
    assert_eq!(ids(&list), [lead_item.as_str()]);

    // Nobody else opens it, whatever their role; the answer does not say whether it exists.
    for other in [&lead, &director] {
        let res = Req::get(&format!("/api/feedback/{id}"))
            .user(other)
            .send(&app)
            .await;
        assert_eq!(res.status, StatusCode::NOT_FOUND, "{}", res.text());
        assert_eq!(res.message(), "We couldn't find that feedback.");
    }
    let missing = Req::get(&format!("/api/feedback/{}", Uuid::now_v7()))
        .user(&lead)
        .send(&app)
        .await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
    // Admins open everyone's and see who sent it.
    let res = Req::get(&format!("/api/feedback/{id}"))
        .user(&admin)
        .send(&app)
        .await;
    assert_eq!(res.status, StatusCode::OK);
    assert_eq!(res.json["item"]["author"]["name"], "Test fbmember");
    assert_eq!(res.json["item"]["mine"], false);
    assert_eq!(res.json["item"]["canChangeStatus"], true);
    assert_eq!(res.json["item"]["canWithdraw"], false);

    // Everyone's is for admins only.
    for other in [&member, &lead, &director] {
        let res = Req::get("/api/feedback?view=all")
            .user(other)
            .send(&app)
            .await;
        assert_eq!(res.status, StatusCode::FORBIDDEN);
    }
    let all = Req::get("/api/feedback?view=all")
        .user(&admin)
        .send(&app)
        .await;
    assert_eq!(ids(&all), [lead_item.as_str(), id.as_str()]);
    assert_eq!(all.json["newCount"], 2);
    assert_eq!(all.json["canTriage"], true);
    let bugs = Req::get("/api/feedback?view=all&kind=bug")
        .user(&admin)
        .send(&app)
        .await;
    assert_eq!(ids(&bugs), [lead_item.as_str()]);
    let bad = Req::get("/api/feedback?status=closed")
        .user(&admin)
        .send(&app)
        .await;
    assert_eq!(bad.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(bad.json["error"]["fields"]["status"].is_string());

    // Signed out, nothing.
    let res = Req::get("/api/feedback").send(&app).await;
    assert_eq!(res.status, StatusCode::UNAUTHORIZED);
    let res = Req::post("/api/feedback")
        .multipart(&[("item", None, "application/json", b"{}")])
        .send(&app)
        .await;
    assert_eq!(res.status, StatusCode::UNAUTHORIZED);

    // Sending is audited without the text.
    let entries = audit(&db).await;
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].0, "feedback.create");
    assert_eq!(entries[0].1, "Left a comment");
    assert_eq!(entries[1].1, "Reported a bug");
    let details = entries[1].2.clone().unwrap();
    assert_eq!(details["after"]["kind"], "bug");
    assert_eq!(details["after"]["screenshot"], false);
    assert_eq!(
        details["after"]["attached"],
        json!(["page", "browser", "os", "screen", "window", "build"])
    );
    assert!(!details.to_string().contains("What happened"));
}

#[sqlx::test(migrations = "./migrations")]
async fn admins_set_the_status_and_everyone_on_it_replies(db: PgPool) {
    let app = testing::app(db.clone()).await;
    let (admin, director, lead, _member) = people(&db).await;
    let id = sent(&app, &lead, "bug", "Save does nothing").await;
    let path = format!("/api/feedback/{id}");

    // Only admins change the status.
    for other in [&lead, &director] {
        let res = Req::put(&format!("{path}/status"))
            .user(other)
            .json(json!({ "status": "planned" }))
            .send(&app)
            .await;
        assert_eq!(res.status, StatusCode::FORBIDDEN, "{}", res.text());
    }
    let res = Req::put(&format!("{path}/status"))
        .user(&admin)
        .json(json!({ "status": "withdrawn" }))
        .send(&app)
        .await;
    assert_eq!(res.status, StatusCode::UNPROCESSABLE_ENTITY);
    let res = Req::put(&format!("{path}/status"))
        .user(&admin)
        .json(json!({ "status": "planned" }))
        .send(&app)
        .await;
    assert_eq!(res.status, StatusCode::OK, "{}", res.text());
    assert_eq!(res.json["item"]["status"], "planned");
    let change = &res.json["item"]["entries"][0];
    assert_eq!(change["kind"], "status");
    assert_eq!(change["from"], "new");
    assert_eq!(change["to"], "planned");
    assert_eq!(change["author"]["andrewId"], "fbadmin");
    assert_eq!(change["bySender"], false);
    // The same status again changes nothing.
    let again = Req::put(&format!("{path}/status"))
        .user(&admin)
        .json(json!({ "status": "planned" }))
        .send(&app)
        .await;
    assert_eq!(again.status, StatusCode::OK);
    assert_eq!(again.json["item"]["entries"].as_array().unwrap().len(), 1);

    // The admin replies; the sender sees it and answers. Replies keep their lines and stay text.
    let res = Req::post(&format!("{path}/replies"))
        .user(&admin)
        .json(json!({ "body": "  Thanks!\r\nWe'll fix it <b>soon</b>.  " }))
        .send(&app)
        .await;
    assert_eq!(res.status, StatusCode::CREATED, "{}", res.text());
    let thread = Req::get(&path).user(&lead).send(&app).await;
    assert_eq!(thread.json["item"]["status"], "planned");
    let entries = thread.json["item"]["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[1]["body"], "Thanks!\nWe'll fix it <b>soon</b>.");
    assert_eq!(entries[1]["mine"], false);
    assert_eq!(thread.json["item"]["canWithdraw"], false);
    let res = Req::post(&format!("{path}/replies"))
        .user(&lead)
        .json(json!({ "body": "It happens on Safari too." }))
        .send(&app)
        .await;
    assert_eq!(res.status, StatusCode::CREATED);
    let last = res.json["item"]["entries"]
        .as_array()
        .unwrap()
        .last()
        .unwrap()
        .clone();
    assert_eq!(last["bySender"], true);
    assert_eq!(last["mine"], true);
    // Others cannot reply to it.
    let res = Req::post(&format!("{path}/replies"))
        .user(&director)
        .json(json!({ "body": "Me too" }))
        .send(&app)
        .await;
    assert_eq!(res.status, StatusCode::NOT_FOUND);
    // Replies need text, without hidden characters.
    for (body, message) in [
        ("   ", "Add your reply."),
        (
            "a\u{202E}b",
            "Remove the special characters from your reply.",
        ),
    ] {
        let res = Req::post(&format!("{path}/replies"))
            .user(&lead)
            .json(json!({ "body": body }))
            .send(&app)
            .await;
        assert_eq!(res.status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(res.json["error"]["fields"]["body"], message);
    }

    // The list shows the replies and the last activity.
    let list = Req::get("/api/feedback").user(&lead).send(&app).await;
    let row = &list.json["items"][0];
    assert_eq!(row["status"], "planned");
    assert_eq!(row["replies"], 2);
    assert!(row["lastActivityAt"].as_str().unwrap() > row["createdAt"].as_str().unwrap());

    // Writes need the session's CSRF token.
    let res = Req::post(&format!("{path}/replies"))
        .cookie(&lead)
        .json(json!({ "body": "No token" }))
        .send(&app)
        .await;
    assert_eq!(res.status, StatusCode::FORBIDDEN);

    let entries = audit(&db).await;
    let summaries: Vec<&str> = entries.iter().map(|entry| entry.1.as_str()).collect();
    assert_eq!(
        summaries,
        ["Reported a bug", "Marked a bug report as Planned"]
    );
    let details = entries[1].2.clone().unwrap();
    assert_eq!(details["before"]["status"], "new");
    assert_eq!(details["after"]["status"], "planned");
}

#[sqlx::test(migrations = "./migrations")]
async fn only_the_sender_withdraws_and_only_while_it_is_new(db: PgPool) {
    let app = testing::app(db.clone()).await;
    let (admin, _director, lead, member) = people(&db).await;
    let first = sent(&app, &lead, "feature", "Dark mode").await;
    let second = sent(&app, &lead, "bug", "Typo on the overview").await;

    // An admin cannot withdraw someone else's; nobody else even finds it.
    let res = Req::post(&format!("/api/feedback/{first}/withdraw"))
        .user(&admin)
        .send(&app)
        .await;
    assert_eq!(res.status, StatusCode::FORBIDDEN);
    let res = Req::post(&format!("/api/feedback/{first}/withdraw"))
        .user(&member)
        .send(&app)
        .await;
    assert_eq!(res.status, StatusCode::NOT_FOUND);

    let res = Req::post(&format!("/api/feedback/{first}/withdraw"))
        .user(&lead)
        .send(&app)
        .await;
    assert_eq!(res.status, StatusCode::OK, "{}", res.text());
    let withdrawn = &res.json["item"];
    assert_eq!(withdrawn["status"], "withdrawn");
    assert!(withdrawn["withdrawnAt"].is_string());
    assert_eq!(withdrawn["canReply"], false);
    assert_eq!(withdrawn["canWithdraw"], false);
    assert_eq!(withdrawn["entries"][0]["to"], "withdrawn");
    // Withdrawn is final: no replies, and admins cannot change it.
    let res = Req::post(&format!("/api/feedback/{first}/replies"))
        .user(&lead)
        .json(json!({ "body": "Never mind" }))
        .send(&app)
        .await;
    assert_eq!(res.status, StatusCode::CONFLICT);
    let res = Req::put(&format!("/api/feedback/{first}/status"))
        .user(&admin)
        .json(json!({ "status": "planned" }))
        .send(&app)
        .await;
    assert_eq!(res.status, StatusCode::CONFLICT);

    // Once an admin acted on it, it stays.
    let res = Req::put(&format!("/api/feedback/{second}/status"))
        .user(&admin)
        .json(json!({ "status": "in_progress" }))
        .send(&app)
        .await;
    assert_eq!(res.status, StatusCode::OK);
    let res = Req::post(&format!("/api/feedback/{second}/withdraw"))
        .user(&lead)
        .send(&app)
        .await;
    assert_eq!(res.status, StatusCode::CONFLICT);
    assert!(
        res.message()
            .starts_with("It can only be withdrawn while it")
    );

    let entries = audit(&db).await;
    let summaries: Vec<&str> = entries.iter().map(|entry| entry.1.as_str()).collect();
    assert_eq!(
        summaries,
        [
            "Requested a feature",
            "Reported a bug",
            "Withdrew a feature request",
            "Marked a bug report as In progress",
        ]
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn what_is_sent_is_checked_field_by_field(db: PgPool) {
    let app = testing::app(db.clone()).await;
    let lead = testing::user(&db, "fblead", &[(Role::Lead, Some(Committee::Events))]).await;

    let res = send(
        &app,
        &lead,
        json!({ "title": "  ", "description": "", "context": { "page": "https://evil.example/" } }),
        None,
    )
    .await;
    assert_eq!(
        res.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        res.text()
    );
    let fields = &res.json["error"]["fields"];
    assert!(
        fields["kind"]
            .as_str()
            .unwrap()
            .starts_with("Choose what you")
    );
    assert_eq!(fields["title"], "Add the title.");
    assert_eq!(fields["description"], "Add the description.");
    assert_eq!(
        fields["context.page"],
        "We couldn\u{2019}t read the page you were on. Untick it and send again."
    );

    let mut long = item("bug", &"t".repeat(121));
    long["description"] = json!("d".repeat(4001));
    let res = send(&app, &lead, long, None).await;
    let fields = &res.json["error"]["fields"];
    assert_eq!(
        fields["title"],
        "Keep the title to 120 characters or fewer."
    );
    assert_eq!(
        fields["description"],
        "Keep the description to 4,000 characters or fewer. It has 4,001 now."
    );

    // Markup is kept as text; what was left unticked stays out.
    let res = send(
        &app,
        &lead,
        json!({
            "kind": "feature",
            "title": "<script>alert(1)</script>",
            "description": "<img src=x onerror=alert(1)>",
            "context": { "page": null, "browser": "Chrome 142" }
        }),
        None,
    )
    .await;
    assert_eq!(res.status, StatusCode::CREATED, "{}", res.text());
    assert_eq!(res.json["item"]["title"], "<script>alert(1)</script>");
    assert_eq!(
        res.json["item"]["description"],
        "<img src=x onerror=alert(1)>"
    );
    assert_eq!(
        res.json["item"]["context"],
        json!({ "page": null, "browser": "Chrome 142", "os": null, "screen": null, "window": null, "build": null })
    );

    // A body that is not the form, or an item that is not JSON, is refused.
    let res = Req::post("/api/feedback")
        .user(&lead)
        .json(item("bug", "Not a form"))
        .send(&app)
        .await;
    assert_eq!(res.status, StatusCode::BAD_REQUEST);
    let res = Req::post("/api/feedback")
        .user(&lead)
        .multipart(&[("item", None, "application/json", b"{not json")])
        .send(&app)
        .await;
    assert_eq!(res.status, StatusCode::BAD_REQUEST);
    let res = Req::get("/api/feedback/not-an-id")
        .user(&lead)
        .send(&app)
        .await;
    assert_eq!(res.status, StatusCode::NOT_FOUND);
}

#[sqlx::test(migrations = "./migrations")]
async fn each_person_has_limits_on_items_replies_and_screenshots(db: PgPool) {
    let app = testing::app(db.clone()).await;
    let lead = testing::user(&db, "fblead", &[(Role::Lead, Some(Committee::Events))]).await;
    let other = testing::user(&db, "fbother", &[]).await;

    let mut last = String::new();
    for n in 0..ITEMS_PER_HOUR {
        last = sent(&app, &lead, "comment", &format!("Comment {n}")).await;
    }
    let res = send(&app, &lead, item("comment", "One too many"), None).await;
    assert_eq!(res.status, StatusCode::TOO_MANY_REQUESTS, "{}", res.text());
    assert_eq!(res.code(), "rate_limited");
    assert!(
        res.message()
            .starts_with("You\u{2019}ve sent 10 pieces of feedback in the last hour"),
        "{}",
        res.message()
    );
    let wait: i64 = res.header("retry-after").unwrap().parse().unwrap();
    assert!((3500..=3600).contains(&wait), "{wait}");
    // Someone else is not held back.
    sent(&app, &other, "comment", "Mine still works").await;

    // Replies: the last hour's count.
    sqlx::query(
        "INSERT INTO feedback_entries (id, item_id, kind, author_id, body)
         SELECT gen_random_uuid(), $1, 'reply', $2, 'Earlier reply' FROM generate_series(1, $3)",
    )
    .bind(Uuid::parse_str(&last).unwrap())
    .bind(lead.id)
    .bind(i32::try_from(REPLIES_PER_HOUR).unwrap())
    .execute(&db)
    .await
    .unwrap();
    let res = Req::post(&format!("/api/feedback/{last}/replies"))
        .user(&lead)
        .json(json!({ "body": "One more" }))
        .send(&app)
        .await;
    assert_eq!(res.status, StatusCode::TOO_MANY_REQUESTS);
    assert!(res.header("retry-after").is_some());

    // Screenshots: the last 24 hours' count, checked before the image is decoded.
    let them: Vec<Uuid> = sqlx::query_scalar(
        "INSERT INTO feedback_items (id, kind, title, body, author_id, created_at)
         SELECT gen_random_uuid(), 'bug', 'Old', 'Old', $1, now() - interval '2 hours'
         FROM generate_series(1, $2) RETURNING id",
    )
    .bind(other.id)
    .bind(i32::try_from(SCREENSHOTS_PER_DAY).unwrap())
    .fetch_all(&db)
    .await
    .unwrap();
    for id in them {
        sqlx::query(
            "INSERT INTO feedback_screenshots (item_id, content_type, width, height, data)
             VALUES ($1, 'image/png', 1, 1, '\\x89504e47')",
        )
        .bind(id)
        .execute(&db)
        .await
        .unwrap();
    }
    let res = send(
        &app,
        &other,
        item("bug", "With a picture"),
        Some(b"not even an image"),
    )
    .await;
    assert_eq!(res.status, StatusCode::TOO_MANY_REQUESTS, "{}", res.text());
    assert!(
        res.message()
            .contains("Remove the screenshot to send this now")
    );
    // Without the screenshot it goes through.
    sent(&app, &other, "bug", "Without a picture").await;
}

#[sqlx::test(migrations = "./migrations")]
async fn the_list_comes_a_page_at_a_time(db: PgPool) {
    let app = testing::app(db.clone()).await;
    let admin = testing::user(&db, "fbadmin", &[(Role::Admin, None)]).await;
    let total = PAGE + 5;
    sqlx::query(
        "INSERT INTO feedback_items (id, kind, title, body, author_id, created_at)
         SELECT gen_random_uuid(), 'comment', 'Item ' || n, 'Text', $1, now() - make_interval(mins => n)
         FROM generate_series(1, $2) AS n",
    )
    .bind(admin.id)
    .bind(i32::try_from(total).unwrap())
    .execute(&db)
    .await
    .unwrap();
    let first = Req::get("/api/feedback").user(&admin).send(&app).await;
    assert_eq!(ids(&first).len(), usize::try_from(PAGE).unwrap());
    assert_eq!(first.json["items"][0]["title"], "Item 1");
    let before = first.json["nextBefore"].as_str().unwrap().to_owned();
    let second = Req::get(&format!("/api/feedback?before={}", urlencode(&before)))
        .user(&admin)
        .send(&app)
        .await;
    assert_eq!(second.status, StatusCode::OK, "{}", second.text());
    assert_eq!(ids(&second).len(), 5);
    assert_eq!(
        second.json["items"][0]["title"],
        format!("Item {}", PAGE + 1)
    );
    assert_eq!(second.json["nextBefore"], Value::Null);
    let bad = Req::get("/api/feedback?before=yesterday")
        .user(&admin)
        .send(&app)
        .await;
    assert_eq!(bad.status, StatusCode::UNPROCESSABLE_ENTITY);
}

fn urlencode(raw: &str) -> String {
    url::form_urlencoded::byte_serialize(raw.as_bytes()).collect()
}

#[sqlx::test(migrations = "./migrations")]
async fn admins_see_new_feedback_on_the_overview_and_in_recent_activity(db: PgPool) {
    let app = testing::app(db.clone()).await;
    let (admin, director, lead, _member) = people(&db).await;
    let first = sent(&app, &lead, "bug", "Save does nothing").await;
    sent(&app, &director, "feature", "Bulk edit").await;

    let attention = |res: &Res| {
        res.json["attention"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["kind"] == "new_feedback")
            .cloned()
    };
    let overview = Req::get("/api/overview").user(&admin).send(&app).await;
    let new = attention(&overview).expect("admins are told about new feedback");
    assert_eq!(new["title"], "2 new pieces of feedback");
    assert_eq!(new["severity"], "info");
    assert_eq!(new["action"]["label"], "Review");
    assert_eq!(
        new["action"]["href"],
        "/portal/feedback/?view=all&status=new"
    );
    for other in [&director, &lead] {
        let overview = Req::get("/api/overview").user(other).send(&app).await;
        assert_eq!(attention(&overview), None);
    }
    let res = Req::put(&format!("/api/feedback/{first}/status"))
        .user(&admin)
        .json(json!({ "status": "done" }))
        .send(&app)
        .await;
    assert_eq!(res.status, StatusCode::OK);
    let overview = Req::get("/api/overview").user(&admin).send(&app).await;
    assert_eq!(
        attention(&overview).unwrap()["title"],
        "1 new piece of feedback"
    );

    // Recent activity links admins to every item and the sender to their own.
    let link = format!("/portal/feedback/{first}/");
    let activity = Req::get("/api/activity").user(&admin).send(&app).await;
    let hrefs: Vec<Value> = activity.json["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["href"].clone())
        .collect();
    assert!(hrefs.contains(&json!(link)), "{hrefs:?}");
    let activity = Req::get("/api/activity").user(&lead).send(&app).await;
    let own: Vec<(Value, Value)> = activity.json["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| (entry["summary"].clone(), entry["href"].clone()))
        .collect();
    assert_eq!(own, [(json!("Reported a bug"), json!(link))]);
}

/// Screenshots go through the upload pipeline but stay private: not in `media`, not under `/media/`, and served only to the sender and admins, never cached.
#[tokio::test]
async fn screenshots_are_cleaned_kept_private_and_served_only_to_the_sender_and_admins() {
    let isolated = testing::IsolatedDb::new().await;
    let db = isolated.pool.clone();
    let app = testing::app(db.clone()).await;
    let (admin, director, lead, member) = people(&db).await;

    // A wide PNG with transparency, larger than a JSON body may be, is kept as one PNG at most 1920 pixels wide.
    let wide = noisy_png(2400, 300);
    assert!(
        wide.len() > crate::routes::JSON_BODY_LIMIT,
        "{}",
        wide.len()
    );
    let res = send(&app, &lead, item("bug", "Look at this"), Some(&wide)).await;
    assert_eq!(res.status, StatusCode::CREATED, "{}", res.text());
    let id = res.json["item"]["id"].as_str().unwrap().to_owned();
    let screenshot = &res.json["item"]["screenshot"];
    assert_eq!(screenshot["url"], format!("/api/feedback/{id}/screenshot"));
    assert_eq!(screenshot["width"], SCREENSHOT_WIDTH);
    assert_eq!(screenshot["height"], 240);
    let media: i64 = sqlx::query_scalar("SELECT count(*) FROM media")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(media, 0);

    for viewer in [&lead, &admin] {
        let image = Req::get(&format!("/api/feedback/{id}/screenshot"))
            .user(viewer)
            .send(&app)
            .await;
        assert_eq!(image.status, StatusCode::OK);
        assert_eq!(image.header("content-type"), Some("image/png"));
        assert_eq!(image.header("cache-control"), Some("private, no-store"));
        assert_eq!(image.header("x-content-type-options"), Some("nosniff"));
        assert_eq!(
            image.header("content-length"),
            Some(image.body.len().to_string().as_str())
        );
        assert_eq!(
            crate::media::process::sniff(&image.body),
            Some(image::ImageFormat::Png)
        );
    }
    for other in [&director, &member] {
        let image = Req::get(&format!("/api/feedback/{id}/screenshot"))
            .user(other)
            .send(&app)
            .await;
        assert_eq!(image.status, StatusCode::NOT_FOUND);
    }
    let image = Req::get(&format!("/api/feedback/{id}/screenshot"))
        .send(&app)
        .await;
    assert_eq!(image.status, StatusCode::UNAUTHORIZED);
    let public = Req::get(&format!("/media/{id}")).send(&app).await;
    assert_eq!(public.status, StatusCode::NOT_FOUND);

    // A photo is re-encoded into one copy as well.
    let res = send(&app, &lead, item("bug", "A photo"), Some(&jpeg(800, 600))).await;
    assert_eq!(res.status, StatusCode::CREATED, "{}", res.text());
    assert_eq!(res.json["item"]["screenshot"]["width"], 800);

    // Only bug reports take one, and only images that can be read.
    let res = send(
        &app,
        &lead,
        item("comment", "Hello"),
        Some(&png(10, 10, 255)),
    )
    .await;
    assert_eq!(res.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(res.json["error"]["fields"]["screenshot"].is_string());
    let res = send(
        &app,
        &lead,
        item("bug", "Not an image"),
        Some(b"GIF89a...."),
    )
    .await;
    assert_eq!(res.status, StatusCode::UNSUPPORTED_MEDIA_TYPE);
    let res = send(
        &app,
        &lead,
        item("bug", "Too big"),
        Some(&vec![0x89; 5 * 1024 * 1024 + 1]),
    )
    .await;
    assert_eq!(res.status, StatusCode::PAYLOAD_TOO_LARGE);
    // Nothing was kept from the refused ones.
    let items: i64 = sqlx::query_scalar("SELECT count(*) FROM feedback_items")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(items, 2);
}

/// A PNG with transparency whose pixels do not compress.
fn noisy_png(width: u32, height: u32) -> Vec<u8> {
    use image::{DynamicImage, Rgba, RgbaImage};
    let mut state: u32 = 0x9E37_79B9;
    let image = RgbaImage::from_fn(width, height, |_, _| {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        let [a, b, c, _] = state.to_le_bytes();
        Rgba([a, b, c, 200])
    });
    let mut bytes = Vec::new();
    DynamicImage::ImageRgba8(image)
        .write_with_encoder(image::codecs::png::PngEncoder::new(&mut bytes))
        .unwrap();
    bytes
}
