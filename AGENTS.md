# AGENTS.md — Apricot
Instructions for coding agents. Follow every rule exactly as written.
Priority when rules conflict: the user's explicit request > the nearest `AGENTS.md` > this file.

Read before you edit:
- anything under `src-tauri/` → read `src-tauri/AGENTS.md` first
- anything under `src-tauri/android-tools/` → also read `src-tauri/android-tools/AGENTS.md`

## 1. Facts you cannot see in the code
- The dev machine runs Windows. Write shell commands for PowerShell, not bash.
- Frontend: React + TypeScript in `src/`. Backend: Rust (edition 2024) in `src-tauri/`. They talk through Tauri IPC.
- The app is a non-destructive photo editor. Each frame stores its edits as a small JSON `AdjustmentRecipe`. Original photos are never modified.
- The target GPU has 4 GB of VRAM.
- An Android phone is driven over ADB (`adb.exe`) to test the Meitu app.

## 2. Commands
- Full check (run before finishing): `npm run lint`. It runs typecheck, oxlint, eslint, `test:timeline`, and `cargo clippy --all-targets -- -D warnings`; clippy must report zero warnings.
- Focused Rust tests: `cargo test --manifest-path src-tauri/Cargo.toml --lib -- <filter>`.
- Live smoke tests (marked `#[ignore]`): `cargo test --manifest-path src-tauri/Cargo.toml --lib -- <filter> --ignored`.
- Run heavy cargo and npm commands one at a time, each with its own log file. Start none of them while a benchmark is running (details in `src-tauri/AGENTS.md`).
- Commits: use one plain-line subject only; put any generated-by/co-author note in that line, with no body or Conventional Commits prefix.

## 3. Definition of done
A task is finished when all of these are true. Report each one in your final message.

1. `npm run lint` passes with zero clippy warnings.
2. Every changed Rust module has a focused test run (`-- <filter>`) that passes.
3. `git diff --name-only` lists no file whose name contains `AppShell` or `Inspector`.
4. Every Rust struct that crosses IPC carries `#[serde(rename_all = "camelCase")]` and has a matching interface in `src/shared/lib/tauri.ts`.
5. The final message states: what changed, which commands ran and their results, and what you did not verify.

## 4. Workflows
### 4.1 Add a feature (Meitu step, bruise removal, 3D mask/warp, Camera Raw, ...)
1. Create the folder `src/features/<name>/`. Copy the structure of the reference feature `src/features/meitu/` (its module is `meituModule.ts`).
2. Implement the `ToolModule` interface (defined in `src/shared/types/index.ts`). The module has three parts:
   - its own slice of `AdjustmentRecipe`;
   - a declarative control schema for the inspector;
   - a render stage.
3. Build every control from `@shared/ui` primitives (section 5).
4. Declare and export the module from `src/features/<name>/<name>Module.ts`, as `src/features/meitu/meituModule.ts` does. There is no central registry: panels and the store import the module directly from the feature folder. No other file outside `src/features/<name>/` may change.
5. Put heavy work (disk reads, thumbnails, CLI calls) into a Rust command (workflow 4.2).
6. Check the definition of done (section 3).

### 4.2 Add a Rust command
1. Write the command in `src-tauri/src/commands/<name>.rs`.
2. Put `#[serde(rename_all = "camelCase")]` on every struct that crosses IPC.
3. Register the command in the Tauri invoke handler (`generate_handler!`).
4. Add a typed wrapper and the matching TypeScript interface in `src/shared/lib/tauri.ts`.
5. Call the command from the frontend only through that wrapper.
6. Add a test, then run `npm run lint`.

## 5. UI rules for `src/features/`
| You need | Use |
| --- | --- |
| A slider | `StudioSlider` |
| An on/off switch | `StudioToggle` |
| One choice out of a few | `StudioSegmentedControl` |
| A titled group of controls | `StudioSection` |
| A button with an icon | `StudioIconButton` |
| A text field | `StudioTextInput` |
| An icon | `lucide-react`, always with `strokeWidth={1.5}` |
| A displayed number | add the class `tabular-nums` |
| Spacing | multiples of 4 px (4, 8, 12, 16, ...) |
| Colors | tokens from `DESIGN_TOKENS` in `src/shared/tokens/designTokens.ts` |

If no primitive covers your need, add one to `@shared/ui` as a separate step and mention it in your final message.

## 6. Data and memory
1. Keep `AdjustmentRecipe` lightweight JSON, one per frame.
2. Load only the active frame into GPU/DOM, plus one preloaded neighbor. At most two frames hold GPU resources.
3. Show the filmstrip (100+ photos) with ~256 px thumbnails generated in Rust, in a list virtualized with `@tanstack/react-virtual`.

## 7. Where code runs
- Disk reads, thumbnail generation, and external CLI calls (`adb.exe`) live in Rust, in `src-tauri/src/commands/`. They never run on the UI thread.
- The frontend reaches Rust only through typed wrappers in `src/shared/lib/`.

## 8. Testing Meitu on the phone
Test every scenario through the regular Apricot flow. That flow prepares the session.

- Start the scenario through the regular Apricot flow.
- Session preparation `clear_meitu_session_temp` is allowed. It stops Meitu and clears only the contents of `pic_temp/`, `tool/`, `video_edit/` inside `/sdcard/Android/data/com.mt.mtxx.mtxx/files/`; that deletes unsaved session data.
- Do not open the Meitu editor with a raw ADB intent. A recovery dialog caused by this bypass is not proof that a scenario is broken.
- Never run `pm clear` and never delete settings, models, source photos, or saved photos.
- Any other `adb shell rm` or device cleanup: ask the user first.
- An explicit constraint from the user beats the preparation step.
- To restart WSA, launch it only through the execution alias `%LOCALAPPDATA%\Microsoft\WindowsApps\WsaClient.exe`. Starting the package exe directly (`wsa/WsaClient/WsaClient.exe`, `Start-Process WsaClient`) bypasses package activation and dies with `STATUS_DLL_NOT_FOUND`. Full restart: stop the WSA client/service processes, wait for `vmmemWSA` to terminate, launch via the alias, `adb connect 127.0.0.1:58526`, then wait for `sys.boot_completed=1`.

### WSA network isolation for Meitu

WSA can lose firewall rules on restart. Before an offline scenario test, verify both IPv4 and IPv6 inside WSA. The rules reject all outgoing traffic owned by the selected Android UID, across all ports. Each Android profile has its own UID. Resolve it for the target user each time. User 0 had UID 10084 on this installation.

Run these read-only checks in PowerShell from the repository root. Set `$androidUser` to the target Android user ID.

```powershell
$androidUser = 0
$adb = '.\platform-tools\adb.exe'
$target = '127.0.0.1:58526'
$package = & $adb -s $target shell pm list packages -U --user $androidUser com.mt.mtxx.mtxx
if ($LASTEXITCODE -ne 0 -or ($package -join "`n") -notmatch '^package:com\.mt\.mtxx\.mtxx uid:(\d+)\s*$') {
    throw 'Cannot identify a unique Meitu UID'
}
$meituUid = $Matches[1]
foreach ($family in 'iptables', 'ip6tables') {
    & $adb -s $target shell "su -c '$family -C OUTPUT -m owner --uid-owner $meituUid -j REJECT'"
    "$family UID=$meituUid exit=$LASTEXITCODE"
}
```

Both checks should return 0. If a check fails, distinguish a missing rule from an ADB or root error. When authorized to restore isolation, insert only the missing rule by replacing `-C OUTPUT` with `-I OUTPUT 1` for that family, then verify both again. Android `dumpsys netpolicy` alone cannot confirm these rules.

If calibration goes from `EditorReady` to `surface=false`, check the focused activity on the same display and user. Meitu's `TemplateSplashActivity` can stop the editor while scrcpy/H264 continues streaming. Back may leave the splash open. Check isolation before changing capture or readiness logic.

### Verification steps
1. Work on a copy of the test photo.
2. Apply the scenario and export the result.
3. Record the outcome and the focus conditions. Delivered ADB events alone are not a result.

## 9. Ask the user before
- editing `AppShell` or `Inspector`;
- running any command that deletes data on the phone, other than `clear_meitu_session_temp`;
- starting cargo or npm while a benchmark runs;
- editing this file.

## 10. Maintaining this file (for humans)
- Add a rule after the same mistake happens twice.
- Delete a rule once lint or a test enforces it.
- Re-check version-bound facts (edition 2024, D8 8.3.37) when you upgrade.
