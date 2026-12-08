-- Phase 06: barcode recognition of downloaded images. A media row without a scan row is waiting.
CREATE TABLE recognition_scans (
    media_id       TEXT    PRIMARY KEY REFERENCES telegram_media (id) ON DELETE CASCADE,
    status         TEXT    NOT NULL CHECK (status IN ('completed', 'failed', 'unsupported')),
    engine_version TEXT    NOT NULL,
    barcode_count  INTEGER NOT NULL DEFAULT 0 CHECK (barcode_count >= 0),
    elapsed_ms     INTEGER,
    width          INTEGER,
    height         INTEGER,
    -- 1: the time budget ran out or a decoder pass crashed, so codes may be missing.
    incomplete     INTEGER NOT NULL DEFAULT 0 CHECK (incomplete IN (0, 1)),
    evidence_path  TEXT,                                -- relative to the evidence directory
    error_code     TEXT,
    scanned_at     INTEGER NOT NULL                     -- unix milliseconds
) STRICT;

CREATE INDEX idx_recognition_scans_status ON recognition_scans (status, scanned_at DESC);

CREATE TABLE recognition_barcodes (
    media_id  TEXT    NOT NULL REFERENCES recognition_scans (media_id) ON DELETE CASCADE,
    raw_value TEXT    NOT NULL,
    format    TEXT    NOT NULL,
    kind      TEXT    NOT NULL CHECK (kind IN ('sub_barcode', 'order_code', 'tracking', 'product_code', 'unknown')),
    -- Hull of the decoder's points in the oriented image; 1D codes give a line, not the full bars.
    x         INTEGER NOT NULL,
    y         INTEGER NOT NULL,
    width     INTEGER NOT NULL,
    height    INTEGER NOT NULL,
    PRIMARY KEY (media_id, format, raw_value)
) STRICT;
