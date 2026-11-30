-- Launch switches for the public site (src/launch.rs). Additive only, so the previous release still runs.
--
-- One row per section an admin has made live or hidden on the portal's Public site screen. A
-- section without a row follows the deployment's default: PUBLIC_SECTIONS when set, otherwise
-- live in local development and on *.scottylabs.net previews and hidden everywhere else.
CREATE TABLE public_sections (
    section text PRIMARY KEY CHECK (section IN ('projects', 'committees', 'ticker')),
    state text NOT NULL CHECK (state IN ('live', 'hidden')),
    changed_at timestamptz NOT NULL DEFAULT now(),
    changed_by uuid REFERENCES users (id) ON DELETE SET NULL
);
