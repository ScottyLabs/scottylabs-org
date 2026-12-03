# ScottyLabs site content platform

Requirements, user flows and architecture for the Projects page, the Committees pages, the home page ticker, and the portal that manages all three.

|  |  |
| -- | -- |
| Owner | Thomas Kanz (Tech UIA) |
| Repo | `ScottyLabs/scottylabs-org` on git.cmu.dev |
| Design source | Figma file "Projects and Committees Pages" (key `8EbIg2lNqqNl9nhAxk8k3Q`) |

Design pages in the Figma file, each wired as a clickable prototype:

| Area | Figma page | Start frame |
| -- | -- | -- |
| Projects | Option C - cards + detail pages | [C v2 index](https://www.figma.com/design/8EbIg2lNqqNl9nhAxk8k3Q/Projects-Page?node-id=50-8319) |
| Committees | Committees - index, pages + editor | [Committees index](https://www.figma.com/design/8EbIg2lNqqNl9nhAxk8k3Q/Projects-Page?node-id=75-4160) |
| Ticker | Home ticker - banner + editor | [Home with ticker](https://www.figma.com/design/8EbIg2lNqqNl9nhAxk8k3Q/Projects-Page?node-id=93-6279) |
| Portal | Portal - sign in + manage | [Portal overview](https://www.figma.com/design/8EbIg2lNqqNl9nhAxk8k3Q/Projects-Page?node-id=106-4378) |

Each Figma page has a "Read me" frame with the rules for that area. Where this document and Figma disagree, this document wins and the Figma should be corrected.

## Contents

1. Summary
1. Goals and non-goals
1. Decisions
1. People and roles
1. Sign-in with OIDC: what exists and how to turn it on
1. Architecture
1. Data model
1. Requirements: public site
1. Requirements: portal
1. User flows
1. API
1. Limits and validation rules
1. Quality requirements

## 1. Summary

scottylabs.org is a SvelteKit site served by one Rust service. Its Projects page, Committees pages and home page ticker hold content that committee members publish and update in the browser, without a pull request. The platform has four parts:

1. **Projects page.** A searchable showcase of work from all seven committees, with a page per project (pictures, description, repository and site links, video).
1. **Committees pages.** An index of the seven committees and one page per committee, built from a fixed set of blocks that the committee's Director arranges.
1. **Home page ticker.** A slow scrolling strip of announcements under the home hero, with the ScottyLabs dog mark between items. Each announcement expires on its own.
1. **Portal.** One place, behind ScottyLabs single sign-on, where admins, Directors and leads manage the three areas above.

## 2. Goals and non-goals

### Goals

- Committee members can publish and update site content without a pull request.
- Every public page matches the existing site style. Editors choose content and arrangement, never fonts, colors or spacing.
- Access follows the organization: admins administer, Directors own their committee, leads own what they are given.
- Everything works on a phone, including posting an announcement and editing a project.
- Sign-in uses the Keycloak instance and tooling ScottyLabs already runs. No new accounts or passwords.

### Non-goals

- A general page builder. Only committee pages are block-built, and only from the listed blocks.
- Editing the home hero, Team page or Sponsors page from the portal.
- Comments, likes or any visitor accounts on the public site.
- Rich text beyond bold, italic, links and lists.
- Choosing when an announcement starts. It goes live when it is posted or approved, and only its expiry is chosen.

## 3. Decisions

| Topic | Decision |
| -- | -- |
| Portal navigation | Top bar with Overview, Ticker, Committees, Projects, People |
| Roles | Admin, Director, Lead, Member |
| Ticker access | Leads may write ticker announcements when their role allows it |
| Publishing | Admins and Directors publish directly. Anything a Lead publishes waits for approval by a Director of that committee or an admin |
| Appointing leads | Directors appoint leads for their own committee. Admins appoint anyone, and only admins appoint Directors and admins |
| Mobile | Sign-in and all composers work on phones |
| Projects page | A card grid plus a detail page per project (Figma prototype C v2) |
| Committees pages | On the main site at `/committees` and `/committees/<slug>`, with a nav item |
| Project ownership | One committee owns each project; other committees can be credited under "Built with" |
| Ticker limits | 6 live at once, 90 characters, expiry required, at most 30 days out |
| Committee page limit | 12 blocks |
| Type | The site's type is Satoshi. Figma uses Inter only because Satoshi is not installed there |

## 4. People and roles

### Roles

| Role | Who | Can do |
| -- | -- | -- |
| Admin | The UIA team leads and the Tech director, through the Keycloak admin group, and anyone an admin adds on People, such as exec | Everything in every section, plus People and roles |
| Director | The Director of a committee | Edit and publish their committee page. Create, edit and publish their committee's projects. Post to the ticker. Appoint leads for their committee. Approve or send back what their leads submit |
| Lead | A committee head listed in governance, or appointed by a Director or admin | Edit the projects they are added to. Write ticker announcements if allowed. Everything they publish needs approval |
| Member | Anyone with a ScottyLabs account who has no role | Sign in and see the "nothing to edit yet" screen |

### Permission matrix

| Action | Admin | Director | Lead | Member |
| -- | -- | -- | -- | -- |
| Sign in | yes | yes | yes | yes |
| View portal overview | yes | own scope | own scope | no |
| Ticker: write | yes | as their committee | if permitted, needs approval | no |
| Ticker: publish, extend, end | yes | own committee's | no | no |
| Ticker: reorder the loop | yes | yes | no | no |
| Committee page: edit and publish | any | own | no | no |
| Project: create | any committee | own committee | no | no |
| Project: edit | any | own committee's | assigned projects, needs approval to publish | no |
| Approve or send back a submission | any | own committee's leads | no | no |
| Appoint or remove a lead | any committee | own committee | no | no |
| Appoint or remove a Director or admin | yes | no | no | no |
| Make a public section live or hide it (section 8.6) | yes | no | no | no |
| Download a content export | yes | no | no | no |
| Send feedback and follow their own (section 9.8) | yes | yes | yes | yes |
| Triage everyone's feedback | yes | no | no | no |

### Where roles come from

Roles are stored in the portal's database (`role_assignments`, section 7), and that table is the only thing permissions read. Three sources write to it:

| Source | Gives | When |
| -- | -- | -- |
| `PROJECT_ADMIN_GROUP` (`/projects/scottylabs-org/admins`) in the token's `groups` claim | Admin | At every sign-in and each time a session is checked with Keycloak (S-5). Governance fills the group with the UIA team leads and, because governance adds the Tech director to every team's leads, the Tech director. A token whose `groups` lacks the group (an empty list counts) takes that admin role away, unless it is the last admin. A token without the claim changes nothing |
| Governance `data/committees.yaml` | Director for each committee's `director`; Lead for each head (`roles.*.members` and `teams.*.roles.*.members`) | At startup, every six hours, and when an admin presses Sync on People. A head who already has a role in the committee is left alone. A director or lead the sync gave goes away when governance stops listing them, unless someone edited a lead's role on People, which makes it the portal's; the sync then says once that governance has stopped listing them. A role removed or changed on People is not given back (see below) |
| The People page | Any role an admin or Director may give | When they change it |

Notes:

- Heads become leads who can write ticker announcements (which still need approval) and edit no projects until a Director adds them.
- People has the last word. When a Director or admin removes someone's director or lead role there, moves it to another committee, or changes a director to a lead, the sync does not give it back for as long as governance keeps listing them there, and each sync says so. A director's role taken away keeps the sync from giving that person any role in that committee; a lead's role only from making them a lead again. Once governance stops listing them there, a new listing counts again. To give the role back sooner, add it on People. The same holds for admins: an admin role removed or changed on People is not given back by the Keycloak group while the person stays in it.
- Tech is left out of the head sync: `committees.yaml` lists no Tech heads, because Tech's leads are the team leads in governance's team files. Tech leads are added on People.
- The organization director in `committees.yaml` is never made an admin. Other exec members who should be admins are added on People.
- Committee roles are not in the Keycloak token. Governance creates Keycloak groups only for tech teams and projects, so the token says who someone is and whether they lead UIA (or direct Tech), not who directs or heads a committee.
- The portal does not read Grouper. Grouper's committee groups are generated from the same `committees.yaml` and sync only to Google Groups.

## 5. Sign-in with OIDC: what exists and how to turn it on

This section describes the identity setup the portal signs in with (Keycloak, governance and the Ricochet relay) and what turns it on for this repository.

### What exists

- **Identity provider:** Keycloak at `idp.scottylabs.org`, realm `scottylabs`.

- **The switch is in governance, not in this repository.** Each repository lists its features in its team file. `scottylabs-org` is registered in `data/teams/uia.yaml` under the "ScottyLabs Website" project.

- **The feature is `oidc_client`.** Governance:

  - creates three Keycloak clients: `scottylabs-org` for prod, `scottylabs-org-staging` shared by staging and previews, and `scottylabs-org-dev` for local development;
  - writes these secrets to OpenBao for each profile: `OIDC_CLIENT_ID`, `OIDC_CLIENT_SECRET`, `KEYCLOAK_URL`, `KEYCLOAK_REALM`, `OAUTH_RELAY_URL`, `PROJECT_GROUP`, `PROJECT_ADMIN_GROUP`;
  - adds the user's group memberships to the token as a `groups` claim in full-path form, for example `/projects/scottylabs-org`. The claim is in the ID token, the access token and userinfo, and lists every realm group the user is in directly.

- **Tokens.** Keycloak signs ID tokens with RS256 and names the key with `kid`; its key set also holds an RSA encryption key, which verifiers skip. The ID token's audience is the client id alone. Keycloak adds `iss` to every redirect (RFC 9207). The realm also offers a `microprofile-jwt` scope whose mapper writes realm roles into a claim also named `groups`, so the portal asks only for `openid email profile`.

- **Redirects go through a relay called Ricochet.** Staging, previews and production share `https://oauth.scottylabs.org/oauth2/callback`. On a production host the service keeps Keycloak sign-in off unless `OAUTH_RELAY_URL` is the site's own callback or `ALLOW_SHARED_RELAY=1`, which production sets (implementation contract, "Ricochet relay"). Local development uses `http://localhost:8090/oauth2/callback`, which kennel runs for you when the flake option below is on.

- **PKCE is mandatory.** Every client requires `code_challenge` with method `S256`, and the service sends one with every sign-in.

### Step 1: enable the feature in governance

`data/teams/uia.yaml` lists `oidc_client` among the repository's features:

```yaml
- name: scottylabs-org
  features:
    kennel: {}
    posthog: {}
    cdn: {}
    oidc_client: {}
```

Options on `oidc_client` (from the governance schema) that the portal does not use:

| Option | Effect | Why the portal does not use it |
| -- | -- | -- |
| `admin: true` | Also creates a service-account client that can view and manage users across the realm, written as `KEYCLOAK_ADMIN_CLIENT_ID` and `KEYCLOAK_ADMIN_CLIENT_SECRET` | The portal finds people in its own `users` table and needs no access to the realm's users |
| `groups: [...]` | Creates empty groups under `/projects/scottylabs-org/` for app-specific roles | Roles live in the portal database |
| `public: true` | Public clients with no secret, for SPAs and native apps | The portal has a server and keeps a secret |

The team file is owned by the UIA leads through CODEOWNERS. When governance applies it, the three clients exist in Keycloak and the secrets are in OpenBao for every profile.

### Step 2: declare the secrets in this repository

`secretspec.toml` declares the seven variables in `[profiles.default]` with `required = false`, so a developer without an OpenBao login still gets a working shell with dev sign-in. Sign-in through Keycloak turns on only when all seven are present.

`APP_URL` is not declared there. Kennel sets it for deployed services and the flake option sets it locally.

### Step 3: turn on the local relay and a database in `flake.nix`

The settings that matter for sign-in:

```nix
scottylabs = {
  project.name = "scottylabs-org";
  ricochet = {
    enable = true;
    appUrl = "http://localhost:5173";
  };
  postgres.enable = true;
};
```

`scottylabs.ricochet.enable` only affects local development: it runs the relay as the pitchfork process `ricochet` on `127.0.0.1:8090` and exports `APP_URL`. Governance seeds the dev profile's `OAUTH_RELAY_URL` to match.

Kennel starts pitchfork processes without the dev shell's secrets, so the `site` process loads the dev profile's secrets itself with `secretspec export`, the way the shell does, before `cargo run -p site`. Without an OpenBao token it starts anyway, with dev sign-in only. Log in once per machine with `nix run git+https://git.cmu.dev/ScottyLabs/kennel#login`.

Open the portal at `http://localhost:5173`, not `http://127.0.0.1:5173`. Sign-in comes back to `APP_URL`, and the sign-in cookie from another host name would not be sent, so the sign-in would end as expired.

### Step 4: add a backend service

An authorization-code flow with a client secret needs a server, so the site runs as the kennel service `site` (section 6).

### The Ricochet contract

How the relay behaves:

- Ricochet reads only `state`. It must be base64url without padding of a JSON object with `return_to`, the absolute URL to send the browser to; other fields, such as the portal's `csrf`, are ignored. Anything else gets a 400 and no redirect.
- It forwards the browser (302) to `return_to` with every provider parameter unchanged and in order: `code`, `state`, `iss`, `session_state`, `error`, `error_description` and any others. It does not touch PKCE, cookies or the code. Only `GET` (query response mode) is handled.
- `return_to` must be https on a host the relay allows; it refuses `www.scottylabs.org`. The development relay runs with `RICOCHET_DEV=1`, which also allows http to a loopback host.
- Previews and staging use the shared relay. Production does not: its `OAUTH_RELAY_URL` is the site's own callback (implementation contract, "Ricochet relay").
- The portal's callback is `<APP_URL>/api/auth/callback`.

### Sign-in sequence

1. The user opens the portal and chooses "Continue with ScottyLabs".
1. The service creates a PKCE (S256) verifier, a nonce and a random `csrf`, and stores them with the page to return to in the `auth_attempts` table for ten minutes. It sets a ten-minute `HttpOnly`, `SameSite=Lax` cookie holding the `csrf` (`__Host-sl_signin` on https, `sl_signin` on http), which ties the sign-in to this browser. It redirects to Keycloak's authorization endpoint, found through `${KEYCLOAK_URL}/realms/${KEYCLOAK_REALM}/.well-known/openid-configuration`, with `redirect_uri = OAUTH_RELAY_URL`, scopes `openid email profile`, and `state` as described above.
1. Keycloak authenticates the user, through the CMU identity provider. People already signed in see the account chooser only.
1. Keycloak redirects to `OAUTH_RELAY_URL`: on previews and staging the relay, which forwards the browser back to the service at `APP_URL` with Keycloak's parameters; in production the service's own callback, directly.
1. The service checks `iss` when present, requires the sign-in cookie to match the `state`, uses up the stored attempt, exchanges the code for tokens, validates the ID token (RS256 signature, issuer, audience, expiry, nonce), and reads `sub`, name, email, `groups` and the Andrew ID. The Andrew ID is `preferred_username`, which the realm takes from CMU's directory, or the claim named by `ANDREW_ID_CLAIM` when that is set. The email is kept as a contact address and never identifies anyone.
1. The service upserts the user, applies the admin group (section 4), creates a session and sets an `HttpOnly`, `SameSite=Lax` session cookie, `Secure` on https. An Andrew ID stays linked to one Keycloak account until an admin resets the link (`docs/implementation/sign-in-recovery.md`).
1. Users with no role land on the no-access screen. Everyone else lands on the page they asked for, or Overview. A failure lands on the sign-in page with `cancelled`, `expired`, `failed`, `unavailable`, `no_andrew_id` or `linked_elsewhere`, and the service logs why.

Signing out ends the portal session. When the session came from Keycloak, the browser also ends Keycloak's own session at Keycloak's end-session endpoint.

## 6. Architecture

One service serves everything on one origin. A static host cannot answer `/projects/<slug>/` for projects created after the build, so project pages need a server fallback; one origin keeps the session cookie first-party and needs no CORS; and each preview deploys as one URL that works end to end.

```
Browser
  |
  +-- scottylabs.org                  kennel service "site" (Rust)
        |-- /                         public pages: the SvelteKit build, prerendered
        |-- /projects/<slug>/         SvelteKit fallback page, with title and meta tags injected
        |-- /portal/...               the portal (same SvelteKit app, client-rendered)
        |-- /api/...                  JSON API, authenticated except /api/public/..., sign-in and the health check
        |-- /media/<id>               uploaded images
        |-- PostgreSQL                content, roles, approvals, audit log
        +-- Garage bucket             uploaded images (kennel garage resource)
```

Components:

| Component | Kennel target | Notes |
| -- | -- | -- |
| Site service | `services.site`, `customDomain = "scottylabs.org"` | Rust (axum). Serves the SvelteKit build from `env.STATIC_DIR`, the API and media. Exposes `GET /api/health` and binds to `PORT` on loopback. Keeps no lasting state on disk: a content export is built as a temporary file and deleted when it is downloaded or after 15 minutes |
| Web app | built with `helpers.buildDenoTask` from `sites/web` | One SvelteKit app: public pages in a `(site)` route group, the portal under `/portal/` |
| Database | `scottylabs.postgres.enable = true` | Kennel provides `DATABASE_URL` locally and per deployment |
| Object storage | `scottylabs.garage.enable = true` | Per-deployment bucket (`S3_ENDPOINT`, `S3_BUCKET` and its key); without one, images are stored in Postgres |

Rust is used because kennel builds Rust services directly and other ScottyLabs services that sign in through Keycloak (for example Tartan.vote) use it, so the relay and token handling follow a working example.

The `implementation contract` (`docs/implementation/contract.md`) pins the API shapes, schema and rules that the code follows.

### How public pages get content

- Public pages load published content from `/api/public/*` (same origin) in the browser. Responses carry `Cache-Control: public, max-age=60, stale-while-revalidate=600, stale-if-error=86400`, so a publish shows up within about a minute.
- The ticker endpoint returns only announcements that are live at request time, so expiry needs no rebuild and no cron job.
- Pages render a skeleton first and must not shift layout when content arrives.
- When the database cannot answer, the service sends the last good answer of each public endpoint, kept in memory for up to a day. When a page still cannot load its content, the ticker strip hides itself, and Projects and Committees pages show what the visitor's browser loaded on the last visit with a note, or a short "could not load" message with a retry when there is no such copy.
- The service tells each page, as it serves it, which sections are live and whether the visitor is signed in to the portal (attributes on the `<html>` element), so the prerendered pages show or hide them before the first paint without an inline script (section 8.6).

## 7. Data model

The migrations in `services/site/migrations/` define the schema. IDs are UUIDv7, generated by the service. A project and a committee page are each stored as a JSON document, with a draft and a published copy.

### users

| Field | Type | Notes |
| -- | -- | -- |
| keycloak_sub | text, unique, nullable | Subject from the ID token. Null until the person first signs in with Keycloak |
| andrew_id | text, unique | The CMU Andrew ID, in lowercase |
| name, email | text | From the token, refreshed at each sign-in. The email is a contact address only |
| keycloak_linked_at | timestamptz, nullable | When the person first signed in here with Keycloak |
| created_at, last_seen_at | timestamptz |  |

### role_assignments

| Field | Type | Notes |
| -- | -- | -- |
| user_id | fk users |  |
| role | `admin`, `director` or `lead` | Members have no row |
| committee | one of the seven committees, nullable | Required for director and lead, null for admin. A person has at most one role per committee |
| can_post_ticker | bool | Leads only. Directors and admins always can |
| appointed_by | fk users, nullable | Null when it comes from governance or the admin group |
| source | `keycloak_group`, `governance` or `portal` |  |
| created_at, updated_at, updated_by |  | When the role was given and last changed, and by whom |

A lead's editable projects are rows in `project_editors`.

What the People page takes away stays away through `admin_group_opt_outs` (admins the Keycloak group would otherwise add again) and `governance_opt_outs` (directors and leads the sync would otherwise add again). `governance_directors`, `governance_heads` and `governance_sync_status` hold who governance listed at the last sync and how that sync went.

### sessions and auth_attempts

- `sessions`: the SHA-256 of the cookie's token, the user, how they signed in (`oidc` or `dev`), when the session was created, last used and expires, and for a Keycloak session its refresh token, latest ID token and when Keycloak last confirmed it. The tokens stay on the server.
- `auth_attempts`: one row per sign-in started (`csrf`, PKCE verifier, nonce, page to return to), used up by the callback.

### committees

Seven fixed rows: `events`, `outreach`, `tech`, `labrador`, `design`, `finance`, `foundry`. Fields: `slug`, `name`, `sort_order`, `color`, `tint`.

### committee_pages

| Field | Type | Notes |
| -- | -- | -- |
| committee | fk committees, primary key | One page per committee |
| draft | jsonb | The page being edited: `{ blocks, settings }` |
| published | jsonb, nullable | The last published page, in the same shape |
| draft_version | int | Goes up with each save, so a save based on a stale draft is refused |
| draft_updated_at, draft_updated_by |  | Drives "Unpublished changes" |
| published_at, published_by |  |  |
| lock_user_id, lock_since, lock_heartbeat_at |  | Who holds the edit lock, since when, and when it was last refreshed |

`settings` holds what the Committees index and the work sessions block show: `indexDescription`, `teamsLine`, `meetingTime`, `meetingRoom`, `mapUrl` and `slackChannel`.

A block is `{ id, type, width, props }`. `width` is 4, 6, 8 or 12. An image in `props` is `{ src, alt, width, height }`, where `src` is `/media/<id>` for an upload or `/seed/...` for a bundled image. `type` and `props`:

| Type | Props | Allowed widths |
| -- | -- | -- |
| cover | tagline, image | 12, always first, cannot be removed |
| text | heading, body (restricted rich text) | 4, 6, 8, 12 |
| image | image, caption | 4, 6, 8, 12 |
| gallery | 3 to 6 images, layout `mosaic` or `thirds`, caption | 8, 12 |
| video | url (YouTube or Vimeo), title, poster image | 6, 8, 12 |
| stats | 2 to 4 items of value and label | 6, 8, 12 |
| teams | heading, intro, teams of name, about, channel | 8, 12 |
| projects | heading | 12. Filled automatically with the committee's published projects |
| quote | text, attribution | 4, 6, 8, 12 |
| work_sessions | none | 4, 6. Shows the meeting time and room from the page's settings |
| cta | heading, text, primary label and url, secondary label and url | 12 |

### projects

| Field | Type | Notes |
| -- | -- | -- |
| slug | text, unique | Used in `/projects/<slug>` |
| committee | fk committees | Owner, used for permissions. Mirrors the draft's `committee` |
| state | `draft`, `published` or `archived` |  |
| draft | jsonb | The project being edited (fields below) |
| published | jsonb, nullable | What visitors see, in the same shape |
| featured | bool | At most one project is featured |
| created_by, created_at, updated_by, updated_at, published_by, published_at |  |  |

The project document:

| Field | Type | Notes |
| -- | -- | -- |
| name | text, 1 to 60 |  |
| summary | text, max 48 | Shown on cards |
| description | text | Restricted rich text |
| committee | one of the seven committees | Owner |
| builtWith | list of committees | Other committees credited |
| status | `live`, `in_development`, `annual` or `ongoing` | Shown on the card |
| kind | `app`, `event`, `tool`, `brand`, `program`, `fundraiser` or `other` | Shown on the card |
| siteUrl, repoUrl, videoUrl | text, nullable |  |
| media | up to 8 images | The first is the cover |

Related tables: `project_editors` (project, user) for leads, and `project_slug_redirects` (old slug, project), which keeps a renamed project's old address working.

### announcements

| Field | Type | Notes |
| -- | -- | -- |
| kind | `event`, `project_update`, `milestone` or `club_news` | Chooses the icon |
| committee | a committee or `club` | Shown as the chip |
| message | text, 1 to 90 |  |
| link_url | text, nullable |  |
| state | `pending_approval`, `live`, `sent_back` or `ended` | Expired is not stored: it is a live announcement whose `expires_at` has passed |
| starts_at | timestamptz, nullable | Set when it goes live |
| expires_at | timestamptz | Required, at most 30 days after it goes live |
| ended_at | timestamptz, nullable | Set by "End now" |
| position | int | Order in the loop |
| created_by, approved_by | fk users |  |
| created_at, updated_at | timestamptz |  |

### approvals

| Field | Type | Notes |
| -- | -- | -- |
| subject_type | `announcement` or `project` |  |
| subject_id | uuid |  |
| committee | text | Routes it to the right Director |
| submitted_by | fk users |  |
| snapshot | jsonb | What was submitted, so the approver sees exactly that |
| status | `waiting`, `approved`, `sent_back` or `withdrawn` | Withdrawn when the lead edits or deletes the subject |
| decided_by, decided_at, note |  | Note is shown to the submitter when sent back |

### media and audit_log

- `media`: `content_type` (`image/jpeg` or `image/png`), `width`, `height`, `variants` (the widths stored), `bytes`, `storage` (`s3` or `database`), `uploaded_by`, `created_at`, and `unreferenced_since`, set while no draft, published version or open submission uses the image. `media_blobs` holds the image data when no bucket is configured. Alt text is stored with each use of an image, not here.
- `audit_log`: `actor_id`, `action`, `subject_type`, `subject_id`, `committee`, `summary`, `details` (values before and after), `created_at`. Feeds "Recent activity" and answers who changed what. It is append-only, and entries leave it after two years.

### public_sections and feedback

- `public_sections`: one row per section an admin has made live or hidden (section 8.6): `section`, `state`, `changed_at`, `changed_by`.
- `feedback_items` (kind, status, title, body, what the sender chose to attach, author), `feedback_entries` (the replies and status changes under an item) and `feedback_screenshots` (one private image per item) hold the feedback in section 9.8.

## 8. Requirements: public site

Requirement IDs are stable so issues, pull requests and code comments can cite them.

### 8.1 Home page ticker

| ID | Requirement |
| -- | -- |
| T-1 | The ticker sits under the home hero, between two hairlines |
| T-2 | Live announcements scroll right to left at 40 px per second and loop without a visible jump |
| T-3 | The dog mark, in the brand gradient (`#40D2FC`, `#1F4CE0`, `#FB1A32`), appears between every two announcements |
| T-4 | Each announcement shows a type icon, the message, a committee chip, and an arrow when it has a link. The whole item is the link and opens in a new tab |
| T-5 | Hovering or keyboard-focusing an item pauses the ticker and shows the selection box with the link's host name |
| T-6 | A pause button stops and restarts the motion. The state is remembered for the visit |
| T-7 | An "All N" button opens a list of every live announcement. The list is keyboard reachable and closes on Escape |
| T-8 | With `prefers-reduced-motion`, the ticker does not scroll. It shows one announcement at a time with previous and next buttons and a position such as "2 of 5" |
| T-9 | With one announcement, it is shown static when it fits the strip and scrolls when it does not. With none, the strip is not rendered and the page keeps the single hairline |
| T-10 | Screen readers get the announcements as a plain list. The moving track is hidden from assistive technology so it is not read twice |
| T-11 | An announcement stops appearing at its expiry time without a deploy |
| T-12 | On phones the strip keeps "All N" and the pause button and drops the left label |

### 8.2 Projects index (`/projects`)

| ID | Requirement |
| -- | -- |
| P-1 | Shows published projects as cards in two columns on desktop and one on phones, with one featured project at the top |
| P-2 | A card shows a 4:3 cover, name, description up to four lines, committee chip, status and kind, and icon links to the repository and site when present |
| P-3 | Projects without a cover show the first letter of the name on the committee tint |
| P-4 | Committee tabs filter the list and show counts. "All" is the default. The selected tab is reflected in the URL |
| P-5 | Search matches name, summary, description, committee, kind and status as you type, and shows a clear empty state with a way to reset |
| P-6 | Hovering a card shows the selection box and the project path. The whole card opens the project page |
| P-7 | Default order is alphabetical by name, after the featured project |

### 8.3 Project page (`/projects/<slug>`)

| ID | Requirement |
| -- | -- |
| P-8 | Shows a large picture with a thumbnail rail, the description beside it, and repository, site and video links below |
| P-9 | Choosing a thumbnail swaps the large picture. Videos play in place from YouTube or Vimeo |
| P-10 | Shows the owning committee and any "Built with" committees, each linking to its committee page |
| P-11 | The "Projects" breadcrumb returns to the index with the filter and search of this visit intact |
| P-12 | Unpublished and archived projects return 404 to visitors. A renamed project's old address leads to its current one |

### 8.4 Committees index (`/committees`)

| ID | Requirement |
| -- | -- |
| C-1 | Lists the seven committees in the site's order, each with a large picture, description, a sentence naming its teams, and where and when it meets |
| C-2 | Picture and text alternate sides on desktop and stack on phones |
| C-3 | Jump chips at the top scroll to a committee |
| C-4 | Hovering a row shows the selection box and path. The row and its button open the committee page |
| C-5 | A closing section lists Saturday work session rooms with links to CMU Maps |

### 8.5 Committee page (`/committees/<slug>`)

| ID | Requirement |
| -- | -- |
| C-6 | Renders the published blocks in order on a 12-column grid with 24 px gutters. Rows fill left to right and wrap when a block does not fit |
| C-7 | The cover shows the committee name, tagline, Director, join and Slack actions, and the cover picture |
| C-8 | The Projects block lists the committee's published projects using the same card as the Projects page |
| C-9 | The Teams block shows sub-teams with a channel to reach them. It lists teams, not individual roles |
| C-10 | On phones every block is full width, in the same order |
| C-11 | Visitors never see draft content |

### 8.6 Launch switches

Three sections of the public site go live when an admin says so, separately from any deploy, so the team can collect content in the portal before the public sees it. `docs/implementation/contract.md` pins the rules.

| ID | Requirement |
| -- | -- |
| L-1 | Three sections go live separately, each when an admin makes it live in the portal, without a redeploy: Projects (`/projects` and every project page), Committees (`/committees` and every committee page) and the home page ticker |
| L-2 | Until a section is live, visitors (anyone without a role in the portal) get the normal 404 page for its pages, and its API answers 404 (the ticker: an empty list). The header has no link to it, the home page has no "About" project links, and the home hero shows its events strip in the ticker's place |
| L-3 | A live committee page leaves out its projects block while Projects is hidden, so it never links to pages visitors cannot open; a project page names its committees without linking them while Committees is hidden |
| L-4 | Everyone with a role in the portal sees every section everywhere, as visitors do once it is live, with a note on pages that are not public yet; admins also get a link to the setting. Those pages are not indexed and not cached for anyone else |
| L-5 | Before an admin decides, a section follows the deployment's default: hidden on scottylabs.org, live on previews and in local development, unless `PUBLIC_SECTIONS` says otherwise |
| L-6 | A change reaches visitors within about a minute, and a cached copy never shows a hidden section to a visitor |

## 9. Requirements: portal

### 9.1 Sign-in and session

| ID | Requirement |
| -- | -- |
| S-1 | The portal is reachable only after sign-in through ScottyLabs single sign-on (section 5). Local development and previews also offer dev sign-in as a seeded persona |
| S-2 | The sign-in page explains what the portal manages and who can edit |
| S-3 | After the provider returns, a short "checking what you can edit" state resolves the role and moves on by itself |
| S-4 | A signed-in user with no role sees the no-access screen with how to get access and a sign-out button |
| S-5 | Sessions last 12 hours of inactivity and at most 7 days (dev sign-in: 8 hours). A session from Keycloak is checked with Keycloak about every 15 minutes and ends when Keycloak has ended it. Expired sessions return to sign-in and then back to the page the user was on, where editors put back work that was not saved yet |
| S-6 | The account menu shows name, role and sign-out |
| S-7 | Role changes apply at the user's next request, not only at next sign-in |

### 9.2 Shell and Overview

| ID | Requirement |
| -- | -- |
| O-1 | One top bar on every screen: Overview, Ticker, Committees, Projects, People, "View site" and the account menu. On phones the sections move to a bottom tab bar |
| O-2 | Sections the user cannot use are hidden, and items they can see but not edit show a lock and the reason |
| O-3 | Overview shows what is live in each section, scoped to the user's role |
| O-4 | "Needs attention" lists, in this order: approvals waiting for the user, the user's own submissions that were sent back, announcements expiring within 3 days, unpublished committee page changes, projects missing a cover, summary or links, and pages not published in 90 days. Each item has one action |
| O-5 | "Recent activity" shows the last 10 audit entries in the user's scope |

### 9.3 Ticker management

| ID | Requirement |
| -- | -- |
| TK-1 | The list shows a live preview of the ticker, the slots in use, and tabs for Live, Waiting and Expired |
| TK-2 | Each row shows type, message, link host, committee, time left with a bar, who posted it, and a menu with Edit, Extend by 1 week and End now |
| TK-3 | Admins and Directors can drag rows to change the order in the loop, which is one order shared by every committee |
| TK-4 | The composer has type, committee, message with a live character count, optional link, and expiry |
| TK-5 | Expiry offers Tomorrow, In 3 days, In 1 week, In 2 weeks, and a date and time picker. A sentence states exactly when the announcement leaves the ticker |
| TK-6 | The composer shows the announcement at real size between two dog marks |
| TK-7 | When all slots are in use, "New announcement" is disabled with the reason for people whose announcements go live at once. A Lead can still send one for approval |
| TK-8 | For a Lead, the primary button reads "Send for approval" and names the approver |
| TK-9 | Expired announcements are kept for 90 days and can be posted again, which opens the composer prefilled |
| TK-10 | Editing a live announcement by an admin or Director takes effect immediately |

### 9.4 Committee pages

| ID | Requirement |
| -- | -- |
| CP-1 | The list shows the seven pages with status (Published, Unpublished changes or Not published yet), last edit and Director. Users see "Edit page" only where they may edit |
| CP-2 | The editor opens full screen with the block library and page outline on the left, the live page in the middle and settings on the right |
| CP-3 | Blocks can be added from the library, selected, dragged to a new position, moved up and down, duplicated and removed. The cover cannot be moved or removed |
| CP-4 | Width is chosen from the widths allowed for that block type (section 7). The grid shows free columns as a drop target |
| CP-5 | Text is edited in place. Formatting is limited to bold, italic, links and lists |
| CP-6 | Theme settings (accent color, type, spacing) are shown as locked |
| CP-7 | The draft saves automatically within 2 seconds of a change and shows "Saved" |
| CP-8 | Preview shows the draft as visitors would see it, on desktop and phone widths |
| CP-9 | Publish shows a summary of changes since the last published version and then makes the draft live |
| CP-10 | On phones the editor is a list of blocks that can be reordered and opened to edit. Widths are not editable on phones and the screen says so |
| CP-11 | Images require alt text before the page can be published, and an uploaded cover must be at least 1,200 pixels wide |
| CP-12 | Undo and redo cover the last 50 changes in the session |

### 9.5 Projects

| ID | Requirement |
| -- | -- |
| PR-1 | The list shows cover, name, path, committee, status, which links exist, and last update, with search, committee filters and a Published, Drafts or Archived filter |
| PR-2 | The editor has name, committee, one-line summary (48 characters), status, type, description, photos and video, live site, repository, and "Built with" |
| PR-3 | Photos can be uploaded, reordered and removed. The first is the cover. Up to 8 photos |
| PR-4 | A live preview shows the card and the page |
| PR-5 | A checklist shows what is missing before publishing. A cover at least 1,200 pixels wide, its alt text and a summary are required; a description and a link are recommended |
| PR-6 | Admins and Directors publish directly. A Lead's publish creates an approval |
| PR-7 | Editing a published project edits a draft. Visitors keep seeing the published version until the draft is published |
| PR-8 | The slug is generated from the name at creation and can be changed only by an admin, with a redirect from the old path. Admins also choose the featured project |
| PR-9 | Archiving removes a project from the public site without deleting it |

### 9.6 People, leads and approvals

| ID | Requirement |
| -- | -- |
| PE-1 | Admins see everyone with a role, with committee, role and what they can edit, and can add a person, change a role or remove it |
| PE-2 | Directors see their own committee's people and can add or remove leads |
| PE-3 | "Add a lead" takes a person, the projects they can edit, and whether they can write ticker announcements. The person search covers everyone the portal knows, by name or Andrew ID; anyone else is added by typing their Andrew ID. For Directors the role is fixed to Lead in their committee |
| PE-4 | A person who has never signed in can still be added by Andrew ID. The role applies when they first sign in |
| PE-5 | The page explains each role in plain words |
| PE-6 | A user cannot remove their own admin role, and the last admin cannot be removed |
| AP-1 | A Lead's submission creates an approval for the Directors of that committee and for admins |
| AP-2 | The approver sees the item exactly as it appears once it is live, its details, and may add a note |
| AP-3 | "Approve and publish" makes it live at once. Announcements keep the expiry time the Lead chose; if it is less than 5 minutes away or has passed, approval is blocked and the approver is asked to send it back for a new time |
| AP-4 | "Send back" returns it to the Lead with the note. The Lead can edit and resubmit |
| AP-5 | The Lead sees the status of their submissions: waiting, approved, or sent back with the note |

### 9.7 Public site

The portal's side of the launch switches (section 8.6).

| ID | Requirement |
| -- | -- |
| PS-1 | Admins have a Public site screen (`/portal/site/`, from the account menu) listing Projects, the committee pages and the home page ticker, each with its state, how ready it is (published projects, published committee pages of seven, live announcements), and who changed it and when |
| PS-2 | "Make live" and "Hide" ask first and say what visitors see afterwards; a toast confirms. Every change is in the activity log with the state before and after |
| PS-3 | While a section is hidden, the admin's overview lists it under "Needs attention" |

### 9.8 Feedback

The contract's "Feedback" section pins the routes and rules.

| ID | Requirement |
| -- | -- |
| FB-1 | Every portal screen, the no-access screen included, has a Feedback button: in the top bar on wide screens and in the phone header, without a sixth section (O-1). The account menu links to My feedback, or the inbox for admins |
| FB-2 | The button opens a dialog (a bottom sheet on phones) with three choices: Report a bug, Request a feature, Leave a comment. Then a one-line title (up to 120 characters) and a plain text description (up to 4,000) with counters, and for bugs an optional screenshot pasted, dropped or chosen (PNG, JPEG or WebP, up to 5 MB) |
| FB-3 | The dialog shows what is sent with it (the page's path, never its query string; browser and system; screen and window size; the site build), and each can be unticked |
| FB-4 | Sending confirms with a toast that links to the item. Closing the dialog keeps the draft for the same person in that tab |
| FB-5 | Anyone signed in, with or without a role, can send feedback. My feedback lists their own items, newest first, with kind, status and last activity; each item shows what was sent and attached, the screenshot, status changes and replies, and takes replies |
| FB-6 | The sender can withdraw an item while it is New. Withdrawn items take no replies and are deleted after 90 days |
| FB-7 | Admins see everyone's feedback on the same screen, opening on All (Mine and All, filters by kind and status, a count of new items), see who sent each item and when, reply, and set the status: New, Planned, In progress, Done or Won't do. Status changes appear in the conversation. Directors and leads see only their own |
| FB-8 | Screenshots are cleaned like uploads (metadata removed, re-encoded) but kept privately: never on the public site, shown only to the sender and admins, and never cached |
| FB-9 | While any feedback is New, the admin's overview lists it under "Needs attention" |
| FB-10 | Sending, status changes and withdrawing are in the activity log without the text. Each person may send 10 items and 60 replies an hour and attach 20 screenshots a day |

## 10. User flows

Each flow lists the happy path, then the exceptions the build handles.

### F1. Visitor reads the ticker

1. Opens scottylabs.org. The ticker scrolls under the hero.
1. Hovers an announcement. The ticker pauses and shows where the link goes.
1. Clicks. The link opens in a new tab.

Exceptions: reduced motion shows the stepper instead. No announcements means no strip. API unreachable means no strip.

### F2. Visitor finds a project

1. Opens Projects. Sees the featured project and the grid.
1. Clicks a committee tab or types in search.
1. Opens a project, looks through the pictures, follows the repository or site link.
1. Uses the breadcrumb to return to the same filtered list.

Exceptions: search with no matches shows the empty state with a reset.

### F3. Visitor explores a committee

1. Opens Committees and reads the seven rows.
1. Opens a committee, reads its page, and follows "Join" or the work session map link.

### F4. Sign in

1. Opens scottylabs.org/portal and chooses "Continue with ScottyLabs".
1. Keycloak shows the account chooser or asks for credentials.
1. The portal shows "Checking what you can edit" and then Overview.

Exceptions: no role leads to the no-access screen. A cancelled or failed sign-in returns to the sign-in page with a plain error. An expired session returns to sign-in and then to the original page.

### F5. Director posts an announcement

1. From Overview or Ticker, chooses "New announcement".
1. Picks the type and committee, writes the message, adds a link.
1. Picks an expiry preset, or opens the picker and sets a date and time.
1. Checks the preview and chooses "Publish announcement".
1. Lands on the list with the new row highlighted and a confirmation. The home page shows it within a minute.

Exceptions: message over 90 characters, expiry in the past or beyond 30 days, an invalid link, and no free slot each block publishing with a message beside the field.

### F6. Lead posts, Director approves

1. The Lead completes the composer and chooses "Send for approval". The item shows as waiting.
1. The Director sees it under "Needs attention" and chooses "Review".
1. The Director reads the preview and chooses "Approve and publish", or writes a note and chooses "Send back".
1. The Lead sees the result. If sent back, they edit and resubmit.

Exceptions: if the slots filled up while waiting, approval is blocked with the reason and the Director can end another announcement first.

### F7. Director edits their committee page

1. Committees, then "Edit page" on their committee.
1. Selects a block and changes its content or width, drags it to a new place, or adds a block from the library.
1. Uses Preview on desktop and phone widths.
1. Chooses Publish, reads the summary of changes, and confirms.
1. Returns to the list with the page marked Published.

Exceptions: an image without alt text blocks publishing. Two people editing the same page: the second sees who is editing and opens read-only until the first leaves or 5 minutes pass without a change. An admin can take the page over.

### F8. Add or edit a project

1. Projects, then "Add project" or "Edit" on a row.
1. Fills in the fields, uploads photos and orders them.
1. Checks the preview and the checklist.
1. Publishes (admin or Director) or sends for approval (Lead).

Exceptions: a duplicate slug is resolved by adding a number. An upload that is too large or the wrong type is rejected with the limit stated.

### F9. Director appoints a lead

1. People, then "Add a lead".
1. Searches for the person, ticks the projects they can edit, and chooses whether they can write ticker announcements.
1. Confirms. The person appears in the list and gets access at their next request.

Exceptions: the person already has a role in the portal: shown with a message, and only an admin can give them another one.

### F10. Admin manages roles

1. People and roles, then "Add person" or the role menu on a row.
1. Chooses Lead, Director or Admin, and the committee where needed.
1. Confirms. The change is written to the audit log.

### F11. An announcement expires

1. At `expires_at` the public API stops returning it. No one has to act.
1. Three days earlier it appears under "Needs attention" for the admins and the Director who manage it, with "Extend".
1. Afterwards it is listed under Expired for 90 days with "Post again".

### F12. Sign out

1. Account menu, then "Sign out".
1. The portal session ends. A session from Keycloak also ends at Keycloak; otherwise the sign-in page is shown.

### F13. Someone reports a bug, an admin answers

1. On any portal screen, "Feedback", then "Report a bug".
1. They write a title and what happened, paste a screenshot, check what is sent with it, and choose "Send report". A toast says "Thanks, we got it. You can follow it in My feedback." with View.
1. An admin sees "1 new piece of feedback" on the overview, opens the inbox, reads the report with who sent it and the screenshot, replies, and marks it Planned.
1. The sender opens My feedback and sees the status and the reply in the conversation. When the work is finished, the admin marks it Done.

## 11. API

All paths are under `https://scottylabs.org`. Authenticated routes use the session cookie and require a CSRF token on writes. Errors return JSON as `{ "error": { "code", "message" } }`, with `fields` for problems in single fields.

This section summarizes the routes. `docs/implementation/contract.md` is the authority for paths, bodies, status codes and error codes; where the two differ, the contract wins.

### Public, cacheable

| Method and path | Returns |
| -- | -- |
| GET `/api/health` | 200 when ready. Required by kennel |
| GET `/api/public/ticker` | Live announcements in order |
| GET `/api/public/projects` | Published projects, with `committee` and `q` filters. The Projects page filters its loaded list in the browser as you type and asks the API with `q` for matches deeper in the descriptions; its `?q=` stays in the page address |
| GET `/api/public/projects/:slug` | One published project |
| GET `/api/public/committees` | The seven committees with index content |
| GET `/api/public/committees/:slug` | Published blocks for one committee page |

### Session

| Method and path | Purpose |
| -- | -- |
| GET `/api/auth/config` | Which sign-in methods are on |
| GET `/api/auth/login?returnTo=` | Starts the OIDC flow |
| GET `/api/auth/callback` | Completes it and sets the session |
| POST `/api/auth/dev-login` | Signs in as a seeded persona where dev sign-in is allowed |
| POST `/api/auth/dev-personas` | Lists the personas on a preview, given the preview's key |
| POST `/api/auth/logout` | Ends the session |
| GET `/api/me` | Current user, role, scope and permissions |

### Portal

| Method and path | Who |
| -- | -- |
| GET `/api/overview` | Any role |
| GET, POST `/api/announcements`; GET, PATCH, DELETE `/api/announcements/:id` | Any role reads; Admin, Director and permitted Lead write |
| POST `/api/announcements/:id/extend`, `/end`; PUT `/api/announcements/order` | Admin, Director |
| POST `/api/announcements/:id/repost` | Whoever may post from its source |
| GET `/api/committee-pages`; GET `/api/committee-pages/:slug` | Any role, read only unless they may edit |
| POST, DELETE `/api/committee-pages/:slug/lock`; PUT `/api/committee-pages/:slug/draft`; GET `/api/committee-pages/:slug/changes` | Admin, that committee's Director |
| POST `/api/committee-pages/:slug/publish`, `/discard` | Admin, that committee's Director |
| POST `/api/committee-pages/:slug/lock/take-over` | Admin |
| GET, POST `/api/projects`; GET `/api/projects/:id` | By scope |
| PUT `/api/projects/:id/draft`; POST `/api/projects/:id/publish`, `/discard` | Editors of the project; a Lead's publish creates an approval |
| POST `/api/projects/:id/archive`, `/unarchive` | Admin, the owning Director |
| PATCH `/api/projects/:id/settings`; PUT `/api/projects/:id/editors` | Admin (settings); Admin and the owning Director (editors) |
| POST `/api/media` (multipart) | Any role |
| GET `/api/media`; DELETE `/api/media/:id` | Admin |
| GET `/api/approvals`; POST `/api/approvals/:id/approve`, `/send-back` | Admin, Director; Leads list their own with `mine=true` |
| GET, POST `/api/people`; GET `/api/people/search?q=` | Admin; Director for own leads. Search reads the portal's own `users` table |
| PATCH, DELETE `/api/people/assignments/:id` | Admin; Director for own leads |
| POST `/api/people/sync-governance` | Admin |
| DELETE `/api/people/:id/sessions`, `/keycloak-link` | Admin |
| GET `/api/activity` | By scope |
| GET `/api/site/sections` | Any role |
| PUT `/api/site/sections/:section` | Admin |
| GET `/api/export/estimate`; POST `/api/export`; GET `/api/export/:id`, `/download` | Admin, for an encrypted copy of the site's content; each export only for the admin who started it |
| GET, POST `/api/feedback`; GET `/api/feedback/:id`, `/screenshot`; POST `/api/feedback/:id/replies` | Anyone signed in, for their own feedback; admins for everyone's (`view=all`) |
| POST `/api/feedback/:id/withdraw` | The sender, while it is New |
| PUT `/api/feedback/:id/status` | Admin |

Authorization is enforced in the service on every route. The interface hiding a button is never the only check.

## 12. Limits and validation rules

| Item | Rule |
| -- | -- |
| Announcement message | 1 to 90 characters, one line, plain text |
| Announcement link | Optional, `https` only |
| Announcement expiry | Required, in the future, at most 30 days after it goes live |
| Live announcements | At most 6 |
| Expired announcements kept | 90 days |
| Committee page blocks | At most 12 including the cover |
| Block widths | 4, 6, 8 or 12 columns, restricted per block type |
| Stats | 2 to 4 items |
| Gallery | 3 to 6 photos |
| Project name | 1 to 60 characters |
| Project summary | At most 48 characters |
| Project photos | At most 8 |
| Uploads | JPG, PNG or WebP, at most 5 MB, at least 1200 px wide for covers (bundled `/seed/` images are exempt). The service strips metadata and produces 480, 960 and 1920 px versions, never wider than the original. Each person may upload 100 images and 500 MB of stored versions a day, and an image no page has used for 7 days is deleted |
| Alt text | Required to publish, for every image on committee pages and for project covers |
| Rich text | Bold, italic, links, bulleted and numbered lists, up to 4,000 characters of text. Everything else is removed on save |
| Video | A link to one YouTube or Vimeo video |
| Feedback | Title 1 to 120 characters on one line; description and replies 1 to 4,000 characters of plain text; one screenshot for bug reports, PNG, JPEG or WebP, at most 5 MB, kept at most 1,920 px wide; 10 items and 60 replies per person an hour, 20 screenshots a day; withdrawn items deleted after 90 days |

## 13. Quality requirements

### Accessibility

- WCAG 2.2 AA. Text contrast at least 4.5 to 1, including text on committee tints.
- Everything is usable by keyboard with visible focus. Drag and drop always has a keyboard or button alternative (move up, move down, drag the order list).
- Moving content can be paused (T-6) and respects reduced motion (T-8).
- Dialogs trap focus, close on Escape and return focus to the control that opened them.
- Form errors are next to the field, say what is wrong and how to fix it, and are announced to screen readers.

### Performance

- Public pages: Largest Contentful Paint under 2.5 seconds on a mid-range phone on 4G. The ticker adds no layout shift.
- Images are served in responsive sizes with `width` and `height` set and lazy loading below the fold.
- The ticker animates a transform only, so the browser moves it off the main thread.
- Portal pages respond to an action within 200 ms or show progress.

### Security

- OIDC authorization-code flow with PKCE `S256`, state and nonce. Tokens stay on the server.
- Session cookies are `HttpOnly`, `SameSite=Lax` and, on https, `Secure`. Writes require a CSRF token.
- Role and scope are checked on the server for every request.
- Rich text is sanitized on save and on render. Links are limited to `https` and `mailto`.
- Uploads are checked by content, not file extension, re-encoded, and stored under generated keys.
- Rate limits on sign-in, uploads, writes and public project searches.
- No secrets in the repository. All come from OpenBao through `secretspec.toml`.
- Public endpoints expose no personal data beyond names already on the Team page.

### Reliability and operations

- The service keeps no lasting state on disk. Kennel's filesystem is read-only apart from `/tmp`, where a content export is built and deleted once it is downloaded or 15 minutes old.
- Database migrations run at startup and are backward compatible with the previous release.
- Every publish, approval, role change and deletion is written to the audit log.
- Errors are logged with their cause and never returned to the browser. Page views on public pages go to PostHog when its key and host are set.
- The database is backed up on kennel's schedule. Admins can also download an encrypted copy of the site's content from the portal's Content export screen.

### Content and voice

- Interface text is sentence case, plain, and names things the way members do.
- A button says what it does, and the confirmation uses the same word: "Publish" then "Published".
- Empty states say what to do next.

### Tests

| Layer | What |
| -- | -- |
| Rust unit tests, beside the code in `services/site/src` | Validation rules in section 12, permission checks for the roles and actions in the matrix, expiry logic, block width rules, rich text sanitizing |
| Rust route tests (the `tests.rs` files under `services/site/src/routes`) | The real router against a throwaway database: routes by role, including refused requests, and approval state transitions |
| Web tests (`sites/web/tests`, run with `deno test tests/`) | The plain TypeScript logic behind the public pages and the portal, such as ticker modes, project filters, the page editor, uploads and the launch switches |

## References

- Kennel docs: [deploying](https://docs.kennel.scottylabs.org/guides/deploying/), [secrets](https://docs.kennel.scottylabs.org/guides/secrets/), [local development and the OAuth relay](https://docs.kennel.scottylabs.org/guides/local-development/)
- Governance docs: [enabling features, including OIDC](https://docs.governance.scottylabs.org/features/)
- Governance data: `data/teams/uia.yaml` (features for this repository) and `data/committees.yaml` (Directors and heads)
- This repository: `flake.nix`, `secretspec.toml`, `services/site` (the service), `sites/web` (the web app), `docs/implementation/contract.md` and `docs/implementation/sign-in-recovery.md`
