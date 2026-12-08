-- Phase 04: monitored chats (with persistent checkpoints) and media metadata. No media BLOBs.
CREATE TABLE telegram_chats (
    account_id          INTEGER NOT NULL,
    chat_id             INTEGER NOT NULL,           -- Bot API style dialog id (64-bit)
    kind                TEXT    NOT NULL CHECK (kind IN ('group', 'supergroup', 'channel')),
    title               TEXT    NOT NULL,
    username            TEXT,
    monitored           INTEGER NOT NULL DEFAULT 1 CHECK (monitored IN (0, 1)),
    last_message_id     INTEGER NOT NULL DEFAULT 0, -- checkpoint: everything <= this was seen
    backfill_before_id  INTEGER,                    -- history sync cursor (exclusive)
    backfill_remaining  INTEGER NOT NULL DEFAULT 0 CHECK (backfill_remaining >= 0),
    last_synced_at      TEXT,
    last_error_code     TEXT,
    created_at          TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    updated_at          TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    PRIMARY KEY (account_id, chat_id)
) STRICT;

CREATE TABLE telegram_media (
    id              TEXT    PRIMARY KEY,
    account_id      INTEGER NOT NULL,
    chat_id         INTEGER NOT NULL,
    message_id      INTEGER NOT NULL,
    grouped_id      INTEGER,
    sender_id       INTEGER,
    message_date    TEXT    NOT NULL,
    caption         TEXT    NOT NULL DEFAULT '',
    media_type      TEXT    NOT NULL CHECK (media_type IN ('photo', 'video', 'document')),
    mime_type       TEXT    NOT NULL,
    file_size       INTEGER,
    file_reference  BLOB,
    local_file_path TEXT,                            -- relative to the media directory
    download_status TEXT    NOT NULL DEFAULT 'pending'
                    CHECK (download_status IN ('pending', 'downloading', 'completed', 'failed', 'skipped')),
    attempts        INTEGER NOT NULL DEFAULT 0,
    error_code      TEXT,
    created_at      TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    updated_at      TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    UNIQUE (account_id, chat_id, message_id),
    FOREIGN KEY (account_id, chat_id) REFERENCES telegram_chats (account_id, chat_id) ON DELETE CASCADE
) STRICT;

CREATE INDEX idx_telegram_media_status ON telegram_media (account_id, download_status, created_at);
CREATE INDEX idx_telegram_media_date ON telegram_media (account_id, message_date DESC);
CREATE INDEX idx_telegram_media_group ON telegram_media (account_id, chat_id, grouped_id);
