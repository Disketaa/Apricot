# Apricot Runtime Stability Audit

**Baseline:** 7b8d331
**Scope:** `src-tauri/src/commands/adb_connection.rs`, `meitu_display.rs`, `meitu_live_capture.rs`, `bridge.rs`, `src-tauri/android-tools/ApricotDisplay.java`, `ApricotHierarchy.java`, `meitu_worker.rs`, `meitu_video.rs`
**Constraint:** No production code changes, no WSA/ADB/live tests. Findings only.

---

## Already fixed — excluded from findings

The following issues were resolved in prior commits and are not rediscovered here:

| Commit | Fix | Files |
|--------|-----|-------|
| `0c6d61c` | Batch teardown now uses `ensure_other_workers_idle()` + `try_write()` instead of `lock_system_operation(false)`, avoiding lock-ordering deadlock at batch finish. | `bridge.rs` |
| `c7ad201` | Removed diagnostic watchdog, event logging, and `request_id` tracing from `ApricotDisplay.java`, `ApricotHierarchy.java`, and `ProjectChannel`. Added `readiness_ms` to `MeituProcessResult`. | `ApricotDisplay.java`, `ApricotHierarchy.java`, `meitu_display.rs`, `bridge.rs` |
| `4cbde2c` | Added `pending_response` tracking, `resume_pending()` drainage, `read_header()` with clean-timeout detection, and `PAYLOAD_TRANSFER_BUDGET` for bounded payload reads. | `meitu_display.rs`, `meitu_live_capture.rs` |

---

## Findings

### F-01: ADB_INIT_LOCK serializes all connections, blocking single-worker runs

- **Severity:** High
- **Confidence:** High
- **Location:** `src-tauri/src/commands/adb_connection.rs:20` (static lock), `:635-655` (lock acquisition inside `ensure_adb_connected_impl`)
- **Evidence:** `ADB_INIT_LOCK` is a global `Mutex<()>`. `ensure_adb_connected_impl` acquires it with `try_lock()` in a spin loop (25 ms polls) for the full 45 s connection budget. Every ADB connection attempt across all workers serializes on this one lock. If one worker is slow (e.g. WSA launch consuming the 45 s budget), all other workers block on lock acquisition rather than attempting to connect. The lock wait consumes the same 45 s budget as the actual commands (comment at line 634: "Lock waiting is part of the same 45 s budget").
- **Reproducible failure path:** Worker 0 calls `ensure_adb_connected()` while WSA is cold; it spends ~45 s launching WSA and polling. Worker 1 calls `ensure_adb_connected()` concurrently; it spins on `try_lock()` for 45 s, then fails with "ADB init lock waited longer than 45000 ms" without ever sending an ADB command. In a single-worker run, a re-entrant call (e.g. `stop_meitu_on_exit` during exit while a connection is in progress) blocks identically.
- **Classification:** Root cause of connection failures under concurrency and during WSA cold start.
- **Minimal fix:** Replace the global `ADB_INIT_LOCK` with per-worker connection state, or make the lock acquisition non-blocking with a short sub-budget so a worker fails fast on contention instead of consuming its entire 45 s budget waiting.
- **Regression test:** Unit test that two concurrent `ensure_adb_connected_impl` calls (mocked `run_command`) do not serialize for the full budget; assert the second call returns a lock-contention error within a few milliseconds rather than after 45 s.

---

### F-02: wsa_running() checks process existence, not ADB port readiness

- **Severity:** Medium
- **Confidence:** High
- **Location:** `src-tauri/src/commands/adb_connection.rs:532-551` (`wsa_running` / `wsa_running_with_deadline`)
- **Evidence:** `wsa_running()` runs `tasklist /FI "IMAGENAME eq WsaClient.exe"` and checks whether `wsaclient.exe` appears in stdout. A running process does not guarantee the ADB daemon is listening on `127.0.0.1:58526`. WSA can be in a state where the process exists but the ADB server has not yet bound the port (or has crashed after process start). Conversely, `ensure_adb_connected` may proceed to `adb get-state` based on a stale `wsa_running() == true` result and fail with connection refused.
- **Reproducible failure path:** WSA process is running but ADB daemon is not yet listening. `wsa_running()` returns true, `ensure_adb_connected` skips `launch_wsa_once()`, calls `adb get-state`, gets connection refused, and burns the 45 s budget retrying instead of launching WSA.
- **Classification:** Root cause of spurious connection failures after WSA restart.
- **Minimal fix:** Replace the `tasklist` process check with an actual ADB port probe (`adb connect` or a TCP connect to `127.0.0.1:58526`) as the readiness criterion, keeping `tasklist` only as a fallback diagnostic.
- **Regression test:** Unit test `wsa_running_with_deadline` with a mocked `run_command` that returns `tasklist` output containing `wsaclient.exe` but where a TCP connect to the port fails; assert `wsa_running()` returns false.

---

### F-03: launch_wsa_once() does not wait for WSA readiness after launch

- **Severity:** Medium
- **Confidence:** High
- **Location:** `src-tauri/src/commands/adb_connection.rs:495-530` (`launch_wsa_once`), called at `:734-745`
- **Evidence:** `launch_wsa_once()` spawns `WsaClient.exe` and logs the PID, then returns immediately. The caller at line 741 calls `wsa_running_with_deadline(Some(deadline))` once and logs the result, but does not loop or wait. WSA takes several seconds to initialize the ADB daemon; a single instantaneous check after spawn almost always observes "not running yet". The `decide()` function then returns `Retry` on subsequent iterations (because `launched == true`), so the code just sleeps and re-polls `get-state`/`connect` until the 45 s budget expires, without ever re-launching WSA.
- **Reproducible failure path:** Cold WSA start. `ensure_adb_connected` calls `launch_wsa_once()`, immediately checks `wsa_running()` (false, WSA still booting), sets `launched = true`, then spends the rest of the budget in `Retry` sleeps polling `get-state` which keeps failing because WSA isn't ready. Connection fails after 45 s even though WSA would have been ready at ~10 s.
- **Classification:** Root cause of connection failures after WSA restart / cold start.
- **Minimal fix:** After `launch_wsa_once()`, poll `wsa_running()` (or better, `is_adb_device_ready()`) in a bounded loop with short sleeps until WSA is ready or the remaining budget is exhausted, before returning to the retry loop.
- **Regression test:** Unit test `decide()` + launch flow with a mocked `wsa_running()` that returns false on the first call and true on the second; assert the connection loop re-checks readiness after launch rather than treating `launched=true` as a terminal condition.

---

### F-04: classify_get_state() rank ordering undervalues CommandTimedOut

- **Severity:** Low
- **Confidence:** Medium
- **Location:** `src-tauri/src/commands/adb_connection.rs:308-318` (`state_rank`), used at `:677,693,712`
- **Evidence:** `state_rank()` assigns `CommandTimedOut` rank 2, which is lower than `Offline` (3), `Unauthorized` (4), and `ConnectionRefused` (5). In `ensure_adb_connected_impl`, `last_state` is only updated when `state_rank(state) >= state_rank(last_state)` (lines 677, 693, 712). If a previous probe observed `Offline` and a later probe times out, `last_state` stays `Offline` and `last_error` is not updated to the timeout. The final error message (line 757) reports `Offline` with a stale error, hiding the actual timeout.
- **Reproducible failure path:** Device is offline (rank 3). Next `get-state` times out (rank 2). `last_state` remains `Offline`. Final error says "Offline" even though the last observed failure was a timeout, which has different remediation (WSA launch vs. device reconnect).
- **Classification:** Secondary symptom — misleads diagnostics but does not cause the failure itself.
- **Minimal fix:** Raise `CommandTimedOut` rank above `Offline` (e.g. 4) so a timeout always supersedes a softer state, or update `last_error` on every probe regardless of rank.
- **Regression test:** Unit test that `state_rank(CommandTimedOut) > state_rank(Offline)`.

---

### F-05: capture() and stats() use read_line() without clean-timeout detection

- **Severity:** High
- **Confidence:** High
- **Location:** `src-tauri/src/commands/meitu_display.rs:304-362` (`capture`), `:366-392` (`stats`)
- **Evidence:** `latest()` (line 236) was hardened in 4cbde2c to use `read_header()` which distinguishes `CleanTimeout` (nothing consumed, channel stays synchronized) from `Fatal` (channel poisoned). `capture()` and `stats()` still call `self.reader.read_line(&mut header)` directly (lines 321, 383). A read timeout on `read_line()` sets `broken = true` and returns an error (lines 321-328, 383-390), poisoning the channel even when the timeout is transient and no bytes were consumed. Unlike `latest()`, there is no `pending_response` mechanism to drain a delayed response on the next call.
- **Reproducible failure path:** A `capture()` call times out while the device is still processing. The channel is marked `broken`. All subsequent `latest()`, `capture()`, and `stats()` calls fail with "ImageReader capture channel is closed" until the display is recreated.
- **Classification:** Root cause of unnecessary display recreation after transient stalls.
- **Minimal fix:** Route `capture()` and `stats()` through `read_header()` with `LATEST_HEADER_TIMEOUT` and `pending_response` tracking, matching `latest()`. Alternatively, on a clean timeout set `pending_response = true` instead of `broken = true`.
- **Regression test:** Scripted TCP peer test where `capture()` header read times out cleanly (no bytes sent), then the next `capture()` succeeds after the peer sends the delayed response; assert channel is not broken.

---

### F-06: capture() uses the full caller timeout as the socket read timeout

- **Severity:** Medium
- **Confidence:** High
- **Location:** `src-tauri/src/commands/meitu_display.rs:318` (`capture`), `:316-319`
- **Evidence:** `capture()` calls `self.reader.get_ref().set_read_timeout(Some(timeout))` where `timeout` is the caller-supplied budget (up to 10 s from `pixels_timeout` at `meitu_live_capture.rs:338`). `latest()` uses `LATEST_HEADER_TIMEOUT` (1 s) for the header read. A stalled `capture()` blocks for the full 10 s before failing, whereas `latest()` fails after 1 s. This inflates preparation latency and holds the `project_channel` mutex for the full duration, blocking `try_latest_frame()` monitoring probes.
- **Reproducible failure path:** Device stalls mid-capture. `capture()` blocks for 10 s. During those 10 s, `try_latest_frame()` cannot acquire the channel lock (`try_lock()` fails, returns `None`), so monitoring skips frames. After 10 s, `capture()` fails and the channel is broken.
- **Classification:** Secondary symptom — amplifies latency and monitoring gaps, not an independent failure.
- **Minimal fix:** Cap the `capture()` header read timeout at `LATEST_HEADER_TIMEOUT` (1 s), then use the remaining budget for `read_payload()` as `latest()` does.
- **Regression test:** Scripted peer test where `capture()` header never arrives; assert the call returns within ~1 s (LATEST_HEADER_TIMEOUT) rather than the full 10 s timeout.

---

### F-07: resume_pending() drains only one pending response

- **Severity:** Medium
- **Confidence:** Medium
- **Location:** `src-tauri/src/commands/meitu_display.rs:155-184` (`resume_pending`)
- **Evidence:** `resume_pending()` is called at the start of `latest()` (line 240), `capture()` (line 308), and `stats()` (line 370). It drains exactly one response if `pending_response` is true. If multiple requests have timed out and multiple delayed responses are queued on the device side, only the first is consumed. The second delayed response would be read as the answer to the next request, desynchronizing the protocol (a FRAME consumed as a UNCHANGED/EMPTY header, or vice versa).
- **Reproducible failure path:** Two `latest()` calls time out in quick succession. The device sends two delayed FRAME responses. The next `latest()` drains the first FRAME (including its payload) and then sends its own `latest` command. The second delayed FRAME arrives and is parsed as the response to the new `latest` command, producing a corrupted sequence/length or a protocol error.
- **Classification:** Unverified hypothesis — requires multiple concurrent timeouts, which the current single-consumer design makes unlikely but not impossible (e.g. `latest()` from monitoring and `capture()` from a benchmark racing on the same channel).
- **Minimal fix:** Loop `resume_pending()` until no `pending_response` remains, or drain all available lines before sending a new command.
- **Regression test:** Scripted peer test where two delayed responses are queued; assert the channel remains synchronized after the next request.

---

### F-08: ApricotDisplay.java drain thread dies on first conversion error

- **Severity:** High
- **Confidence:** High
- **Location:** `src-tauri/android-tools/ApricotDisplay.java:159-167` (`drainImages` catch block)
- **Evidence:** `drainImages()` runs in a daemon thread ("apricot-image-reader"). It acquires images in a loop and converts them via `toRgba()`. If `toRgba()` throws (e.g. unexpected pixel stride, buffer underrun, `IllegalStateException` at line 85), the catch block at line 159 sets `drainError` and returns (line 167), terminating the drain thread. No further images are acquired, `latestFrame` is never updated, and `notifyAll()` is called once so waiting consumers wake up and see `drainError != null`. All subsequent `latest()` and `capture()` calls return "ERROR ImageReader: <drainError>".
- **Reproducible failure path:** The ImageReader produces a frame with an unexpected pixel stride or buffer geometry. `toRgba()` throws. The drain thread dies. All display operations fail permanently until the display is restarted.
- **Classification:** Root cause of permanent display failure after a single bad frame.
- **Minimal fix:** In the catch block, log the error, close the image, and `continue` the loop instead of returning. Only set `drainError` and exit on unrecoverable errors (e.g. `RuntimeException` from `acquireLatestImage` itself).
- **Regression test:** Unit test `toRgba()` with a malformed plane (pixelStride < 4) — assert it throws; then integration-level test with a scripted drain loop that injects a throwing conversion and asserts the loop continues and subsequent frames are still converted.

---

### F-09: Operation not permitted when pushing photos after WSA restart

- **Severity:** High
- **Confidence:** Medium
- **Location:** `src-tauri/src/commands/bridge.rs:360-373` (`remove_android_file`), `:777-815` (`clear_meitu_session_temp`), `:2927-2931` (directory creation in `open_photo_in_meitu`); `src-tauri/src/commands/meitu_worker.rs:231-310` (`ensure_profile`)
- **Evidence:** For worker index != 0, file operations use `worker::root()` which runs `su -c <script>` (line 104-106). `remove_android_file` uses `su -c rm -f -- <path>` for secondary workers (line 362). `clear_meitu_session_temp` uses `su -c` for non-zero users (line 807). Directory creation in `open_photo_in_meitu` uses `su -c mkdir -p ... && chown 1023:1023 ... && chmod 775 ...` (line 2928). After a WSA restart, the `su` binary may not be available, SELinux may restrict `chown`/`chmod`, or the secondary user's `/data/media/<user>` directory may not exist yet. These operations fail with "Operation not permitted" or "su: not found".
- **Reproducible failure path:** WSA restarts. `open_photo_in_meitu` pushes a photo for worker 1. `mkdir -p` via `su` fails because `su` is unavailable or the user profile isn't started. The push to `/data/media/1/Pictures/Apricot/` fails because the directory doesn't exist. Alternatively, `clear_meitu_session_temp` fails on `su -c find ... -exec rm -rf`, leaving session temp files that trigger the "unsaved images" restore dialog on next launch.
- **Classification:** Root cause of push/cleanup failures after WSA restart.
- **Minimal fix:** Add a fallback: if `su -c` fails with "Operation not permitted" or "su: not found", retry as a plain `adb shell` command (works for user 0 and world-writable paths). For `clear_meitu_session_temp`, validate `su` availability before attempting and degrade gracefully (skip cleanup, log warning) rather than failing the whole session preparation.
- **Regression test:** Unit test `remove_android_file` and `clear_meitu_session_temp` with a mocked `run_command` that returns `su: not found`; assert the function falls back to plain shell or returns a graceful error rather than crashing.

---

### F-10: UiAutomation connect() can throw DeadObjectException / RemoteException

- **Severity:** Medium
- **Confidence:** High
- **Location:** `src-tauri/android-tools/ApricotHierarchy.java:62-66` (`main`, `connect` call), `:90-97` (`finally` block)
- **Evidence:** `ApricotHierarchy` accesses `android.app.UiAutomation` via reflection. `call(automation, "connect")` at line 66 can throw `DeadObjectException` or `RemoteException` if the UiAutomation system service is dead or unresponsive. The `finally` block (line 90) calls `disconnect()` only if `automation != null` (line 92), and `quitSafely()` on the thread (line 96). If `connect()` throws, `automation` is non-null (assigned at line 64) but the connection never succeeded; `disconnect()` on a failed connection may itself throw, but that is caught by the outer try/catch at line 86-89 which logs and re-throws. The Rust side (`read_macro_editor_ui_for_target`, `bridge.rs:1807-1857`) treats any non-success as a fatal hierarchy error.
- **Reproducible failure path:** The Android accessibility/UiAutomation service is temporarily unavailable (e.g. during WSA resume). `ApricotHierarchy` crashes at `connect()`. `run_command` returns non-success. `read_macro_editor_ui_for_target` returns an error. `export_hierarchy` (line 2169) propagates it; for project scenarios `android_runtime_lost()` checks for "deadobjectexception" (line 100) and sets `PROJECT_RUNTIME_ERROR`, disabling all project operations until recovery.
- **Classification:** Root cause of hierarchy dump failures that cascade into project runtime loss.
- **Minimal fix:** Wrap `connect()` and `disconnect()` in separate try/catch blocks so a failed connect does not prevent `quitSafely()`, and return a distinct error code rather than crashing the process. On the Rust side, retry the hierarchy dump once with a short backoff before treating it as fatal.
- **Regression test:** Unit test `read_macro_editor_ui_for_target` with a mocked `run_command` that returns a non-success result containing "DeadObjectException"; assert `android_runtime_lost()` returns true and the error is propagated as project runtime loss.

---

### F-11: stop_meitu_on_exit() skips cleanup when locks are contended

- **Severity:** Medium
- **Confidence:** High
- **Location:** `src-tauri/src/commands/bridge.rs:817-855` (`stop_meitu_on_exit`)
- **Evidence:** `stop_meitu_on_exit()` uses `try_lock()` on `PROJECT_SYSTEM_OPERATION` (line 819) and `MEITU_OPERATION` (line 844). If either lock is held by an in-flight operation, it logs "skipped" and returns without stopping Meitu or cleaning up displays. This is called from `lib.rs:83` on `ExitRequested`. If the app is exiting while a Meitu operation is in progress (common during benchmark/export), Meitu is left running on the Android device, displays are not torn down, and ADB forwards are not removed.
- **Reproducible failure path:** User closes the app during an export. `stop_meitu_on_exit()` finds `MEITU_OPERATION` locked, skips cleanup. Meitu keeps running on Android, holding the virtual display and ImageReader. On next launch, stale session state may cause restore dialogs or display conflicts.
- **Classification:** Secondary symptom — resource leakage on exit, not a runtime crash cause.
- **Minimal fix:** Change `try_lock()` to a blocking `lock()` with a short timeout (e.g. 2 s) in `stop_meitu_on_exit()`, or fall back to stopping only the current worker's display without the global lock. Ensure cleanup is best-effort: log failures but do not block exit.
- **Regression test:** Unit test `stop_meitu_on_exit()` with `MEITU_OPERATION` held by another thread; assert it still attempts display cleanup within a bounded time rather than skipping entirely.

---

### F-12: Excessive preparation latency — sequential worker preparation

- **Severity:** Medium
- **Confidence:** High
- **Location:** `src-tauri/src/commands/bridge.rs:560-622` (`prepare_meitu_project_batch`), `:496-500` (`prepare_project_display`), `:464-494` (`prepare_project_session`)
- **Evidence:** `prepare_meitu_project_batch` prepares workers sequentially in three phases (profile, session cleanup, display). Each `prepare_project_session` calls `force_stop_meitu()` (line 481, stops Meitu for the user, 5 s timeout) and `clear_meitu_session_temp()` (line 485, up to 5 s). For N workers, this is N × (profile + stop + clear + display) serially. `ensure_adb_connected` (line 580) can take up to 45 s if WSA needs launching. Total preparation can exceed 2-3 minutes for multiple workers.
- **Reproducible failure path:** 8 project workers. Each worker's `prepare_project_session` takes ~10-15 s (stop + clear + display start). Total: 80-120 s just for session preparation, before any photo is opened. The benchmark harness times out.
- **Classification:** Secondary symptom — latency, not correctness. Root cause is sequential rather than parallel preparation.
- **Minimal fix:** Parallelize worker preparation where safe: profile creation and display start are per-worker and independent; only ADB connection and `ensure_meitu_resizable` are system-wide and must be serialized. Use `rayon` or `std::thread` scoped threads for per-worker phases, keeping `PROJECT_SYSTEM_OPERATION` write lock only for the system-wide steps.
- **Regression test:** Benchmark test measuring `prepare_meitu_project_batch` wall time with mocked fast ADB commands; assert it scales sub-linearly with worker count (e.g. 2 workers < 2× single worker time).

---

### F-13: Excessive preparation latency — editor readiness loop up to 30 s

- **Severity:** Medium
- **Confidence:** High
- **Location:** `src-tauri/src/commands/bridge.rs:3133-3517` (editor readiness loop in `open_photo_in_meitu`)
- **Evidence:** After launching the Meitu editor, the code polls `inspect_calibration_window()` every 250 ms for up to 30 s (line 3114-3115). Each iteration runs `dumpsys window windows` (capped at 5 s per call). The loop requires two consecutive stable frames, hierarchy `Ready`, and patch stability. On a cold WSA start, Meitu can take 10-20 s to initialize, consuming most of the 30 s budget. If the editor is slow, the loop exhausts the budget and returns "Редактор Meitu не готов за 30 с".
- **Reproducible failure path:** Cold Meitu launch. The editor window appears at ~15 s but the readiness loop needs two stable frames (another ~1-2 s) plus hierarchy checks. Total approaches 30 s. Any stall (GC, JIT, WSA scheduling) pushes it over the budget and the open fails.
- **Classification:** Secondary symptom — latency causing spurious open failures.
- **Minimal fix:** Extend the deadline to 45 s (matching the ADB connection budget) or make it configurable. Reduce the dumpsys poll interval to 100 ms once the editor window is observed (surface + frame present), since the expensive part is waiting for the window to appear, not for UI controls to stabilize.
- **Regression test:** Benchmark test with a mocked `inspect_calibration_window` that returns `EditorReady` after a simulated 15 s delay; assert the open completes within 30 s.

---

### F-14: Non-project paths do not set PROJECT_RUNTIME_ERROR on broken pipe

- **Severity:** Medium
- **Confidence:** Medium
- **Location:** `src-tauri/src/commands/bridge.rs:153-161` (`project_command_error`), `:94-107` (`android_runtime_lost`)
- **Evidence:** `project_command_error()` only calls `fail_project_runtime()` (which sets `PROJECT_RUNTIME_ERROR`) when the error matches `android_runtime_lost()` markers. However, this function is only called from project-scoped paths (`recover_meitu_project_open` line 693, `transition_previous_editor_to_home` line 1545, `save_project_scenario_photo` line 3784). Non-project paths (`open_photo_in_meitu` non-project, `apply_meitu_auto`, `save_meitu_photo` non-project) return errors directly without setting `PROJECT_RUNTIME_ERROR`. A "broken pipe" or "DeadObjectException" in a non-project path is not recorded as runtime loss, so subsequent operations proceed as if the Android runtime is healthy.
- **Reproducible failure path:** Non-project `open_photo_in_meitu` gets a "broken pipe" on `adb shell input`. The error is returned to the frontend. The next call proceeds, sends more input commands, and keeps failing because the underlying Android service is dead. No recovery (force stop, display restart) is triggered.
- **Classification:** Secondary symptom — delays recovery for non-project flows.
- **Minimal fix:** Call `project_command_error()` (or equivalent runtime-loss recording) in non-project command error paths as well, so `PROJECT_RUNTIME_ERROR` is set and recovery is triggered on the next command.
- **Regression test:** Unit test `project_command_error` with a "broken pipe" error; assert it returns the error with runtime-loss context. Integration test: non-project command fails with broken pipe; assert `check_project_runtime()` or equivalent reflects the loss on the next call.

---

### F-15: AndroidDisplay::Drop runs ADB commands that may fail silently if ADB is disconnected

- **Severity:** Low
- **Confidence:** Medium
- **Location:** `src-tauri/src/commands/meitu_display.rs:915-981` (`Drop for AndroidDisplay`)
- **Evidence:** `Drop` runs `self.command(&["forward", "--remove", ...])` (line 952) and `self.command(&["shell", "rm", "-f", ...])` (line 954). `command()` (line 903) calls `run_command` and ignores the result (`let _ =`). If ADB is already disconnected (device offline, WSA stopped), these commands fail but errors are silently ignored. More critically, `server.kill()` (line 948) and `server.wait()` (line 949) may block if the scrcpy server process is hung. Thread joins (line 956) may block if a thread is stuck in a blocking read.
- **Reproducible failure path:** WSA is stopped while a display is active. `AndroidDisplay` is dropped. `server.wait()` blocks because the scrcpy server is waiting on a dead socket. The drop hangs, delaying app exit or worker teardown.
- **Classification:** Secondary symptom — hang during cleanup, not a runtime crash.
- **Minimal fix:** Add timeouts to `server.wait()` (e.g. `wait_timeout`) and thread joins, or kill the server process tree more aggressively. Ignore ADB command errors in `Drop` (already done) but add a bounded wait for the server process.
- **Regression test:** Unit test `Drop` with a mocked server that never exits; assert `Drop` returns within a bounded time (e.g. 5 s) rather than hanging indefinitely.

---

## Resource ownership and lock ordering summary

| Resource | Owner | Lock | Potential contention |
|----------|-------|------|---------------------|
| ADB connection | Global | `ADB_INIT_LOCK` (Mutex) | Serializes all connections; F-01 |
| WSA launch | Global | `WSA_COMMAND_LOCK` (Mutex) | Acquired inside `ADB_INIT_LOCK`; consistent ordering, no deadlock |
| Meitu operation | Per-worker | `MEITU_OPERATION` / `SECONDARY_OPERATIONS` | Held during `ensure_adb_connected`; if another thread holds `ADB_INIT_LOCK` and needs `MEITU_OPERATION`, potential deadlock (not currently reachable) |
| System operation | Global | `PROJECT_SYSTEM_OPERATION` (RwLock) | `try_lock()` in `stop_meitu_on_exit` skips cleanup; F-11 |
| Project batch | Per-worker | `PROJECT_BATCHES[index]` (Mutex) | Contended during export confirmation and session prep |
| Preview | Global | `PREVIEW` (Mutex) | Contended between capture and preview polling |
| Display | Per-worker | `PROJECT_DISPLAYS[index]` / `DISPLAY` (Mutex) | `try_lock()` in `benchmark_preview_frame_sync` skips when busy (fixed in 4cbde2c) |
| Stay-awake | Global | `STAY_AWAKE` (Mutex) | Acquired in `keep_awake()` and `Drop`; nested with display lock |

**Lock ordering (consistent):** `ADB_INIT_LOCK` → `WSA_COMMAND_LOCK` (only in `launch_wsa_once`). `MEITU_OPERATION` → `PROJECT_SYSTEM_OPERATION` (in `stop_meitu`). No reverse ordering observed, so no lock-ordering deadlock. The main risk is lock *contention* (F-01, F-11), not deadlock.

---

## Readiness checks summary

| Check | Location | What it verifies | Gap |
|-------|----------|-----------------|-----|
| `wsa_running()` | `adb_connection.rs:532` | `WsaClient.exe` process exists | Not ADB port readiness; F-02 |
| `is_adb_device_ready()` | `adb_connection.rs:425` | `adb get-state` == "device" | Good |
| `android_services_ready()` | `adb_connection.rs:591` | `service check package; service check activity` | Good |
| `connected()` | `adb_connection.rs:553` | Android services ready | Calls `wait_for_android_services` |
| `check_project_transport()` | `bridge.rs:136` | `get-state` == "device" + runtime error clear | Good |
| `check_project_runtime()` | `bridge.rs:122` | `PROJECT_RUNTIME_ERROR` + `project_video_error` | Non-project paths don't set it; F-14 |

---

## Error propagation and cleanup summary

- **ADB command errors:** `run_command` returns `AdbCommandResult` with `success`, `exit_code`, `timed_out`. Callers use `describe_result()` for messages. Timeouts are classified as `CommandTimedOut`.
- **Display errors:** `AndroidDisplay::Drop` logs frame metadata and `drop_reason`. Errors during cleanup are ignored (`let _ =`).
- **Project runtime loss:** `PROJECT_RUNTIME_ERROR` is set by `fail_project_runtime()` when `android_runtime_lost()` matches. Once set, all project commands fail until `prepare_project_session` clears it (line 539).
- **Display cleanup on exit:** `stop_meitu_on_exit()` may skip cleanup if locks are contended (F-11).

---

## Recommended fix priority

1. **F-05** (capture/stats read_line poisoning) — High severity, directly causes unnecessary display recreation. Fix: route through `read_header()` with `pending_response`.
2. **F-01** (ADB_INIT_LOCK serialization) — High severity, blocks all workers during WSA cold start. Fix: per-worker lock or fast-fail on contention.
3. **F-08** (drain thread death) — High severity, permanent display failure after one bad frame. Fix: continue loop on conversion error.
4. **F-03** (launch_wsa_once no readiness wait) — Medium severity, 45 s wasted on cold WSA start. Fix: poll readiness after launch.
5. **F-09** (Operation not permitted after WSA restart) — High severity, breaks push/cleanup. Fix: su fallback to plain shell.
6. **F-12, F-13** (preparation latency) — Medium severity, benchmark timeouts. Fix: parallelize worker prep, extend readiness deadline.

---

## What was NOT verified

- No live WSA/ADB tests were executed (per constraint).
- No production code was modified.
- The `ApricotHierarchy.java` UiAutomation failure path (F-10) was not reproduced on a device; it is based on code inspection of the reflection-based service access.
- The `su` unavailability after WSA restart (F-09) was not tested on a device; it is based on the code paths using `worker::root()` / `su -c`.
- Lock-ordering deadlock was not observed; the analysis is static inspection of lock acquisition sites.
