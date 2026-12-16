-- Descriptions the model gives of an artwork or a media file, as JSON in a fixed schema, kept per
-- model. Matching compares these before it asks about any picture pair (see artwork::describe).
-- `version` is the prompt they were made with: another version is described again.
CREATE TABLE ai_profiles (
    key        TEXT    NOT NULL,
    model      TEXT    NOT NULL,
    version    INTEGER NOT NULL,
    profile    TEXT    NOT NULL,
    created_at TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    PRIMARY KEY (key, model)
);
