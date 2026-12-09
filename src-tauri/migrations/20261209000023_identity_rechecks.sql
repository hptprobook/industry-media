-- OCR recovery is pair-specific evidence, never a replacement for the original OCR or ownership.
CREATE TABLE artwork_identity_rechecks (
    artwork_sha TEXT NOT NULL,
    media_id TEXT NOT NULL REFERENCES telegram_media(id) ON DELETE CASCADE,
    model_version TEXT NOT NULL,
    reader_version TEXT NOT NULL,
    source_digest TEXT NOT NULL,
    words TEXT NOT NULL,
    PRIMARY KEY (artwork_sha, media_id, model_version, reader_version)
);
