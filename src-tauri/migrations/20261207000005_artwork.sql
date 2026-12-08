-- Phase 13: artwork of orders waiting for Media, embeddings and the user's confirmations.
-- Pictures stay on disk; only vectors are stored here.
CREATE TABLE artwork_orders (
    sub_barcode   TEXT    PRIMARY KEY,
    pw_order_id   TEXT,
    order_name    TEXT,
    product_type  TEXT,
    sku           TEXT,
    position      INTEGER NOT NULL,          -- order of the Industry queue (priority first)
    synced_at     TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
) STRICT;

CREATE TABLE artwork_refs (
    sub_barcode TEXT NOT NULL REFERENCES artwork_orders (sub_barcode) ON DELETE CASCADE,
    kind        TEXT NOT NULL CHECK (kind IN ('mockup', 'design')),
    url         TEXT NOT NULL,
    PRIMARY KEY (sub_barcode, url)
) STRICT;

CREATE INDEX idx_artwork_refs_url ON artwork_refs (url);

-- Survives a sync, so an unchanged artwork is never downloaded or embedded again.
CREATE TABLE artwork_files (
    url        TEXT PRIMARY KEY,
    state      TEXT NOT NULL CHECK (state IN ('ready', 'failed', 'unsupported')),
    sha256     TEXT,
    error_code TEXT,
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
) STRICT;

CREATE TABLE artwork_embeddings (
    sha256        TEXT NOT NULL,
    model_version TEXT NOT NULL,
    vector        BLOB NOT NULL,
    PRIMARY KEY (sha256, model_version)
) STRICT;

-- What the user said was right. `rank` NULL = the right order was not among the suggestions.
-- This is the evaluation data set; nothing is sent to Industry.
CREATE TABLE artwork_confirmations (
    media_id      TEXT    PRIMARY KEY REFERENCES telegram_media (id) ON DELETE CASCADE,
    sub_barcode   TEXT,
    rank          INTEGER CHECK (rank >= 1),
    similarity    REAL,
    model_version TEXT    NOT NULL,
    confirmed_at  TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
) STRICT;
