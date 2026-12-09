-- Recompute only video-derived evidence with the new two-frame sampling policy.
-- Original files, photo/artwork caches and user ownership/upload receipts are preserved.
DELETE FROM artwork_identity_rechecks WHERE media_id IN (SELECT id FROM telegram_media WHERE media_type='video');
DELETE FROM artwork_pair_scores WHERE media_id IN (SELECT id FROM telegram_media WHERE media_type='video');
DELETE FROM media_texts WHERE media_id IN (SELECT id FROM telegram_media WHERE media_type='video');
DELETE FROM media_embeddings WHERE media_id IN (SELECT id FROM telegram_media WHERE media_type='video');
