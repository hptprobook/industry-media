-- Matching goes from an order's artwork to the downloaded photos, so every downloaded media gets
-- vectors once. `vectors` holds one vector per frame (one for a photo); NULL means it failed.
CREATE TABLE media_embeddings (
    media_id      TEXT PRIMARY KEY REFERENCES telegram_media (id) ON DELETE CASCADE,
    model_version TEXT NOT NULL,
    vectors       BLOB,
    frame_count   INTEGER NOT NULL DEFAULT 0 CHECK (frame_count >= 0),
    error_code    TEXT
) STRICT;

-- Industry's `mockup` is a sample listing photo (other names on it), not the order's artwork.
DELETE FROM artwork_refs WHERE kind = 'mockup';
