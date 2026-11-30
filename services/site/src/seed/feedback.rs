//! Two pieces of demo feedback, so the portal's feedback screens and the admins' inbox have something to show in development and on previews. Seeded only with demo content (`SEED_DEMO_CONTENT=1`, never in production), once per database (recorded in `seed_markers`), so deleting them sticks.

use chrono::{TimeDelta, Utc};
use serde_json::json;
use sqlx::PgConnection;
use uuid::Uuid;

use crate::config::Config;

pub async fn run(conn: &mut PgConnection, config: &Config) -> anyhow::Result<()> {
    if !config.seed_demo {
        return Ok(());
    }
    // Seeding runs in one transaction under an advisory lock, so two instances starting at once cannot both claim the marker.
    let first_time = sqlx::query_scalar::<_, String>(
        "INSERT INTO seed_markers (name) VALUES ('feedback') ON CONFLICT (name) DO NOTHING RETURNING name",
    )
    .fetch_optional(&mut *conn)
    .await?
    .is_some();
    if !first_time {
        return Ok(());
    }
    let person = |andrew_id: &'static str| {
        sqlx::query_scalar::<_, Uuid>("SELECT id FROM users WHERE andrew_id = $1").bind(andrew_id)
    };
    let sara = person("spchoksh").fetch_optional(&mut *conn).await?;
    let evan = person("evanfost").fetch_optional(&mut *conn).await?;
    let thomas = person("tkanz").fetch_optional(&mut *conn).await?;
    let now = Utc::now();

    // A lead's bug report that an admin has planned and answered.
    if let Some(sara) = sara {
        let id = Uuid::now_v7();
        let sent = now - TimeDelta::days(2);
        sqlx::query(
            "INSERT INTO feedback_items
                 (id, kind, status, title, body, context, author_id, created_at, last_activity_at)
             VALUES ($1, 'bug', $2, $3, $4, $5, $6, $7, $7)",
        )
        .bind(id)
        .bind(if thomas.is_some() { "planned" } else { "new" })
        .bind("The ticker preview cuts off my message on my phone")
        .bind(
            "I wrote an announcement on my phone and the preview under the message only showed the first half of it.\n\nI expected it to wrap like it does on my laptop, so I could check the whole message before sending it for approval.",
        )
        .bind(json!({
            "page": "/portal/ticker/new/",
            "browser": "Safari 18",
            "os": "iOS 18.1",
            "screen": { "width": 390, "height": 844 },
            "window": { "width": 390, "height": 664 },
            "build": null,
        }))
        .bind(sara)
        .bind(sent)
        .execute(&mut *conn)
        .await?;
        if let Some(thomas) = thomas {
            let answered = sent + TimeDelta::hours(3);
            sqlx::query(
                "INSERT INTO feedback_entries (id, item_id, kind, author_id, status_from, status_to, created_at)
                 VALUES ($1, $2, 'status', $3, 'new', 'planned', $4)",
            )
            .bind(Uuid::now_v7())
            .bind(id)
            .bind(thomas)
            .bind(answered)
            .execute(&mut *conn)
            .await?;
            sqlx::query(
                "INSERT INTO feedback_entries (id, item_id, kind, author_id, body, created_at)
                 VALUES ($1, $2, 'reply', $3, $4, $5)",
            )
            .bind(Uuid::now_v7())
            .bind(id)
            .bind(thomas)
            .bind("Thanks, Sara. We can see it on an iPhone too. A fix is planned for next week, and we'll reply here when it's live.")
            .bind(answered)
            .execute(&mut *conn)
            .await?;
            sqlx::query("UPDATE feedback_items SET last_activity_at = $2 WHERE id = $1")
                .bind(id)
                .bind(answered)
                .execute(&mut *conn)
                .await?;
        }
    }

    // A director's feature request nobody has looked at yet.
    if let Some(evan) = evan {
        sqlx::query(
            "INSERT INTO feedback_items
                 (id, kind, title, body, context, author_id, created_at, last_activity_at)
             VALUES ($1, 'feature', $2, $3, $4, $5, $6, $6)",
        )
        .bind(Uuid::now_v7())
        .bind("Let directors schedule announcements ahead of time")
        .bind(
            "We often know about an event a week before we want it on the ticker. It would help to write the announcement then and pick when it goes live, instead of remembering to post it on the day.",
        )
        .bind(json!({
            "page": "/portal/ticker/",
            "browser": "Chrome 142",
            "os": "macOS",
            "screen": { "width": 1512, "height": 982 },
            "window": { "width": 1440, "height": 860 },
            "build": null,
        }))
        .bind(evan)
        .bind(now - TimeDelta::hours(5))
        .execute(&mut *conn)
        .await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use sqlx::PgPool;

    use crate::testing;

    async fn count(db: &PgPool) -> i64 {
        sqlx::query_scalar("SELECT count(*) FROM feedback_items")
            .fetch_one(db)
            .await
            .unwrap()
    }

    #[sqlx::test(migrations = "./migrations")]
    async fn demo_feedback_is_seeded_once_and_only_with_demo_content(db: PgPool) {
        let mut config = testing::config();
        config.seed_demo = false;
        crate::seed::run(&db, &config).await.unwrap();
        assert_eq!(count(&db).await, 0);

        crate::seed::run(&db, &testing::config()).await.unwrap();
        assert_eq!(count(&db).await, 2);
        let statuses: Vec<String> =
            sqlx::query_scalar("SELECT status FROM feedback_items ORDER BY status")
                .fetch_all(&db)
                .await
                .unwrap();
        assert_eq!(statuses, ["new", "planned"]);

        // Deleting them sticks across restarts.
        sqlx::query("DELETE FROM feedback_items")
            .execute(&db)
            .await
            .unwrap();
        crate::seed::run(&db, &testing::config()).await.unwrap();
        assert_eq!(count(&db).await, 0);
    }
}
