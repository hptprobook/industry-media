-- Optional matching by a vision model running locally in Ollama. Results are suggestions only.

-- The model whose results are shown; no row or NULL means the built-in matching is used.
CREATE TABLE ai_state (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    model TEXT
);

-- Lettering the model read in a picture; key is 'art:<sha256>' or 'media:<id>'.
CREATE TABLE ai_reads (
    key TEXT NOT NULL,
    model TEXT NOT NULL,
    text TEXT NOT NULL,
    PRIMARY KEY (key, model)
);

-- One artwork compared with one media.
CREATE TABLE ai_pairs (
    sha256 TEXT NOT NULL,
    media_id TEXT NOT NULL,
    model TEXT NOT NULL,
    matched INTEGER NOT NULL,
    confidence REAL NOT NULL,
    reason TEXT NOT NULL,
    elapsed_ms INTEGER NOT NULL,
    PRIMARY KEY (sha256, media_id, model)
);
