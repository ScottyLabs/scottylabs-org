# Architecture

## One service, one address

A single Rust service, `services/site`, answers everything on scottylabs.org:

| Path | What answers |
| -- | -- |
| `/api/...` | The JSON API |
| `/media/<id>` | Uploaded images |
| everything else | The built SvelteKit app from `sites/web` |

```text
browser ── kennel's Caddy ── site service ─┬─ Postgres         content, people, sessions
                                           ├─ object storage   uploaded images
                                           └─ Keycloak         sign-in
```

Keeping it to one address means the session cookie is first-party, nothing needs CORS, and every pull request preview works end to end on one URL.

## The web app

`sites/web` is one SvelteKit app holding both the public site and the portal.

- **Public pages** are prerendered. The parts that come from the portal (ticker, projects, committee pages) are fetched from `/api/public/...` in the browser.
- **Project pages** (`/projects/<slug>/`) aren't prerendered, since projects are created in the portal. The service answers them with the app shell and fills in the project's title and description, or a 404 when no published project has that address.
- **The portal** (`/portal/...`) runs entirely in the browser and talks to the API.

## Data

Everything the portal manages is in Postgres:

| Tables | Hold |
| -- | -- |
| `users`, `role_assignments`, `sessions` | People, their roles and their sign-ins |
| `announcements` | The ticker |
| `committees`, `committee_pages` | Each committee's draft and published page |
| `projects`, `project_editors`, `project_slug_redirects` | Projects, who may edit them, and old addresses |
| `approvals` | What leads have sent for approval |
| `media`, `media_blobs` | Uploads |
| `feedback_items`, `feedback_entries`, `feedback_screenshots` | Feedback sent from the portal |
| `public_sections` | Which sections are live |
| `audit_log` | Who did what, and when |
| `governance_*` | What the last sync from governance said |

## Uploads

Images can be JPEG, PNG or WebP, up to 5 MB. The service decodes and re-encodes every one, which removes metadata such as location, and keeps copies 480, 960 and 1920 pixels wide. They go to object storage, or to Postgres when no storage is configured.

## Sign-in

People sign in with their ScottyLabs account through Keycloak. The redirect comes back through a relay called Ricochet: one that runs beside the service locally, and the shared one for previews, staging and production.

- The browser gets one `HttpOnly` session cookie. The database keeps only a hash of it.
- A session ends after 12 hours without use, and after 7 days at most.
- Every 15 minutes or so, a session in use is checked with Keycloak, so a disabled account or a sign-out elsewhere ends it here too.
- Every write needs the session's CSRF token and, when the browser sends an `Origin`, a matching one.

Roles don't come from the sign-in itself, apart from admins. See [Roles and permissions](./roles.md).

## Launch switches

Projects, Committees and the ticker each have a switch, so the site can ship before the public sees a section.

- A section is **hidden** on scottylabs.org until an admin makes it live on the portal's Public site screen. On previews and locally everything starts live. `PUBLIC_SECTIONS` changes the starting point.
- While a section is hidden, visitors get the normal 404 page for its pages, its public API answers 404 (the ticker: an empty list), and the header has no link to it.
- Anyone with a role in the portal sees hidden sections anyway, with a note that they aren't public yet.
- Flipping a switch needs no deploy.

## Caching

Public API answers are cached for a minute, so a change made in the portal reaches visitors within about a minute. Uploaded images are cached for a year; a new upload gets a new address. Portal pages are never cached.

## Staying up

The service starts and serves pages without the database, and keeps serving them if the database goes away. API calls answer `503` until it's back. It retries on its own.

## Where things are

| Path | What |
| -- | -- |
| `services/site/src/routes/` | The API, one file or folder per area |
| `services/site/src/auth/` | Sign-in and sessions |
| `services/site/src/permissions.rs` | Every "who can do this" rule, in one place |
| `services/site/src/launch.rs` | The launch switches |
| `services/site/src/export/` | The content export |
| `services/site/src/seed/` | First content for an empty database |
| `services/site/migrations/` | Database migrations |
| `sites/web/src/routes/(site)/` | Public pages |
| `sites/web/src/routes/portal/` | Portal screens |
| `sites/web/src/lib/` | Shared components and logic |
| `sites/web/tests/` | Web tests |
