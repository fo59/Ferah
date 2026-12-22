# Contributing to Ferah

Thanks for helping! A few guidelines keep Ferah small, fast and safe.

## Good first contributions

- **Process classification:** add a tool to the right list in `src-tauri/src/categories.rs` and a test case.
- **Translations:** copy the `en` block in `ui/i18n.js`, translate it, and add the language to the settings menu
  and to `Settings::sanitize`.
- **Themes:** add a JSON file to `themes/`.

## Ground rules

1. **No network access.** Features must work fully offline. No telemetry, analytics or remote assets.
2. **No privilege escalation.** Ferah never runs anything as root.
3. **Safety lives in Rust.** Never rely on the UI to enforce a safety rule; validate in the command handler.
4. **Escape everything** coming from the system before inserting it into HTML (`esc()` in `ui/app.js`).
5. **Stay light.** Anything that runs on every tick must be measured. Expensive work only runs while the panel is visible.
6. **No new dependencies** without a good reason; prefer the standard library or what Tauri already ships.

## Development

```bash
npm install
npm run dev
cd src-tauri
cargo fmt
cargo clippy --all-targets -- -D warnings
cargo test
```

`cargo test -- --ignored --nocapture smoke` runs a smoke test against your real machine; it prints only aggregate
numbers, never process names.

## Commit and PR

Keep pull requests focused, describe what you tested (macOS / Linux), and add screenshots for UI changes.
