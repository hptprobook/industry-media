-- A rescan with another model read many artworks in one question, and some readings landed on the
-- wrong picture. It copied them over the readings of the model in use, so a reading saved word for
-- word under two models is one of those. Dropped here; they are read again when next needed.
DELETE FROM ai_reads WHERE key IN (SELECT key FROM ai_reads GROUP BY key, text HAVING COUNT(*) > 1);
