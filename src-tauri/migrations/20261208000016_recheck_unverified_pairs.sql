-- Pairs that failed before the closer look existed are compared again at the next scan.
DELETE FROM artwork_pair_scores
WHERE NOT (inliers >= 12 AND inliers >= 0.35 * matches AND coverage >= 0.08);
