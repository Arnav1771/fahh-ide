# How to run Fahh Editor

## Prerequisites

- Node.js 20+ and pnpm 9 (`corepack enable` picks the version pinned in `package.json`)
- Rust stable
- Linux: the Tauri system libraries
  `sudo apt install libwebkit2gtk-4.1-dev libssl-dev libayatana-appindicator3-dev librsvg2-dev patchelf`
  (macOS and Windows need no extra packages)

## Develop

```bash
pnpm install --frozen-lockfile
pnpm tauri dev            # the desktop app with hot reload
pnpm dev                  # the frontend alone at http://localhost:1420 (no Tauri bridge: agent and files are unavailable)
```

## Test

```bash
pnpm exec tsc --noEmit    # type check
pnpm test                 # vitest
cd src-tauri && cargo test && cargo clippy -- -D warnings
```

`cargo test` builds the whole crate, so it needs the Tauri libraries above. On a small machine,
limit parallel jobs: `CARGO_BUILD_JOBS=2 cargo test`.

## The agent alone

`fahh-agent` (in the same crate) is the Fahh Local agent as a terminal program; its `--json` mode
is what the Fahh Familiar VS Code extension drives. Release builds ship it inside the installers;
the Linux installer (`curl -fsSL https://arnav1771.github.io/fahh-agent/install.sh | sh`) installs
it as a standalone binary that runs without a desktop.

## Build a release

```bash
pnpm tauri build          # output: target/release/bundle/
```
