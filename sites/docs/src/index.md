# ScottyLabs.org

This is the code behind [scottylabs.org](https://scottylabs.org): the public site, and the portal where committees keep their part of it up to date.

## What's in it

- **The public site.** Home, Team, Sponsors and Over the years, plus three sections managed from the portal: the home page ticker, Projects, and a page for each committee.
- **The portal.** At `/portal/`, behind ScottyLabs sign-in. Admins, Directors and leads post announcements, edit committee pages and publish projects there, without a pull request.
- **One service.** A Rust service serves the pages, the portal and the API from one address. Content lives in Postgres and uploaded images in object storage.

The three managed sections start hidden on scottylabs.org. An admin makes each one live from the portal when its content is ready.

## Where to start

| If you want to | Read |
| -- | -- |
| Post, edit or publish something in the portal | [User guide](./user-guide/index.md) |
| Run it on your machine | [Local development](./guides/local-development.md) |
| Run the tests | [Testing](./guides/testing.md) |
| Know what happens when you merge | [Deploying](./guides/deploying.md) |
| Change the Team, Sponsors or history pages | [Static pages](./guides/static-pages.md) |
| See how the pieces fit | [Architecture](./reference/architecture.md) |
| Check who can do what | [Roles and permissions](./reference/roles.md) |

## Going deeper

These pages are the short version. The full rules live in the repository:

- [`docs/site-content-portal-spec.md`](https://git.cmu.dev/ScottyLabs/scottylabs-org/src/branch/main/docs/site-content-portal-spec.md): what the site and portal should do, and why.
- [`docs/implementation/contract.md`](https://git.cmu.dev/ScottyLabs/scottylabs-org/src/branch/main/docs/implementation/contract.md): every endpoint, rule and limit the code follows.
- [`docs/implementation/sign-in-recovery.md`](https://git.cmu.dev/ScottyLabs/scottylabs-org/src/branch/main/docs/implementation/sign-in-recovery.md): what to do when someone can't sign in.
