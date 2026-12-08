-- Phase 08: keep the order id with an assignment, so it can still be named after the order has left
-- the queue.
ALTER TABLE artwork_confirmations ADD COLUMN pw_order_id TEXT;
UPDATE artwork_confirmations SET pw_order_id =
    (SELECT pw_order_id FROM artwork_orders o WHERE o.sub_barcode = artwork_confirmations.sub_barcode);
