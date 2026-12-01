# Local development

## Set up

Install Lix and log in to OpenBao by following kennel's [local development](https://docs.kennel.scottylabs.org/guides/local-development/#installing-nix) and [secrets](https://docs.kennel.scottylabs.org/guides/secrets/#local-development) guides. Then, in the repository:

```bash
nix develop
pitchfork start --local
```

Open <http://localhost:5173>. The first start compiles the service, which takes a few minutes.

## What's running

| Process | What it is | Where |
| -- | -- | -- |
| `web` | The Vite dev server, with hot reloading | `localhost:5173` |
| `site` | The Rust service: API, uploads and sign-in | `127.0.0.1:8080` |
| `postgres` | The database | a local socket |
| `garage` | Storage for uploaded images | local |
| `ricochet` | The sign-in relay Keycloak redirects through | `127.0.0.1:8090` |

Vite passes `/api` and `/media` on to the service, so the browser sees one address, as it does in production.

```bash
pitchfork status
pitchfork logs site      # follow one process
pitchfork stop --local
```

## Signing in

Open <http://localhost:5173/portal/>. Locally the sign-in page lists five sample people; pick one and you're in, with no password:

- an admin
- the Directors of Events and Tech
- a lead in Events, who can post to the ticker and edit one project
- a member with no role

Use them to see what each role can and can't do.

"Continue with ScottyLabs" works locally too once you've logged in to OpenBao, and goes through the real Keycloak. Without an OpenBao login the service still starts, with the sample people only.

Sample sign-in never works on scottylabs.org. On pull request previews it needs a shared key (see [Deploying](./deploying.md#previews)).

## Sample content

The first start fills the database with the seven committees and their pages, a set of projects, and a few announcements. Seeding only adds what's missing, so restarting never overwrites your edits.

## Seeing it the way production serves it

The Vite dev server always shows every section. To check the [launch switches](../reference/architecture.md#launch-switches), or anything else the service does to pages, build the site and let the service serve it:

```bash
(cd sites/web && deno task build)
STATIC_DIR="$PWD/sites/web/build" SITE_BIND_ADDR=127.0.0.1:8081 APP_URL=http://localhost:8081 \
  cargo run -p site
```

Then open <http://localhost:8081>. Add `PUBLIC_SECTIONS=none` to start with everything hidden, as scottylabs.org does.

## Editing these docs

```bash
docs
```

serves this site at <http://localhost:8000> and reloads as you edit the files in `sites/docs/src/`.
