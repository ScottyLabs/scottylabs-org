# For admins

Admins can do everything Directors can, in every committee. This page covers what only admins do.

## Making a section public

Projects, the committee pages and the home page ticker each go public separately, when you decide. Until then visitors see the site as it was, and everyone with a role in the portal sees the new section with a note that it isn't public yet.

Open the menu under your name and choose **Public site**.

![The Public site screen, with a card for Projects, Committee pages and the Home page ticker](./images/public-site.webp)

Each card shows whether the section is live, how ready it is (for example, how many projects are published), and who last changed it.

- **Make live** shows the section to everyone.
- **Hide** takes it off the public site again.

Either way the portal asks first and spells out what visitors will see.

![The confirmation shown before hiding Projects, explaining what visitors will see](./images/public-site-hide.webp)

The change reaches visitors within about a minute. Nothing needs to be deployed, and every change is recorded in Recent activity.

A good order for a launch: fill in the content, look through the section while it's hidden, then make it live.

## Roles for the whole organization

On [People](./people.md) you can add Directors and other admins, move someone to another committee, sign someone out everywhere, and sync Directors and heads from governance.

If someone can't sign in at all, the steps are in the repository's [sign-in recovery notes](https://git.cmu.dev/ScottyLabs/scottylabs-org/src/branch/main/docs/implementation/sign-in-recovery.md).

## The feedback inbox

Open the menu under your name and choose **Feedback inbox**. It opens on everyone's feedback, newest first.

![The feedback inbox, listing a feature request and a bug report with their senders and status](./images/feedback-inbox.webp)

Open an item to reply and to set its status: New, Planned, In progress, Done or Won't do. The sender sees both. New feedback also appears under Needs attention on your Overview.

## Download a copy of the content

**Content export** gives you one encrypted file with everything the portal manages: projects, committee pages, announcements, approvals, people and roles, and feedback.

Open the menu under your name and choose **Content export**.

![The Content export screen, listing what is included, the options and the estimated size](./images/export.webp)

1. Choose whether to include **uploaded images** and the **audit log**, the record of who did what. The estimated size updates as you choose.
1. Set a **password** of at least 12 characters, or let the portal suggest a strong one.
1. Choose **Download export** and confirm.

Three things to know:

- **Keep the password with the file.** The portal doesn't store it, and without it the file can't be opened.
- **You get one download.** The file is deleted once you've downloaded it, or after 15 minutes if you don't.
- **Open it with** 7-Zip, Keka, The Unarchiver or WinZip. The Mac's built-in Archive Utility can't open it.

Sign-in sessions and the site's secrets are never included.

This is for keeping a copy or moving content somewhere else. Regular backups of the site are handled separately and don't depend on it.
