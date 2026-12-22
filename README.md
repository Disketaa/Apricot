# Apricot

Apricot is a non-destructive photo editor. The frontend uses React, TypeScript and Vite; the desktop backend uses Tauri and Rust. Each frame stores its edits as a JSON adjustment recipe, leaving original photos unchanged.

Apricot also integrates with the Meitu Android app running in WSA (Windows Subsystem for Android): it drives Meitu over ADB to apply editing scenarios and export results back into Apricot.

## Requirements

- Windows x64.
- Node.js and npm for the frontend; Rust (edition 2024) for the backend.
- WSA installed and running for Meitu scenarios. Apricot can launch WSA itself via the `WsaClient.exe` execution alias.
- `platform-tools` with `adb.exe` placed at `<project root>/platform-tools/` (this is where the backend looks for it).
- The Meitu app (`com.mt.mtxx.mtxx`) installed inside WSA. A test Android device is not required; scripted TCP peers cover automated Rust tests.

## Development

Frontend only:

```bash
npm install
npm run dev
```

Full desktop app:

```bash
npm run tauri dev
```

Full checks (typecheck, lint, tests, clippy):

```bash
npm run lint
```

## Release build

```bash
npm run tauri build
```

## Release portability limits

- Windows x64 only; there is no macOS or Linux build.
- The app is not a fully self-contained binary: the scrcpy server is embedded in the binary, but `adb.exe` is resolved relative to the project root, so `platform-tools/` must be present there.
- Meitu scenarios additionally require WSA with the Meitu package installed; without them only the local photo-editing features work.
- The target GPU has 4 GB of VRAM; memory rules in `AGENTS.md` assume this budget.

## Multi-worker architecture and scenarios

The Meitu multi-worker architecture (several parallel Android users/workers driven over ADB) and the project scenarios built on it are kept in the codebase, but their stable operation is not confirmed; they are not the current priority. The current priority is batch processing through native Meitu templates. Known issues and findings about worker preparation, locks, and runtime-loss recovery are documented in `docs/runtime-stability-audit.md`, which is preserved as a historical audit report together with its measurements and technical limitations.

## Documentation

- `AGENTS.md` — agent instructions and project rules.
- `docs/runtime-stability-audit.md` — historical stability audit of the Meitu/ADB runtime (kept for reference).
- `src-tauri/AGENTS.md`, `src-tauri/android-tools/AGENTS.md`, `src-tauri/android-tools/README.md` — backend and Android tooling notes.
