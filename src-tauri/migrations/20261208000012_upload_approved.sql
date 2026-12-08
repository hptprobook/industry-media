-- Set once Industry has confirmed approval of the order this file was uploaded to. Giving the file
-- to an order again replaces the row, which clears it.
ALTER TABLE artwork_confirmations ADD COLUMN approved_at TEXT;
