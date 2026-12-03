# Deploying

[Kennel](https://docs.kennel.scottylabs.org) deploys this repository. There's nothing to run by hand.

| What you do | What happens |
| -- | -- |
| Open or update a pull request | A preview goes up at `scottylabs-org-site-pr-<number>.scottylabs.net` |
| Merge to `main` | scottylabs.org is updated |
| Close the pull request | Its preview and its database are removed |

These docs deploy the same way, as the `docs` site next to the `site` service.

Each deployment gets its own Postgres database and its own bucket for uploads. The service applies database migrations when it starts, then fills in any [sample content](./local-development.md#sample-content) that's missing.

## Previews

A preview is a full copy of the site with sample content and every section visible. The bot comments its address on the pull request.

To get into the portal on a preview, either:

- use "Continue with ScottyLabs", which works for anyone with a ScottyLabs account, or
- sign in as one of the [sample people](./local-development.md#signing-in). On previews this asks for a shared key, `PORTAL_DEV_LOGIN_KEY`, which maintainers keep in the preview profile in OpenBao. Without a key there, sample sign-in stays off.

Nothing on a preview is kept. When the pull request closes, the database goes with it.

## Production

Three things are different on scottylabs.org:

- **The managed sections start hidden.** Projects, Committees and the ticker stay off the public site until an admin makes each one live from the portal's Public site screen. See [launch switches](../reference/architecture.md#launch-switches).
- **No sample people.** Sample sign-in can't be turned on there.
- **Sign-in needs one more setting.** Governance's `oidc_client` feature writes the Keycloak settings for every environment, and they all point at the shared relay. On production the service keeps Keycloak sign-in off unless `ALLOW_SHARED_RELAY=1` is in the profile or `OAUTH_RELAY_URL` is the site's own address, `https://scottylabs.org/api/auth/callback`. The production profile sets `ALLOW_SHARED_RELAY=1`. Without either, the portal's sign-in page says sign-in isn't set up; the public site is unaffected.

## Changing a setting

Settings are plain values in the project's OpenBao profile, declared in `secretspec.toml`:

```bash
secretspec set -P prod PUBLIC_SECTIONS
```

Kennel compares running deployments with OpenBao every five minutes and restarts a service whose values changed, so there's no redeploy. The settings are listed in [Configuration](../reference/configuration.md).

## Database changes

Migrations live in `services/site/migrations/` and run in order at startup.

Add a new file for every change. Never edit one that has already been applied anywhere, even its comments: the service checks each applied file against what it ran, and refuses to start when they differ.

## Checking on it

- `GET /api/health` answers `200 ok` once the database is ready, and `503` while it is starting or unreachable.
- Logs are in Grafana, linked from the `kennel/deploy` status on each commit.
- The service starts even when the database is down. It keeps serving pages and images, answers the API with `503`, and reconnects in the background.
- When someone can't sign in, follow [`sign-in-recovery.md`](https://git.cmu.dev/ScottyLabs/scottylabs-org/src/branch/main/docs/implementation/sign-in-recovery.md).

Backups of the database and uploads are handled by the platform. The portal's content export is for taking a copy out, not for recovery.
