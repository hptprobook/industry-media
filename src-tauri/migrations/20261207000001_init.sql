-- Phase 01: foundation tables only. Domain tables (telegram, jobs, media...) come in later phases.

-- Key/value store for small app state (not secrets: secrets live in the OS keychain).
CREATE TABLE app_kv (
    key         TEXT PRIMARY KEY NOT NULL CHECK (length(key) BETWEEN 1 AND 128),
    value       TEXT NOT NULL,
    updated_at  TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
) STRICT;

-- Append-only audit trail of user/system actions.
CREATE TABLE audit_events (
    id              TEXT PRIMARY KEY NOT NULL,
    occurred_at     TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    actor           TEXT NOT NULL CHECK (actor IN ('user', 'system')),
    action          TEXT NOT NULL,
    target          TEXT,
    detail          TEXT,
    correlation_id  TEXT
) STRICT;

CREATE INDEX idx_audit_events_occurred_at ON audit_events (occurred_at DESC);
CREATE INDEX idx_audit_events_action ON audit_events (action);
