//! The blocking half of an export: turns the [`Piece`]s that `produce` reads into a ZIP archive, then adds `README.txt` and `manifest.json`.
//!
//! [`write`] builds the real archive, every entry encrypted with AES-256 (WinZip AE-2), images stored as they are and text deflated. [`measure`] runs the same pieces through unencrypted archives that only count bytes, one for each combination of options, so the estimate is the size of an archive built the same way, plus what encryption adds to each entry.

use std::fmt::Write as _;
use std::io::{self, Seek, SeekFrom, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use chrono::{DateTime, Datelike, NaiveDateTime, Timelike, Utc};
use serde::Serialize;
use sha2::{Digest, Sha256};
use tokio::sync::mpsc::Receiver;
use uuid::Uuid;
use zip::write::{FileOptions, SimpleFileOptions};
use zip::{AesMode, CompressionMethod, ZipWriter};

use super::produce::{BuildError, Piece};
use super::{Options, files};

/// What AES-256 encryption adds to every entry (WinZip AE-2): a 16 byte salt, a 2 byte password check and a 10 byte authentication code around the data, and an 11 byte extra field in both the local header and the central directory.
pub const AES_ENTRY_OVERHEAD: u64 = 16 + 2 + 10 + 11 + 11;

/// What an entry holds, which decides how it is stored and which options include it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A file under `data/` other than the audit log.
    Data,
    /// `data/audit-log.json`.
    Audit,
    /// An uploaded image under `media/`, or a feedback screenshot under `media/feedback/`, stored without compression: images do not shrink.
    Media,
    /// `README.txt` and `manifest.json`.
    About,
}

impl Kind {
    fn included(self, options: Options) -> bool {
        match self {
            Self::Data | Self::About => true,
            Self::Audit => options.include_audit,
            Self::Media => options.include_media,
        }
    }
}

/// One file in the archive, as the manifest lists it.
#[derive(Clone, Debug)]
pub struct Entry {
    pub path: String,
    pub kind: Kind,
    /// Its size before compression and encryption.
    pub bytes: u64,
    pub sha256: [u8; 32],
    /// How many records a data file holds.
    pub records: Option<u64>,
}

/// The latest migration the database has applied.
#[derive(Clone, Debug, Serialize)]
pub struct Schema {
    pub version: i64,
    pub description: String,
}

/// Who made the export.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Exporter {
    pub andrew_id: String,
    pub name: String,
}

/// What the README and the manifest say about the export.
#[derive(Clone, Debug)]
pub struct Meta {
    pub id: Uuid,
    pub exported_at: DateTime<Utc>,
    /// The same moment on the wall clock in Pittsburgh.
    pub local: NaiveDateTime,
    /// The site's origin, `APP_URL`.
    pub site: String,
    pub exported_by: Exporter,
    pub options: Options,
}

/// How many of each kind of record an archive holds. Mirrors `ExportCounts` in types.ts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Counts {
    pub projects: u64,
    pub committee_pages: u64,
    pub announcements: u64,
    pub approvals: u64,
    pub people: u64,
    pub roles: u64,
    /// Governance opt-outs, admin group opt-outs, heads and directors together.
    pub governance: u64,
    pub public_sections: u64,
    /// Uploaded images described in `data/media.json`.
    pub media: u64,
    /// Uploaded images whose files are in the archive.
    pub media_files: u64,
    /// Feedback items in `data/feedback.json`.
    pub feedback: u64,
    /// Replies and changes of status in `data/feedback-entries.json`.
    pub feedback_entries: u64,
    /// Feedback screenshots whose files are in the archive.
    pub feedback_screenshot_files: u64,
    pub audit_entries: u64,
}

impl Counts {
    pub fn of(entries: &[Entry]) -> Self {
        let records = |path: &str| {
            entries
                .iter()
                .find(|entry| entry.path == path)
                .and_then(|entry| entry.records)
                .unwrap_or(0)
        };
        Self {
            projects: records(files::PROJECTS),
            committee_pages: records(files::COMMITTEE_PAGES),
            announcements: records(files::ANNOUNCEMENTS),
            approvals: records(files::APPROVALS),
            people: records(files::PEOPLE),
            roles: records(files::ROLES),
            governance: records(files::GOVERNANCE),
            public_sections: records(files::PUBLIC_SECTIONS),
            media: records(files::MEDIA),
            media_files: entries
                .iter()
                .filter(|entry| {
                    entry.kind == Kind::Media
                        && !entry.path.starts_with(files::FEEDBACK_SCREENSHOTS)
                })
                .count() as u64,
            feedback: records(files::FEEDBACK),
            feedback_entries: records(files::FEEDBACK_ENTRIES),
            feedback_screenshot_files: entries
                .iter()
                .filter(|entry| {
                    entry.kind == Kind::Media && entry.path.starts_with(files::FEEDBACK_SCREENSHOTS)
                })
                .count() as u64,
            audit_entries: records(files::AUDIT_LOG),
        }
    }
}

struct Open {
    path: String,
    kind: Kind,
    bytes: u64,
    hasher: Sha256,
}

/// A ZIP archive being written entry by entry, remembering each entry's size and SHA-256.
struct Archive<'p, W: Write + Seek> {
    zip: ZipWriter<W>,
    /// Every entry is encrypted with it; `None` only while measuring.
    password: Option<&'p str>,
    modified: zip::DateTime,
    open: Option<Open>,
    entries: Vec<Entry>,
    /// While measuring: bytes of the images that stand in as empty entries.
    unread: u64,
}

impl<'p, W: Write + Seek> Archive<'p, W> {
    fn new(sink: W, password: Option<&'p str>, modified: zip::DateTime) -> Self {
        Self {
            zip: ZipWriter::new(sink),
            password,
            modified,
            open: None,
            entries: Vec::new(),
            unread: 0,
        }
    }

    fn options(&self, kind: Kind) -> FileOptions<'p, 'static, ()> {
        let method = if kind == Kind::Media {
            CompressionMethod::Stored
        } else {
            CompressionMethod::Deflated
        };
        let options = SimpleFileOptions::default()
            .compression_method(method)
            .last_modified_time(self.modified)
            // Tools that keep permissions extract the files readable by their owner only.
            .unix_permissions(0o600);
        match self.password {
            Some(password) => options.with_aes_encryption(AesMode::Aes256, password),
            None => options,
        }
    }

    fn start(&mut self, path: &str, kind: Kind) -> Result<(), BuildError> {
        self.end(None)?;
        let options = self.options(kind);
        self.zip.start_file(path, options)?;
        self.open = Some(Open {
            path: path.to_owned(),
            kind,
            bytes: 0,
            hasher: Sha256::new(),
        });
        Ok(())
    }

    fn write(&mut self, bytes: &[u8]) -> Result<(), BuildError> {
        let Some(open) = self.open.as_mut() else {
            return Err(BuildError::Internal(anyhow::anyhow!(
                "data arrived outside a file"
            )));
        };
        self.zip.write_all(bytes)?;
        open.hasher.update(bytes);
        open.bytes += bytes.len() as u64;
        Ok(())
    }

    /// Closes the open entry, if any, recording it.
    fn end(&mut self, records: Option<u64>) -> Result<(), BuildError> {
        if let Some(open) = self.open.take() {
            self.entries.push(Entry {
                path: open.path,
                kind: open.kind,
                bytes: open.bytes,
                sha256: open.hasher.finalize().into(),
                records,
            });
        }
        Ok(())
    }

    fn add(&mut self, path: &str, kind: Kind, content: &[u8]) -> Result<(), BuildError> {
        self.start(path, kind)?;
        self.write(content)?;
        self.end(None)
    }

    /// While measuring: an image that is not read. Its entry is written empty, so its headers count, and its size is added to [`Archive::unread`]. The manifest lists it with a stand-in hash that looks like a real one.
    fn placeholder(&mut self, path: &str, bytes: u64) -> Result<(), BuildError> {
        self.start(path, Kind::Media)?;
        self.open = None;
        self.entries.push(Entry {
            path: path.to_owned(),
            kind: Kind::Media,
            bytes,
            sha256: Sha256::digest(path.as_bytes()).into(),
            records: Some(1),
        });
        self.unread += bytes;
        Ok(())
    }

    /// Adds the README and the manifest, which describe every entry before them, and finishes the archive.
    fn finish(mut self, meta: &Meta, schema: &Schema) -> Result<(W, Vec<Entry>, u64), BuildError> {
        self.end(None)?;
        let readme = readme(meta, schema, &self.entries);
        self.add(files::README, Kind::About, readme.as_bytes())?;
        let manifest = manifest(meta, schema, &self.entries)?;
        self.add(files::MANIFEST, Kind::About, &manifest)?;
        let sink = self.zip.finish()?;
        Ok((sink, self.entries, self.unread))
    }
}

fn zip_time(local: NaiveDateTime) -> zip::DateTime {
    let parts = (
        u16::try_from(local.year()),
        u8::try_from(local.month()),
        u8::try_from(local.day()),
        u8::try_from(local.hour()),
        u8::try_from(local.minute()),
        u8::try_from(local.second()),
    );
    match parts {
        (Ok(year), Ok(month), Ok(day), Ok(hour), Ok(minute), Ok(second)) => {
            zip::DateTime::from_date_and_time(year, month, day, hour, minute, second)
                .unwrap_or_default()
        }
        _ => zip::DateTime::default(),
    }
}

/// Writes the encrypted archive into `sink` from the pieces `produce` sends, until it says it is done. Returns the sink and the entries written.
pub fn write<W: Write + Seek>(
    sink: W,
    password: &str,
    meta: &Meta,
    mut pieces: Receiver<Piece>,
) -> Result<(W, Vec<Entry>), BuildError> {
    let mut archive = Archive::new(sink, Some(password), zip_time(meta.local));
    let mut schema = None;
    let mut done = false;
    while let Some(piece) = pieces.blocking_recv() {
        match piece {
            Piece::Begin(found) => schema = Some(found),
            Piece::Start { path, kind } => archive.start(&path, kind)?,
            Piece::Data(bytes) => archive.write(&bytes)?,
            Piece::End { records } => archive.end(Some(records))?,
            Piece::Placeholder { .. } => {
                return Err(BuildError::Internal(anyhow::anyhow!(
                    "an export was sent an image to measure"
                )));
            }
            Piece::Done => {
                done = true;
                break;
            }
        }
    }
    let (Some(schema), true) = (schema, done) else {
        return Err(BuildError::Stopped);
    };
    let (sink, entries, _) = archive.finish(meta, &schema)?;
    Ok((sink, entries))
}

/// Every combination of options, as the estimate lists them.
pub const COMBINATIONS: [Options; 4] = [
    Options {
        include_media: false,
        include_audit: false,
    },
    Options {
        include_media: true,
        include_audit: false,
    },
    Options {
        include_media: false,
        include_audit: true,
    },
    Options {
        include_media: true,
        include_audit: true,
    },
];

/// What [`measure`] found.
#[derive(Debug)]
pub struct Measured {
    /// The entries of the archive with every option on.
    pub entries: Vec<Entry>,
    /// The size of the encrypted archive for each of [`COMBINATIONS`].
    pub sizes: Vec<(Options, u64)>,
}

/// Measures the archive for every combination of options from one run of the pieces (`produce` in estimate mode): everything is compressed as in [`write`] but not encrypted, images stand in as empty entries of a known size, and each entry then counts what encryption adds ([`AES_ENTRY_OVERHEAD`]).
pub fn measure(meta: &Meta, mut pieces: Receiver<Piece>) -> Result<Measured, BuildError> {
    let modified = zip_time(meta.local);
    let mut archives: Vec<(Options, Archive<'static, Counter>)> = COMBINATIONS
        .iter()
        .map(|options| (*options, Archive::new(Counter::default(), None, modified)))
        .collect();
    let mut schema = None;
    let mut open = None;
    let mut done = false;
    while let Some(piece) = pieces.blocking_recv() {
        match piece {
            Piece::Begin(found) => schema = Some(found),
            Piece::Start { path, kind } => {
                open = Some(kind);
                for (options, archive) in &mut archives {
                    if kind.included(*options) {
                        archive.start(&path, kind)?;
                    }
                }
            }
            Piece::Data(bytes) => {
                for (options, archive) in &mut archives {
                    if open.is_some_and(|kind| kind.included(*options)) {
                        archive.write(&bytes)?;
                    }
                }
            }
            Piece::End { records } => {
                for (options, archive) in &mut archives {
                    if open.is_some_and(|kind| kind.included(*options)) {
                        archive.end(Some(records))?;
                    }
                }
                open = None;
            }
            Piece::Placeholder { path, bytes } => {
                for (options, archive) in &mut archives {
                    if options.include_media {
                        archive.placeholder(&path, bytes)?;
                    }
                }
            }
            Piece::Done => {
                done = true;
                break;
            }
        }
    }
    let (Some(schema), true) = (schema, done) else {
        return Err(BuildError::Stopped);
    };
    let mut sizes = Vec::with_capacity(archives.len());
    let mut everything = Vec::new();
    for (options, archive) in archives {
        let meta = Meta {
            options,
            ..meta.clone()
        };
        let (counter, entries, unread) = archive.finish(&meta, &schema)?;
        let size = counter.len + unread + AES_ENTRY_OVERHEAD * entries.len() as u64;
        sizes.push((options, size));
        if options.include_media && options.include_audit {
            everything = entries;
        }
    }
    Ok(Measured {
        entries: everything,
        sizes,
    })
}

/// A sink that keeps nothing and counts the bytes an archive would take.
#[derive(Debug, Default)]
pub struct Counter {
    position: u64,
    pub len: u64,
}

impl Write for Counter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.position += buf.len() as u64;
        self.len = self.len.max(self.position);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Seek for Counter {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let target = match to {
            SeekFrom::Start(offset) => Some(offset),
            SeekFrom::End(delta) => self.len.checked_add_signed(delta),
            SeekFrom::Current(delta) => self.position.checked_add_signed(delta),
        };
        self.position = target.ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
        Ok(self.position)
    }
}

/// A file being written that reports how far it has got, for the progress shown while an export builds.
pub struct Tracked<W> {
    inner: W,
    position: u64,
    written: Arc<AtomicU64>,
}

impl<W> Tracked<W> {
    pub fn new(inner: W, written: Arc<AtomicU64>) -> Self {
        Self {
            inner,
            position: 0,
            written,
        }
    }

    pub fn into_inner(self) -> W {
        self.inner
    }
}

impl<W: Write> Write for Tracked<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let written = self.inner.write(buf)?;
        self.position += written as u64;
        self.written.fetch_max(self.position, Ordering::Relaxed);
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

impl<W: Seek> Seek for Tracked<W> {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.position = self.inner.seek(to)?;
        Ok(self.position)
    }
}

// ---------------------------------------------------------------------------
// README.txt and manifest.json

/// `1234567` as "1,234,567".
fn grouped(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// What each data file holds, for the README.
const SHAPES: &str = "\
Every data file is JSON in UTF-8. Times are ISO 8601 in UTC, ids are UUIDs, and
people are named by their id (userId, createdBy, approvedBy and so on), which
data/people.json lists. Each file is an array with one object per line, except
data/governance.json, which is one object.

data/projects.json
  Every project, whatever its state (draft, published or archived): id, slug,
  committee (the owner), state, featured, draft and published (the project as
  edited and as published, or null: name, summary, description in HTML,
  committee, builtWith, status, kind, siteUrl, repoUrl, videoUrl and media),
  editors (leads who may edit it: userId, addedBy, addedAt), redirects (old
  slugs that lead to it), and who created, last changed and published it, and
  when.

data/committee-pages.json
  One object per committee, in the site's order: committee (its slug), name,
  sortOrder, color, tint, and its page: draft and published (each with blocks,
  the page's content in order, and settings), draftVersion, and who last saved
  and published it, and when.

data/announcements.json
  Every ticker announcement, whatever its state (pending_approval, live,
  sent_back or ended; one past expiresAt has expired): id, kind, committee (a
  committee slug, or club), message, linkUrl, state, startsAt, expiresAt,
  endedAt, position, who created and approved it, and when it was created and
  last changed.

data/approvals.json
  Every approval request: id, subjectType (announcement or project), subjectId,
  committee, submittedBy, snapshot (exactly what was submitted), status
  (waiting, approved, sent_back or withdrawn), note (why it was sent back),
  decidedBy, decidedAt and createdAt.

data/people.json
  Everyone the portal knows: id, andrewId, name, email, keycloakSubject (the
  Keycloak account they sign in with, or null), createdAt, lastSeenAt and
  keycloakLinkedAt (their first sign-in with Keycloak).

data/roles.json
  Every role: id, userId, role (admin, director or lead), committee (null for
  admins), canPostTicker, source (keycloak_group, governance or portal),
  appointedBy, createdAt, updatedAt and updatedBy.

data/governance.json
  optOuts (roles removed on the People page that the governance sync must not
  give back: userId, committee, role, createdAt), adminGroupOptOuts (admins
  removed on the People page whom the Keycloak admin group must not make admins
  again: userId, createdBy, createdAt), and heads and directors (whom
  governance listed at its last sync: committee, userId).

data/public-sections.json
  The public sections (projects, committees and ticker): section, state (live
  or hidden), followsDefault (nobody has saved a state, so it follows the
  deployment's default), changedAt and changedBy.

data/media.json
  Every uploaded image: id, contentType, width and height (of its largest
  stored copy), variants (the widths stored), storedBytes (all copies
  together), storage (database or s3), uploadedBy, createdAt,
  unreferencedSince (since when nothing uses it, or null), file (where its
  largest copy is in this archive) and inArchive (whether it is).

data/feedback.json
  Every bug report, feature request and comment sent from the portal: id,
  kind (bug, feature or comment), status (new, planned, in_progress, done,
  wont_do or withdrawn), title, description (plain text), context (what the
  sender chose to attach, each null when left out: page, a path on the site;
  browser; os; screen and window, each with width and height; build),
  authorId (null once the sender was deleted), createdAt, lastActivityAt,
  withdrawnAt, and screenshot (null, or contentType, width, height, bytes,
  file, where it is in this archive, and inArchive, whether it is).

data/feedback-entries.json
  The conversation under each item, oldest first: id, itemId, kind (reply or
  status), authorId, body (a reply, as plain text), statusFrom and statusTo (a
  change of status) and createdAt.

data/audit-log.json (only when the audit log is included)
  Every audit entry, oldest first: id, at, actorId (null for the service
  itself), action, subjectType, subjectId, committee, summary (the sentence
  Recent activity shows) and details (values before and after, or null).
";

fn yes_no(on: bool, what: &str) -> String {
    if on {
        format!("{what} included")
    } else {
        format!("{what} not included")
    }
}

fn readme(meta: &Meta, schema: &Schema, entries: &[Entry]) -> String {
    let counts = Counts::of(entries);
    let mut out = String::new();
    let _ = writeln!(out, "ScottyLabs site content export");
    let _ = writeln!(out, "==============================");
    let _ = writeln!(out);
    let _ = writeln!(
        out,
        "A copy of the content managed in the ScottyLabs portal: projects, committee\n\
         pages, ticker announcements, approvals, people and their roles, and the\n\
         feedback sent from the portal."
    );
    let _ = writeln!(out);
    let _ = writeln!(
        out,
        "Exported:         {} Pittsburgh time ({})",
        meta.local.format("%B %-d, %Y at %-I:%M %p"),
        meta.exported_at.format("%Y-%m-%dT%H:%M:%SZ")
    );
    let _ = writeln!(out, "From:             {}", meta.site);
    let _ = writeln!(
        out,
        "Exported by:      {} ({})",
        meta.exported_by.name, meta.exported_by.andrew_id
    );
    let _ = writeln!(
        out,
        "Database schema:  migration {} ({})",
        schema.version, schema.description
    );
    let _ = writeln!(
        out,
        "Options:          {}; {}",
        yes_no(meta.options.include_media, "uploaded images"),
        yes_no(meta.options.include_audit, "audit log")
    );
    let _ = writeln!(out, "Export id:        {}", meta.id);
    let _ = writeln!(out);
    let _ = writeln!(out, "Opening it");
    let _ = writeln!(out, "----------");
    let _ = writeln!(
        out,
        "Every file in this archive is encrypted with AES-256 and the password chosen\n\
         when the export was made. The site does not keep the password, so keep it\n\
         with the file: without it the files cannot be read. File names and sizes can\n\
         be seen without it; what the files hold cannot.\n\
         \n\
         Open it with 7-Zip (Windows, or 7zz on the command line), Keka or The\n\
         Unarchiver (macOS), or WinZip, and enter the password when asked. macOS\n\
         Archive Utility, which opens zip files when you double-click them, cannot\n\
         open AES-encrypted archives.\n\
         \n\
         manifest.json lists every other file with its size and SHA-256, to check\n\
         that nothing changed since the export was made."
    );
    let _ = writeln!(out);
    let _ = writeln!(out, "What it holds");
    let _ = writeln!(out, "-------------");
    let lines = [
        ("Projects", counts.projects),
        ("Committee pages", counts.committee_pages),
        ("Announcements", counts.announcements),
        ("Approvals", counts.approvals),
        ("People", counts.people),
        ("Roles", counts.roles),
        ("Governance records", counts.governance),
        ("Public sections", counts.public_sections),
        ("Uploaded images", counts.media),
        ("Image files", counts.media_files),
        ("Feedback", counts.feedback),
        ("Feedback entries", counts.feedback_entries),
        ("Screenshot files", counts.feedback_screenshot_files),
    ];
    for (label, count) in lines {
        let _ = writeln!(out, "  {label:<20}{:>10}", grouped(count));
    }
    if meta.options.include_audit {
        let _ = writeln!(
            out,
            "  {:<20}{:>10}",
            "Audit entries",
            grouped(counts.audit_entries)
        );
    }
    let _ = writeln!(out);
    let _ = writeln!(out, "Files");
    let _ = writeln!(out, "-----");
    let _ = writeln!(out, "  README.txt          this file");
    let _ = writeln!(
        out,
        "  manifest.json       when, where and how it was made, and every file's size\n\
         \x20                     and SHA-256"
    );
    for entry in entries {
        let _ = writeln!(
            out,
            "  {:<48}{:>14} bytes",
            entry.path,
            grouped(entry.bytes)
        );
    }
    let _ = writeln!(out);
    if meta.options.include_media {
        let _ = writeln!(
            out,
            "media/ holds the largest stored copy of each uploaded image (at most 1920\n\
             pixels wide), named after its id in data/media.json. Uploads are re-encoded\n\
             when they are added, so the file a person uploaded is not kept.\n\
             media/feedback/ holds the screenshots sent with bug reports, named after\n\
             the item's id in data/feedback.json, re-encoded the same way."
        );
    } else {
        let _ = writeln!(
            out,
            "Uploaded images are described in data/media.json and feedback screenshots in\n\
             data/feedback.json; their files are not included in this export."
        );
    }
    let _ = writeln!(out);
    let _ = writeln!(
        out,
        "Images under /seed/ come with the site's code and are not uploads, so they\n\
         are not included; pages and projects that use them name them by that path."
    );
    let _ = writeln!(out);
    let _ = writeln!(out, "What the data files hold");
    let _ = writeln!(out, "------------------------");
    out.push_str(SHAPES);
    let _ = writeln!(out);
    let _ = writeln!(out, "Never included");
    let _ = writeln!(out, "--------------");
    let _ = writeln!(
        out,
        "Sessions, sign-in attempts, refresh and ID tokens, CSRF material, dev sign-in\n\
         keys and the site's configuration secrets are never exported."
    );
    out
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Manifest<'a> {
    format: &'static str,
    format_version: u32,
    export_id: Uuid,
    exported_at: DateTime<Utc>,
    site: &'a str,
    exported_by: &'a Exporter,
    schema_version: &'a Schema,
    options: Options,
    counts: Counts,
    files: Vec<ManifestFile<'a>>,
}

#[derive(Serialize)]
struct ManifestFile<'a> {
    path: &'a str,
    bytes: u64,
    sha256: String,
}

fn manifest(meta: &Meta, schema: &Schema, entries: &[Entry]) -> Result<Vec<u8>, BuildError> {
    let manifest = Manifest {
        format: "scottylabs-org-content-export",
        format_version: 1,
        export_id: meta.id,
        exported_at: meta.exported_at,
        site: &meta.site,
        exported_by: &meta.exported_by,
        schema_version: schema,
        options: meta.options,
        counts: Counts::of(entries),
        files: entries
            .iter()
            .map(|entry| ManifestFile {
                path: &entry.path,
                bytes: entry.bytes,
                sha256: hex(&entry.sha256),
            })
            .collect(),
    };
    let mut bytes = serde_json::to_vec_pretty(&manifest)?;
    bytes.push(b'\n');
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use std::io::{Cursor, Read};

    use bytes::Bytes;
    use chrono::NaiveDate;
    use tokio::sync::mpsc;

    use super::*;

    fn meta(options: Options) -> Meta {
        Meta {
            id: Uuid::nil(),
            exported_at: DateTime::parse_from_rfc3339("2026-11-29T15:31:12Z")
                .unwrap()
                .with_timezone(&Utc),
            local: NaiveDate::from_ymd_opt(2026, 11, 29)
                .unwrap()
                .and_hms_opt(10, 31, 12)
                .unwrap(),
            site: "http://localhost:5173".into(),
            exported_by: Exporter {
                andrew_id: "tkanz".into(),
                name: "Thomas Kanz".into(),
            },
            options,
        }
    }

    /// Pieces as `produce` sends them: two data files, an audit log and two images, with images as real bytes or as placeholders.
    fn pieces(measuring: bool) -> Vec<Piece> {
        let image = |n: u8| Bytes::from(vec![n; 3000 + usize::from(n) * 100]);
        let mut list = vec![
            Piece::Begin(Schema {
                version: 1001,
                description: "public sections".into(),
            }),
            Piece::Start {
                path: "data/projects.json".into(),
                kind: Kind::Data,
            },
            Piece::Data(Bytes::from_static(b"[\n{\"name\":\"Nova\"},\n")),
            Piece::Data(Bytes::from_static(b"{\"name\":\"CMU Courses\"}\n]\n")),
            Piece::End { records: 2 },
            Piece::Start {
                path: "data/audit-log.json".into(),
                kind: Kind::Audit,
            },
            Piece::Data(Bytes::from(
                "[\n".to_owned() + &"{\"action\":\"project.publish\"},\n".repeat(200) + "{}\n]\n",
            )),
            Piece::End { records: 201 },
        ];
        for n in [1u8, 2] {
            let path = format!("media/{}.jpg", Uuid::from_u128(u128::from(n)));
            if measuring {
                list.push(Piece::Placeholder {
                    path,
                    bytes: image(n).len() as u64,
                });
            } else {
                list.push(Piece::Start {
                    path,
                    kind: Kind::Media,
                });
                list.push(Piece::Data(image(n)));
                list.push(Piece::End { records: 1 });
            }
        }
        list.push(Piece::Done);
        list
    }

    /// Runs `consume` on a blocking thread with `pieces` sent to it.
    async fn feed<T: Send + 'static>(
        pieces: Vec<Piece>,
        consume: impl FnOnce(Receiver<Piece>) -> T + Send + 'static,
    ) -> T {
        let (tx, rx) = mpsc::channel(4);
        let consumer = tokio::task::spawn_blocking(move || consume(rx));
        for piece in pieces {
            tx.send(piece).await.unwrap();
        }
        drop(tx);
        consumer.await.unwrap()
    }

    fn without_images(pieces: Vec<Piece>, options: Options) -> Vec<Piece> {
        // Leaves out what `produce` leaves out for these options.
        let mut out = Vec::new();
        let mut skipping = false;
        for piece in pieces {
            match &piece {
                Piece::Start { kind, .. } => skipping = !kind.included(options),
                Piece::End { .. } if skipping => {
                    skipping = false;
                    continue;
                }
                _ => {}
            }
            if !skipping {
                out.push(piece);
            }
        }
        out
    }

    #[tokio::test]
    async fn the_estimate_matches_the_archive_it_measures() {
        let measured = feed(pieces(true), |rx| measure(&meta(Options::default()), rx))
            .await
            .unwrap();
        for (options, estimated) in &measured.sizes {
            let pieces = without_images(pieces(false), *options);
            let meta = meta(*options);
            let (cursor, entries) = feed(pieces, move |rx| {
                write(Cursor::new(Vec::new()), "correct horse battery", &meta, rx)
            })
            .await
            .unwrap();
            let real = cursor.into_inner().len() as u64;
            // Only the manifest's hashes of the images differ: real ones against stand-ins of the same length.
            let off = real.abs_diff(*estimated);
            assert!(off <= 16, "{options:?}: estimated {estimated}, real {real}");
            let media = entries.iter().filter(|e| e.kind == Kind::Media).count();
            assert_eq!(media, if options.include_media { 2 } else { 0 });
        }
        assert_eq!(Counts::of(&measured.entries).audit_entries, 201);
        assert_eq!(Counts::of(&measured.entries).media_files, 2);
    }

    #[tokio::test]
    async fn every_entry_needs_the_password() {
        let options = Options {
            include_media: true,
            include_audit: true,
        };
        let meta = meta(options);
        let (cursor, entries) = feed(pieces(false), move |rx| {
            write(Cursor::new(Vec::new()), "correct horse battery", &meta, rx)
        })
        .await
        .unwrap();
        let mut archive = zip::ZipArchive::new(Cursor::new(cursor.into_inner())).unwrap();
        assert_eq!(archive.len(), entries.len());
        for i in 0..archive.len() {
            assert!(
                archive.by_index(i).is_err(),
                "entry {i} opened without a password"
            );
            assert!(archive.by_index_decrypt(i, b"wrong horse battery").is_err());
            let mut file = archive
                .by_index_decrypt(i, b"correct horse battery")
                .unwrap();
            let name = file.name().unwrap().into_owned();
            let mut content = Vec::new();
            file.read_to_end(&mut content).unwrap();
            let entry = entries.iter().find(|e| e.path == name).unwrap();
            assert_eq!(content.len() as u64, entry.bytes);
            assert_eq!(<[u8; 32]>::from(Sha256::digest(&content)), entry.sha256);
            // Images are stored as they are; text is deflated.
            let stored = file.compression() == CompressionMethod::Stored;
            assert_eq!(stored, name.starts_with("media/"), "{name}");
        }
        let mut readme = String::new();
        archive
            .by_name_decrypt("README.txt", b"correct horse battery")
            .unwrap()
            .read_to_string(&mut readme)
            .unwrap();
        assert!(readme.contains("migration 1001 (public sections)"));
        assert!(readme.contains("From:             http://localhost:5173"));
        assert!(readme.contains("November 29, 2026 at 10:31 AM Pittsburgh time"));
        assert!(readme.contains("macOS\nArchive Utility"));
        assert!(readme.is_ascii());
        let mut manifest = String::new();
        archive
            .by_name_decrypt("manifest.json", b"correct horse battery")
            .unwrap()
            .read_to_string(&mut manifest)
            .unwrap();
        let manifest: serde_json::Value = serde_json::from_str(&manifest).unwrap();
        assert_eq!(manifest["schemaVersion"]["version"], 1001);
        assert_eq!(manifest["options"]["includeAudit"], true);
        assert_eq!(manifest["counts"]["projects"], 2);
        let listed: Vec<&str> = manifest["files"]
            .as_array()
            .unwrap()
            .iter()
            .map(|file| file["path"].as_str().unwrap())
            .collect();
        assert!(listed.contains(&"README.txt"));
        assert!(!listed.contains(&"manifest.json"));
    }

    #[tokio::test]
    async fn an_export_cut_short_is_not_finished() {
        let mut list = pieces(false);
        list.pop();
        let meta = meta(Options::default());
        let result = feed(list, move |rx| {
            write(Cursor::new(Vec::new()), "correct horse battery", &meta, rx)
        })
        .await;
        assert!(matches!(result, Err(BuildError::Stopped)));
    }

    #[test]
    fn numbers_are_grouped() {
        assert_eq!(grouped(0), "0");
        assert_eq!(grouped(999), "999");
        assert_eq!(grouped(1000), "1,000");
        assert_eq!(grouped(1_234_567), "1,234,567");
        assert_eq!(hex(&[0, 15, 255]), "000fff");
    }

    #[test]
    fn the_counter_follows_seeks() {
        let mut counter = Counter::default();
        counter.write_all(&[0; 10]).unwrap();
        counter.seek(SeekFrom::Start(2)).unwrap();
        counter.write_all(&[0; 3]).unwrap();
        assert_eq!(counter.len, 10);
        counter.seek(SeekFrom::End(0)).unwrap();
        counter.write_all(&[0; 5]).unwrap();
        assert_eq!(counter.len, 15);
        assert!(counter.seek(SeekFrom::Current(-100)).is_err());
    }
}
