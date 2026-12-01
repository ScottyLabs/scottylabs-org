# Static pages

Some pages aren't managed from the portal. Their content is in the repository, so changing them takes a pull request.

| Page | Where its content lives |
| -- | -- |
| Team (`/team`) | `sites/web/src/lib/data/team.ts` |
| Over the years (`/over-the-years`) | `sites/web/src/lib/data/history.ts` |
| Sponsors (`/sponsors`) | `sites/web/src/lib/sections/sponsors/sponsors.ts` |
| Home | The sections in `sites/web/src/lib/sections/home/` |

## Making a change

1. Edit the file. Names, roles, years and links are plain values in the TypeScript source.
1. Check it at <http://localhost:5173> (see [Local development](./local-development.md)).
1. Open a pull request. The preview shows your change on a real address before anyone merges it.

## Photos and documents

Headshots, history photos and the legal documents linked in the footer are not in the repository. They're in the `assets.scottylabs.org` bucket, and the data files refer to them by filename.

That bucket is readable by anyone, so only upload what should be public. The steps for uploading are in [`sites/web/src/lib/data/README.md`](https://git.cmu.dev/ScottyLabs/scottylabs-org/src/branch/main/sites/web/src/lib/data/README.md).

## What moved to the portal

The home page ticker, Projects and the committee pages are edited in the portal, not here. The service seeds their first content when it starts on an empty database (`services/site/src/seed/`); after that, what's saved in the portal is what visitors see.
