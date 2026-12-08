-- Retain remote-upload receipts even after deleting local media/confirmations.
CREATE TABLE uploaded_media (
    media_id TEXT PRIMARY KEY REFERENCES telegram_media(id),
    pw_order_id TEXT NOT NULL,
    approved INTEGER NOT NULL DEFAULT 0 CHECK (approved IN (0,1))
);
CREATE TABLE uploaded_orders (
    pw_order_id TEXT PRIMARY KEY,
    order_id TEXT,
    approval_confirmed INTEGER NOT NULL DEFAULT 0 CHECK (approval_confirmed IN (0,1)),
    finished INTEGER NOT NULL DEFAULT 0 CHECK (finished IN (0,1))
);
