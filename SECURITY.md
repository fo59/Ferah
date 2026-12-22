# Security Policy

## Reporting a vulnerability

Please **do not open a public issue** for security problems. Use GitHub's
[private vulnerability reporting](https://docs.github.com/en/code-security/security-advisories/guidance-on-reporting-and-writing-information-about-vulnerabilities/privately-reporting-a-security-vulnerability)
on this repository. We aim to acknowledge reports within 72 hours and ship a fix for confirmed issues as soon as
possible. Reporters are credited in the release notes unless they prefer otherwise.

## Supported versions

Only the latest release receives security fixes.

## Threat model

Ferah runs unprivileged as the logged-in user and can terminate processes, so the design focuses on making sure it
can never be turned against that user or the system.

| Risk | Mitigation |
|---|---|
| Stopping something critical | Only processes owned by the current UID. OS components (by executable path), shells, terminals, SSH/GPG agents, PID ≤ 1 and Ferah itself are refused in the backend, regardless of what the UI sends. |
| PID reuse (killing an unrelated process that inherited a PID) | Each request carries `(pid, start_time)`, re-verified immediately before every signal; Linux uses `pidfd_open` + `pidfd_send_signal`. SIGKILL escalation re-verifies again. |
| Privilege escalation | None is ever attempted: no `sudo`, no helper tools, no setuid. |
| Malicious process names (XSS) | Every system-provided string is HTML-escaped before rendering; a strict CSP (`script-src 'self'`) blocks inline and remote scripts. |
| Compromised WebView | Tauri capabilities grant only event listening and window dragging: no filesystem, shell, HTTP or opener plugins. Commands validate and cap all inputs (e.g. at most 512 targets per request). The `open_target` command only opens three fixed targets (themes folder, repository page, speed test page). |
| Secrets in command lines | Raw command lines never leave the Rust process; only a derived, truncated script/package name is shown. |
| Malicious theme or settings file | Files are size-limited (256 KB) and parsed with serde; theme variables must match `--[a-z0-9-]+` and values a strict character allowlist without `url(`, `var(` or `image`. |
| Deleting the wrong files | Cleaning only targets a fixed allowlist of cache folders and launch agents inside the user's home. The UI sends an id, never a path; the backend re-validates every path right before acting (exists, not a symlink, canonical path inside home and at least two levels deep). Items are moved to the Trash with the OS API (macOS) or the freedesktop spec (Linux, same filesystem only), never deleted. Caches whose tool is running are refused. |
| Running system tools | Only fixed binaries by absolute path (`lsof`, `plutil`, `ioreg`, `launchctl`, `fdesetup`, `csrutil`, `spctl`, `socketfilterfw`, `systemctl --user`), no shell, validated arguments (`--` before paths), hard timeouts and output caps. |
| Network exposure | No listening sockets. The only outbound connection is to `127.0.0.1:11434` for Ollama, with timeouts, a 1 MB response cap and model-name validation. A CI job fails if any other URL or socket appears in the code. The speed test link opens the user's browser; Ferah itself never connects. |
| Supply chain | Small dependency set, `Cargo.lock` committed, `cargo deny` (RustSec advisories, sources) runs in CI, Dependabot enabled. |

## How it is tested

- Unit tests for every safety rule (protected processes, PID reuse, path validation, theme/settings sanitizing).
- Randomized tests (`src-tauri/src/fuzz.rs`) feed tens of thousands of malformed inputs to every parser that reads
  data from other programs, the OS, files or the network, and check that none of them can panic (a panic aborts the
  app) and that validation invariants always hold: no path outside home is ever accepted, no random `(pid, start)`
  pair is ever signalled, no accepted theme value contains CSS syntax.
- The cleaner is tested against a throwaway fake home directory, never a real one.
- The UI is rendered with hostile process, port, model and file names to verify nothing is executed.
- `cargo audit` / `cargo deny` and `npm audit` for known-vulnerable dependencies.

## Out of scope

- Anything that requires an attacker who already runs code as your user (they could kill your processes anyway).
- Unsigned / un-notarized builds triggering OS warnings (signing is planned).
