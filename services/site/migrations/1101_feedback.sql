-- In-portal feedback (src/routes/feedback.rs): bug reports, feature requests and comments sent
-- from the portal, the conversation about each, and a screenshot kept privately. Additive only, so
-- the previous release still runs.
--
-- Lengths are checked by the service in characters; the checks here count bytes, generously, so
-- they hold in any database encoding.

CREATE TABLE feedback_items (
    id uuid PRIMARY KEY,
    kind text NOT NULL CHECK (kind IN ('bug', 'feature', 'comment')),
    status text NOT NULL DEFAULT 'new'
        CHECK (status IN ('new', 'planned', 'in_progress', 'done', 'wont_do', 'withdrawn')),
    title text NOT NULL CHECK (octet_length(title) BETWEEN 1 AND 480),
    body text NOT NULL CHECK (octet_length(body) BETWEEN 1 AND 16000),
    -- What the sender chose to attach: page (a path, never a query string), browser, os, screen,
    -- window and build. A key they unticked is left out.
    context jsonb NOT NULL DEFAULT '{}'::jsonb CHECK (jsonb_typeof(context) = 'object'),
    -- Kept without a sender when the person is deleted, as announcements and approvals are.
    author_id uuid REFERENCES users (id) ON DELETE SET NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    -- The last reply or status change, for the lists.
    last_activity_at timestamptz NOT NULL DEFAULT now(),
    -- Withdrawn items are deleted 90 days after this (src/retention.rs).
    withdrawn_at timestamptz,
    CHECK ((status = 'withdrawn') = (withdrawn_at IS NOT NULL))
);

CREATE INDEX feedback_items_newest ON feedback_items (created_at DESC, id DESC);
CREATE INDEX feedback_items_by_author ON feedback_items (author_id, created_at DESC, id DESC);
CREATE INDEX feedback_items_new ON feedback_items (created_at) WHERE status = 'new';
CREATE INDEX feedback_items_withdrawn ON feedback_items (withdrawn_at) WHERE status = 'withdrawn';

-- The conversation under an item: replies, and every change of status, in order.
CREATE TABLE feedback_entries (
    id uuid PRIMARY KEY,
    item_id uuid NOT NULL REFERENCES feedback_items (id) ON DELETE CASCADE,
    kind text NOT NULL CHECK (kind IN ('reply', 'status')),
    author_id uuid REFERENCES users (id) ON DELETE SET NULL,
    body text CHECK (octet_length(body) BETWEEN 1 AND 16000),
    status_from text
        CHECK (status_from IN ('new', 'planned', 'in_progress', 'done', 'wont_do', 'withdrawn')),
    status_to text
        CHECK (status_to IN ('new', 'planned', 'in_progress', 'done', 'wont_do', 'withdrawn')),
    created_at timestamptz NOT NULL DEFAULT now(),
    CHECK (
        (kind = 'reply' AND body IS NOT NULL AND status_from IS NULL AND status_to IS NULL)
        OR (kind = 'status' AND body IS NULL AND status_from IS NOT NULL AND status_to IS NOT NULL)
    )
);

CREATE INDEX feedback_entries_thread ON feedback_entries (item_id, created_at, id);
CREATE INDEX feedback_entries_replies_by ON feedback_entries (author_id, created_at)
    WHERE kind = 'reply';

-- A screenshot sent with a bug report, re-encoded without metadata. Private: never in the media
-- table and never under /media/; served only to the sender and admins, with no-store.
CREATE TABLE feedback_screenshots (
    item_id uuid PRIMARY KEY REFERENCES feedback_items (id) ON DELETE CASCADE,
    content_type text NOT NULL CHECK (content_type IN ('image/jpeg', 'image/png')),
    width integer NOT NULL CHECK (width > 0),
    height integer NOT NULL CHECK (height > 0),
    data bytea NOT NULL CHECK (octet_length(data) > 0),
    created_at timestamptz NOT NULL DEFAULT now()
);

CREATE INDEX feedback_screenshots_created ON feedback_screenshots (created_at);
