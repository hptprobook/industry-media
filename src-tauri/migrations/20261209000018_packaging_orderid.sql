-- Dedicated Telegram workflow; existing groups keep their Media/artwork behavior.
ALTER TABLE telegram_chats ADD COLUMN workflow TEXT NOT NULL DEFAULT 'media'
    CHECK (workflow IN ('media','packaging'));

CREATE TABLE packaging_results (
    media_id TEXT PRIMARY KEY REFERENCES telegram_media(id) ON DELETE CASCADE,
    detected_code TEXT,
    manual_code TEXT,
    state TEXT NOT NULL DEFAULT 'pending' CHECK(state IN ('pending','ready','review','uploaded')),
    reason TEXT,
    scan_version TEXT,
    last_attempt_ms INTEGER NOT NULL DEFAULT 0,
    server_base TEXT,
    uploaded_code TEXT,
    remote_name TEXT,
    sha256 TEXT
) STRICT;

CREATE TABLE packaging_receipts (
    server_base TEXT NOT NULL,
    order_code TEXT NOT NULL,
    sha256 TEXT NOT NULL,
    remote_name TEXT NOT NULL,
    uploaded_at TEXT NOT NULL DEFAULT(strftime('%Y-%m-%dT%H:%M:%fZ','now')),
    PRIMARY KEY(server_base,order_code,sha256)
) STRICT;
