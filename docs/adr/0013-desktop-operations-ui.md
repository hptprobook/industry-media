# ADR 0013 — Operations interface

Accepted, 2026-12-08.

- Group navigation around media processing, operations and system settings. Load pages lazily; preserve existing Tauri commands and business rules.
- Keep the dashboard focused on actual pending orders, media, selections, failures, live work, connections and application resource use. Move technical health and paths behind a collapsed system section.
- Share `MetricGrid`, `ProgressPanel` and `MediaPreview` across screens. Share artwork queue controls in `ArtworkSyncPanel`; preserve inline assigned/sibling media and upload review.
- Show measured progress only when available. Waiting/upload-start states remain indeterminate; artwork job percentages describe the current step, while OCR/XFeat bars use actual indexed counts. No fabricated upload percentage or ETA.
- Queue pause stops subsequent jobs while the current job finishes. The interface must distinguish this from interrupting a running scan. Cancellation retains explicit confirmation.
- Replace permanent descriptive/info banners with concise controls, empty states and notifications. Deduplicate polling notifications for one minute within a provider; distinct user-action event keys allow repeated successful operations to report separately. Keep form validation, per-file review details and destructive-action confirmation accessible.
- Use existing Ant Design 6 components/tokens and CSS responsive layouts. No Python runtime, new frontend runtime dependency or server contract change.

Validation uses existing regression tests, dedicated notification/queue-control cases and browser previews with fake Tauri responses. Live verification must not upload test files or delete real media as a test.
