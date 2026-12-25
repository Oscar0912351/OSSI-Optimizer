# OSSI Optimizer

A one-click optimizer for Windows 11. It scans the PC, builds two plans and applies the one you pick:

- **Optimized:** performance changes. Some use more power. No cost to security, features or stability.
- **All in:** every applicable change, including ones that cost security, features, power or heat, with the price shown before you confirm. Windows Update is never blocked.

Scanning is read-only. When you choose Apply, every change is recorded before it is written and read back to verify it. Reversible changes can be undone from History; irreversible changes (such as removing apps) are marked before you confirm.

> **Status:** internal alpha. Apply writes to Windows (requires administrator rights). A local NSIS installer can be built, but builds are not Authenticode-signed yet and are not ready for broad public distribution.

## Requirements

- Windows 11 24H2 (build 26100) or newer, x64.
- Administrator rights. The app asks for them through UAC when it starts.

## Network

The app only calls the network from its Rust core, never from the UI. A guest only checks for updates. The full list:

| Where | When |
|---|---|
| `github.com/Oscar0912351/optimizer` releases and GitHub's file servers | Update check 15 seconds after start, then once an hour. A new version downloads and verifies itself in the background; it is only installed when you choose Restart to update |
| `ossidev.dk` | Only if you choose to sign in with OSSI. A password you type in the app goes there and nowhere else; it is never stored or logged |
| `lh3.googleusercontent.com`, `avatars.githubusercontent.com`, `cdn.discordapp.com`, `media.discordapp.net` | Only when signed in and your OSSI account has a picture from Google, GitHub or Discord: the app fetches that picture to show it |

No analytics, no crash upload, no telemetry.

## Building

Needs Rust 1.95+, Node 24 and the [Tauri prerequisites](https://v2.tauri.app/start/prerequisites/) for Windows.

```powershell
npm install
npm run dev:app      # tauri dev in an elevated window (one UAC prompt)
cargo run -p ossi-opt -- --help   # the engine without a UI
```

Checks:

```powershell
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo deny check
npm run typecheck
npm run lint
npm run build
```

## Landing page

Run `npm run dev:landing` for the standalone site at `http://127.0.0.1:1432`.
`npm run build:landing` writes the static site to `landing/dist/`, separate from the desktop build.
The demo shows the React interface with saved scan data and compressed timing.

## Layout

| Path | What |
|---|---|
| `crates/engine` | System engine: scan, catalogue, plans, apply, verify, undo, measure. No UI, no network |
| `crates/cli` | `ossi-opt`, the engine from the command line (JSON out) |
| `src-tauri` | Desktop shell: window, IPC, account, updates |
| `src` | React UI. Types for IPC are generated from Rust (`npm run bindings`) |
| `benchmarks` | The same pure hot paths in Rust, Node.js, Bun, Go and Python, compared with matching checksums (`npm run bench`) |

## License

MIT. See [LICENSE](LICENSE).
