-- Industry media of a QC-error order that an upload still has to remove. Written before the order
-- leaves "QC error", so a retry removes what is left and never what was uploaded after.
CREATE TABLE qc_stale_media (
    pw_order_id TEXT NOT NULL,
    media_id    TEXT NOT NULL,
    PRIMARY KEY (pw_order_id, media_id)
) STRICT;
