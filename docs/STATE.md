## Goal
Lightweight macOS + Windows Rust app to view/upload/download Azure Blob Storage across user-configured storage accounts (tray icon opens app window).
## Now
Plan written in docs/PLAN.md; awaiting user review.
## Next
1. M0: install Rust via rustup; scaffold Cargo workspace (crates/core) + Tauri 2 app (app/).
2. M0 spikes: verify azure_storage_blob 1.1 Shared Key support; verify azure_identity 1.0 interactive browser credential (else own PKCE flow).
3. M1..M6 per docs/PLAN.md section 4.
## Constraints
(none stated yet)
## Decisions
DECISION: Explorer-style app (option A), no folder sync — user choice.
DECISION: Blob containers only, not Azure Files shares — user choice.
DECISION: Auth = Entra ID OR account key / connection string, per account — user choice.
DECISION: Tray icon that opens app window — user choice.
DECISION: Tauri 2.13.x stable + official azure_storage_blob 1.1 / azure_identity 1.0 — stable crates on crates.io 2026-12-10; Tauri 3 is alpha.
DECISION: Secrets in OS keychain via keyring 4.2; JSON config holds no secrets — security.
DECISION: Shared logic in crates/core with no Tauri dependency — reusable for CLI/sync later.
## Facts
Repo: d:\Repositories\Azure-Files, branch main, no commits yet.
Node v26.14.0 / npm 12.2.2 installed. Rust/cargo NOT installed (checked 2026-12-10).
## Done
docs/PLAN.md written — RESULT: scope, stack, architecture, milestones M0-M6, testing, build.
## Open items
- Choose frontend framework (Svelte vs React) in M0.
- Entra app registration needed (public client, scope https://storage.azure.com/user_impersonation) if SDK lacks interactive credential.
- Apple Developer ID + Windows code-signing cert for M6.
## Failed attempts
