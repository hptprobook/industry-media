-- Pairs the user marked as wrong: this media is never offered for this order again.
-- No foreign key to artwork_orders: the answer must survive the order list being read again.
CREATE TABLE artwork_rejections (
    media_id    TEXT NOT NULL REFERENCES telegram_media (id) ON DELETE CASCADE,
    sub_barcode TEXT NOT NULL,
    rejected_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    PRIMARY KEY (media_id, sub_barcode)
) STRICT;
