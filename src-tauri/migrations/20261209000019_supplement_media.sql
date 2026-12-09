-- Separate from approval receipts: appending photos must never enqueue Pending Approval.
CREATE TABLE supplement_media (
    media_id TEXT PRIMARY KEY REFERENCES telegram_media(id) ON DELETE CASCADE,
    server_base TEXT NOT NULL,
    pw_order_id TEXT NOT NULL,
    order_id TEXT NOT NULL,
    state TEXT NOT NULL CHECK(state IN ('reserved','uploaded','synced')),
    remote_name TEXT NOT NULL,
    error TEXT,
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
) STRICT;
CREATE INDEX supplement_media_order ON supplement_media(server_base,pw_order_id,state);
