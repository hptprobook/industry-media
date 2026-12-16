-- Stakes and other accessories were compared as part of the design. Refusals that name them are
-- dropped, so those media are asked about again.
DELETE FROM ai_pairs WHERE matched = 0 AND (reason LIKE '%cọc%' OR reason LIKE '%stake%');
