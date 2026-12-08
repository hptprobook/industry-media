-- Phase 05: persistent local job queue. Timestamps are unix milliseconds.
CREATE TABLE jobs (
    id              TEXT    PRIMARY KEY,
    category        TEXT    NOT NULL CHECK (category IN ('telegram_sync', 'download', 'recognition',
                    'artwork_index', 'image_processing', 'video_processing', 'upload', 'cleanup')),
    type            TEXT    NOT NULL,
    label           TEXT    NOT NULL DEFAULT '',
    payload         TEXT    NOT NULL DEFAULT '{}',
    partition_key   TEXT,                               -- e.g. the Telegram account
    priority        INTEGER NOT NULL DEFAULT 0,
    state           TEXT    NOT NULL DEFAULT 'pending'
                    CHECK (state IN ('pending', 'running', 'completed', 'failed', 'cancelled')),
    attempts        INTEGER NOT NULL DEFAULT 0 CHECK (attempts >= 0),
    max_attempts    INTEGER NOT NULL CHECK (max_attempts >= 1),
    timeout_seconds INTEGER NOT NULL CHECK (timeout_seconds > 0),
    progress        INTEGER NOT NULL DEFAULT 0 CHECK (progress BETWEEN 0 AND 100),
    scheduled_at    INTEGER NOT NULL,
    locked_at       INTEGER,
    lease_until     INTEGER,
    worker_id       TEXT,
    last_error      TEXT,                               -- error code only, never secrets
    created_at      INTEGER NOT NULL,
    updated_at      INTEGER NOT NULL,
    idempotency_key TEXT    NOT NULL UNIQUE
) STRICT;

CREATE INDEX idx_jobs_claim ON jobs (category, state, priority DESC, scheduled_at);
CREATE INDEX idx_jobs_state ON jobs (state, updated_at DESC);

-- Paused categories survive restarts.
CREATE TABLE job_pauses (
    category TEXT PRIMARY KEY
) STRICT;
