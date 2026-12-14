# 0018 — Optional local vision model (Ollama) for artwork matching

Status: superseded by [0019](0019-vilao-vision-model.md) on 2026-12-14.

The user runs Ollama on the desktop computer and wants it to judge photos instead of the
current OCR and feature matching.

- Opt-in in Settings, off by default. The OCR/XFeat path stays as the fallback.
- Scope: photo/video ↔ artwork matching only. Packaging order-code reading is unchanged.
- The model only suggests. A model can state a wrong match with high confidence, so
  `identity_verified` is false, and automatic assignment and product-media auto upload are
  off while AI mode is on. A person confirms every photo.
- Only `http://127.0.0.1`, `localhost` or `[::1]` is accepted: pictures never leave the computer.
- Each picture's lettering is read once, at most 4 artworks are shortlisted per media item, and
  every verdict is stored per model so an interrupted run resumes.

Unknown: speed and accuracy of any particular model on real production pictures.
