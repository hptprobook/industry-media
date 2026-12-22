# Industry Media desktop

Answer in Vietnamese. Read README.md and the relevant docs/adr entry first.
React 19 and Vite 8 live in src. Trace src/services/backend.ts through Tauri commands into src-tauri/src.
The backend is native Rust. Port 1420 is for WebView HMR only. Keep HTTPS verification enabled.
Check docs/INDUSTRY_API_CONTRACT.md and industry-be before changing Industry payloads.

Use Node 24 with pnpm and Rust stable >= 1.94. Preserve both lockfiles.
Run pnpm typecheck, pnpm test and focused cargo test --locked --lib from src-tauri.
Skip ignored tests that touch OS keychain. Never read local config, session stores, API keys, databases or media content.
Do not log into Telegram, sync, upload, clean media, enable background automation or change autostart without explicit scope.
Check git status and git diff --check. Keep generated files, target, dist and SQLite state out of changes.
