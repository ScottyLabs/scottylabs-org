# Testing

The backend has about 450 tests and the web side about 190. None of them need the internet or any secrets.

## Backend

These are the ones to trust most:

```bash
nix build .#services.x86_64-linux.site.package.passthru.checks.test
nix build .#services.x86_64-linux.site.package.passthru.checks.clippy
```

On a Mac, swap in `aarch64-darwin`. They start their own Postgres, so there's nothing to set up.

To run them by hand, open the dev shell with its Postgres up (`pitchfork start --local`), then:

```bash
cargo test -p site
```

Each test gets its own throwaway database.

## Web

```bash
cd sites/web
deno test --allow-read tests/
```

`--allow-read` is there because a few tests read source files. Without it, four fail with a permission error, not a real failure.

## What they cover

Backend tests send real requests through the whole router against a real database, with no mocks:

- who can do what: admins, Directors, leads and members
- sign-in, sessions, and the checks on every write
- the launch switches (a hidden section answers 404)
- the ticker, projects, committee pages, approvals and the activity log
- the encrypted content export, and feedback sent from the portal
- migrations, and the service staying up when the database is down

Web tests cover the logic that runs in the browser: forms and validators, expiry dates, links, and the rules for what the public pages show.

## What they don't cover

There are no browser tests, so nothing clicks through the actual screens. Try your change in a pull request preview for that.

## Before you push

Run both Nix checks. They use a different Rust toolchain from the dev shell, with lints it doesn't have, so `cargo clippy` passing locally doesn't mean the check will.

## Writing a backend test

`services/site/src/testing.rs` has helpers that build the app on a fresh database, create people with roles, and send requests as them:

```rust
#[sqlx::test(migrations = "./migrations")]
async fn directors_can_post(db: sqlx::PgPool) {
    let app = testing::app(db.clone()).await;
    let director = testing::user(&db, "evanfost", &[(Role::Director, Some(Committee::Events))]).await;

    let res = Req::post("/api/announcements")
        .user(&director)
        .json(serde_json::json!({ "message": "Hi" }))
        .send(&app)
        .await;

    assert_eq!(res.status, StatusCode::CREATED);
}
```

Requests sent with `.user(...)` carry the session cookie and the CSRF token for you.
