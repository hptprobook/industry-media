# 0017 — Independent descriptor evidence before learned artwork matches

Status: accepted, 2026-12-09. Corrects ADR0016's matcher-only acceptance.

The initial rollout suggested unrelated products on real videos: engineer/whale17points,
cycling/doctor13points, blade sign/fitness15points, airport/fitness27points. Passing four
packaging negatives and one octopus positive did not validate the production image distribution.
Do not treat learned match confidence or more inliers as demonstrated accuracy.

Two corrections apply to every candidate:

- First require independent mutual-nearest-neighbour descriptor matching with the original
  cosine ≥0.78 and distance ratio <0.8 ambiguity filter. Its geometry must be verified or
  promising under the existing gates. Otherwise reject before learned inference.
- Match with LighterGlue and retain only correspondences on which both matchers agree.
  Verify this intersection with RANSAC. Coverage is the smaller convex-hull area of the
  inliers in each image, replacing the bounding rectangle that counted empty space
  between small/distant clusters as supported area. Retain12points/35%/8% thresholds;
  a closer crop still needs30points/60% on independently supported correspondences.

No alternate score fallback. The displayed/ranked inliers are actual common correspondences,
so they can be lower than the original LighterGlue-only count. Precision is preferred to
recovering marginal matches. XFeat/model weights,512px/192points and full-scan/upload rules stay.

Cache version is `xfeat-lg-v7-coloured-parts-512px-192pts-fixed6-conf01-consensus-hull1`;
all summaries/descriptors/pair scores are recalculated. Existing explicit choices are preserved.
The four reported local pairs had no confirmation records when investigated; the live database
and configuration were only read. No uploads or deletions were made during investigation.

Regression: permanent exact descriptor fixtures for the four reported pairs, clustered spatial
support counterexample, existing positive/negative learned fixture and extracted-image self match.
Opt-in cached-all-views/actual-video closer-look regression rejects all four cases. The stored
40-view octopus/package descriptor set retains an octopus match18inliers/22matches/0.11182hull
coverage and rejects all four package negatives. This is limited sample evidence, not a measured
production false-positive rate. Original PNG/JPEG root samples were removed before the final
fresh decode rerun; that rerun could not run. The extractor itself is unchanged.
