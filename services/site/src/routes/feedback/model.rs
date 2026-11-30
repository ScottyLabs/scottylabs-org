//! What a piece of feedback holds and the rules it must meet. Everything here is plain text: it is stored as sent (trimmed) and shown as text with its line breaks, never as HTML.

use serde::{Deserialize, Serialize};

use crate::error::{AppError, AppResult, Problems};
use crate::models::{FeedbackKind, check_line, check_text, text_enum};

/// Longest title, in characters. One line.
pub const MAX_TITLE_CHARS: usize = 120;
/// Longest description or reply, in characters. Line breaks count as one each.
pub const MAX_TEXT_CHARS: usize = 4000;
/// Longest page path kept with an item, in characters.
const MAX_PATH_CHARS: usize = 300;
/// Longest browser, system or build description, in characters.
const MAX_LABEL_CHARS: usize = 80;
/// Largest screen or window side believed, in pixels.
const MAX_SIDE: u32 = 100_000;

text_enum!(
    /// A line in an item's conversation: a reply, or a change of status.
    EntryKind {
        Reply => "reply",
        Status => "status",
    }
);

/// The `item` part of `POST /api/feedback`. Mirrors `FeedbackInput` in types.ts.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Input {
    #[serde(default)]
    pub kind: Option<FeedbackKind>,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub context: Context,
}

/// An [`Input`] that passed every rule, ready to store.
#[derive(Debug)]
pub struct Valid {
    pub kind: FeedbackKind,
    pub title: String,
    pub description: String,
    pub context: Context,
}

impl Input {
    /// Checks every field and fails once with all the problems, each under its field: `kind`, `title`, `description`, `screenshot` and `context.<key>`.
    pub fn check(self, with_screenshot: bool) -> AppResult<Valid> {
        let mut problems = Problems::new();
        if self.kind.is_none() {
            problems.add(
                "kind",
                "Choose what you\u{2019}re sending: a bug report, a feature request or a comment.",
            );
        }
        let title = check_line(&self.title, 1, MAX_TITLE_CHARS, "the title")
            .map_err(|message| problems.add("title", message))
            .unwrap_or_default();
        let description = check_text(&self.description, 1, MAX_TEXT_CHARS, "the description")
            .map_err(|message| problems.add("description", message))
            .unwrap_or_default();
        if with_screenshot && self.kind.is_some_and(|kind| kind != FeedbackKind::Bug) {
            problems.add(
                "screenshot",
                "Screenshots go with bug reports. Remove it, or choose Report a bug.",
            );
        }
        let context = self.context.check(&mut problems);
        problems.finish()?;
        let kind = self
            .kind
            .ok_or_else(|| AppError::field("kind", "Choose what you\u{2019}re sending."))?;
        Ok(Valid {
            kind,
            title,
            description,
            context,
        })
    }
}

/// A screen or window size, in CSS pixels.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct Size {
    pub width: u32,
    pub height: u32,
}

/// What the sender chose to attach. Each is null when they unticked it. Mirrors `FeedbackContext` in types.ts.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Context {
    /// The portal page they were on: a path only, never a query string or fragment.
    #[serde(default)]
    pub page: Option<String>,
    /// Such as "Chrome 142", worked out from the user agent in the browser.
    #[serde(default)]
    pub browser: Option<String>,
    /// Such as "macOS" or "iOS 18.1".
    #[serde(default)]
    pub os: Option<String>,
    #[serde(default)]
    pub screen: Option<Size>,
    #[serde(default)]
    pub window: Option<Size>,
    /// The site build the page came from.
    #[serde(default)]
    pub build: Option<String>,
}

impl Context {
    /// The context with every value checked; a value that fails is left out and named in `problems`, with a message that says to untick it.
    fn check(self, problems: &mut Problems) -> Self {
        let mut label = |field: &str, raw: Option<String>, what: &str| -> Option<String> {
            let raw = raw?;
            if raw.trim().is_empty() {
                return None;
            }
            check_line(&raw, 1, MAX_LABEL_CHARS, what)
                .map_err(|_| problems.add(format!("context.{field}"), unreadable(what)))
                .ok()
        };
        let browser = label("browser", self.browser, "your browser");
        let os = label("os", self.os, "your system");
        let build = label("build", self.build, "the site build");
        let page = self.page.and_then(|raw| match page_path(&raw) {
            Ok(path) => path,
            Err(()) => {
                problems.add("context.page", unreadable("the page you were on"));
                None
            }
        });
        let mut size = |field: &str, value: Option<Size>, what: &str| -> Option<Size> {
            let value = value?;
            let fits = |side: u32| (1..=MAX_SIDE).contains(&side);
            if fits(value.width) && fits(value.height) {
                Some(value)
            } else {
                problems.add(format!("context.{field}"), unreadable(what));
                None
            }
        };
        let screen = size("screen", self.screen, "your screen size");
        let window = size("window", self.window, "your window size");
        Self {
            page,
            browser,
            os,
            screen,
            window,
            build,
        }
    }

    /// The names of what was attached, for the audit log, which keeps no values.
    pub fn attached(&self) -> Vec<&'static str> {
        [
            ("page", self.page.is_some()),
            ("browser", self.browser.is_some()),
            ("os", self.os.is_some()),
            ("screen", self.screen.is_some()),
            ("window", self.window.is_some()),
            ("build", self.build.is_some()),
        ]
        .into_iter()
        .filter_map(|(name, present)| present.then_some(name))
        .collect()
    }
}

fn unreadable(what: &str) -> String {
    format!("We couldn\u{2019}t read {what}. Untick it and send again.")
}

/// The path of a page on this site, without its query string or fragment, which can hold search terms or tokens. `Ok(None)` when nothing is left; `Err` for anything that is not a path on this site.
pub fn page_path(raw: &str) -> Result<Option<String>, ()> {
    let path = raw
        .trim()
        .split(['?', '#'])
        .next()
        .unwrap_or_default()
        .trim();
    if path.is_empty() {
        return Ok(None);
    }
    if !path.starts_with('/') || path.starts_with("//") || path.contains('\\') {
        return Err(());
    }
    check_line(path, 1, MAX_PATH_CHARS, "the page")
        .map(Some)
        .map_err(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(kind: Option<FeedbackKind>, title: &str, description: &str) -> Input {
        Input {
            kind,
            title: title.into(),
            description: description.into(),
            context: Context::default(),
        }
    }

    fn fields(error: AppError) -> std::collections::BTreeMap<String, String> {
        match error {
            AppError::Validation { fields, .. } => fields,
            other => panic!("not a validation error: {other:?}"),
        }
    }

    #[test]
    fn titles_are_one_line_and_descriptions_keep_their_lines() {
        let valid = input(
            Some(FeedbackKind::Bug),
            "  Save does nothing  ",
            "I pressed Save.\r\n\r\nNothing happened.  ",
        )
        .check(true)
        .unwrap();
        assert_eq!(valid.title, "Save does nothing");
        assert_eq!(valid.description, "I pressed Save.\n\nNothing happened.");

        let problems = fields(
            input(None, "Two\nlines", &"x".repeat(MAX_TEXT_CHARS + 1))
                .check(false)
                .unwrap_err(),
        );
        assert!(problems["kind"].starts_with("Choose what you"));
        assert_eq!(problems["title"], "Keep the title on one line.");
        assert_eq!(
            problems["description"],
            "Keep the description to 4,000 characters or fewer. It has 4,001 now."
        );
        let problems = fields(
            input(Some(FeedbackKind::Comment), " ", " ")
                .check(false)
                .unwrap_err(),
        );
        assert_eq!(problems["title"], "Add the title.");
        assert_eq!(problems["description"], "Add the description.");
        let long = "t".repeat(MAX_TITLE_CHARS + 1);
        let problems = fields(
            input(Some(FeedbackKind::Bug), &long, "x")
                .check(false)
                .unwrap_err(),
        );
        assert_eq!(
            problems["title"],
            "Keep the title to 120 characters or fewer."
        );
    }

    #[test]
    fn only_bug_reports_take_a_screenshot() {
        for kind in [FeedbackKind::Feature, FeedbackKind::Comment] {
            let problems = fields(input(Some(kind), "Idea", "More").check(true).unwrap_err());
            assert!(problems["screenshot"].starts_with("Screenshots go with bug reports"));
        }
        assert!(
            input(Some(FeedbackKind::Bug), "Broken", "It broke")
                .check(true)
                .is_ok()
        );
    }

    #[test]
    fn pages_keep_their_path_and_never_a_query() {
        assert_eq!(
            page_path("/portal/projects/?q=secret#top"),
            Ok(Some("/portal/projects/".into()))
        );
        assert_eq!(page_path(" /portal/ "), Ok(Some("/portal/".into())));
        assert_eq!(page_path("?only=query"), Ok(None));
        assert_eq!(page_path(""), Ok(None));
        for bad in [
            "https://evil.example/",
            "//evil.example/",
            "portal/",
            "/a\\b",
            "/a\nb",
        ] {
            assert_eq!(page_path(bad), Err(()), "{bad:?}");
        }
        assert_eq!(
            page_path(&format!("/{}", "a".repeat(MAX_PATH_CHARS))),
            Err(())
        );
    }

    #[test]
    fn context_values_that_cannot_be_read_ask_to_be_unticked() {
        let mut problems = Problems::new();
        let context = Context {
            page: Some("/portal/ticker/?tab=waiting".into()),
            browser: Some("Chrome 142".into()),
            os: Some("mac\u{202E}OS".into()),
            screen: Some(Size {
                width: 1512,
                height: 982,
            }),
            window: Some(Size {
                width: 0,
                height: 800,
            }),
            build: Some("   ".into()),
        }
        .check(&mut problems);
        assert_eq!(context.page.as_deref(), Some("/portal/ticker/"));
        assert_eq!(context.browser.as_deref(), Some("Chrome 142"));
        assert_eq!(context.os, None);
        assert_eq!(context.window, None);
        assert_eq!(context.build, None);
        assert_eq!(context.attached(), ["page", "browser", "screen"]);
        let error = fields(problems.finish().unwrap_err());
        assert_eq!(
            error["context.os"],
            "We couldn\u{2019}t read your system. Untick it and send again."
        );
        assert!(error.contains_key("context.window"));
        assert!(!error.contains_key("context.build"));
    }
}
