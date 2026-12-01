# ScottyLabs.org!

The official site for ScottyLabs, and the portal its committees use to keep it up to date.

## Getting started

Install Lix and log in to OpenBao by following kennel's [local development](https://docs.kennel.scottylabs.org/guides/local-development/#installing-nix) and [secrets](https://docs.kennel.scottylabs.org/guides/secrets/#local-development) guides, then:

```bash
nix develop
pitchfork start --local
```

Open <http://localhost:5173>.

## Documentation

The docs live in [`sites/docs`](./sites/docs/src/index.md) and deploy alongside the site. Run `docs` in the dev shell to read them at <http://localhost:8000>.

- [User guide](./sites/docs/src/user-guide/index.md), for the people who edit the site in the portal
- [Local development](./sites/docs/src/guides/local-development.md)
- [Testing](./sites/docs/src/guides/testing.md)
- [Deploying](./sites/docs/src/guides/deploying.md)
- [Architecture](./sites/docs/src/reference/architecture.md)
