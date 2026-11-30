// JSON shapes shared by the site service (services/site) and this app.
// docs/implementation/contract.md describes every endpoint that returns them.
// Keys are camelCase on the wire. Timestamps are RFC 3339 strings in UTC.

export const COMMITTEE_SLUGS = [
  "events",
  "outreach",
  "tech",
  "labrador",
  "design",
  "finance",
  "foundry",
] as const;
export type CommitteeSlug = (typeof COMMITTEE_SLUGS)[number];

/** Who an announcement is from: a committee, or ScottyLabs as a whole. */
export type TickerSource = CommitteeSlug | "club";

/**
 * An image. `src` is either `/media/<uuid>` (uploaded; request a width with
 * `?w=480`, `?w=960` or `?w=1920`) or `/seed/<path>` (bundled with the site).
 */
export interface ImageRef {
  src: string;
  alt: string;
  width: number | null;
  height: number | null;
}

export interface PersonRef {
  id: string;
  andrewId: string;
  name: string;
  initials: string;
}

export interface ApiErrorBody {
  error: {
    code:
      | "bad_request"
      | "validation_failed"
      | "unauthenticated"
      | "forbidden"
      | "not_found"
      | "conflict"
      | "method_not_allowed"
      | "payload_too_large"
      | "unsupported_media_type"
      | "rate_limited"
      | "upstream_failed"
      | "unavailable"
      | "auth_not_configured"
      | "internal";
    message: string;
    /** Per-field messages for validation_failed, keyed by camelCase field path. */
    fields?: Record<string, string>;
  };
}

// ---------------------------------------------------------------------------
// Ticker

export type AnnouncementKind = "event" | "project_update" | "milestone" | "club_news";

export interface PublicAnnouncement {
  id: string;
  kind: AnnouncementKind;
  committee: TickerSource;
  message: string;
  linkUrl: string | null;
}

/** GET /api/public/ticker */
export interface PublicTickerResponse {
  announcements: PublicAnnouncement[];
}

export type AnnouncementState = "pending_approval" | "live" | "expired" | "ended" | "sent_back";

export interface Announcement {
  id: string;
  kind: AnnouncementKind;
  committee: TickerSource;
  message: string;
  linkUrl: string | null;
  state: AnnouncementState;
  startsAt: string | null;
  expiresAt: string;
  endedAt: string | null;
  position: number;
  createdBy: PersonRef | null;
  approvedBy: PersonRef | null;
  createdAt: string;
  updatedAt: string;
  /** The latest approval for this announcement, if a lead submitted it. */
  approval: ApprovalRef | null;
  canEdit: boolean;
  /** Extend, end and reorder. */
  canManage: boolean;
}

export type AnnouncementTab = "live" | "waiting" | "expired";

/** GET /api/announcements?tab=live|waiting|expired&before=, and PUT /api/announcements/order (the live tab). */
export interface AnnouncementListResponse {
  announcements: Announcement[];
  slots: { used: number; total: number };
  /** How many announcements each tab holds for this person. */
  counts: Record<AnnouncementTab, number>;
  /** For leads: the directors who approve their announcements, per committee they post for. */
  approvers: { committee: CommitteeSlug; people: PersonRef[] }[];
  /**
   * The expired tab comes 50 at a time: pass this as `before` for the next ones. Null on the last
   * page and on the other tabs.
   */
  nextBefore: string | null;
}

/**
 * GET /api/announcements/:id; POST /api/announcements and /:id/repost (201); PATCH /:id,
 * POST /:id/extend and /:id/end (200).
 */
export interface AnnouncementResponse {
  announcement: Announcement;
}

/** POST /api/announcements, and PATCH with every field optional. */
export interface AnnouncementInput {
  kind: AnnouncementKind;
  committee: TickerSource;
  message: string;
  linkUrl: string | null;
  expiresAt: string;
}

// ---------------------------------------------------------------------------
// Committees

export interface CommitteeSettings {
  /** One or two sentences for the Committees index. */
  indexDescription: string;
  /** For example "3 teams: Logistics, TartanHacks and NOVA". */
  teamsLine: string;
  /** For example "Saturdays, 4-6 PM". */
  meetingTime: string;
  /** For example "Tepper 2700, 2701, 2613". */
  meetingRoom: string;
  mapUrl: string | null;
  /** Slack channel name without the leading #. */
  slackChannel: string | null;
}

export type BlockWidth = 4 | 6 | 8 | 12;

export interface LinkButton {
  label: string;
  url: string;
}

export type BlockByType = {
  cover: { tagline: string; image: ImageRef | null };
  /** `body` is sanitized HTML limited to p, strong, em, a, ul, ol, li and br. */
  text: { heading: string; body: string };
  image: { image: ImageRef | null; caption: string };
  gallery: { images: ImageRef[]; layout: "mosaic" | "thirds"; caption: string };
  /** `url` is a YouTube or Vimeo watch URL. */
  video: { url: string; title: string; poster: ImageRef | null };
  stats: { items: { value: string; label: string }[] };
  teams: {
    heading: string;
    intro: string;
    teams: { name: string; about: string; channel: string }[];
  };
  /** Filled with the committee's published projects when rendered. */
  projects: { heading: string };
  quote: { text: string; attribution: string };
  /** Reads meeting time and room from the committee settings. */
  work_sessions: Record<string, never>;
  cta: { heading: string; text: string; primary: LinkButton | null; secondary: LinkButton | null };
};

export type BlockType = keyof BlockByType;

export type Block = {
  [T in BlockType]: { id: string; type: T; width: BlockWidth; props: BlockByType[T] };
}[BlockType];

/** Widths each block type may use. The cover is always first and full width. */
export const BLOCK_WIDTHS: Record<BlockType, BlockWidth[]> = {
  cover: [12],
  text: [4, 6, 8, 12],
  image: [4, 6, 8, 12],
  gallery: [8, 12],
  video: [6, 8, 12],
  stats: [6, 8, 12],
  teams: [8, 12],
  projects: [12],
  quote: [4, 6, 8, 12],
  work_sessions: [4, 6],
  cta: [12],
};

export const MAX_BLOCKS = 12;

export interface CommitteePageDoc {
  blocks: Block[];
  settings: CommitteeSettings;
}

/** A committee as visitors see it, built from its published page. */
export interface CommitteeSummary extends CommitteeSettings {
  slug: CommitteeSlug;
  name: string;
  color: string;
  tint: string;
  tagline: string;
  cover: ImageRef | null;
}

/** GET /api/public/committees */
export interface PublicCommitteesResponse {
  committees: CommitteeSummary[];
}

/** GET /api/public/committees/:slug */
export interface PublicCommitteePageResponse {
  committee: CommitteeSummary;
  blocks: Block[];
  /** Published projects owned by this committee, for the projects block. */
  projects: ProjectCard[];
  publishedAt: string | null;
}

export type CommitteePageStatus = "published" | "unpublished_changes" | "never_published";

export interface CommitteePageSummary {
  slug: CommitteeSlug;
  name: string;
  color: string;
  tint: string;
  status: CommitteePageStatus;
  cover: ImageRef | null;
  publishedAt: string | null;
  draftUpdatedAt: string;
  draftUpdatedBy: PersonRef | null;
  directors: PersonRef[];
  canEdit: boolean;
}

/** GET /api/committee-pages */
export interface CommitteePagesResponse {
  pages: CommitteePageSummary[];
}

export interface EditLock {
  holder: PersonRef;
  since: string;
  /** True when the current user holds it. */
  mine: boolean;
}

/** GET /api/committee-pages/:slug */
export interface CommitteePageEditorResponse {
  committee: { slug: CommitteeSlug; name: string; color: string; tint: string };
  draft: CommitteePageDoc;
  published: CommitteePageDoc | null;
  draftVersion: number;
  status: CommitteePageStatus;
  lock: EditLock | null;
  canEdit: boolean;
  /** Published projects owned by this committee, for the projects block. */
  projects: ProjectCard[];
}

/** PUT /api/committee-pages/:slug/draft */
export interface SaveDraftInput {
  doc: CommitteePageDoc;
  baseVersion: number;
}

export interface SaveDraftResponse {
  draftVersion: number;
  savedAt: string;
  status: CommitteePageStatus;
}

/** GET /api/committee-pages/:slug/changes */
export interface PageChangesResponse {
  changes: string[];
}

// ---------------------------------------------------------------------------
// Projects

export type ProjectStatus = "live" | "in_development" | "annual" | "ongoing";
export type ProjectKind = "app" | "event" | "tool" | "brand" | "program" | "fundraiser" | "other";

export interface ProjectCard {
  id: string;
  slug: string;
  name: string;
  /** At most 48 characters. */
  summary: string;
  /** Plain text from the description, at most about 240 characters. */
  excerpt: string;
  committee: CommitteeSlug;
  status: ProjectStatus;
  kind: ProjectKind;
  cover: ImageRef | null;
  siteUrl: string | null;
  repoUrl: string | null;
  /** A link to one YouTube or Vimeo video, for the featured card's "Watch video" and the project page. */
  videoUrl: string | null;
  featured: boolean;
}

/** The card's fields, `videoUrl` among them, and the rest of the page. */
export interface ProjectDetail extends ProjectCard {
  /** Sanitized HTML, same rules as the text block. */
  description: string;
  builtWith: CommitteeSlug[];
  media: ImageRef[];
  publishedAt: string;
}

/**
 * GET /api/public/projects?committee=&q=. With `q`, only the projects where every word appears,
 * ignoring case and accents, in the name, summary, whole description, committee, kind or status.
 */
export interface PublicProjectsResponse {
  projects: ProjectCard[];
}

/** GET /api/public/projects/:slug. A renamed slug answers with `redirectTo`. */
export interface PublicProjectResponse {
  project: ProjectDetail | null;
  redirectTo: string | null;
}

/** What an editor changes. Published as a whole. */
export interface ProjectDoc {
  name: string;
  summary: string;
  description: string;
  committee: CommitteeSlug;
  builtWith: CommitteeSlug[];
  status: ProjectStatus;
  kind: ProjectKind;
  siteUrl: string | null;
  repoUrl: string | null;
  videoUrl: string | null;
  /** The first image is the cover. At most 8. */
  media: ImageRef[];
}

export type ProjectState = "draft" | "published" | "archived";

export interface ProjectAdminSummary {
  id: string;
  slug: string;
  name: string;
  committee: CommitteeSlug;
  state: ProjectState;
  hasUnpublishedChanges: boolean;
  pendingApproval: boolean;
  cover: ImageRef | null;
  hasRepo: boolean;
  hasSite: boolean;
  featured: boolean;
  updatedAt: string;
  updatedBy: PersonRef | null;
  canEdit: boolean;
  canPublish: boolean;
}

/** GET /api/projects?committee=&state=&q= */
export interface ProjectListResponse {
  projects: ProjectAdminSummary[];
}

export interface ProjectChecklist {
  cover: boolean;
  /** The cover is at least 1,200 pixels wide (bundled /seed/ images always pass, and so does no cover). Publishing needs it. */
  coverWide: boolean;
  summary: boolean;
  description: boolean;
  links: boolean;
  altText: boolean;
}

/** GET /api/projects/:id, also returned by every project write. */
export interface ProjectEditorResponse {
  project: {
    id: string;
    slug: string;
    state: ProjectState;
    featured: boolean;
    draft: ProjectDoc;
    published: ProjectDoc | null;
    hasUnpublishedChanges: boolean;
    /** A lead's submission while it waits, or the note it came back with since the last publish. */
    pendingApproval: ApprovalRef | null;
    editors: PersonRef[];
    /** Directors of the owning committee, who approve what leads send. */
    approvers: PersonRef[];
    checklist: ProjectChecklist;
    updatedAt: string;
    canEdit: boolean;
    canPublish: boolean;
    canArchive: boolean;
    canManageEditors: boolean;
  };
}

// ---------------------------------------------------------------------------
// Media

/** POST /api/media (multipart: file, alt) */
export interface UploadResponse {
  id: string;
  image: ImageRef;
}

/** One upload in GET /api/media (admins). */
export interface MediaItem {
  id: string;
  /** `src` is `/media/<id>`; `alt` is empty, since each page keeps its own. */
  image: ImageRef;
  contentType: string;
  /** Bytes of every stored width together. */
  bytes: number;
  uploadedBy: PersonRef | null;
  createdAt: string;
  /** Shown by a draft, a published version or an open submission. */
  inUse: boolean;
}

/** GET /api/media?limit=&uploadedBy= (admins). DELETE /api/media/:id answers 204. */
export interface MediaListResponse {
  media: MediaItem[];
}

// ---------------------------------------------------------------------------
// Approvals

export type ApprovalStatus = "waiting" | "approved" | "sent_back" | "withdrawn";

export interface ApprovalRef {
  id: string;
  status: ApprovalStatus;
  note: string | null;
  decidedBy: PersonRef | null;
  decidedAt: string | null;
}

export interface Approval extends ApprovalRef {
  subjectType: "announcement" | "project";
  subjectId: string;
  committee: CommitteeSlug;
  submittedBy: PersonRef | null;
  submittedAt: string;
  /** Exactly what was submitted. */
  announcement: AnnouncementInput | null;
  project: ProjectDoc | null;
  /** Portal path that shows the subject. */
  href: string;
  canDecide: boolean;
}

/** GET /api/approvals?status=waiting|decided&mine=true */
export interface ApprovalListResponse {
  approvals: Approval[];
}

// ---------------------------------------------------------------------------
// People and roles

export type Role = "admin" | "director" | "lead";

export interface RoleAssignment {
  id: string;
  role: Role;
  committee: CommitteeSlug | null;
  canPostTicker: boolean;
  /** Projects a lead may edit. Empty for other roles. */
  projectIds: string[];
  appointedBy: PersonRef | null;
  appointedAt: string;
  source: "keycloak_group" | "governance" | "portal";
}

/** A role on the People page, with what admins need to review roles governance does not list. GET /api/people always sends these fields; they are optional so a plain RoleAssignment still fits. */
export interface PeopleRoleAssignment extends RoleAssignment {
  /** When the role last changed, and who changed it (null for the governance sync and sign-in). */
  changedAt?: string;
  changedBy?: PersonRef | null;
  /** Whether governance listed this person in this role at the last sync. Null for admins, Tech leads and before the first sync. */
  governanceListed?: boolean | null;
}

export interface PersonRow {
  /**
   * `email` and `lastSeenAt` are null for directors. For directors, `hasSignedIn` says whether
   * the person signed in since getting their role in the director's committee.
   */
  person: PersonRef & { email: string | null; hasSignedIn: boolean; lastSeenAt: string | null };
  /** For directors, only the roles in the committees they direct. */
  roles: PeopleRoleAssignment[];
}

/** The last governance sync, by the Sync button or the service itself. */
export interface GovernanceSyncStatus {
  lastAttemptAt: string | null;
  lastSuccessAt: string | null;
  /** Why the last attempt failed; null when it worked. */
  lastError: string | null;
  /** What the last successful run said, as in GovernanceSyncResponse. */
  messages: string[];
}

/** GET /api/people?committee= */
export interface PeopleResponse {
  people: PersonRow[];
  /** Admins only. */
  governance?: GovernanceSyncStatus;
}

/** POST /api/people */
export interface AddPersonInput {
  andrewId: string;
  name: string | null;
  role: Role;
  committee: CommitteeSlug | null;
  canPostTicker: boolean;
  projectIds: string[];
}

/** PATCH /api/people/assignments/:id */
export interface UpdateAssignmentInput {
  role?: Role;
  committee?: CommitteeSlug | null;
  canPostTicker?: boolean;
  projectIds?: string[];
}

/** GET /api/people/search?q=. Searches of fewer than 2 characters find nobody. */
export interface PeopleSearchResponse {
  /** `hasSignedIn` is for admins only; directors get the name and Andrew ID. */
  people: (PersonRef & { hasSignedIn?: boolean })[];
}

/** POST /api/people/sync-governance. Directors and committee heads from governance's committees.yaml; Tech heads are not synced. */
export interface GovernanceSyncResponse {
  /** Directors made, directors changed or removed, and directors already in place. */
  added: number;
  updated: number;
  unchanged: number;
  /** Heads made leads (source "governance"), governance leads removed because governance no longer lists them, and heads who already had a role in their committee. */
  headsAdded: number;
  headsRemoved: number;
  headsUnchanged: number;
  /** Skipped entries and removals, as sentences to show as they are. */
  messages: string[];
}

// ---------------------------------------------------------------------------
// Session

export interface Permissions {
  canUsePortal: boolean;
  isAdmin: boolean;
  directorOf: CommitteeSlug[];
  leadOf: CommitteeSlug[];
  /** Sources this person may post ticker announcements from. */
  tickerSources: TickerSource[];
  /** True for leads, whose announcements wait for a director. */
  tickerNeedsApproval: boolean;
  /** Committees whose ticker announcements this person may extend, end and reorder. */
  tickerManages: TickerSource[];
  editablePages: CommitteeSlug[];
  /** Committees this person may create and publish projects for. */
  projectCommittees: CommitteeSlug[];
  /** Projects a lead was given. Directors and admins reach theirs through projectCommittees. */
  editableProjectIds: string[];
  approvesFor: CommitteeSlug[];
  /** "all" for admins, the director's committees for directors, empty otherwise. */
  peopleScope: "all" | CommitteeSlug[];
}

/** GET /api/me */
export interface MeResponse {
  user: PersonRef & { email: string | null };
  roles: RoleAssignment[];
  permissions: Permissions;
  csrfToken: string;
  authMode: "oidc" | "dev";
}

/** GET /api/auth/config */
export interface AuthConfigResponse {
  oidc: boolean;
  devLogin: boolean;
  /** Previews may require a shared key for dev sign-in. */
  devLoginNeedsKey: boolean;
  /** Empty when `devLoginNeedsKey`: POST /api/auth/dev-personas with the key lists them. */
  devPersonas: DevPersona[];
}

export interface DevPersona {
  andrewId: string;
  name: string;
  label: string;
}

/** POST /api/auth/dev-login */
export interface DevLoginInput {
  andrewId: string;
  key: string | null;
}

/** POST /api/auth/dev-personas: 403 when the key is wrong. */
export interface DevPersonasInput {
  key: string | null;
}

export interface DevPersonasResponse {
  personas: DevPersona[];
}

/**
 * POST /api/auth/logout answers 200 with this when the session came from Keycloak and Keycloak can
 * end its own session too (open `endSessionUrl` for that); otherwise 204.
 */
export interface LogoutResponse {
  endSessionUrl: string;
}

/** DELETE /api/people/:id/sessions (admins): how many sessions ended. */
export interface EndSessionsResponse {
  ended: number;
}

// ---------------------------------------------------------------------------
// Overview and activity

export interface AttentionItem {
  kind:
    | "approval"
    | "expiring"
    | "unpublished_page"
    | "project_incomplete"
    | "stale_page"
    | "sent_back"
    /** Admins only: sections of the public site that are not live yet. */
    | "hidden_sections"
    /** Admins only: feedback sent from the portal that is still new. */
    | "new_feedback";
  severity: "info" | "warning" | "neutral";
  title: string;
  detail: string;
  action: { label: string; href: string };
  at: string;
}

export interface ActivityEntry {
  id: string;
  actor: PersonRef | null;
  summary: string;
  at: string;
  href: string | null;
}

/** GET /api/overview */
export interface OverviewResponse {
  ticker: {
    live: number;
    slots: number;
    mineLive: number;
    nextToExpire: { id: string; message: string; expiresAt: string } | null;
  };
  committees: {
    total: number;
    published: number;
    withUnpublishedChanges: CommitteeSlug[];
    editable: CommitteeSlug[];
    covers: { slug: CommitteeSlug; cover: ImageRef | null }[];
    /** When each page the viewer edits was last saved, and by whom. */
    lastEdited: { slug: CommitteeSlug; at: string; by: PersonRef | null }[];
  };
  projects: {
    total: number;
    published: number;
    drafts: number;
    inScope: number;
    covers: ImageRef[];
  };
  attention: AttentionItem[];
  activity: ActivityEntry[];
}

/** GET /api/activity?limit= */
export interface ActivityResponse {
  entries: ActivityEntry[];
}

// ---------------------------------------------------------------------------
// The public site's launch switches

/** A part of the public site that an admin makes live from the portal. */
export type PublicSection = "projects" | "committees" | "ticker";

/** In the order the Public site screen lists them. */
export const PUBLIC_SECTIONS: readonly PublicSection[] = ["projects", "committees", "ticker"];

export type PublicSectionState = "live" | "hidden";

export interface PublicSectionStatus {
  section: PublicSection;
  state: PublicSectionState;
  /** Nobody has saved a state yet, so it follows the deployment's default (PUBLIC_SECTIONS, or the host). */
  isDefault: boolean;
  changedAt: string | null;
  changedBy: PersonRef | null;
  /**
   * How much it has to show: published projects (total null), published committee pages of seven,
   * or live announcements of the six slots.
   */
  readiness: { count: number; total: number | null };
}

/** GET /api/site/sections (anyone in the portal), and the answer of PUT /api/site/sections/:section (admins). */
export interface PublicSectionsResponse {
  sections: PublicSectionStatus[];
  /** Whether this person may make sections live or hide them. */
  canChange: boolean;
}

/** PUT /api/site/sections/:section */
export interface PublicSectionInput {
  state: PublicSectionState;
}

// ---------------------------------------------------------------------------
// Content export (admins)

/** What an export includes besides the data files. */
export interface ExportOptions {
  /** The largest stored copy of every uploaded image. */
  includeMedia: boolean;
  /** data/audit-log.json, which can be large. */
  includeAudit: boolean;
}

/** POST /api/export. The password is used to encrypt the archive and is never stored. */
export interface ExportStartInput extends ExportOptions {
  /** 12 to 1,024 characters; length is the only rule. */
  password: string;
}

export type ExportState = "building" | "ready" | "failed" | "downloaded" | "expired";

/** GET /api/export/:id, and the answer of POST /api/export (202). */
export interface ExportStatus {
  id: string;
  state: ExportState;
  options: ExportOptions;
  startedAt: string;
  /** While building: bytes of the archive written so far. */
  bytesWritten: number | null;
  /** Once ready: the archive's size. */
  bytes: number | null;
  /** While ready: when it is deleted unless downloaded (15 minutes). */
  expiresAt: string | null;
  /** When it failed: why, as a sentence to show. */
  failure: string | null;
  /** While ready: GET it to download the archive, once. */
  downloadUrl: string | null;
}

/** How many of each kind of record an export holds. */
export interface ExportCounts {
  projects: number;
  committeePages: number;
  announcements: number;
  approvals: number;
  people: number;
  roles: number;
  /** Governance opt-outs, admin group opt-outs, heads and directors together. */
  governance: number;
  publicSections: number;
  /** Uploaded images described in data/media.json. */
  media: number;
  /** Uploaded images whose files would be in the archive. */
  mediaFiles: number;
  /** Feedback sent from the portal, in data/feedback.json. */
  feedback: number;
  /** Replies and changes of status, in data/feedback-entries.json. */
  feedbackEntries: number;
  /** Feedback screenshots whose files would be in the archive, under media/feedback/. */
  feedbackScreenshotFiles: number;
  auditEntries: number;
}

/** The download size for one combination of options. */
export interface ExportSizeEstimate extends ExportOptions {
  bytes: number;
}

/** GET /api/export/estimate (admins). */
export interface ExportEstimateResponse {
  counts: ExportCounts;
  /** The data files but the audit log, as JSON before compression. */
  dataBytes: number;
  /** The audit log as JSON before compression. */
  auditBytes: number;
  /** The largest stored copy of every uploaded image, and every feedback screenshot, together. */
  mediaBytes: number;
  /** One per combination of options. */
  sizes: ExportSizeEstimate[];
  /** This admin's export that is building or waiting to be downloaded. */
  current: ExportStatus | null;
}

// ---------------------------------------------------------------------------
// Feedback sent from the portal (bug reports, feature requests and comments)

export type FeedbackKind = "bug" | "feature" | "comment";

/** Admins set the first five; only the sender withdraws, while it is new. */
export type FeedbackStatus = "new" | "planned" | "in_progress" | "done" | "wont_do" | "withdrawn";

/** A screen or window size, in CSS pixels. */
export interface FeedbackSize {
  width: number;
  height: number;
}

/** What the sender chose to attach. Each is null when they left it out. */
export interface FeedbackContext {
  /** The portal page they were on: a path, never a query string. */
  page: string | null;
  /** Such as "Chrome 142". */
  browser: string | null;
  /** Such as "macOS" or "iOS 18.1". */
  os: string | null;
  screen: FeedbackSize | null;
  window: FeedbackSize | null;
  /** The site build the page came from. */
  build: string | null;
}

/**
 * The `item` part of POST /api/feedback, a multipart form whose optional `screenshot` part (bug
 * reports only) is a PNG, JPEG or WebP image of at most 5 MB.
 */
export interface FeedbackInput {
  kind: FeedbackKind;
  /** One line, 1 to 120 characters. */
  title: string;
  /** Plain text, 1 to 4,000 characters; line breaks are kept. */
  description: string;
  context: FeedbackContext;
}

/** One row of GET /api/feedback. */
export interface FeedbackSummary {
  id: string;
  kind: FeedbackKind;
  status: FeedbackStatus;
  title: string;
  /** Null once the sender was deleted. */
  author: PersonRef | null;
  /** Whether the viewer sent it. */
  mine: boolean;
  createdAt: string;
  /** The last reply or change of status. */
  lastActivityAt: string;
  replies: number;
  hasScreenshot: boolean;
}

/** GET /api/feedback?view=mine|all&kind=&status=&before= */
export interface FeedbackListResponse {
  items: FeedbackSummary[];
  view: "mine" | "all";
  /** Whether the viewer sees everyone's feedback and changes its status (admins). */
  canTriage: boolean;
  /** For admins, how many items, everyone's, are still new; null for everyone else. */
  newCount: number | null;
  /** The `before` for the next page, or null on the last one. */
  nextBefore: string | null;
}

/** A reply, or a change of status, in an item's conversation. */
export interface FeedbackEntry {
  id: string;
  kind: "reply" | "status";
  author: PersonRef | null;
  /** Whether the viewer wrote it. */
  mine: boolean;
  /** Whether the item's sender wrote it; anyone else is the portal team. */
  bySender: boolean;
  /** A reply, as plain text. */
  body: string | null;
  from: FeedbackStatus | null;
  to: FeedbackStatus | null;
  createdAt: string;
}

/** An item with what was attached and its conversation, oldest first. */
export interface FeedbackItem {
  id: string;
  kind: FeedbackKind;
  status: FeedbackStatus;
  title: string;
  /** Plain text with line breaks. */
  description: string;
  author: PersonRef | null;
  mine: boolean;
  createdAt: string;
  lastActivityAt: string;
  withdrawnAt: string | null;
  context: FeedbackContext;
  /** Served only to the sender and admins, never cached. */
  screenshot: { url: string; width: number; height: number } | null;
  entries: FeedbackEntry[];
  canReply: boolean;
  canWithdraw: boolean;
  canChangeStatus: boolean;
}

/**
 * GET /api/feedback/:id, and the answer of POST /api/feedback (201), POST /api/feedback/:id/replies
 * (201), PUT /api/feedback/:id/status and POST /api/feedback/:id/withdraw.
 */
export interface FeedbackItemResponse {
  item: FeedbackItem;
}

/** POST /api/feedback/:id/replies */
export interface FeedbackReplyInput {
  /** Plain text, 1 to 4,000 characters. */
  body: string;
}

/** PUT /api/feedback/:id/status (admins). */
export interface FeedbackStatusInput {
  status: Exclude<FeedbackStatus, "withdrawn">;
}
