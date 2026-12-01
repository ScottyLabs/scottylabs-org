# Limits

The portal enforces these, and the editors show them as you type.

## Ticker

| What | Limit |
| -- | -- |
| Message | 1 to 90 characters, one line, plain text |
| Link | Optional, `https` only |
| Expiry | Required, in the future, at most 30 days after it goes live |
| Live at once | 6 announcements |
| Expired announcements | Kept 90 days, and can be posted again |

## Committee pages

| What | Limit |
| -- | -- |
| Blocks on a page | 12, including the cover |
| Block widths | 4, 6, 8 or 12 columns, depending on the block |
| Stats block | 2 to 4 items |
| Gallery block | 3 to 6 photos |
| Text formatting | Bold, italic, links and lists. Anything else is removed on save |
| Images | Need alt text before the page can be published |

## Projects

| What | Limit |
| -- | -- |
| One-line summary | 48 characters |
| Photos | 8. The first is the cover |
| Cover | At least 1200 pixels wide, with alt text |
| Video | A YouTube or Vimeo link |

## Uploads

| What | Limit |
| -- | -- |
| Format | JPEG, PNG or WebP |
| Size | 5 MB |
| Stored as | Copies 480, 960 and 1920 pixels wide, with metadata removed |

## Feedback

| What | Limit |
| -- | -- |
| Title | 1 to 120 characters |
| Description and replies | 1 to 4,000 characters, plain text |
| Screenshot | One per bug report, up to 5 MB |
| Per person | 10 items and 60 replies an hour, 20 screenshots a day |
| Withdrawn items | Deleted after 90 days |

## Content export

| What | Limit |
| -- | -- |
| Password | 12 to 1,024 characters |
| Per admin | One building at a time, five started an hour |
| Time to build | 30 minutes |
| Time to download | 15 minutes after it's ready, once |

## Sessions and requests

| What | Limit |
| -- | -- |
| Session | Ends after 12 hours without use, 7 days at most |
| Starting a sign-in | 60 a minute from one address |
| Saving changes | 120 a minute from one address |
| Uploads | 30 a minute from one address |

The exact rules are in [`docs/implementation/contract.md`](https://git.cmu.dev/ScottyLabs/scottylabs-org/src/branch/main/docs/implementation/contract.md), under "Limits on requests".
