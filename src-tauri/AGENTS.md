# src-tauri/AGENTS.md — Rust backend

Rules for work inside `src-tauri/`. The root `AGENTS.md` still applies.

## Build and checks

- Crate edition is 2024: declare FFI with `unsafe extern "system" { ... }` blocks.
- `cargo clippy --all-targets -- -D warnings` must report zero warnings.
- Focused tests: `cargo test --manifest-path src-tauri/Cargo.toml --lib -- <filter>`. Add `--ignored` after the filter for live smoke tests.
- Run heavy cargo and npm commands one at a time, each with its own log file. Parallel runs overwrite each other's logs.
- Start none of them during a benchmark run. A mid-run rebuild kills device sessions (symptoms: `os error 10060`, socket death).

## IPC structs

- Every struct that crosses the IPC boundary carries `#[serde(rename_all = "camelCase")]`.
- Every such struct has a matching interface in `src/shared/lib/tauri.ts`.
- After you change a struct, compare it with its TypeScript interface field by field. A mismatch does not fail serialization. It shows up in the frontend as `toFixed` or `undefined` crashes.

## Windows telemetry (benchmark)

| API | Fact |
| --- | --- |
| `GetSystemTimes` | Kernel time includes idle. busy% = ((kernelΔ + userΔ) − idleΔ) / (kernelΔ + userΔ). |
| `GetProcessTimes` | Returns 100 ns ticks: 10,000,000 per second. |
| Process enumeration | `Toolhelp32Snapshot`. |
| Working set | `GetProcessMemoryInfo` (psapi). |

Rules:
1. Compute every delta as `newer.since(&older)`, with the newer snapshot as the receiver. The reverse order silently returns zeros because of `saturating_sub`.
2. Divide per-process CPU by `available_parallelism()`, so 100% means all cores.
3. The WSA VM process (`vmmemWSA`) cannot be opened with `OpenProcess` from an unprivileged app. Its memory and CPU may be truly unavailable. Report that explicitly: set the `*_detected` flag to false and leave the field `null`. Never show a total that silently leaves it out.
4. Write regression tests with synthetic counter snapshots.

## Tests that touch devices or streams

- Use scripted TCP peers (`TcpListener` plus a writer thread). Never use a live device.
- Mark live smoke tests `#[ignore]` and run them explicitly with `--ignored`.

## ADB and scrcpy sessions

1. After `connect()` on an ADB forward succeeds, still run the handshake (a dummy byte or a greeting line) with a short read timeout. The forward accepts TCP connections before the Android endpoint exists.
2. A display session is a stateful, single-socket command channel. On any I/O error, mark the session `broken`. Do not retry a partial write on the same stream.
