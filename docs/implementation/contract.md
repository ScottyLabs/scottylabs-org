# Implementation contract

This is the reference for the site content platform described in `docs/site-content-portal-spec.md`. The spec says what the site does and why. This file pins the shapes and rules every part of the code shares: the environment, the API, sign-in, permissions and limits.

If something here conflicts with the spec, this file wins for code. A change to a shape or rule goes into this file together with the code.

## Architecture

One Rust service, `services/site`, serves everything on one origin:

| Path | What |
| -- | -- |
| `/api/...` | JSON API |
| `/media/<uuid>?w=480\|960\|1920` | Uploaded images |
| everything else | The SvelteKit build in `STATIC_DIR` |

Why one origin (spec section 6): project pages at `/projects/<slug>/` need a server fallback; the session cookie is first-party and needs no CORS; and each preview deploys as one URL that works end to end.

`sites/web` is one SvelteKit app containing the public site and the portal:

- Public pages live in the `(site)` route group and are prerendered. Pages that show managed content fetch it from `/api/public/...` in the browser.
- `/projects/[slug]/` is not prerendered. The service answers it with the SPA fallback `200.html`, with the project's title and description injected, and status 404 when no published project has that slug.
- `/committees/[slug]/` is prerendered for the seven slugs.
- The portal lives under `/portal/` with `ssr = false` and `prerender = false`, so the service answers every portal path with `200.html`.

Local development runs Vite on port 5173 and the service on 127.0.0.1:8080. Vite proxies `/api` and `/media` to the service (or to `SITE_SERVICE_URL` when set), so the browser sees one origin, as in production.

The service speaks HTTP/1.1 only (`server::serve`); kennel's Caddy, its health probe and Vite's proxy all do.

Production answers only on its own host (`host_redirect::canonical_host`). When the `APP_URL` host is `scottylabs.org` or `www.scottylabs.org`, a request that names another host is answered `308` to the same path and query on `APP_URL` (`Cache-Control: public, max-age=86400`) for `GET` and `HEAD`, and `403 forbidden` otherwise. `/api/health` is exempt for kennel's probe on `127.0.0.1`, and requests without a host pass.

## Environment

| Variable | Where it comes from | Required |
| -- | -- | -- |
| `DATABASE_URL`, `PGUSER` | kennel, or the dev shell | yes. The service starts without the database and connects in the background (see "Availability") |
| `DATABASE_POOL_SIZE` | anywhere | optional. Request pool connections, 1 to 50, default 10 |
| `APP_URL` | kennel; the dev shell sets `http://localhost:5173` | yes. The service refuses to start without it |
| `PORT` | kennel. Binds `127.0.0.1:$PORT`; kennel's Caddy and health probe are on the same host | in deploys |
| `SITE_BIND_ADDR` | dev shell, `127.0.0.1:8080`. Wins over `PORT` when set, so binding all interfaces is always an explicit choice | local |
| `STATIC_DIR` | flake `env`. Unset locally, where Vite serves pages | in deploys |
| `S3_ENDPOINT`, `S3_BUCKET`, and the key as `AWS_ACCESS_KEY_ID` and `AWS_SECRET_ACCESS_KEY` | kennel `garage` provisioner in deploys; the dev shell names the key `S3_ACCESS_KEY` and `S3_SECRET_KEY`, which win when both are set. `S3_REGION` defaults to `garage` | optional. Without them media is stored in Postgres; a partial set logs which are missing, and startup logs where uploads go |
| `OIDC_CLIENT_ID`, `OIDC_CLIENT_SECRET`, `KEYCLOAK_URL`, `KEYCLOAK_REALM`, `OAUTH_RELAY_URL`, `PROJECT_GROUP`, `PROJECT_ADMIN_GROUP` | governance `oidc_client` | optional. Sign-in through Keycloak is on only when all seven are set, and on a production host only when `OAUTH_RELAY_URL` is the site's own callback (see "Ricochet relay"). A partial set logs which are missing |
| `ANDREW_ID_CLAIM` | a deployment whose Keycloak has a mapper for it | optional. Names an ID token claim that holds the Andrew ID; when set it decides alone (see "Keycloak sign-in") |
| `ALLOW_SHARED_RELAY` | production; a plain value declared in `secretspec.toml`, not a secret | optional. `1` keeps Keycloak sign-in on for a production host whose `OAUTH_RELAY_URL` is the shared relay, and logs a warning at every start; `0` or unset requires `OAUTH_RELAY_URL` to be the site's own callback. Any other value stops startup (see "Ricochet relay") |
| `PORTAL_DEV_LOGIN` | dev shell sets `1`; the preview profile defaults it to `1` | optional |
| `PORTAL_DEV_LOGIN_KEY` | OpenBao, preview profile only | optional. At least 16 characters; a shorter key leaves dev sign-in off |
| `SEED_DEMO_CONTENT` | dev shell; the preview profile defaults it to `1` | optional |
| `GOVERNANCE_SYNC` | `1` or `0`; declared in `secretspec.toml` so a deployment can turn it off | optional. Unset, the governance sync runs everywhere except local development with open dev sign-in. Any other value stops startup |
| `PUBLIC_SECTIONS` | anywhere; a plain value declared in `secretspec.toml`, not a secret | optional. The public sections live until an admin saves a state on the Public site screen: `projects`, `committees` and `ticker`, separated by commas or spaces, or `all` or `none`; any other word stops startup. Unset, all are live when the `APP_URL` host is `localhost`, a loopback address or a `*.scottylabs.net` preview, and all are hidden on every other host, production included (see "Public site") |
| `PUBLIC_POSTHOG_KEY`, `PUBLIC_POSTHOG_HOST` | governance `posthog` feature, prod profile; kennel serves them to the browser in `/_app/env.js` and passes them to the service | optional. Page views on public pages are sent only when both are set, and the service then lets public pages connect to the host (see "Page headers and privacy") |
| `EXPORT_DIR` | anywhere; a plain path, not a secret | optional. An absolute path where content exports are built and wait to be downloaded (see "Content export"). Unset, `/tmp/scottylabs-site-exports-<bind address>`. Set it to a directory on disk where `/tmp` is a RAM-backed tmpfs, because an export with images is about as large as all the uploads |
| `RUST_LOG` | anywhere | optional. Unset, `info,site=debug` |

### Dev login rules

Enforced in the service (`config::dev_login_mode`):

1. Off unless `PORTAL_DEV_LOGIN=1` and `SEED_DEMO_CONTENT=1`; `GET /api/auth/config` says `devLogin: false` otherwise.
1. Always off when the `APP_URL` host is `scottylabs.org` or `www.scottylabs.org`.
1. When `APP_URL` is not `localhost` or `127.0.0.1`, `PORTAL_DEV_LOGIN_KEY` must be set and the request must send the same key, compared in constant time. There, `GET /api/auth/config` lists no personas; `POST /api/auth/dev-personas` with the key does.
1. Only the seeded personas below can be used. Away from `localhost` and `127.0.0.1`, never one who has signed in there with Keycloak (`keycloak_sub` or `keycloak_linked_at` set).
1. A dev session lasts 8 hours at most, and works only while dev sign-in is on and, on previews, with the key it was made with: turning dev sign-in off or changing the key ends it.

## Seed data

Seeding runs at startup inside one transaction and only inserts what is missing, so it is safe on every restart and never overwrites edits. The ticker and the demo feedback are each seeded once per database (recorded in `seed_markers`), so deleting them sticks.

Always seeded:

- The seven committees with colors from the Team page and their tints.
- Each committee page, published, with the content from the Figma prototype.
- The published projects of the Projects page design, with their screenshots. TartanHacks is seeded as the featured project when none is.
- The CollegeCart announcement, live for 30 days from first seed.

Seeded only when `SEED_DEMO_CONTENT=1` (dev shell, previews):

- The other sample announcements from the Figma ticker.
- Two pieces of demo feedback.
- Personas for dev login, with roles:

| Andrew ID | Name | Role |
| -- | -- | -- |
| `tkanz` | Thomas Kanz | admin |
| `evanfost` | Evan Foster | director, events |
| `apallati` | Anish Pallati | director, tech |
| `spchoksh` | Sara Chokshi | lead, events, can post to the ticker, edits Nova |
| `newmember` | New Member | no role |

Bundled seed images live in `sites/web/static/seed/` and are referenced as `/seed/...`. Each seed photo also has a `-480.jpg` copy, and a `-960.jpg` one where that is at most 80% of its width, written by `sites/web/scripts/seed-sizes.ts`.

## Conventions

### Rust

- Edition 2024, nightly toolchain from kennel. Format with `cargo fmt`. `cargo clippy` clean, on the dev shell's nightly and on the stable toolchain the Nix checks (`site-clippy`, `site-test`) use in CI. Files the tests read with `include_str!` must be listed in `extraSources` in `flake.nix`.
- `sqlx` with runtime-checked queries (`query`, `query_as`, `query_scalar`). Do not use the `query!` macros, which need a database at compile time. `sqlx::migrate!` is fine.
- Migrations are additive. `db::migrate` accepts applied migrations it does not know, so a release also starts against the schema of the release after it.
- IDs are `Uuid::now_v7()`.
- Handlers return `Result<T, AppError>` (`src/error.rs`). Errors serialize as `{ "error": { "code", "message", "fields"? } }` with the matching status: `bad_request` 400, `validation_failed` 422, `unauthenticated` 401, `forbidden` 403, `not_found` 404, `conflict` 409, `method_not_allowed` 405, `payload_too_large` 413, `unsupported_media_type` 415, `rate_limited` 429, `upstream_failed` 502 (a service this one depends on, such as the governance repository, is down or sent something unusable), `unavailable` 503 (with `Retry-After: 5`; the database is unreachable or too slow, the service is starting, or it is busy), `auth_not_configured` 503, `internal` 500. Internal errors log the cause and never return it.
- An id in a path that is not one answers 404 in the error shape (`routes::common::parse_id`). A wrong method on an API route answers 405 with `Allow`; an unknown API path answers 404.
- Messages are for people: plain sentences that say what to do. "Write a message of 90 characters or fewer." not "message: invalid length".
- JSON structs use `#[serde(rename_all = "camelCase")]`. Enums serialize as their snake_case names (`"in_development"`), matching `sites/web/src/lib/api/types.ts`.
- Read request bodies with `crate::json::Json` (`src/json.rs`), whose rejections use the API error shape. Responses can use `axum::Json`.
- Shared route helpers live in `routes::common`: `blocking`, `query_param` (drops control characters from filters and searches), `parse_id(raw, what)`, `no_store`, `quoted` and `PUBLIC_CACHE`. CPU-bound work, such as sanitizing rich text, decoding images and searching, runs on the blocking pool.
- Every write that changes content or roles writes an audit entry with `audit::record` or `audit::record_details` in the same transaction (see "Audit log").
- Authorization lives in `src/permissions.rs` as pure functions over `Viewer`, unit tested. A handler must call them; hiding a button in the UI is never the check. A write that depends on a role also calls `permissions::recheck(conn, viewer)` inside its transaction, which reads the viewer's roles and lead projects again and share-locks the role rows until the transaction ends.
- Lock order: a decision locks the approval before its subject, and project and announcement writes lock a waiting approval before the project or announcement. Advisory lock keys in use: 724501 (seeding), 724610 (the live ticker set), 724620 (governance sync), 724630 (a person's upload quota), 724640 (retention), 724650 (a person's feedback quota), `hashtext('projects.featured')` and `hashtext('public_sections')`.
- No `unwrap` or `expect` outside startup and tests.
- Tests build the app, users and requests with `src/testing.rs`. A test that spends seconds away from the database uses `testing::IsolatedDb` with `#[tokio::test]`.
- Every request's log lines carry its method and path, never the query. Colors only on a terminal. Logs name counts, never people, for the governance sync and retention.
- No non-ASCII punctuation in source files (a commit hook rejects em dashes, smart quotes, ellipses and arrows). In Rust strings use escapes such as `\u{2019}`.

### Web

- Svelte 5 runes, SvelteKit 3, TypeScript strict. Check the installed packages in `node_modules` when unsure of an API; do not rely on memory of older versions.
- Use the tokens in `src/app.css` and the existing components. The portal UI kit lives in `src/lib/portal/ui/`. Satoshi is the site font; JetBrains Mono for inspector labels.
- Call the API through `src/lib/api/client.ts`, whose paths are relative to `/api` (`get<MeResponse>("/me")`). It adds the CSRF header and turns error bodies into `ApiError`.
- Portal pages read the signed-in person with `getPortalSession()` and show confirmations with `getToasts()` (both from `src/lib/portal/index.ts`), and render their `<h1>` straight away (`PageHeader` does), because the shell moves focus to it after navigation.
- `goto` takes `{ replace: true, reset: false }` and links take `data-sveltekit-reset="false"` to keep focus and scroll.
- A public page that writes its own meta description returns `{ ownDescription: true }` from its `load`, and the root layout leaves its default out.
- Every interactive element works with the keyboard and has a visible focus style. Honour `prefers-reduced-motion`. Text contrast meets WCAG AA.
- Links that open a new tab carry `rel="noopener noreferrer"`; `Button` and `IconButton` add it themselves.
- In Svelte markup use HTML entities (`'`, `&mdash;`) rather than typographic characters.
- Mirrors of service rules, kept in step with them: `src/lib/editor/` (`richtext.rs`), `src/lib/media/video.ts` (`blocks::video_id`), `src/lib/committees/limits.ts` and `src/lib/committees/editor/publish-checks.ts` (`blocks.rs`), `MIN_COVER_WIDTH` in `src/lib/media/images.ts`, and `matchesSearch` in `src/lib/projects/filter.ts` (`routes/projects/search.rs`).
- Portal addresses other screens link to: `/portal/?review=<approvalId>` (the approval dialog on the overview), `/portal/ticker/` (`?tab=waiting|expired`, `?highlight=<id>`), `/portal/ticker/new/` (`?from=<id>` prefills from an announcement that left the ticker), `/portal/ticker/<id>/`, `/portal/projects/?add=1` (opens the Add project dialog), `/portal/projects/<id>/`, `/portal/committees/?highlight=<slug>`, `/portal/committees/<slug>/` (redirects to `/portal/committees/<slug>/edit/`, read only for people who cannot edit the page), `/portal/site/`, `/portal/export/` and `/portal/feedback/<id>/`.

### Text and links

- **One-line fields** (`models::check_line`) are trimmed and refuse line breaks, control characters such as tab and NUL, U+2028 and U+2029, the bidirectional embeddings, overrides and isolates (U+202A to U+202E, U+2066 to U+2069), the zero width space, word joiner, byte order mark and Mongolian vowel separator: "Remove the special characters from <label>." Image alt text follows these rules, at most 300 characters.
- **Plain text over several lines** (`models::check_text`) keeps line breaks and tabs and refuses the rest of that list. It is stored and shown as text, never as HTML.
- **Rich text** (`richtext.rs`, for project descriptions and committee text blocks) keeps `p`, `br`, `strong`, `em`, `a` (`https` and `mailto:`), `ul`, `ol` and `li`, sanitized with `ammonia`; links open in a new tab. At most 4,000 visible characters. Sources over 64,000 bytes or 4,000 tags are refused before sanitizing, and the bidirectional controls are refused, also written as character references (`422` at `description` or `blocks.<i>.body`). Stored rich text is sanitized again whenever it is sent to a browser: editor answers, approvals and the public answers.
- **Stored text read back.** A stored image description that breaks the one-line rules is cleaned when read (`ImageRef::readable`) and the image kept. Approvals drop stored links the editor would refuse and images from outside the site.
- **Links** are `https` only, at most 2,048 characters, without a username or password (`models::check_https_url`). Buttons also take `mailto:` addresses and paths on this site that start with a single `/` (`check_button_url`). Video links name one YouTube or Vimeo video the page can embed (`check_video_url`, `blocks::video_id`): "Use a link to one YouTube or Vimeo video, not a channel or playlist."
- **Images** are only `/media/<uuid>` or `/seed/...`. An uploaded image must exist in `media`, and its stored width and height stand in for what the browser sent.

## Auth

### Keycloak sign-in

- `GET /api/auth/login?returnTo=/portal/...`
  - `returnTo` must start with `/portal`; anything else becomes `/portal/`.
  - Without OIDC configured, redirect to `/portal/sign-in/?error=not_configured`.
  - Create a PKCE S256 verifier, a nonce and a 32-byte random `csrf`. Store them with `returnTo` in `auth_attempts`, and set a ten-minute cookie holding `csrf` (`__Host-sl_signin` on https, `sl_signin` on http), so a sign-in finishes only in the browser that started it.
  - `state` is base64url (no padding) of `{"return_to": "<APP_URL>/api/auth/callback", "csrf": "<csrf>"}`. Ricochet reads only `return_to` (other fields are ignored) and forwards the browser there with every provider parameter unchanged: `code`, `state`, `iss`, `session_state`, `error`, `error_description`.
  - `redirect_uri` is `OAUTH_RELAY_URL`: the shared relay on previews and staging, the site's own callback in production (see "Ricochet relay"). Scopes: exactly `openid email profile`. Do not add `microprofile-jwt`: the realm offers it, and its mapper writes realm roles into a claim also named `groups`, in place of the group paths below.
  - Redirect (302) to Keycloak's authorization endpoint from discovery at `<KEYCLOAK_URL>/realms/<KEYCLOAK_REALM>`.
  - Each call to Keycloak gets 5 seconds: discovery (configuration and keys together), and each token request. A 5xx or 429 answer counts as no answer. One discovery runs at a time, without holding a lock while it runs, and a failed one is remembered for 30 seconds, during which the last good result is used, or the sign-in fails at once. Keycloak not answering ends the sign-in with `unavailable`.
- `GET /api/auth/callback?code&state` (or `?error=...`)
  - If `iss` is present it must equal `<KEYCLOAK_URL>/realms/<KEYCLOAK_REALM>` exactly (RFC 9207), on errors too; otherwise `failed`. A callback without `iss` is accepted.
  - On `error`, use up the attempt and go to `cancelled` for `access_denied`, `failed` for anything else.
  - Decode `state` and require the sign-in cookie: missing gives `expired`, another value gives `failed`. Load and delete the attempt by `csrf`. Reject attempts older than 10 minutes.
  - Exchange the code with the verifier and `redirect_uri = OAUTH_RELAY_URL`. Keycloak's `invalid_grant` gives `expired`; other token errors give `failed`. Verify the ID token (signature, issuer, audience, expiry, nonce). Only RS256 is accepted, the algorithm of the realm's signing key, so a token signed with the client secret (HS256, which discovery also lists) is refused. Keys are picked by `kid`; the realm's encryption key (`use: enc`) is skipped.
  - Read `sub`, `name`, `email`, the `groups` claim and the Andrew ID:
    - With `ANDREW_ID_CLAIM` set, that claim is the Andrew ID, and nothing else counts.
    - Otherwise the Andrew ID is `preferred_username`, trimmed and lowercased (`auth::oidc::andrew_id_of`). The ScottyLabs realm takes usernames from CMU's directory (the LDAP `uid`), only its admins can change one, and people get in only through CMU's own sign-in, so the other ScottyLabs services read it the same way. If the realm ever lets people choose a username or sign in without CMU, set `ANDREW_ID_CLAIM` to a claim Keycloak fills from the directory.
    - The token's `email` is the person's preferred address in that directory, which often is not `<andrew id>@andrew.cmu.edu`; it is stored as a contact address and never compared.
    - A token without a username shaped like an Andrew ID (or, with `ANDREW_ID_CLAIM`, without that claim) is refused with `no_andrew_id`, and nothing is linked or created.
  - Upsert the user: match `keycloak_sub`, else an existing row with that `andrew_id` (people can be added before they first sign in; linking such a row is audited), else insert. An Andrew ID whose row is linked to another `keycloak_sub` is refused with `linked_elsewhere`; an admin can reset the link (see "Sessions" and `sign-in-recovery.md`).
  - If `groups` contains `PROJECT_ADMIN_GROUP`, ensure an `admin` assignment with source `keycloak_group`.
  - End the session the browser already had, create a session that keeps Keycloak's refresh token and ID token on the server, and redirect to the attempt's `returnTo`. On any failure redirect to `/portal/sign-in/?error=<code>` with codes `cancelled`, `expired`, `failed`, `unavailable` (Keycloak did not answer), `no_andrew_id` and `linked_elsewhere`. `/api/auth/login` also sends `not_configured`, `unavailable` and, past its rate limit, `rate_limited`.
  - Every unsuccessful callback logs why, never with a code, token or secret: a provider `error` (warn, with `error` and `error_description`), a refused code exchange (warn, with Keycloak's `error` and `error_description`), a missing sign-in cookie or an unknown, used or stale attempt (info), and every other failure (warn). Text taken from the URL is cut to 200 characters.
  - The audit log records sign-ins (`auth.sign_in`, Keycloak and dev), sign-outs (`auth.sign_out`), first links of people added before they signed in (`auth.link`), refused identities (`auth.identity_refused`: Keycloak vouched for the account, but it named no Andrew ID, or the Andrew ID is linked elsewhere) and refused dev sign-ins as someone who signs in with Keycloak (`auth.sign_in_failed`, `linked_account`), never a code or token. Failures that prove nobody's identity (cancelled, refused codes, wrong issuer, Keycloak unavailable, a wrong preview key) are only logged, not audited.

### Ricochet relay

- Staging and previews share `https://oauth.scottylabs.org/oauth2/callback`, which sends the browser on to `state.return_to`. It refuses `www.scottylabs.org` and plain http.
- Production signs in through the same relay, with `ALLOW_SHARED_RELAY=1` in its profile. The callback works the same when Keycloak redirects straight to it with `code`, `state`, `session_state` and `iss`; `state.return_to` is not used.
- The service checks this at startup (`config::relay_guard`): when the `APP_URL` host is not `localhost`, a loopback address or a `*.scottylabs.net` host, Keycloak sign-in is on only if `OAUTH_RELAY_URL` is exactly `<APP_URL>/api/auth/callback` or `ALLOW_SHARED_RELAY=1`. Otherwise sign-in stays off, startup logs one error naming the two settings, and `/api/auth/config` says `oidc: false`. With `ALLOW_SHARED_RELAY=1`, startup logs a warning instead.
- Development: kennel runs Ricochet as the pitchfork process `ricochet` on `127.0.0.1:8090` with `RICOCHET_DEV=1`, which accepts any http loopback `return_to`. The `scottylabs-org-dev` client allows only `http://localhost:8090/oauth2/callback`.
- Open the portal at `http://localhost:5173` in development, not `http://127.0.0.1:5173`. Sign-in returns to `APP_URL` (`http://localhost:5173`), and the sign-in cookie set on another host is not sent there, so the callback ends with `error=expired`.
- The pitchfork `site` process loads the dev profile's secrets with `secretspec export` before `cargo run`, as the dev shell does, because kennel starts processes without them, and sets `RUST_LOG=info,site=debug`. Without an OpenBao token it starts anyway, with dev sign-in only. Log in once with `nix run git+https://git.cmu.dev/ScottyLabs/kennel#login`.

### Where roles come from

Authorization reads only `role_assignments`. Three things write to it:

- **Admins from `PROJECT_ADMIN_GROUP`** (`/projects/scottylabs-org/admins`) in the token's `groups` claim, at every sign-in and every check of a session with Keycloak (see "Sessions"), with source `keycloak_group`. Removing someone's admin role on the People page, or changing it to another role, writes a row to `admin_group_opt_outs` in the same transaction, and the group then gives them no admin role; the row goes when a token shows they left the group, or when an admin gives them the admin role on the People page. Governance fills that group with the UIA team leads, plus the Tech director because governance adds the Tech director to every team's leads. A `groups` list without the group, including an empty list, removes an admin role that came from the group (never the last admin). A token without the claim changes nothing. Roles added in the portal are never touched. `PROJECT_GROUP` grants nothing.
- **Directors and heads from governance's `data/committees.yaml`**, with source `governance`: each committee's `director` becomes its director, and the members of `committees.<c>.roles.*` and `committees.<c>.teams.*.roles.*` become leads of that committee (can post to the ticker, which needs approval; no projects). Tech is left out of the head sync, because its leads live in governance's team files. The organization director is never made an admin.
  - A head who already has a role in the committee is left alone. A governance director or lead whom governance stops listing is removed, a lead with their projects, and a director also when governance names no successor. More than 2 committees losing their director that way in one run reads as a broken file: nobody is removed and the run says so. A committee missing from the file keeps its governance roles, and the run says so.
  - Editing a lead on the People page makes it `portal`, so later syncs keep it; when governance stops listing such a lead, the sync says so once in `messages` and in the activity log ("Kept ... as a lead in ..."). Directors the People page gave are kept and named in `messages` on every run.
  - The People page has the last word. Removing a director or lead role there, moving it to another committee, or changing a director to a lead writes a row to `governance_opt_outs` in the same transaction, with the role that was taken away. A director's role taken away keeps the sync from giving that person any role in that committee; a lead's role only from making them a lead again. Each run says so in `messages` while governance lists them there, and the row is deleted once governance lists the person in that committee neither as director nor as a head. To give the role back, add it on the People page.
  - `governance_directors` and `governance_heads` hold who governance listed at the last sync, and `governance_sync_status` the last run's messages or why it failed, for the People page.
- **Everything else in the portal**: admins, directors and leads added on the People page, with source `portal`.

Committee roles are not in the Keycloak token: governance creates Keycloak groups only for tech teams and projects. The portal does not read Grouper, which is generated from the same `committees.yaml` and syncs only to Google Groups.

The governance sync runs from the admin Sync button, at startup (in the background, once the database is ready, with a one minute limit) and every six hours while the service runs. A failed run logs a warning and leaves roles as they were; from the Sync button, a governance repository that is down or unusable answers `502 upstream_failed`. `GOVERNANCE_SYNC` turns it on or off; see Environment. Runs by the service itself are audited with no actor. Roles do not expire on their own.

### Sessions

- Cookie `__Host-sl_session` when `APP_URL` is https, otherwise `sl_session`. `HttpOnly`, `Path=/`, `SameSite=Lax`, `Secure` on https. Value is 32 random bytes, base64url. The database stores only its SHA-256.
- Expires after 12 hours without a request, and 7 days after creation at most (dev sessions: 8 hours). `last_seen_at` is refreshed at most once a minute.
- **Checked with Keycloak.** A Keycloak session keeps Keycloak's refresh token and latest ID token in its row (never sent to a browser). The refresh token is kept as Keycloak issued it; using it also needs the client secret, which the database does not hold. At most every 15 minutes, a request on the session starts a refresh-token grant in the background, 5 seconds at most, one at a time per session across processes (`validation_retry_at`). `invalid_grant` (account disabled, signed out of Keycloak, or Keycloak's own session over) or a token for another `sub` ends the session at once (`auth.session_end`, no actor). Otherwise the new ID token's `groups` add or remove the admin role from `PROJECT_ADMIN_GROUP`, as at sign-in. When Keycloak cannot be reached the session is kept and asked again 5 minutes later, but an admin role that came only from the group stops counting 24 hours after the last confirmation (sign-in or refresh) until one succeeds; `/api/me` lists the role while `permissions.isAdmin` is false. A Keycloak session without a refresh token is never checked, so its group admin lapses 24 hours after sign-in. Dev sessions are never checked.
- A Keycloak session also ends when Keycloak's own session ends (the realm's SSO idle or maximum time, or a sign-out elsewhere), at the first check after that. So spec S-5's 12 hours and 7 days hold only while the realm's SSO session idle and maximum are at least that long.
- **Dev sessions end, not only stop working**, when dev sign-in turns off, the preview key changes, nothing is seeded, or (on previews) the person has signed in here with Keycloak: the first request on one deletes it, and startup deletes every one the configuration does not allow (`session::end_disallowed_dev_sessions`).
- Signing in (Keycloak or dev) ends the session the browser already had.
- `POST /api/auth/logout` deletes the session and clears the cookie. It answers 204, or 200 `LogoutResponse` `{ "endSessionUrl" }` when the session came from Keycloak and Keycloak's discovery lists an `end_session_endpoint` on its own origin: the URL carries `id_token_hint` and `client_id` and no return address (none is registered). The web accepts an absolute https address (http on localhost) and posts those fields as a form to the URL without its query (`endSessionForm` in `src/lib/portal/sign-out.ts`), so the ID token stays out of the address bar, history, access logs and Referer headers, and Keycloak ends its session too. Otherwise the person goes to `/portal/sign-in/?signedOut=1`.
- Admins can sign a person out everywhere (`DELETE /api/people/:id/sessions`, `auth.sessions_end`; "Sign out everywhere" in a person's role menu on the People page) and reset the link between their Andrew ID and a Keycloak account (`DELETE /api/people/:id/keycloak-link`, `auth.link_reset`, which also ends their sessions; `users.keycloak_linked_at` stays). Removing someone's last role on the People page ends their sessions too. Recovery steps are in `sign-in-recovery.md`.
- **Work kept in the tab** (`src/lib/portal/kept-changes.ts`). When a portal call gets a 401, the web sends the person to sign in and back to the page (`?returnTo=&reason=session_ended`). First the `PortalSession.onEnd` callbacks run: the project editor, the committee page editor and the ticker composer keep what the service does not have in `sessionStorage` under `sl:kept-changes:<key>` (`project:<id>`, `committee-page:<slug>`, `announcement:<id>`, `announcement:new`, `announcement:new:<from>`) as `{ userId, base, value, keptAt }`, where `base` is what the work was written on (the project's `updatedAt`, the page's `draftVersion`, the announcement's `updatedAt`). The feedback dialog keeps its draft the same way under `feedback:draft`. Back on the page, the work goes back on its own when the same person is signed in and `base` matches; the page asks ("Put my changes back" or "Discard them") when the record changed meanwhile; and work that is someone else's, older than 24 hours or not shaped like the record is dropped. Signing out clears all kept work; a session ending, and every `GET /api/me` answer, clears everything but that person's.

### CSRF and origin checks

Every `POST`, `PUT`, `PATCH` and `DELETE` under `/api/` must:

1. carry `X-CSRF-Token` equal to the session's CSRF token (from `GET /api/me`), except `/api/auth/dev-login` and `/api/auth/dev-personas`, which run before a session exists. The token is base64url of SHA-256 over a fixed prefix and the session cookie, so the database stores nothing that passes this check (`sessions.csrf_token` holds a random value no request is compared with). A session row with a `legacy_csrf_token` also passes with that value. The web client, given a 403 for a write, asks `GET /api/me` once and sends the write again when the token changed; and
1. if an `Origin` header is present, match the origin of `APP_URL`.

Authenticated endpoints send no CORS headers. Public `GET /api/public/*` endpoints send `Access-Control-Allow-Origin: *`.

### Viewer and permissions

`src/auth/extract.rs` provides two extractors:

- `Viewer`: the signed-in user with their role assignments and permissions. Rejects with 401 when there is no valid session.
- `PortalViewer`: a `Viewer` that has at least one role. Rejects with 403 otherwise. Use this on every portal endpoint except `/api/me` and `/api/feedback*`, which are for everyone signed in (see "Feedback").

`src/permissions.rs` is the single place for these rules:

| Question | Admin | Director of C | Lead in C |
| -- | -- | -- | -- |
| Use the portal | yes | yes | yes |
| Post to the ticker as source S | any S, including `club` | S = C | S = C if `can_post_ticker`; needs approval |
| Edit, extend, end announcements from S | any | S = C | own pending or sent back ones only |
| Reorder live announcements (the whole loop) | yes | yes | no |
| Edit and publish committee page C | yes | yes | no |
| Take over the edit lock of a committee page (`can_take_over_page`) | yes | no | no |
| Create, publish, archive projects owned by C | yes | yes | no |
| Open a project, drafts included (`can_view_project`) | every project | every project | those they edit |
| Edit a project's draft | yes | owned by C | if listed in `project_editors`; publishing needs approval |
| Set a project as featured, change its slug | yes | no | no |
| Approve or send back for C | yes | yes | no |
| See people | all | people with a role in C | no |
| Add, change, remove leads in C | yes | yes, for people with no other role (`can_appoint_person_with`) | no |
| Add, change, remove directors and admins | yes | no | no |
| Sync directors and heads from governance | yes | no | no |
| List and delete uploads (`can_manage_media`) | yes | no | no |
| See public sections that are not live, on the public pages | yes | yes | yes |
| Make a public section live or hide it | yes | no | no |
| Download a content export (`can_export_content`); each export only by the admin who started it | yes | no | no |
| Send feedback, and open, reply to and follow one's own (`can_send_feedback`, `can_view_feedback`, `can_reply_to_feedback`); members without a role too | yes | yes | yes |
| Withdraw one's own feedback while it is new (`can_withdraw_feedback`) | yes | yes | yes |
| See everyone's feedback and who sent it, reply to any, change its status (`can_triage_feedback`, `can_change_feedback_status`) | yes | no | no |

Extra rules:

- Nobody can remove their own admin role, and the last admin cannot be removed.
- A director appointing a lead may only give them projects owned by the same committee.
- A person has at most one role per committee, and may hold roles in several committees, but only an admin can give a second committee.
- The six ticker slots are shared first come, first served, with no quota per committee.

## API

All bodies are JSON unless stated. Types are in `sites/web/src/lib/api/types.ts`. API responses that set no `Cache-Control` get `no-store`.

### Public (no auth, `Cache-Control: public, max-age=60, stale-while-revalidate=600, stale-if-error=86400`)

| Method and path | Response |
| -- | -- |
| GET `/api/health` | `200 ok` (plain text) once migrations and seeding are done and the database answers within 1.5 s; otherwise `503` with `starting` or `unavailable` and `Retry-After` |
| GET `/api/public/ticker` | `PublicTickerResponse`: live, unexpired, ordered by `position` then `starts_at` |
| GET `/api/public/projects?committee=&q=` | `PublicProjectsResponse`: published, featured first, then by name. `committee` keeps the projects whose published version belongs to that committee. `q` keeps those where every word appears, ignoring case and accents, in the name, summary, whole description, committee name, kind or status (the words on the card); it is trimmed, cut to 100 characters, and control characters are dropped. Blank means no search. Searches count 60 a minute per visitor (`429` with `Retry-After`), and at most 4 run at once (`503` after waiting 2 s) |
| GET `/api/public/projects/:slug` | `PublicProjectResponse`; 404 when unknown or not published |
| GET `/api/public/committees` | `PublicCommitteesResponse`: the committees whose page is published, in `sort_order` |
| GET `/api/public/committees/:slug` | `PublicCommitteePageResponse`, with the committee's published projects as the same cards the project list returns; 404 for unknown slugs and until the page is published |

While a section is not live (see "Public site"), people without a role in the portal get `404` from its endpoints (the ticker: `{ "announcements": [] }`), committee pages come with an empty `projects` while Projects is not live, and every answer about a hidden section is `private, no-store`.

### Auth and session

| Method and path | Response |
| -- | -- |
| GET `/api/auth/config` | `AuthConfigResponse` |
| GET `/api/auth/login?returnTo=` | 302 |
| GET `/api/auth/callback` | 302 |
| POST `/api/auth/dev-login` | `DevLoginInput` to 204 with cookie |
| POST `/api/auth/dev-personas` | `DevPersonasInput` to `DevPersonasResponse`; 403 when dev sign-in is off or the key is wrong |
| POST `/api/auth/logout` | 204, or 200 `LogoutResponse` (see "Sessions") |
| GET `/api/me` | `MeResponse`, or 401 |

### Ticker

| Method and path | Who | Notes |
| -- | -- | -- |
| GET `/api/announcements?tab=live\|waiting\|expired&before=` | portal | `AnnouncementListResponse`, with `counts` (`{ live, waiting, expired }` as this person sees them) and `approvers` (for leads, the directors of each committee they post for). `waiting` holds pending and sent back: a person's own submissions plus those from sources they manage. Leads see their own plus live ones. `expired` keeps 90 days and comes 50 at a time, newest first by when each left the ticker (`coalesce(ended_at, expires_at)`, then id): `nextBefore` is the `before` for the next page (`<RFC 3339 time in microseconds>_<id>`, opaque to the web), null on the last page and on the other tabs, which ignore `before`. A `before` that is not one answers `422` at `before` |
| GET `/api/announcements/:id` | portal | `AnnouncementResponse`. A waiting one only for its author and those who manage its source; 404 otherwise |
| POST `/api/announcements` | may post | `201 AnnouncementResponse`. Live at once for admins and directors. For leads, creates a `pending_approval` announcement and an approval |
| PATCH `/api/announcements/:id` | may edit | Partial `AnnouncementInput`. `409` once it has left the ticker |
| POST `/api/announcements/:id/extend` | may manage | Body `{ "days": 7 }`, 1 to 30. The new expiry is capped at 30 days after the request; `422` when that gains nothing. `409` unless live |
| POST `/api/announcements/:id/end` | may manage | Sets `state = ended`, `ended_at = now()`. `409` unless live |
| POST `/api/announcements/:id/repost` | may post from its source | Body `{ "expiresAt" }`. `201` with a new announcement copied from an expired or ended one |
| PUT `/api/announcements/order` | reorder | Body `{ "ids": [...] }`, the live ones in their new order. Answers the live tab's `AnnouncementListResponse` |
| DELETE `/api/announcements/:id` | creator of a pending or sent back one, or manager | 204 |

Rules:

- Message 1 to 90 characters on one line. `linkUrl` optional. `expiresAt` in the future and at most 30 days ahead when posting, editing or reposting.
- At most 6 live at once; posting or approving a seventh fails with `conflict` and says to end one first. Every write that can add to or reorder the live set takes `pg_advisory_xact_lock(724610)` before counting. A new or approved announcement joins the end of the loop.
- Editing a pending or sent back announcement resubmits it: the row returns to `pending_approval` and a new approval with the new snapshot takes the place of the waiting one, credited to the original author. An approver who edits someone else's waiting announcement leaves it waiting the same way. Waiting announcements cannot move to the `club` source, because approvals belong to a committee.
- Approving (`announcements::apply_approval`) keeps the lead's chosen `expiresAt`; if it is less than 5 minutes away, approval fails with `validation_failed` at `expiresAt` and asks the approver to send it back for a later time. It publishes the snapshot (`starts_at` the time of approval, `approved_by`). Both hooks refuse with `conflict` an approval that is not the announcement's open submission.
- Web: `#lib/ticker/Ticker.svelte` without props fetches `/api/public/ticker` in the browser, and again every 5 minutes; pass `announcements` and `variant="card"` to show a given list inside a card.

### Committee pages

| Method and path | Who |
| -- | -- |
| GET `/api/committee-pages` | portal |
| GET `/api/committee-pages/:slug` | portal (read only unless `canEdit`) |
| POST `/api/committee-pages/:slug/lock` | editors: take or refresh the 5 minute edit lock; answers the `EditLock`. 409 with the holder when someone else holds it |
| POST `/api/committee-pages/:slug/lock/take-over` | admins: take the lock from whoever holds it; answers the admin's `EditLock`. The holder's next heartbeat or save gets `409` naming the admin. Audited as `committee_page.take_over` |
| DELETE `/api/committee-pages/:slug/lock` | the holder; 204, and only ever clears the caller's own lock |
| PUT `/api/committee-pages/:slug/draft` | holder of the lock. 409 when `baseVersion` is stale |
| GET `/api/committee-pages/:slug/changes` | editors. Plain sentences such as "Moved Stats above What we do" |
| POST `/api/committee-pages/:slug/publish` | editors. Body `{ "draftVersion" }`. 409 when it is not the latest; 422 with fields when the draft cannot go live |
| POST `/api/committee-pages/:slug/discard` | editors. Draft becomes the published version; 409 for a page never published |

Rules:

- **Saving a draft**: block types and widths per `BLOCK_WIDTHS`, the cover first and only once, at most 12 blocks, unique block ids (1 to 64 letters, digits, `-` and `_`), stats 2 to 4 items, a gallery 0 to 6 images, at most 20 teams, and the rules in "Text and links".
- **Publishing** additionally requires a cover photo, uploaded covers at least 1,200 pixels wide ("Use a cover photo at least 1,200 pixels wide. This one is <n> pixels wide." at `blocks.0.image`; `/seed/` images are exempt), alt text on every image (cover, image blocks, gallery photos, video posters), a photo in every image block, 3 to 6 photos in a gallery, a link in every video block, at least one team in a Teams block and a value for every Stats number.
- **Field paths.** Validation errors name fields `blocks.<index>.<prop>` (for example `blocks.3.items.1.value` or `blocks.0.image.alt`) and `settings.<field>`, by position in the document that was sent. `blocks` alone is about the page as a whole.
- **Text limits**, in characters after trimming: tagline 120; headings 80; captions 200; quotes, call to action text and the teams introduction 240; Stats value 12 and label 60; team name 40 and description 140; attribution 80; button label 40; video title 80; index description 300; teams line 120; meeting time 60; room 80; Slack channels 80. Text bodies hold 4,000 visible characters. Plain text fields are one line.
- **Stored forms.** Text that is only empty paragraphs becomes `""`. Quotes are stored without quotation marks; the page adds them. Team channels, like `settings.slackChannel`, are stored lower case without `#`. A button with neither label nor link becomes `null`.
- **The edit lock.** Saving, publishing and discarding also take a free or lapsed lock, and all of them answer 409 with the holder's name while someone else holds a fresh lock. The editor asks to keep the lock once a minute only while the person is active, so an editor left open frees the page five to six minutes after the last activity.
- **Changes** are sentences in page order: "Moved Stats above What we do", "Made What we do full width", "Added an image block", "Edited Teams", "Edited the cover", then "Removed Quote" and "Changed the page settings". A text block is named by its heading, any other block by its type. The list is empty when nothing changed; a page never published gets one sentence saying so.
- A published page is sanitized once per version for reading (`committee_pages::published_for_reading`).

### Projects

| Method and path | Who |
| -- | -- |
| GET `/api/projects?committee=&state=&q=` | portal; leads see their projects, directors and admins see all with `canEdit` set per row |
| POST `/api/projects` | body `{ "name", "committee" }`; creates a draft, slug from the name, unique with `-2`, `-3` |
| GET `/api/projects/:id` | `ProjectEditorResponse`. `project.approvers` lists the directors of the owning committee; `pendingApproval` is the waiting submission, or the sent back one with its note until the project is published again |
| PUT `/api/projects/:id/draft` | body `{ "doc": ProjectDoc }` |
| POST `/api/projects/:id/publish` | publishes, or for leads creates an approval (response still `ProjectEditorResponse`) |
| POST `/api/projects/:id/archive`, `/unarchive` | admin, director |
| POST `/api/projects/:id/discard` | draft becomes the published version; 409 for a project never published |
| PATCH `/api/projects/:id/settings` | admin: `{ "slug"?, "featured"? }`. A slug change records a redirect |
| PUT `/api/projects/:id/editors` | `{ "userIds": [...] }`, directors of the owner and admins |

Rules:

- Name 1 to 60 characters; summary up to 48; description up to 4,000 characters of text after sanitizing; links `https`; `repoUrl` any https host; `videoUrl` a link to one video; at most 8 media; `builtWith` drops the owner and is kept in committee order. Slugs are lowercase letters, digits and single hyphens, up to 60 characters.
- Publishing needs a summary and a cover with alt text; an uploaded cover must be at least 1,200 pixels wide (refused at `media.0`; `/seed/` images are exempt). `ProjectChecklist.coverWide` says so to the editor.
- A lead's edit to the draft, or discarding it, withdraws their waiting approval; a director's edit does not. Publishing directly and archiving withdraw a waiting approval. Approving publishes the snapshot and keeps later edits in the draft. Archived projects cannot be published or approved until they are unarchived.
- Public lists and committee pages go by the published version's committee, so a move saved in a draft shows once it is published. Discarding a draft that moved the project needs `can_publish_projects_for` the published committee, like any other move.
- At most one project is featured: featuring one stops featuring the others, under `hashtext('projects.featured')`.
- A new project never takes an address that redirects to another project, and an admin cannot rename a project to one.
- `ProjectCard.videoUrl` comes from the published version; the featured card links "Watch video" to `/projects/<slug>/#watch`.
- Web: the Projects page filters its loaded cards as you type and, from two characters, also asks `GET /api/public/projects?q=`, which reads whole descriptions; a failed request leaves the local result.

### Media

`POST /api/media`, multipart with `file` and optional `alt`, any portal user.

- At most 5 MB (`413` above; the request body limit is 6 MB). JPEG, PNG or WebP, detected from the bytes, not the name or header.
- Decode with limits: at most 12000 pixels on each side, 40 megapixels in all and 160 MB of decoded pixels (both checked from the header before decoding, so 16-bit images are refused above 20 megapixels with `413`, "That image holds too much data to process..."), and 256 MB of allocation. Two uploads decode at once and four more may wait; past that an upload answers `503 unavailable` at once. The EXIF orientation is applied.
- Re-encode, which strips metadata: JPEG at quality 82 for opaque images, PNG when the image has transparency. Stored widths are 480, 960 and 1920 where narrower than the original, plus the original capped at 1920 (a 1200 px image gives 480, 960 and 1200). `media.width` and `height` are the widest stored variant.
- Store under `media/<uuid>/<width>` in S3 when configured, otherwise in `media_blobs`.
- Each person may upload at most 100 images and 500 MB of stored variants in any 24 hours, counted under a per-person lock; past it, `429 rate_limited` with `Retry-After`.
- Respond `201 UploadResponse`. Every upload is audited (`media.upload`).

`GET /media/:id?w=`: the smallest stored variant at least `w` wide, or the largest. `Cache-Control: public, max-age=31536000, immutable`, `X-Content-Type-Options: nosniff`. Media rows are kept in memory once looked up (the 4,096 most recently used), so images in S3 keep being served while the database is briefly unreachable. Streaming an image from S3 may take 5 seconds to connect and pause 15 seconds, with no limit on the whole download; an upload to S3 has 15 seconds in all. Logs and errors name the bucket, key and status of a failed S3 call (upload, download or delete), never the presigned URL.

Admins also have `GET /api/media?limit=&uploadedBy=` (`MediaListResponse`: newest first, 50 unless `limit` says otherwise, at most 200, with `uploadedBy` and `inUse`) and `DELETE /api/media/:id` (204), which deletes the S3 objects or `media_blobs` rows, then the row, audited as `media.delete`. Pages that show a deleted image lose it, and drafts ask for another at their next save.

### Public site

| Method and path | Who |
| -- | -- |
| GET `/api/site/sections` | portal. `PublicSectionsResponse`: each section's `state`, `isDefault` (no saved state), `changedAt`, `changedBy` and `readiness` (published projects; published committee pages of 7; live announcements of 6), and `canChange` |
| PUT `/api/site/sections/:section` | admins. Body `PublicSectionInput` `{ "state": "live" \| "hidden" }`; answers `PublicSectionsResponse`. `404` for a section that does not exist |

Each section of the public site stays hidden until an admin makes it live on the portal's Public site screen (`/portal/site/`), without a redeploy (`src/launch.rs`, `src/routes/site.rs`). The sections are `projects` (`/projects` and below, `GET /api/public/projects*`, the Projects link in the site header and the home page's project links), `committees` (`/committees` and below, `GET /api/public/committees*` and the Committees link) and `ticker` (the home page ticker and `GET /api/public/ticker`; while it is hidden the hero shows its events strip).

- **Storage and defaults.** `public_sections (section, state, changed_at, changed_by)` holds a row per section an admin has saved. A section without a row follows `PUBLIC_SECTIONS` (see Environment), or, unset, is live when the `APP_URL` host is `localhost`, a loopback address or `*.scottylabs.net` and hidden on every other host. A saved state always wins; saving the default pins it. Startup logs the defaults.
- **In memory.** `AppState.launch` (`launch::Switches`) answers from what it last read, and reads the table again at most every 5 seconds, one read at a time, waiting 1 second at most. A change saved in this process applies at once; another process sees it within 5 seconds. Before the first read works it uses the defaults; after a failed read, the last state it read.
- **Who sees what.** People with a role see every section everywhere, as visitors will once it is live. Everyone else, including members without a role and anyone whose session cannot be checked because the database is not ready or fails, gets for a hidden section:
  - its pages: the `200.html` shell with status 404, which renders the normal 404 page. Project pages get no head tags and old slugs no redirect, so the answer says nothing about a project. Files that are not HTML are served as usual (the home page's pictures live under `/projects/`);
  - its public API: `404 not_found` from the projects and committees endpoints, before any database work, rate limit or search, and `{ "announcements": [] }` from the ticker;
  - while Projects is hidden, committee pages with an empty `projects`, so the page leaves out its projects block.
- **The state on every page.** The service writes `data-sl-live="<live sections>"` on the `<html>` element of every HTML answer (files, shells, the portal), and for someone signed in to the portal while any section is hidden `data-sl-viewer="admin"` or `"editor"` (`launch::mark_page`). Rules at the end of `src/app.css` read them before the first paint: `data-sl-needs` (shown only while the section shows to this visitor), `data-sl-instead` (shown only while it does not: the events strip), `data-sl-preview-of` (notes for people in the portal while the section is not live) and `data-sl-admin-only` (inside them, the link to the setting). The app reads the same attributes (`src/lib/site/sections.ts`): load guards in `src/routes/(site)/projects/+layout.ts` and `committees/+layout.ts` render the 404 page and stop client-side navigation, the ticker fetches nothing while hidden, and the portal session and the Public site screen update the attributes as people sign in and out or change a state. Pages without the attributes (Vite in development) show every section; the API enforces the switches either way.
- **Caching.**
  - Every answer about a hidden section, the 404s and empty ticker for visitors and every answer that shows an editor a hidden section (pages and JSON), is `Cache-Control: private, no-store` with `Vary: Cookie`. Editors' pages of a hidden section also carry `X-Robots-Tag: noindex`. While any section is hidden, every page an editor gets is `private, no-store`.
  - Pages for visitors keep `no-cache` and add `Vary: Cookie` while any section is hidden; their ETag covers the bytes sent, the state included, so a browser revalidating a page from before a flip gets the new one.
  - Public JSON of live sections keeps the public `Cache-Control`; a committee page without its hidden projects is public with `Vary: Cookie`. A flip reaches visitors within about a minute.
  - With every section live there is no `Vary`, and pages never look up the session.
- **Saving.** Saving the state a section already has saved changes and logs nothing; otherwise one audit entry, `public_section.live` ("Made Projects live on the public site") or `public_section.hide` ("Hid the ticker from the public site"), subject `public_section` with the section as `subject_id`, no committee, details `{ "before": { "state", "default" }, "after": { "state", "default": false } }`. Two admins at once take turns (`hashtext('public_sections')`). A change drops every last good copy (see "Availability").

### Content export

An encrypted copy of the site's content for admins, built in the background and downloaded once (`src/export/`, `src/routes/export.rs`; web `src/routes/portal/export/`, `src/lib/portal/content-export.ts`).

| Method and path | Who |
| -- | -- |
| GET `/api/export/estimate` | admins. `ExportEstimateResponse`: `counts` per kind, `dataBytes` and `auditBytes` (the JSON before compression), `mediaBytes` (the largest stored copy of every upload, and the feedback screenshots), `sizes` (the download size for each of the four option combinations) and `current` (the admin's export that is building or ready, or null). At most two estimates run at once; a third waits 3 seconds, then answers `503` |
| POST `/api/export` | admins, with CSRF. Body `ExportStartInput` `{ "password", "includeMedia", "includeAudit" }`. Answers `202` with `ExportStatus` (`state: "building"`). `422` at `password` for fewer than 12 or more than 1,024 characters (counted as Unicode code points; length is the only rule). `409` while the admin's last export is building, `503` while two are building, `429` with `Retry-After` past five starts in an hour. A ready export the admin has not downloaded gives way to the new one (`export.expired`) |
| GET `/api/export/:id` | the admin who started it (`404` for anyone else). `ExportStatus`: `state` `building` (with `bytesWritten`), `ready` (with `bytes`, `expiresAt` and `downloadUrl`), `failed` (with `failure`, a sentence), `downloaded` or `expired` |
| GET `/api/export/:id/download` | the admin who started it, once. `200` with `Content-Type: application/zip`, `Content-Disposition: attachment; filename="scottylabs-org-export-<YYYY-MM-DD>.zip"` (the day in Pittsburgh), `Content-Length` and `Cache-Control: no-store`. The file is deleted as the download starts. `409` while building, after a failure or when already downloaded; `404` once expired. `HEAD` answers the headers without using up the download |

- **Format.** One ZIP archive, every entry encrypted with AES-256 (WinZip AE-2) and the admin's password. Images are stored as they are, JSON and text are deflated, and entries carry permissions `0600`. As in every ZIP, entry names and sizes can be read without the password; their contents cannot.
- **Contents.**
  - `README.txt` (what it is, when and from which site it was exported and by whom, the options, counts, every file with its size, how to open it, the shape of each data file) and `manifest.json` (format and version, export id, time, site, exporter, schema version, options, counts, and every other file's path, size and SHA-256).
  - `data/projects.json` (every state, with `editors`, `redirects` and the settings), `data/committee-pages.json`, `data/announcements.json`, `data/approvals.json`, `data/people.json`, `data/roles.json`, `data/governance.json`, `data/public-sections.json`, `data/media.json` (upload metadata, with `file` and `inArchive`), `data/feedback.json`, `data/feedback-entries.json` and, when asked, `data/audit-log.json`. Arrays have one object per line; times are UTC; people are named by id.
  - When asked, `media/<id>.<jpg|png>`, the largest stored copy of every upload, and the feedback screenshots under `media/feedback/<item id>.<jpg|png>`. Seed images (`/seed/...`) come with the site and are not included.
  - Never: sessions, sign-in attempts, refresh and ID tokens, CSRF tokens, dev sign-in keys or fingerprints, or configuration secrets.
- **Consistency and memory.** The data files come from one `REPEATABLE READ, READ ONLY` transaction, read a page at a time. Images are read first, one at a time. The reader sends pieces of at most 64 KB through a channel of 8 to a blocking thread that compresses, encrypts and writes, so memory stays at a few pages and one image whatever the size of the export.
- **The password** is held as `Zeroizing<String>` until the archive is written, and never logged, stored, audited, echoed or put in a URL.
- **Files.** The archive is written to a new file with a random name and mode `0600` in `EXPORT_DIR`, a directory the service creates with mode `0700`; an existing one must belong to the service's user and not be a link. Startup deletes every file in it, after binding. A finished export waits 15 minutes for its download, then is deleted; a download deletes the file as it starts and streams from the open handle; a failed build deletes its file.
- **Jobs** live in one process's memory, like the rate limits: a restart forgets them, and with several replicas an export is only reachable on the one that built it. A build has 30 minutes, then is `failed`.
- **Audit** (`audit::subject::CONTENT_EXPORT`, `subject_id` the export id, no committee; Recent activity links admins to `/portal/export/`): `export.started` (actor, details `{ "options" }`), `export.downloaded` (actor, `{ "options", "bytes" }`), `export.failed` (no actor, `{ "options", "reason" }`) and `export.expired` (no actor, `{ "options", "bytes", "why" }`). No entry, log line or error holds the password.

### Feedback

Bug reports, feature requests and comments sent from the portal's Feedback button, the conversation about each, and the admins' inbox (`src/routes/feedback.rs` and `routes/feedback/`; web `src/lib/portal/feedback.ts`, `src/lib/portal/feedback/`, `src/routes/portal/feedback/`). Every route takes a `Viewer`, not a `PortalViewer`: people without a role send feedback too, and `/portal/feedback/` and below are open to them (`isOpenToEveryone` in `src/lib/portal/access.ts`).

| Method and path | Who |
| -- | -- |
| GET `/api/feedback?view=mine\|all&kind=&status=&before=` | everyone signed in. `FeedbackListResponse`: the viewer's own items, or with `view=all` everyone's (admins; `403` for others), newest first by when each was sent, 50 at a time (`nextBefore` is the `before` for the next page, as on the ticker's expired tab). `kind` is `bug`, `feature` or `comment`, `status` one of the six; anything else answers `422` at that field. `newCount` (admins only, else null) counts everyone's items that are `new` |
| POST `/api/feedback` | everyone signed in, with CSRF. A multipart form: `item`, JSON `FeedbackInput` `{ kind, title, description, context }` (at most 64 KB), and for `bug` only an optional `screenshot` file. `201` with `FeedbackItemResponse`. `422` with fields `kind`, `title`, `description`, `screenshot` and `context.<key>`; `413` and `415` for a screenshot as for uploads; `429` with `Retry-After` past the person's limits |
| GET `/api/feedback/:id` | its sender and admins; `404` for anyone else, the same as for an id that does not exist. `FeedbackItemResponse`: the item, its `context`, its `screenshot` (`url`, `width`, `height`) or null, its `entries` (replies and changes of status, oldest first, each with `bySender`) and `canReply`, `canWithdraw`, `canChangeStatus` |
| POST `/api/feedback/:id/replies` | its sender and admins, with CSRF, while it is not withdrawn (`409` once it is). Body `{ "body" }`, plain text, 1 to 4,000 characters. `201` with the item |
| PUT `/api/feedback/:id/status` | admins, with CSRF. Body `{ "status" }`: `new`, `planned`, `in_progress`, `done` or `wont_do` (`422` for `withdrawn`); `409` once its sender withdrew it. The same status again changes nothing. `200` with the item |
| POST `/api/feedback/:id/withdraw` | its sender, with CSRF, while it is `new` (`409` after; `403` for an admin who did not send it). Withdrawn is final. `200` with the item |
| GET `/api/feedback/:id/screenshot` | its sender and admins (`404` otherwise). The image (`image/jpeg` or `image/png`) with `Content-Length`, `Cache-Control: private, no-store`, `Content-Disposition: inline` and `Cross-Origin-Resource-Policy: same-origin` |

- **Text** is plain: titles follow the one-line rules (1 to 120 characters), descriptions and replies `models::check_text` (1 to 4,000 characters). The web shows it as text with its line breaks (`white-space: pre-wrap`).
- **Storage.** `feedback_items` (kind, status, title, description, `context` as JSON, sender, `created_at`, `last_activity_at`, `withdrawn_at`), `feedback_entries` (the conversation: `reply` with a body, or `status` with `status_from` and `status_to`, each with its author and time) and `feedback_screenshots` (one per item: content type, size and the bytes).
- **Context.** The sender chooses what goes with the item: `page` (a path on this site; the service cuts anything after `?` or `#`), `browser` and `os` (worked out in the browser, such as "Chrome 142" and "macOS"), `screen` and `window` sizes, and `build`. The service checks each as a short one-line value; one it cannot read is refused at `context.<key>`.
- **Screenshots** (bug reports only, at most 5 MB, PNG, JPEG or WebP by their bytes) go through the upload pipeline (`media::process::process_single`, sharing the upload decode slots and limits) into one copy at most 1,920 pixels wide, refused with `413` above 8 MB once re-encoded. They are kept in `feedback_screenshots`, never in `media` or under `/media/`.
- **Deleted people.** Deleting a user keeps their feedback and replies with no sender (`ON DELETE SET NULL`); the portal shows "Someone who has left", and only admins can open the item.
- **Audit** (`audit::subject::FEEDBACK`, `subject_id` the item id, no committee; Recent activity links admins and the person who acted to `/portal/feedback/<id>/`): `feedback.create` ("Reported a bug", "Requested a feature", "Left a comment"; details `{ "after": { "kind", "status", "screenshot", "attached" } }`, the names of what was attached, never a title, description or value), `feedback.status` ("Marked a bug report as Planned"; `{ "before": { "kind", "status" }, "after": ... }`) and `feedback.withdraw` ("Withdrew a feature request"). Replies are kept in the item's conversation with their author and time and are not repeated in the audit log.

### Approvals

| Method and path | Who |
| -- | -- |
| GET `/api/approvals?status=waiting\|decided&mine=` | approvers see their committees; leads see their own (`mine=true`). `status` defaults to `waiting` (oldest first, at most 100); `decided` means approved or sent back (newest decision first, at most 50). Without `mine=true`, someone who approves for no committee gets `403` |
| POST `/api/approvals/:id/approve` | approvers. Optional body `{ "note" }`, up to 500 characters, kept on the approval and shown to the lead |
| POST `/api/approvals/:id/send-back` | approvers. Body `{ "note" }`, 1 to 500 characters |

- Both decisions answer `200` with the updated `Approval`; `404` for an unknown id, `403` unless `permissions::can_approve_for` the committee, `409` when it is not waiting.
- A decision locks the approval, then calls `announcements::apply_approval` or `projects::apply_approval` (or the send-back hooks) in the same transaction. The hooks write the audit entry against the subject (`announcement.approve`, `announcement.send_back`, `project.approve`, `project.send_back`), so Recent activity shows each decision once.
- Withdrawn approvals happen when the lead edits or deletes the subject.
- With `mine=true`, only the latest submission of each subject is listed, and only while the subject exists. Approvers' lists keep every decision.
- A snapshot that does not read as its subject type comes back with `announcement` and `project` both `null` and is logged.

### People

| Method and path | Who |
| -- | -- |
| GET `/api/people?committee=` | admins, directors (their committees) |
| GET `/api/people/search?q=` | admins, directors. Matches name or Andrew ID among known users, 10 results; nobody for fewer than 2 characters |
| POST `/api/people` | `AddPersonInput`; `201` with the person's `PersonRow` |
| PATCH `/api/people/assignments/:id` | `UpdateAssignmentInput`; `200` with the `PersonRow` |
| DELETE `/api/people/assignments/:id` | 204 |
| DELETE `/api/people/:id/sessions` | admins. Ends every session of the person; `EndSessionsResponse` `{ "ended" }`. Clears the cookie when admins end their own |
| DELETE `/api/people/:id/keycloak-link` | admins. Clears `keycloak_sub` and ends the person's sessions; 204. Nothing changes for someone not linked |
| POST `/api/people/sync-governance` | admins. Runs the governance sync (see "Where roles come from"). `GovernanceSyncResponse`: `added`, `updated` and `unchanged` count directors, `headsAdded`, `headsRemoved` and `headsUnchanged` count heads, and `messages` says what the run skipped, kept or removed |

- Adding a second role in the same committee is `409`; change the existing one. Removing or demoting a lead removes their `project_editors` rows in that committee.
- **What directors get.** In `GET /api/people` and the answers of `POST` and `PATCH`: `email` and `lastSeenAt` as null, only roles in the committees they direct, and `hasSignedIn` for whether the person signed in after getting their role there. In search: `id`, `andrewId`, `name` and `initials` only. A director may add a lead only for a person with no role at all; anyone else needs an admin (`403`).
- **What admins get.** Each role has `changedAt` and `changedBy` (null `changedBy` for the sync and sign-in) and `governanceListed`: whether governance listed the person in that role at the last successful sync, null for admins, Tech leads and before the first sync (`PeopleRoleAssignment`). `PeopleResponse.governance` (`GovernanceSyncStatus`) has `lastAttemptAt`, `lastSuccessAt`, `lastError` and the last successful run's `messages`.

### Overview and activity

| Method and path | Who |
| -- | -- |
| GET `/api/overview` | portal, scoped to the viewer |
| GET `/api/activity?limit=` | portal, scoped (`permissions::activity_scope`); 10 unless `limit` says otherwise, at most 50 |

**Activity scope.** Admins see everything. Everyone sees their own actions. Directors see every entry for committees they direct. For committees the viewer only leads in: an announcement entry shows when the viewer wrote the announcement, or when it is open to everyone and the entry was not written while it waited (`announcement.submit`, `announcement.resubmit`, `announcement.send_back`); a project entry only for projects they may open; entries about a person only when they are about the viewer. An entry's `href` is null when the viewer cannot open the page. `audit::HIDDEN_FROM_ACTIVITY` (`media.upload`, `media.expire`, `auth.sign_in`, `auth.sign_out`, `auth.sign_in_failed`, `auth.identity_refused`, `auth.session_end`) stays out of Recent activity and the overview for everyone; `auth.link`, `auth.sessions_end` and `auth.link_reset` show.

**Attention items**, in this order: approvals waiting for the viewer; the viewer's own sent back items (the latest submission of a subject that exists, with the note as `detail`); announcements the viewer can manage that expire within 3 days; committee pages they can edit with unpublished changes; projects they can edit missing a cover, summary or links (neither a site nor a repository link); pages they can edit not published for 90 days; for admins, one item while any public section is not live (`hidden_sections`, Review `/portal/site/`); for admins, one item while any feedback is new (`new_feedback`, "3 new pieces of feedback", Review `/portal/feedback/?view=all&status=new`). Severity is `info` for approvals and unpublished pages, `warning` for sent back and expiring, `neutral` for projects and stale pages. Dates in titles and details are in Pittsburgh time.

**Overview counts.** `ticker.mineLive` and `nextToExpire` cover live announcements from sources the viewer manages or that they posted. `committees.published` counts all seven; `withUnpublishedChanges` and `lastEdited` (`{ slug, at, by }`) cover pages the viewer edits; `covers` has all seven in site order. `projects.total` counts every project that is not archived; `inScope`, `published` and `drafts` count those the viewer edits; `covers` has up to six of those, published first.

## Audit log

- **The log only grows.** A trigger on `audit_log` refuses `DELETE` and `TRUNCATE` and skips `UPDATE` with a warning; `actor_id` goes to null only while that user is being deleted. Entries leave only through the database function `expire_audit_log()` (see "Retention").
- **Details.** `audit_log.details` (jsonb) keeps before and after values, written by `audit::record_details(conn, entry, details)`; `audit::change(before, after)` builds the usual `{ "before", "after" }`. Kept for role changes (`role.add`, `role.update`, `role.remove`, `role.sync`), project settings (`project.slug`, `project.feature`, `project.move`, `project.archive`, `project.unarchive`, `project.editors`), publishes and approvals (`project.publish`, `project.approve`, `committee_page.publish`, `announcement.approve`), discards, deletions (`announcement.delete`, `media.delete`, `media.expire`), live ticker edits, uploads and edit lock takeovers. Recent activity shows only the sentences. Details never hold secrets or session data.
- **Subjects** are named from `audit::subject` (`announcement`, `committee_page`, `project`, `person`, `approval`, `media`, `public_section`, `content_export`, `feedback`), which `audit::href` turns into portal links.
- **Autosaves.** A project's draft edits are logged at most once per 15 minutes per person and project ("Edited Nova"), a committee page's (`committee_page.edit_draft`) at most once per 30 minutes per person and page. Publishes and discards are logged every time.

## Retention

`src/retention.rs` runs hourly from five minutes after the database is ready, under an advisory lock that another replica skips. Each step deletes only what matches its rule at that moment, so it is safe to repeat, and it logs counts only:

- sessions past their idle or absolute limit, and sign-in attempts more than an hour old;
- announcements that left the ticker more than 90 days ago (`coalesce(ended_at, expires_at)`), submissions never approved included, with their approvals;
- uploads that no project or committee page draft or published version and no waiting or sent back submission has used for 7 days (`media.unreferenced_since`), files first, each under its row lock and checked again, at most 200 a run, audited as `media.expire` without an actor. Committee page saves share-lock the images they use, so a page that takes an image back keeps it;
- feedback its sender withdrew more than 90 days ago, with its conversation and screenshot. Other feedback stays: it is the record of what was reported and what came of it;
- audit entries more than 2 years old, through `expire_audit_log()`. Summaries name people, so a person's name stays in the log for up to two years after they leave; deleting a user keeps their entries with no actor.

## Availability

- **Starting without the database.** `main` binds and serves at once. The request pool (`db::request_pool`) connects lazily; migrations and seeding run in the background on a one-connection pool of their own without the request timeouts (`db::prepare_until_ready`), retrying after 1 s, then twice as long each time up to a minute, and never giving up. `AppState.database` (`db::Readiness`) records `starting`, `unavailable` (could not connect), `failed` (a migration or the seed failed) or `ready`. Until it is ready, every `/api` call but the health check answers `503 unavailable` with `Retry-After: 5`; the static site is served as usual. Retention and the governance sync start once the database is ready.
- **Health is readiness.** `GET /api/health` answers `200 ok` only when the database is ready and `SELECT 1` answers within 1.5 s (kennel's probe waits 2 s). It names no cause; the log does.
- **Outages answer 503, not 500.** Database errors that mean the database is down, unreachable, overloaded or too slow (pool timeout or closed, I/O, TLS, SQLSTATE classes 08, 53, 57 and 58, and 55P03) become `unavailable`, wherever they are in an error's chain (`db::is_unavailable`); other database errors stay `internal`.
- **Last good public answers.** `last_good::keep` keeps the latest `200` of every `GET /api/public/*` in memory, keyed by path and, for the project list, `committee` (at most 256 copies, 1 MB each, 16 MB in all). Searches, paths written with percent-encoding and answers that say `private` or `no-store` are not kept. When a later request answers a 5xx, the kept copy is sent with `200`, `Cache-Control: no-store`, `Access-Control-Allow-Origin: *` and `X-Content-Stale: true`. A copy never outlives what it shows: it is dropped when its path answers a 4xx other than 429, every copy is dropped after any successful write that can change public content (all writes under `/api` but draft saves, edit locks, sign-in, uploads, starting an export and feedback), none is served past 24 hours, and the ticker's only until its first announcement expires (`last_good::KeepUntil`). Copies are per process.
- **Public pages through an outage (web).** The committee pages, the Committees index, the Projects page and project pages keep the last content each visitor loaded in `localStorage` under `sl-last-good:<key>` (`committee:<slug>`, `committees`, `projects`, `project:<slug>`) as `{ value, savedAt }`, at most 512 KB each, checked for shape and dropped after a week (`src/lib/site/last-good.ts`). When the content cannot load, a page shows what it showed before in this visit, else the saved copy, with `LastGoodNote` above it, and its error message only when it has neither. The ticker keeps what it loaded and hides when it has nothing.
- **CDN.** The public `Cache-Control` carries `stale-if-error=86400`, so a CDN that caches `/api/public/*` may keep serving it for a day while the service fails. `/media` is immutable.

## Static serving

For a request outside `/api` and `/media`, with `STATIC_DIR` set:

1. Only `GET` and `HEAD`. Reject paths with `..`, `.` segments, backslashes or NUL. Decode percent-encoding once.
1. Serve the file if it exists. A directory with `index.html` and no trailing slash redirects (308) to the slash form.
1. Otherwise serve `200.html`:
   - `/projects/<slug>/`: inject the project's name, summary and cover as `<title>` (`<Name> - ScottyLabs`), the meta description and Open Graph tags, each marked `data-sl-injected`. The app removes the marked tags before any page writes its head (`src/lib/site/head.ts`, called from the root layout), so crawlers that run no scripts read them and visitors never get two descriptions. `/projects/<slug>` without the slash redirects (308) to the slash form, and a renamed slug in `project_slug_redirects` redirects (308) to the current one. Status 404 when no published project has that slug, and 503 `no-store` when the lookup fails.
   - `/portal/` and below: status 200, `Cache-Control: no-store`.
   - Anything else: status 404 (SvelteKit renders its error page).
1. Every HTML answer, files and shells alike, carries the launch switches on `<html>` (`data-sl-live`, and `data-sl-viewer` for someone signed in to the portal while a section is hidden). A page of a section that is not live answers people without a role with the 404 shell, `private, no-store`, before any lookup; other files under those paths, such as the home page's pictures under `/projects/`, are served as usual. See "Public site".

Headers on every response: `X-Content-Type-Options: nosniff`, `Referrer-Policy: strict-origin-when-cross-origin`, `X-Frame-Options: DENY`, `Permissions-Policy: camera=(), microphone=(), geolocation=()`, a `Content-Security-Policy` (see "Page headers and privacy"), and HSTS when `APP_URL` is https.

Caching: `/_app/immutable/*` is `public, max-age=31536000, immutable`; HTML is `no-cache`; other static files are `public, max-age=3600`. HTML and other files that are not immutable carry a content `ETag` and no `Last-Modified`, because the Nix store dates every file 1970.

## Page headers and privacy

- **Content-Security-Policy.** `vite.config.ts` turns on SvelteKit's `csp` in `hash` mode, so every prerendered page and `200.html` carries a `<meta>` policy with the hash of its start-up script. The service sends the full policy as a header (`static_files::content_security_policy`); browsers enforce both:
  - `default-src 'self'; script-src 'self' 'unsafe-hashes' 'sha256-7dQw...' <page hashes>; style-src 'self'; style-src-attr 'unsafe-inline'; img-src 'self' data: blob: https://assets.scottylabs.org; connect-src 'self' [analytics host]; frame-src https://www.youtube-nocookie.com https://player.vimeo.com https://calendar.google.com; frame-ancestors 'none'; base-uri 'self'; form-action 'self' [Keycloak origin]; object-src 'none'`.
  - For an HTML file or the `200.html` shell, `<page hashes>` are computed from the inline scripts in that response (`inline_script_hashes`: no `src`, and no `type` other than JavaScript or `module`), so they always equal the ones SvelteKit wrote; a `304` carries the same header. Other responses get the policy without page hashes.
  - The one inline event handler allowed is Svelte's `this.__e=event` (the `sha256-7dQw...` hash, also in `vite.config.ts`), which Svelte writes on prerendered images with an `onload` or `onerror` handler.
  - `style-src-attr 'unsafe-inline'` covers the style attributes Svelte writes. Stylesheets and `<style>` elements come from this origin.
  - The analytics host is in `connect-src` only for public pages (`Audience::Public`), and only when the service has both PostHog values (`Config::analytics_origin`). The Keycloak origin is in `form-action` when sign-in is configured.
  - The Google Calendar frame is the events calendar on the home page; the video hosts load only after a visitor presses Play.
- **Analytics (PostHog) count page views on public pages and nothing else.** Rules in `src/lib/site/analytics.ts`, applied by the root layout:
  - PostHog loads only when the page load starts on a public page, both `PUBLIC_POSTHOG_KEY` and `PUBLIC_POSTHOG_HOST` are set, and the browser sends neither Do Not Track nor Global Privacy Control. A page load that starts under `/portal` never loads it, even after the person moves on to public pages.
  - With PostHog in the page, every navigation into `/portal` (link, `goto`, form) is a full page load, so the portal never runs with it. A path counts as the portal however it is spelled (`isPortalPath`, and the matched route id).
  - Options: page views on history changes and page leaves only. Off: autocapture, rage clicks, dead clicks, heatmaps, exceptions, web vitals, session recording, surveys, product tours, conversations and web experiments. `advanced_disable_flags` stops the remote config and feature flag requests and `disable_external_dependency_loading` every script from the analytics host. `mask_all_text` and `mask_all_element_attributes`, `respect_dnt`, `persistence: "localStorage"` (no analytics cookie) and `cross_subdomain_cookie: false`.
  - `before_send` drops any event whose `$current_url`, or the browser's current path, is under `/portal`, and cuts portal addresses in the other properties to `<origin>/portal/` or `/portal/`.
- **The rich text editor writes only sanitized markup.** Every write into the editable element goes through `ShownRichText` (`src/lib/editor/shown.ts`), which runs `sanitize()` on the value from outside (load, kept work, undo) and on what it puts back when focus leaves.

## Limits on requests

- JSON bodies at most 256 KB, uploads and `POST /api/feedback` 6 MB. A NUL anywhere in a JSON string is refused with `validation_failed`, because Postgres cannot store it.
- Per IP, a minute (`ratelimit.rs`): starting a sign-in 60 (a campus network often shares one address), dev sign-in and its persona list 20, writes 120, uploads (and `POST /api/feedback`, which may carry a screenshot) 30, public project searches 60. Other reads are not limited. A refused `GET /api/auth/login` redirects to `/portal/sign-in/?error=rate_limited` instead of answering JSON. When the service listens on a loopback address only, a loopback peer is kennel's proxy and the client is `CF-Connecting-IP`, then the right-most `X-Forwarded-For`; listening on every interface, and from any other peer, those headers are ignored. An IPv6 client counts as its /64.
- Time: a request has 30 seconds to produce its response (uploads 120), then answers `503 unavailable`; headers must arrive within 30 seconds (also the idle limit of a kept-alive connection), and a body may pause at most 30 seconds. Request connections stop a statement after 5 seconds and a lock wait after 2, end a transaction idle for 30, and wait at most 3 seconds for a pool connection. Shutdown waits at most 8 seconds for open requests, then 1 second for work on the blocking pool (image decodes, searches), and exits.
- Database connections: anonymous work (`/api/public/*` and the `/projects/<slug>/` shells) holds at most half the pool at once (`AppState::public_slots`) and waits at most 2 seconds for its turn, then answers 503 (public endpoints send their last good copy), so the health check and the portal keep the other half.
- Uploads, per person: 100 images and 500 MB of stored variants in any 24 hours (see "Media").
- Feedback, per person, counted in the database under a per-person lock (`routes::feedback`): 10 items in any hour, 60 replies in any hour, and 20 screenshots in any 24 hours; past one, `429 rate_limited` with `Retry-After` and a sentence that says when to try again.
- Content exports: one building at a time per admin and two across the service, five started per admin in any hour, 30 minutes to build, and 15 minutes to download a finished one. Built in the background, so no request waits for one; the download is streamed from the file. See "Content export".

## Where the code lives

Rust paths are under `services/site/src/`, web paths under `sites/web/`.

| Area | Files |
| -- | -- |
| Build and configuration | `flake.nix`, `Cargo.toml`, `services/site/Cargo.toml`, `secretspec.toml`, `.gitleaks.toml`, `services/site/migrations/`, `vite.config.ts` |
| Service core | `{main,state,config,db,error,models,json,server,host_redirect}.rs`, `routes/mod.rs`, `routes/common.rs`, `testing.rs` |
| Shared shapes | `src/lib/api/types.ts`, `src/lib/api/client.ts` |
| Sign-in and sessions | `auth/`, `routes/auth.rs`, `routes/auth/`, `routes/me.rs`, `docs/implementation/sign-in-recovery.md`; web: `src/lib/portal/session.svelte.ts`, `src/lib/portal/sign-in/`, `src/lib/portal/sign-out.ts`, `src/lib/portal/kept-changes.ts`, `src/routes/portal/{sign-in,no-access}` |
| Permissions, audit and limits | `permissions.rs`, `audit.rs`, `ratelimit.rs`, `retention.rs`, `routes/activity.rs` |
| People and governance | `routes/people.rs`, `routes/people/`, `seed/people.rs`; web: `src/routes/portal/people/` |
| Static serving and availability | `static_files.rs`, `static_files/`, `last_good.rs`; web: `src/lib/site/`, `src/routes/+layout.*`, `src/routes/+error.svelte`, `src/routes/(site)/+layout.svelte`, `src/lib/sections/home/Header.svelte` |
| Media | `media/`, `routes/media.rs`; web: `src/lib/media/` |
| Portal shell and UI kit | `src/lib/portal/shell/`, `src/lib/portal/ui/`, `src/routes/portal/{+layout.*,+error.svelte}` |
| Rich text | `richtext.rs`; web: `src/lib/editor/` |
| Ticker | `routes/announcements.rs`, `routes/announcements/`, `seed/ticker.rs`; web: `src/lib/ticker/`, `src/routes/portal/ticker/`, the strip in `src/lib/sections/home/Hero.svelte` |
| Projects | `routes/projects/`, `seed/projects.rs`; web: `src/lib/projects/`, `src/routes/(site)/projects/`, `src/routes/portal/projects/`, the project links in `src/lib/sections/home/Projects.svelte` |
| Committees | `routes/committee_pages/`, `blocks.rs`, `seed/committees.rs`; web: `src/lib/committees/`, `src/routes/(site)/committees/`, `src/routes/portal/committees/` |
| Overview and approvals | `routes/overview.rs`, `routes/overview/`, `routes/approvals.rs`, `routes/approvals/`, `approvals_core.rs`; web: `src/routes/portal/+page.svelte`, `src/lib/portal/overview/`, `src/lib/portal/approvals/` |
| Public site | `launch.rs`, `routes/site.rs`, `routes/site/`; web: `src/lib/site/sections.ts`, `src/lib/site/PreviewBanner.svelte`, the launch rules at the end of `src/app.css`, `src/routes/(site)/{projects,committees}/+layout.ts`, `src/lib/portal/public-site.ts`, `src/routes/portal/site/` |
| Content export | `export/`, `routes/export.rs`; web: `src/lib/portal/content-export.ts`, `src/routes/portal/export/` |
| Feedback | `routes/feedback.rs`, `routes/feedback/`, `seed/feedback.rs`; web: `src/lib/portal/feedback.ts`, `src/lib/portal/feedback/`, `src/routes/portal/feedback/` |
