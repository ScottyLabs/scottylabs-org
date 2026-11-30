//! The content export: an encrypted copy of the site's content that admins download from the portal (see "Content export" in docs/implementation/contract.md).
//!
//! - [`estimate`] measures what an export would hold and how large each combination of options makes it, by running the export's own reader and compressor without writing anything.
//! - [`start`] checks the password and the limits, records `export.started`, and builds the archive in the background: `produce` reads the database and the images on the async runtime, `archive` compresses and encrypts on a blocking thread, and a bounded channel between them keeps memory to a few pages and one image. The archive goes into a private file (owner-only, random name) in a directory only the service's user can open.
//! - The admin who started it polls its status, then downloads it once (`take`); the file is deleted as the download starts. Exports nobody downloads are deleted after [`KEEP_FOR`] ([`spawn_sweeper`]), and files left by an earlier run are deleted at startup ([`Exports::prepare`]).
//!
//! The password lives only in the request and in the build, as `Zeroizing`, so it is wiped as soon as the archive is written. It is never logged, stored or audited.
//!
//! Jobs live in this process's memory, like the rate limits: a restart forgets them, and the startup clean-up deletes their files.

mod archive;
mod produce;

use std::collections::HashMap;
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use anyhow::anyhow;
use chrono::{DateTime, NaiveDate, NaiveDateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::sync::{OwnedSemaphorePermit, Semaphore, mpsc};
use uuid::Uuid;
use zeroize::Zeroizing;

pub use archive::Counts;
use archive::{Exporter, Meta, Tracked};
use produce::{BuildError, Mode, PIECES_IN_FLIGHT};

use crate::audit::{self, subject};
use crate::auth::Viewer;
use crate::error::{AppError, AppResult};
use crate::permissions;
use crate::state::AppState;

/// The files of an archive.
pub mod files {
    pub const README: &str = "README.txt";
    pub const MANIFEST: &str = "manifest.json";
    pub const PROJECTS: &str = "data/projects.json";
    pub const COMMITTEE_PAGES: &str = "data/committee-pages.json";
    pub const ANNOUNCEMENTS: &str = "data/announcements.json";
    pub const APPROVALS: &str = "data/approvals.json";
    pub const PEOPLE: &str = "data/people.json";
    pub const ROLES: &str = "data/roles.json";
    pub const GOVERNANCE: &str = "data/governance.json";
    pub const PUBLIC_SECTIONS: &str = "data/public-sections.json";
    pub const MEDIA: &str = "data/media.json";
    pub const FEEDBACK: &str = "data/feedback.json";
    pub const FEEDBACK_ENTRIES: &str = "data/feedback-entries.json";
    pub const AUDIT_LOG: &str = "data/audit-log.json";
    /// Where screenshots sent with feedback go, when images are included: `media/feedback/<item id>.<jpg|png>`.
    pub const FEEDBACK_SCREENSHOTS: &str = "media/feedback/";
}

/// Passwords shorter than this are refused. Length is the only rule.
pub const PASSWORD_MIN: usize = 12;
pub const PASSWORD_MAX: usize = 1024;
/// Exports building at once across the service ("Two" in [`Refusal::Busy`]'s message).
pub const MAX_BUILDING: usize = 2;
/// Exports one admin may start in any hour.
pub const PER_HOUR: usize = 5;
const HOUR: Duration = Duration::from_secs(60 * 60);
/// How long a finished export waits to be downloaded before it is deleted.
pub const KEEP_FOR: Duration = Duration::from_secs(15 * 60);
/// An export still building after this is stopped.
pub const MAX_BUILD_TIME: Duration = Duration::from_secs(30 * 60);
/// How often unfetched exports are looked for.
const SWEEP_EVERY: Duration = Duration::from_secs(30);
/// How long past [`MAX_BUILD_TIME`] a build that never reported back counts as failed.
const SWEEP_GRACE: Duration = Duration::from_secs(60);
/// Estimates running at once across the service; each reads and compresses everything.
const CONCURRENT_ESTIMATES: usize = 2;
/// How long an estimate waits for one of those slots before answering 503.
const ESTIMATE_WAIT: Duration = Duration::from_secs(3);

/// What an export includes besides the data files. Mirrors `ExportOptions` in types.ts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Options {
    /// The largest stored copy of every uploaded image.
    pub include_media: bool,
    /// `data/audit-log.json`, which can be large.
    pub include_audit: bool,
}

/// A moment in UTC and on the wall clock in Pittsburgh, where the README and the file name date the export.
#[derive(Clone, Copy, Debug)]
pub struct Moment {
    pub at: DateTime<Utc>,
    pub local: NaiveDateTime,
}

// ---------------------------------------------------------------------------
// The jobs

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Building,
    Ready,
    Failed,
    Downloaded,
    Expired,
}

/// An export as its admin sees it. Mirrors `ExportStatus` in types.ts.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub id: Uuid,
    pub state: State,
    pub options: Options,
    pub started_at: DateTime<Utc>,
    /// While building: how much of the archive is written.
    pub bytes_written: Option<u64>,
    /// Once ready: the size of the archive.
    pub bytes: Option<u64>,
    /// While ready: when it is deleted unless downloaded.
    pub expires_at: Option<DateTime<Utc>>,
    /// When it failed: why, in a sentence.
    pub failure: Option<&'static str>,
    /// While ready: where to download it.
    pub download_url: Option<String>,
}

#[derive(Clone, Copy, Debug)]
enum Phase {
    Building,
    Ready { bytes: u64, at: DateTime<Utc> },
    Failed { reason: &'static str },
    Downloaded { bytes: u64 },
    Expired,
}

struct Job {
    owner: Uuid,
    options: Options,
    started_at: DateTime<Utc>,
    /// The day it was made in Pittsburgh, for the download's file name.
    day: NaiveDate,
    file: PathBuf,
    written: Arc<AtomicU64>,
    phase: Phase,
    /// When `phase` last changed.
    since: Instant,
}

impl Job {
    fn status(&self, id: Uuid) -> Status {
        let ready = match self.phase {
            Phase::Ready { at, .. } => chrono::Duration::from_std(KEEP_FOR)
                .ok()
                .map(|keep| at + keep),
            _ => None,
        };
        Status {
            id,
            state: match self.phase {
                Phase::Building => State::Building,
                Phase::Ready { .. } => State::Ready,
                Phase::Failed { .. } => State::Failed,
                Phase::Downloaded { .. } => State::Downloaded,
                Phase::Expired => State::Expired,
            },
            options: self.options,
            started_at: self.started_at,
            bytes_written: matches!(self.phase, Phase::Building)
                .then(|| self.written.load(Ordering::Relaxed)),
            bytes: match self.phase {
                Phase::Ready { bytes, .. } | Phase::Downloaded { bytes } => Some(bytes),
                _ => None,
            },
            expires_at: ready,
            failure: match self.phase {
                Phase::Failed { reason } => Some(reason),
                _ => None,
            },
            download_url: ready.map(|_| format!("/api/export/{id}/download")),
        }
    }
}

/// Why an export could not start.
#[derive(Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The admin's last export is still building.
    YoursIsBuilding,
    /// [`MAX_BUILDING`] are building.
    Busy,
    /// [`PER_HOUR`] were started in the last hour; the next may start after this.
    TooMany { retry_after: Duration },
}

impl From<Refusal> for AppError {
    fn from(refusal: Refusal) -> Self {
        match refusal {
            Refusal::YoursIsBuilding => AppError::Conflict(
                "Your last export is still being prepared. Wait for it to finish, then start another.".into(),
            ),
            Refusal::Busy => AppError::Unavailable(
                "Two exports are being prepared right now, the most at once. Try again in a few minutes.".into(),
            ),
            Refusal::TooMany { .. } => AppError::RateLimited,
        }
    }
}

/// The file of an export being downloaded.
#[derive(Debug)]
pub struct Download {
    pub file: PathBuf,
    pub bytes: u64,
    pub day: NaiveDate,
    pub options: Options,
}

/// Why a download was refused.
#[derive(Debug, PartialEq, Eq)]
pub enum NotReady {
    Unknown,
    Building,
    Failed(&'static str),
    Downloaded,
    Expired,
}

impl From<NotReady> for AppError {
    fn from(not_ready: NotReady) -> Self {
        match not_ready {
            NotReady::Unknown => AppError::not_found("export"),
            NotReady::Building => AppError::Conflict(
                "This export is still being prepared. Download it once it is ready.".into(),
            ),
            NotReady::Failed(reason) => AppError::Conflict(reason.into()),
            NotReady::Downloaded => AppError::Conflict(
                "This export was already downloaded. Start a new one to get another copy.".into(),
            ),
            NotReady::Expired => AppError::NotFound(
                "This export was deleted because it wasn't downloaded within 15 minutes. Start a new one."
                    .into(),
            ),
        }
    }
}

/// An unfetched export that was deleted, for its audit entry.
#[derive(Debug)]
struct Dropped {
    id: Uuid,
    file: PathBuf,
    options: Options,
    bytes: u64,
}

#[derive(Default)]
struct Inner {
    jobs: HashMap<Uuid, Job>,
    /// When each admin started their exports in the last hour.
    starts: HashMap<Uuid, Vec<Instant>>,
}

/// Every export this process knows about, and where their files go.
pub struct Exports {
    dir: PathBuf,
    inner: Mutex<Inner>,
    estimates: Arc<Semaphore>,
}

impl Exports {
    pub fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            inner: Mutex::default(),
            estimates: Arc::new(Semaphore::new(CONCURRENT_ESTIMATES)),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Makes sure the directory exists and is private, and deletes the files an earlier run left in it. Blocking; run once at startup.
    pub fn prepare(&self) -> io::Result<usize> {
        private_dir(&self.dir)?;
        let mut removed = 0;
        for entry in fs::read_dir(&self.dir)? {
            let entry = entry?;
            if !entry.file_type()?.is_dir() {
                fs::remove_file(entry.path())?;
                removed += 1;
            }
        }
        Ok(removed)
    }

    /// Records a new export for `owner` if the limits allow it, and returns its id, its progress counter and the admin's earlier export that was ready but not downloaded, which the new one replaces.
    fn reserve(
        &self,
        owner: Uuid,
        options: Options,
        file: PathBuf,
        moment: Moment,
        now: Instant,
    ) -> Result<(Uuid, Arc<AtomicU64>, Option<Uuid>), Refusal> {
        let mut inner = self.lock();
        let building = |job: &&Job| matches!(job.phase, Phase::Building);
        if inner
            .jobs
            .values()
            .filter(building)
            .any(|job| job.owner == owner)
        {
            return Err(Refusal::YoursIsBuilding);
        }
        if inner.jobs.values().filter(building).count() >= MAX_BUILDING {
            return Err(Refusal::Busy);
        }
        let starts = inner.starts.entry(owner).or_default();
        starts.retain(|at| now.saturating_duration_since(*at) < HOUR);
        if starts.len() >= PER_HOUR {
            let oldest = starts.iter().min().copied().unwrap_or(now);
            return Err(Refusal::TooMany {
                retry_after: HOUR.saturating_sub(now.saturating_duration_since(oldest)),
            });
        }
        starts.push(now);
        let previous = inner
            .jobs
            .iter()
            .find(|(_, job)| job.owner == owner && matches!(job.phase, Phase::Ready { .. }))
            .map(|(id, _)| *id);
        // Random, not time-ordered: the id is how its admin reaches the export.
        let id = Uuid::new_v4();
        let written = Arc::new(AtomicU64::new(0));
        inner.jobs.insert(
            id,
            Job {
                owner,
                options,
                started_at: moment.at,
                day: moment.local.date(),
                file,
                written: Arc::clone(&written),
                phase: Phase::Building,
                since: now,
            },
        );
        Ok((id, written, previous))
    }

    /// Forgets an export that could not be recorded, and gives back its place in the hourly limit.
    fn cancel(&self, id: Uuid, started: Instant) {
        let mut inner = self.lock();
        if let Some(job) = inner.jobs.remove(&id)
            && let Some(starts) = inner.starts.get_mut(&job.owner)
        {
            starts.retain(|at| *at != started);
        }
    }

    fn finish(&self, id: Uuid, phase: Phase, now: Instant) {
        if let Some(job) = self.lock().jobs.get_mut(&id) {
            job.phase = phase;
            job.since = now;
        }
    }

    /// The export's status, for the admin who started it only.
    pub fn status(&self, id: Uuid, owner: Uuid) -> Option<Status> {
        self.lock()
            .jobs
            .get(&id)
            .filter(|job| job.owner == owner)
            .map(|job| job.status(id))
    }

    /// The admin's export that is building or waiting to be downloaded, if any.
    pub fn current(&self, owner: Uuid) -> Option<Status> {
        self.lock()
            .jobs
            .iter()
            .filter(|(_, job)| job.owner == owner)
            .filter(|(_, job)| matches!(job.phase, Phase::Building | Phase::Ready { .. }))
            .max_by_key(|(_, job)| job.started_at)
            .map(|(id, job)| job.status(*id))
    }

    fn check_ready(job: Option<&Job>, owner: Uuid) -> Result<&Job, NotReady> {
        let job = job
            .filter(|job| job.owner == owner)
            .ok_or(NotReady::Unknown)?;
        match job.phase {
            Phase::Ready { .. } => Ok(job),
            Phase::Building => Err(NotReady::Building),
            Phase::Failed { reason } => Err(NotReady::Failed(reason)),
            Phase::Downloaded { .. } => Err(NotReady::Downloaded),
            Phase::Expired => Err(NotReady::Expired),
        }
    }

    /// What a download of the export would send, without using it up (for `HEAD`).
    pub fn peek(&self, id: Uuid, owner: Uuid) -> Result<Download, NotReady> {
        let inner = self.lock();
        let job = Self::check_ready(inner.jobs.get(&id), owner)?;
        Ok(Self::download_of(job))
    }

    fn download_of(job: &Job) -> Download {
        Download {
            file: job.file.clone(),
            bytes: match job.phase {
                Phase::Ready { bytes, .. } | Phase::Downloaded { bytes } => bytes,
                _ => 0,
            },
            day: job.day,
            options: job.options,
        }
    }

    /// Uses up the export's one download: from here on it answers as downloaded.
    pub fn take(&self, id: Uuid, owner: Uuid, now: Instant) -> Result<Download, NotReady> {
        let mut inner = self.lock();
        let download = Self::download_of(Self::check_ready(inner.jobs.get(&id), owner)?);
        if let Some(job) = inner.jobs.get_mut(&id) {
            job.phase = Phase::Downloaded {
                bytes: download.bytes,
            };
            job.since = now;
        }
        Ok(download)
    }

    /// Gives a taken export its download back, when the download could not be recorded.
    pub fn untake(&self, id: Uuid, at: DateTime<Utc>) {
        if let Some(job) = self.lock().jobs.get_mut(&id)
            && let Phase::Downloaded { bytes } = job.phase
        {
            job.phase = Phase::Ready { bytes, at };
        }
    }

    /// Deletes nothing itself: marks the exports that waited [`KEEP_FOR`] for a download as expired and returns them with the files of builds that never finished, and forgets the ones that ended [`KEEP_FOR`] ago.
    fn sweep(&self, now: Instant) -> (Vec<Dropped>, Vec<PathBuf>) {
        let mut inner = self.lock();
        let mut dropped = Vec::new();
        let mut stuck = Vec::new();
        inner.jobs.retain(|id, job| {
            let old = now.saturating_duration_since(job.since) >= KEEP_FOR;
            // A build stops itself at its limit; one that never reported back (its task ended unexpectedly) is failed a minute later.
            if matches!(job.phase, Phase::Building)
                && now.saturating_duration_since(job.since) >= MAX_BUILD_TIME + SWEEP_GRACE
            {
                stuck.push(job.file.clone());
                job.phase = Phase::Failed {
                    reason: BuildError::TooLong.reason(),
                };
                job.since = now;
                return true;
            }
            match job.phase {
                Phase::Ready { bytes, .. } if old => {
                    dropped.push(Dropped {
                        id: *id,
                        file: job.file.clone(),
                        options: job.options,
                        bytes,
                    });
                    job.phase = Phase::Expired;
                    job.since = now;
                    true
                }
                Phase::Failed { .. } | Phase::Downloaded { .. } | Phase::Expired => !old,
                _ => true,
            }
        });
        inner.starts.retain(|_, starts| {
            starts.retain(|at| now.saturating_duration_since(*at) < HOUR);
            !starts.is_empty()
        });
        (dropped, stuck)
    }

    /// Marks one ready export as expired, when a newer one replaces it.
    fn expire(&self, id: Uuid, now: Instant) -> Option<Dropped> {
        let mut inner = self.lock();
        let job = inner.jobs.get_mut(&id)?;
        let Phase::Ready { bytes, .. } = job.phase else {
            return None;
        };
        job.phase = Phase::Expired;
        job.since = now;
        Some(Dropped {
            id,
            file: job.file.clone(),
            options: job.options,
            bytes,
        })
    }

    /// One of the estimate slots, or `None` while they stay busy.
    async fn estimate_slot(&self) -> Option<OwnedSemaphorePermit> {
        tokio::time::timeout(ESTIMATE_WAIT, Arc::clone(&self.estimates).acquire_owned())
            .await
            .ok()?
            .ok()
    }

    #[cfg(test)]
    fn dir(&self) -> &Path {
        &self.dir
    }
}

// ---------------------------------------------------------------------------
// Files

/// Creates `dir` readable by the service's user only, or checks that an existing one is a directory that user owns, and makes it private if it is not.
fn private_dir(dir: &Path) -> io::Result<()> {
    DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
    let found = fs::symlink_metadata(dir)?;
    if !found.file_type().is_dir() {
        return Err(io::Error::other(format!(
            "{} is not a directory",
            dir.display()
        )));
    }
    // A file made here belongs to this process's user; the directory must too.
    let probe = dir.join(format!(".owner-{}", random_name()));
    let mine = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&probe)
        .and_then(|file| file.metadata())
        .map(|metadata| metadata.uid());
    let _ = fs::remove_file(&probe);
    if mine? != found.uid() {
        return Err(io::Error::other(format!(
            "{} belongs to another user",
            dir.display()
        )));
    }
    if found.mode() & 0o077 != 0 {
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

fn random_name() -> String {
    format!("{:032x}", rand::random::<u128>())
}

/// A new file for an archive, readable and writable by the service's user only, under a random name.
fn private_file(dir: &Path) -> io::Result<(File, PathBuf)> {
    private_dir(dir)?;
    let path = dir.join(format!("{}.zip", random_name()));
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path)?;
    Ok((file, path))
}

async fn remove(file: &Path) {
    match tokio::fs::remove_file(file).await {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => tracing::warn!(error = %error, "could not delete an export's file"),
    }
}

// ---------------------------------------------------------------------------
// Starting, building, sweeping

/// Whether a password is long enough and not too long, counted in characters. Length is the only rule.
pub fn check_password(password: &str) -> AppResult<()> {
    let length = password.chars().count();
    if length < PASSWORD_MIN {
        return Err(AppError::field(
            "password",
            format!("Use a password of at least {PASSWORD_MIN} characters."),
        ));
    }
    if length > PASSWORD_MAX {
        return Err(AppError::field(
            "password",
            "Use a password of 1,024 characters or fewer.",
        ));
    }
    Ok(())
}

fn meta(state: &AppState, viewer: &Viewer, id: Uuid, options: Options, moment: Moment) -> Meta {
    Meta {
        id,
        exported_at: moment.at,
        local: moment.local,
        site: state.config.origin(),
        exported_by: Exporter {
            andrew_id: viewer.andrew_id.clone(),
            name: viewer.person().name,
        },
        options,
    }
}

fn what(options: Options) -> &'static str {
    match (options.include_media, options.include_audit) {
        (false, false) => "",
        (true, false) => " with uploaded images",
        (false, true) => " with the audit log",
        (true, true) => " with uploaded images and the audit log",
    }
}

/// The answer to a refused start: 429 with `Retry-After` and the time to wait for the hourly limit, otherwise the refusal's error.
pub fn refused(refusal: Refusal) -> axum::response::Response {
    use axum::response::IntoResponse;
    if let Refusal::TooMany { retry_after } = refusal {
        let minutes = retry_after.as_secs().div_ceil(60).max(1);
        let message = format!(
            "You have started {PER_HOUR} exports in the last hour, the most allowed. Try again in {}.",
            if minutes == 1 {
                "a minute".to_owned()
            } else {
                format!("{minutes} minutes")
            }
        );
        let mut response = (
            axum::http::StatusCode::TOO_MANY_REQUESTS,
            axum::Json(json!({ "error": { "code": "rate_limited", "message": message } })),
        )
            .into_response();
        let headers = response.headers_mut();
        headers.insert(
            axum::http::header::RETRY_AFTER,
            axum::http::HeaderValue::from(retry_after.as_secs().max(1)),
        );
        headers.insert(
            axum::http::header::CACHE_CONTROL,
            axum::http::HeaderValue::from_static("no-store"),
        );
        return response;
    }
    AppError::from(refusal).into_response()
}

/// Why [`start`] did not start an export.
pub enum StartError {
    Refused(Refusal),
    Failed(AppError),
}

impl From<AppError> for StartError {
    fn from(error: AppError) -> Self {
        Self::Failed(error)
    }
}

impl From<sqlx::Error> for StartError {
    fn from(error: sqlx::Error) -> Self {
        Self::Failed(error.into())
    }
}

/// Starts an export for `viewer` and returns its status. The caller has checked [`permissions::can_export_content`]; it is checked again with the roles read inside the transaction that records `export.started`.
pub async fn start(
    state: &AppState,
    viewer: &Viewer,
    options: Options,
    password: Zeroizing<String>,
    moment: Moment,
) -> Result<Status, StartError> {
    check_password(&password)?;
    let dir = state.exports.dir.clone();
    let (file, path) = tokio::task::spawn_blocking(move || private_file(&dir))
        .await
        .map_err(|error| AppError::Internal(anyhow!("creating an export's file: {error}")))?
        .map_err(|error| {
            tracing::error!(error = %error, "could not create a file for an export");
            AppError::Unavailable(
                "Exports can't be prepared on this server right now. Try again later.".into(),
            )
        })?;
    let started = Instant::now();
    let (id, written, previous) =
        match state
            .exports
            .reserve(viewer.user_id, options, path.clone(), moment, started)
        {
            Ok(reserved) => reserved,
            Err(refusal) => {
                drop(file);
                remove(&path).await;
                return Err(StartError::Refused(refusal));
            }
        };
    // From here the export must either start or be forgotten, even if the client goes away and this request is dropped, so the rest runs in a task of its own.
    let task = tokio::spawn(begin(
        state.clone(),
        viewer.clone(),
        Reserved {
            id,
            started,
            previous,
            written,
            file,
            path,
        },
        meta(state, viewer, id, options, moment),
        password,
    ));
    task.await
        .map_err(|error| AppError::Internal(anyhow!("starting an export: {error}")))?
        .map_err(StartError::Failed)
}

/// An export recorded in [`Exports`] whose build has not started yet.
struct Reserved {
    id: Uuid,
    started: Instant,
    previous: Option<Uuid>,
    written: Arc<AtomicU64>,
    file: File,
    path: PathBuf,
}

/// Records `export.started` with the roles read again, replaces the admin's unfetched export, and starts the build; or forgets the export.
async fn begin(
    state: AppState,
    viewer: Viewer,
    reserved: Reserved,
    meta: Meta,
    password: Zeroizing<String>,
) -> AppResult<Status> {
    let Reserved {
        id,
        started,
        previous,
        written,
        file,
        path,
    } = reserved;
    let options = meta.options;
    let recorded: AppResult<Viewer> = async {
        let mut tx = state.db.begin().await?;
        let viewer = permissions::recheck(&mut tx, &viewer).await?;
        if !permissions::can_export_content(&viewer) {
            return Err(not_allowed());
        }
        audit::record_details(
            &mut tx,
            audit::Entry {
                actor: Some(viewer.user_id),
                action: "export.started",
                subject_type: subject::CONTENT_EXPORT,
                subject_id: Some(id.to_string()),
                committee: None,
                summary: format!("Started a content export{}", what(options)),
            },
            json!({ "options": options }),
        )
        .await?;
        tx.commit().await?;
        Ok(viewer)
    }
    .await;
    let viewer = match recorded {
        Ok(viewer) => viewer,
        Err(error) => {
            state.exports.cancel(id, started);
            drop(file);
            remove(&path).await;
            return Err(error);
        }
    };
    if let Some(previous) = previous
        && let Some(dropped) = state.exports.expire(previous, Instant::now())
    {
        delete_unfetched(&state, dropped, "replaced by a newer export").await;
    }
    tokio::spawn(build(
        state.clone(),
        id,
        (file, path),
        written,
        meta,
        password,
    ));
    state
        .exports
        .status(id, viewer.user_id)
        .ok_or_else(|| AppError::Internal(anyhow!("an export vanished")))
}

pub fn not_allowed() -> AppError {
    AppError::Forbidden("Only admins can download a content export.".into())
}

/// Builds the archive into `file`, then marks the export ready, or failed with its file deleted.
async fn build(
    state: AppState,
    id: Uuid,
    (file, path): (File, PathBuf),
    written: Arc<AtomicU64>,
    meta: Meta,
    password: Zeroizing<String>,
) {
    let options = meta.options;
    let (pieces, received) = mpsc::channel(PIECES_IN_FLIGHT);
    let writing = tokio::task::spawn_blocking(move || -> Result<u64, BuildError> {
        let result = archive::write(Tracked::new(file, written), &password, &meta, received);
        // Wiped here, as soon as nothing needs it.
        drop(password);
        let file = result?.0.into_inner();
        file.sync_all()?;
        Ok(file.metadata()?.len())
    });
    let reading = produce::produce(state.clone(), Mode::Build(options), pieces);
    let outcome = tokio::time::timeout(MAX_BUILD_TIME, async move {
        let (read, written) = tokio::join!(reading, writing);
        let written = written.unwrap_or_else(|error| {
            Err(BuildError::Internal(anyhow!(
                "the archive writer stopped: {error}"
            )))
        });
        match (read, written) {
            (Ok(()), Ok(bytes)) => Ok(bytes),
            (Err(BuildError::Stopped), Err(error)) => Err(error),
            (Err(error), _) | (Ok(()), Err(error)) => Err(error),
        }
    })
    .await
    .unwrap_or(Err(BuildError::TooLong));
    match outcome {
        Ok(bytes) => {
            tracing::info!(export = %id, bytes, "a content export is ready");
            state.exports.finish(
                id,
                Phase::Ready {
                    bytes,
                    at: Utc::now(),
                },
                Instant::now(),
            );
        }
        Err(error) => {
            tracing::warn!(export = %id, error = %error, "a content export failed");
            remove(&path).await;
            let reason = error.reason();
            state
                .exports
                .finish(id, Phase::Failed { reason }, Instant::now());
            record(
                &state,
                audit::Entry {
                    actor: None,
                    action: "export.failed",
                    subject_type: subject::CONTENT_EXPORT,
                    subject_id: Some(id.to_string()),
                    committee: None,
                    summary: "A content export failed".into(),
                },
                json!({ "options": options, "reason": reason }),
            )
            .await;
        }
    }
}

/// Writes an audit entry outside a request, logging instead of failing when the database cannot take it.
async fn record(state: &AppState, entry: audit::Entry<'_>, details: serde_json::Value) {
    let result: AppResult<()> = async {
        let mut conn = state.db.acquire().await?;
        audit::record_details(&mut conn, entry, details).await
    }
    .await;
    if let Err(error) = result {
        tracing::warn!(error = %error, "could not record an export in the audit log");
    }
}

async fn delete_unfetched(state: &AppState, dropped: Dropped, why: &str) {
    remove(&dropped.file).await;
    record(
        state,
        audit::Entry {
            actor: None,
            action: "export.expired",
            subject_type: subject::CONTENT_EXPORT,
            subject_id: Some(dropped.id.to_string()),
            committee: None,
            summary: "Deleted a content export that was not downloaded".into(),
        },
        json!({ "options": dropped.options, "bytes": dropped.bytes, "why": why }),
    )
    .await;
}

/// Deletes exports nobody downloaded within [`KEEP_FOR`].
pub async fn sweep(state: &AppState, now: Instant) {
    let (dropped, stuck) = state.exports.sweep(now);
    for file in stuck {
        tracing::warn!("a content export never finished; deleting its file");
        remove(&file).await;
    }
    for dropped in dropped {
        delete_unfetched(state, dropped, "not downloaded within 15 minutes").await;
    }
}

/// Runs [`sweep`] every 30 seconds while the service runs.
pub fn spawn_sweeper(state: AppState) {
    tokio::spawn(async move {
        let mut ticks = tokio::time::interval(SWEEP_EVERY);
        ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            ticks.tick().await;
            sweep(&state, Instant::now()).await;
        }
    });
}

/// Audits a download that is about to be sent. On failure the export keeps its download.
pub async fn record_download(
    state: &AppState,
    viewer: &Viewer,
    id: Uuid,
    download: &Download,
) -> AppResult<()> {
    let mut tx = state.db.begin().await?;
    let viewer = permissions::recheck(&mut tx, viewer).await?;
    if !permissions::can_export_content(&viewer) {
        return Err(not_allowed());
    }
    audit::record_details(
        &mut tx,
        audit::Entry {
            actor: Some(viewer.user_id),
            action: "export.downloaded",
            subject_type: subject::CONTENT_EXPORT,
            subject_id: Some(id.to_string()),
            committee: None,
            summary: format!("Downloaded a content export{}", what(download.options)),
        },
        json!({ "options": download.options, "bytes": download.bytes }),
    )
    .await?;
    tx.commit().await?;
    Ok(())
}

// ---------------------------------------------------------------------------
// The estimate

/// What an export would hold. Mirrors `ExportEstimateResponse` in types.ts, without `current`.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Estimate {
    pub counts: Counts,
    /// The data files but the audit log, as JSON before compression.
    pub data_bytes: u64,
    /// `data/audit-log.json` before compression.
    pub audit_bytes: u64,
    /// The largest stored copy of every uploaded image, and every feedback screenshot, together.
    pub media_bytes: u64,
    /// The size of the download for each combination of options.
    pub sizes: Vec<SizeEstimate>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SizeEstimate {
    #[serde(flatten)]
    pub options: Options,
    pub bytes: u64,
}

/// Measures what an export would hold now. Waits up to 3 seconds for one of two slots, then answers 503.
pub async fn estimate(state: &AppState, viewer: &Viewer, moment: Moment) -> AppResult<Estimate> {
    let Some(_slot) = state.exports.estimate_slot().await else {
        return Err(AppError::Unavailable(
            "Several exports are being measured right now. Try again in a moment.".into(),
        ));
    };
    let all = Options {
        include_media: true,
        include_audit: true,
    };
    let meta = meta(state, viewer, Uuid::nil(), all, moment);
    let (pieces, received) = mpsc::channel(PIECES_IN_FLIGHT);
    let measuring = tokio::task::spawn_blocking(move || archive::measure(&meta, received));
    let read = produce::produce(state.clone(), Mode::Estimate, pieces).await;
    let measured = measuring
        .await
        .map_err(|error| AppError::Internal(anyhow!("measuring an export: {error}")))?;
    let measured = match (read, measured) {
        (Ok(()), Ok(measured)) => measured,
        (Err(BuildError::Stopped), Err(error)) | (Err(error), _) | (Ok(()), Err(error)) => {
            return Err(error.into());
        }
    };
    let sum = |kind: archive::Kind| {
        measured
            .entries
            .iter()
            .filter(|entry| entry.kind == kind)
            .map(|entry| entry.bytes)
            .sum::<u64>()
    };
    Ok(Estimate {
        counts: Counts::of(&measured.entries),
        data_bytes: sum(archive::Kind::Data),
        audit_bytes: sum(archive::Kind::Audit),
        media_bytes: sum(archive::Kind::Media),
        sizes: measured
            .sizes
            .into_iter()
            .map(|(options, bytes)| SizeEstimate { options, bytes })
            .collect(),
    })
}

#[cfg(test)]
pub(crate) mod tests;
