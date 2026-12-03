# Configuration

The service reads its settings from the environment. Kennel provides most of them; the rest are declared in `secretspec.toml` and kept in OpenBao, one profile per environment. [Deploying](../guides/deploying.md#changing-a-setting) shows how to change one.

## Provided by kennel

| Variable | What it is |
| -- | -- |
| `APP_URL` | The deployment's public address. Required; the service won't start without it |
| `DATABASE_URL` | Its Postgres database |
| `PORT` | Where to listen. The service binds `127.0.0.1` only |
| `STATIC_DIR` | The built web app to serve. Set in `flake.nix` |
| `S3_ENDPOINT`, `S3_BUCKET` and the storage key | Where uploads go. Without them, uploads are kept in Postgres |

## Sign-in

Written by governance's `oidc_client` feature. Keycloak sign-in turns on once all seven are present.

| Variable | What it is |
| -- | -- |
| `OIDC_CLIENT_ID`, `OIDC_CLIENT_SECRET` | This environment's Keycloak client |
| `KEYCLOAK_URL`, `KEYCLOAK_REALM` | Where Keycloak is |
| `OAUTH_RELAY_URL` | Where Keycloak sends people back to: the relay |
| `PROJECT_ADMIN_GROUP` | The Keycloak group whose members are admins |
| `PROJECT_GROUP` | The project's member group. Grants nothing in the portal |

## Switches you can set

None of these are secrets, and all are optional.

| Variable | Values | What it does |
| -- | -- | -- |
| `PUBLIC_SECTIONS` | `all`, `none`, or any of `projects`, `committees`, `ticker` | Which sections are live before an admin has decided. Unset: all live on previews and locally, none on production |
| `ALLOW_SHARED_RELAY` | `1` or `0` | `1` lets production sign in through the shared relay, and the production profile sets it. Unset or `0`: production signs in only when `OAUTH_RELAY_URL` is the site's own `/api/auth/callback` |
| `GOVERNANCE_SYNC` | `1` or `0` | Turns the sync of Directors and heads from governance on or off. Unset: on everywhere except local development |
| `SEED_DEMO_CONTENT` | `1` | Adds sample announcements and the sample people. On for previews and locally |
| `PORTAL_DEV_LOGIN` | `1` | Allows signing in as a sample person. Never works on scottylabs.org |
| `PORTAL_DEV_LOGIN_KEY` | at least 16 characters | The key sample sign-in asks for on previews |
| `EXPORT_DIR` | an absolute path | Where content exports are built. Unset: a folder under `/tmp` |
| `DATABASE_POOL_SIZE` | 1 to 50 | Database connections for requests. Default 10 |
| `RUST_LOG` | for example `info,site=debug` | Log detail |

A value the service doesn't understand for `PUBLIC_SECTIONS` or `ALLOW_SHARED_RELAY` stops it from starting, with a message saying which.

## Analytics

`PUBLIC_POSTHOG_KEY` and `PUBLIC_POSTHOG_HOST` are required on production. Page views on public pages are sent only when both are set and the browser hasn't asked not to be tracked. The portal never loads analytics.

## The full list

Every variable, with its exact rules, is in the Environment section of [`docs/implementation/contract.md`](https://git.cmu.dev/ScottyLabs/scottylabs-org/src/branch/main/docs/implementation/contract.md).
