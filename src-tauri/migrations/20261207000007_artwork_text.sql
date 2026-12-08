-- Text read from the artwork and from the downloaded media (macOS Vision), used to match orders
-- that carry a name. `text` is empty when nothing was found and NULL when reading failed.
CREATE TABLE artwork_texts (
    sha256 TEXT PRIMARY KEY,
    text   TEXT NOT NULL
) STRICT;

CREATE TABLE media_texts (
    media_id   TEXT PRIMARY KEY REFERENCES telegram_media (id) ON DELETE CASCADE,
    text       TEXT,
    error_code TEXT
) STRICT;
