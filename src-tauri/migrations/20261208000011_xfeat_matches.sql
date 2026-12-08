-- Geometry evidence is shared by the artwork and album screens and published per pair.
-- Legacy descriptor tables/cache remain untouched; model_version isolates XFeat summaries.
CREATE TABLE artwork_pair_scores (
    artwork_sha TEXT NOT NULL,
    media_id TEXT NOT NULL REFERENCES telegram_media(id) ON DELETE CASCADE,
    model_version TEXT NOT NULL,
    matches INTEGER NOT NULL,
    inliers INTEGER NOT NULL,
    coverage REAL NOT NULL,
    PRIMARY KEY (artwork_sha, media_id, model_version)
);
CREATE INDEX artwork_pair_scores_version ON artwork_pair_scores(model_version);
