# Roles and permissions

## The roles

| Role | Who | In short |
| -- | -- | -- |
| Admin | Exec, and this project's admins in governance | Everything, in every committee |
| Director | The Director of a committee | Their committee's page, projects, announcements and leads |
| Lead | Appointed by a Director or an admin | The projects they're added to, and announcements if allowed. What they publish needs approval |
| Member | Anyone with a ScottyLabs account and no role | Can sign in and send feedback, nothing else |

A person can hold roles in more than one committee, but only an admin can give them a second one.

## Who can do what

"C" is a committee the person has the role in.

|  | Admin | Director of C | Lead in C |
| -- | -- | -- | -- |
| Post to the ticker | for any committee, or the club | for C | for C, if allowed; needs approval |
| Edit, extend or end announcements | any | C's | their own, while waiting or sent back |
| Reorder live announcements | yes | yes | no |
| Edit and publish a committee page | any | C's | no |
| Create, publish and archive projects | any | C's | no |
| Edit a project's draft | any | C's | the ones they're added to; publishing needs approval |
| Feature a project or change its address | yes | no | no |
| Approve or send back | any | for C | no |
| See people | everyone | people in C | no |
| Add, change or remove leads | any | in C | no |
| Add, change or remove Directors and admins | yes | no | no |
| See sections that aren't public yet | yes | yes | yes |
| Make a section live or hide it | yes | no | no |
| Download a content export | yes | no | no |
| Send feedback and follow their own | yes | yes | yes |
| See and answer everyone's feedback | yes | no | no |

Two safeguards: nobody can remove their own admin role, and the last admin can't be removed.

All of these rules are in one file, `services/site/src/permissions.rs`.

## Where roles come from

Three things give people roles:

1. **Admins from Keycloak.** Members of this project's admin group in governance become admins when they sign in. Leaving the group removes the role.
1. **Directors and committee heads from governance.** Each committee's Director, and the heads listed under it in governance's `data/committees.yaml`, are synced in: Directors as Directors, heads as leads who can post to the ticker. Tech's heads are left out, since they're kept in governance's team files. The sync runs when the service starts, every six hours, and when an admin presses Sync on the People page.
1. **The People page.** Admins and Directors add everyone else by hand.

The People page has the last word. If you remove or change a role there that governance gave, the sync won't put it back while governance still lists the person. To give it back, add it on the People page.

Someone can be given a role before they've ever signed in, by Andrew ID. It applies the first time they do.
