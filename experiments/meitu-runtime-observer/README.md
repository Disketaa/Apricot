# Meitu runtime observer: feasibility report

**Initial environment preflight failed.** This does not establish that Frida is incompatible with Meitu, WSA, or Houdini.

- Base: `0069c5f51a21245ba801523aa026e0bb7659f808` (current main at preflight). Review: Astra 6.2 High, read-only.
- No Apricot rebuild, compilation, restart, source change, or new debug port. No changes to WSA configuration, network rules, or the Meitu APK.
- ADB briefly listed WSA as a device, then repeatedly returned `device offline`; it subsequently listed no Android transport. One attempt to start the repository's existing WSA client executable failed. Windows System, Application Popup event 26, reported missing `gfxstream_backend.dll`. This describes that executable's launch, not the health of the installed WSA package. No second start, DLL copy, or repair was attempted.
- Frida CLI and JADX were not visible on the Windows PATH. Android Perfetto and Frida server presence and the Meitu process ABI were not verified because the transport was unavailable. No instrumentation process or observer file was installed.
- Measured Meitu events, timings and JPEGs: **none**. The requested 1-worker, 1-photo cycle did not start. No claim about runtime semantics, export correctness, or speed.
- Scope of this commit: documentation only. Production source added: 0 lines. Runtime observer added: 0 lines.

## Smallest next check on a healthy WSA

1. Confirm ADB says `device` and both `package` and `activity` services respond. Reuse an already running Apricot binary and its normal Benchmark UI. Do not relaunch the repository copy of the WSA client.
2. Take a short, app-scoped logcat capture around Benchmark → Templates → Apply and save, one worker, one bundled input, profile 0, template “Молочный тон”. Verify the actual mode: use template application, not inspection or recorded macro replay. Use no screenshots or app logs containing unrelated user data in this repository.
3. Before comparing guest and host timestamps, measure their clock offset. Separate Activity resume / first display, exact-card Applied, stable photo ROI, and export confirmation. Resume / first display is not editor-ready; generic Android drawing is not template completion. If no Meitu-specific processing completion event can be linked to the template and verified visually, keep it unconfirmed.
4. If passive sources lack an event, assess a supported, bounded instrumented session separately. No bypasses, APK changes, or weakening of export checks. A successful attach alone is still not MVP PASS.

Sources: [template marker and ROI](https://github.com/Disketaa/Apricot/blob/0069c5f51a21245ba801523aa026e0bb7659f808/src-tauri/src/commands/meitu_template_probe.rs#L650-L709), [export and confirmation](https://github.com/Disketaa/Apricot/blob/0069c5f51a21245ba801523aa026e0bb7659f808/src/features/benchmark/runBenchmark.ts#L532-L570), [Android startup semantics](https://developer.android.com/topic/performance/vitals/launch-time), [Perfetto ATrace sources](https://perfetto.dev/docs/data-sources/atrace).

## Follow-up: stock logcat validated; MVP PARTIAL

**Without rebuilding Apricot:** `observer.js` passed the Node syntax check; running the PowerShell launcher in Logcat mode against the connected WSA produced actual Meitu framework events. Logcat is a bounded read-only snapshot and fails closed on an offline transport or timeout. No scripts or binaries were installed in Android.

```powershell
.\run.ps1 -Mode Logcat
```

Actual **home-screen** cold launch, profile 0, same activity token and Meitu PID 2960:

| Signal | Android epoch seconds | From process start |
| --- | ---: | ---: |
| `am_proc_start` | 1797857413.209 | 0.000 s |
| `wm_on_create_called` | 1797857415.751 | 2.542 s |
| `wm_on_resume_called` | 1797857415.939 | 2.730 s |
| `wm_activity_launch_time` event delivered | 1797857416.414 | 3.205 s |

Last row is the delivery of the framework first-display event, not an independently observed frame time. Home-screen events cannot identify editor-ready or template-complete. A later WSA boot and PID change were observed. No full photo cycle or JPEG verification yet.

`-Mode Frida` requires an existing authorized Frida transport with exactly one already-running user-0 Meitu main PID. It observes framework `onResume` / `onPause`, preserves original arguments and results, caps output, and attempts to remove hooks at two minutes. Use `stopMeituObserver()` before detaching and verify `unhooked`. No app-private methods, generated Android classes, APK patching, or bypass. **Not run:** no compatible Frida connection was available. Houdini compatibility is unverified. Apricot normally force-stops Meitu during benchmark preparation, so a pre-existing Frida PID is not evidence from the benchmark. Use Logcat across that PID boundary; if later attaching Frida, use the new exact PID and mark earlier events unavailable.

Next: one normal template-application cycle on the existing executable. Align guest and host clocks; confirm exact template, stable photo ROI and correct decodable JPEG independently. Do not equate any activity or generic render event with template completion. Zero lines added to Apricot production source.

## One-photo stock control: run-mxx9zal1

**Final result: PARTIAL.** One worker, profile 0, display 2, one bundled input, “Молочный тон”, existing Apricot executable (reported build base `68b7df8ba703`; working-tree qualification retained). The user started the normal benchmark; the observer read Android events after it. No build, restart, Frida attachment, or second run.

| Android framework event, Meitu PID 3329 | Guest epoch seconds | From Meitu process start |
| --- | ---: | ---: |
| `am_proc_start` | 1797857591.368 | 0.000 s |
| Launcher `wm_on_create_called` | 1797857594.014 | 2.646 s |
| Launcher `wm_on_resume_called` | 1797857594.257 | 2.889 s |
| Launcher `wm_activity_launch_time` | 1797857594.951 | 3.583 s |
| Editor `IMGMainActivity` `wm_activity_launch_time` | 1797857598.832 | 7.464 s |
| `am_kill` with stop reason, after export in the run | 1797857641.554 | 50.186 s |

The editor record has Android's launch-duration field **1197 ms**; neither this nor the guest timestamp is proof of correct-photo/editor readiness. The app clock and guest clock were not aligned tightly enough in this boot to infer visual-to-marker latency. Do not mix the separate home-screen launch above with this control.

| Apricot report, host monotonic durations | Value |
| --- | ---: |
| Cold opening / nested readiness | 23.202 s / 17.085 s |
| Template application | 19.629 s |
| Applied-card marker / final ROI settle | 11.237 s / 0.476 s |
| Save/transfer/store / confirmation | 6.338 s / 0.009 s |
| End-to-end | 72.41 s |

Apricot reported 1/1 saved, exact template marker, ROI delta 10.29, zero recovery/warnings, and cleanup 2/2. Windows last-write UTC for the output was 12:54:01.094 (separate host clock). Direct local decode: JPEG 1919 × 2560. Versus the previously validated run-mxx434ou job 1, 854 of 4,912,640 decoded RGB pixels differ (0.0174%); maximum channel difference 4/255, mean absolute channel difference 0.000137 on the 0–255 scale. This is a match within small pixel differences, not pixel-exact equality. No images or raw user logs were published.

No Meitu-specific template computation start/end was established: the captured Android timeline proves the editor displayed, but the only positive template signal came from existing Apricot card/ROI checks. Frida was not connected; ABI translation compatibility and app-internal events remain unverified. These results do not justify skipping hierarchy, visual waits, or export checks, and do not show production speedup. No second run was requested.

## Frida-only follow-up: blocked before attachment

ADB and stock Meitu were reachable. Guest native ABI was `x86_64`; Meitu's package primary ABI was `arm64-v8a` with no `DEBUGGABLE` flag. SELinux reported `Enforcing`. No `frida-server` executable was reported on PATH, no standard server PID was reported, and no existing authorized Frida endpoint was identified. The Windows Frida CLI was not installed.

Matched prebuilt artifacts exist: [Frida 17.32.1 for Windows x64](https://pypi.org/project/frida/17.32.1/), [Frida Tools 14.13.2](https://pypi.org/project/frida-tools/14.13.2/), and [Frida Server 17.32.1 for Android x86_64](https://github.com/frida/frida/releases/expanded_assets/17.32.1). Compatibility with the translated Android application is not established by matching these versions.

The published [Android server startup](https://github.com/frida/frida-core/blob/17.32.1/server/server-glue.c#L50-L60) invokes a [live SELinux policy modification](https://github.com/frida/frida-core/blob/17.32.1/lib/selinux/patch.c#L144-L160) before attachment. This conflicts with preserving protections on the working WSA. The server and client were not installed, no SELinux change was attempted, and there was no attachment, class enumeration, method hook, new benchmark, or rebuild. **The Meitu-internal event hypothesis remains untested**, not disproved. The system-event result from the prior control is unchanged.

## Static APK check and isolated test lane

**Concrete candidate, not an observed completion event.** Static scope: installed Meitu 12.26.3 base APK, SHA-256 `e9ba568067c8b68c106da78fa681956c31c47cd625e0793826e11302ae3358b9`. Indexed public class/method metadata then used checksum-pinned [JADX 1.5.7](https://github.com/skylot/jadx/releases/expanded_assets/v1.5.7) single-class mode on `classes18.dex`. No app launch, paid-feature operation, protection analysis, app data extraction, or full decompilation export. One candidate type was only a DEX reference, not resolved in the selected DEX, and was not used as evidence.

- The actual photo activity observed in the earlier run, `com.meitu.mtxx.img.IMGMainActivity`, is defined in this DEX. `BeautyMineTemplateFragment` is the candidate for the personal-template UI and has its own progress update path. Similar poster and AI-retouch callbacks were rejected as unrelated.
- `ToolMainViewImpl$updateApplyTemplateProgress$1` observes `LiveData<ApplyState>` and calls the app's logging wrapper with tag `ToolMainView`, a state name and a code. `ApplyState$State` separates INIT, PREPARE, PREPARED, APPLY, ERROR, CANCEL and SUCCESS. The observer's dispatch table maps ERROR, CANCEL and SUCCESS to distinct cases; SUCCESS and CANCEL share a cleanup/dispatch block that detaches the observer, hides the progress UI and passes on the result. Progress dismissal alone is therefore ambiguous.
- The APK contains `APPLY_STATE_CODE__SUCCESS` and `APPLY_STATE_CODE__SUCCESS_WITH_LAYER_DISCARD`; do not treat the latter as equivalent to an intact template. The state and code are plausible application-operation boundaries, not proof the final frame presented. The precise relation to the “Молочный тон” card, rendering and export is still unverified. Template models expose effect JSON in memory; no persistent on-disk database, record, or user ID mapping was verified.
- A bounded read of the currently available Android buffer, filtered to the exact app log tag and state format above, returned zero state lines. This is not a test of the earlier run's lost buffer or evidence that release logging always emits these lines. A positive row must be tied to the same process, test interval and input, and compared to stable expected pixels and JPEG.

**Separate lab lane:** only the existing WSA ADB device was online. No installed local Android Emulator or configured AVD was found at standard or PATH locations. The recommended first lab for the stock app is a separate ARM64 phone with the normal distribution, a synthetic JPEG, and a disposable preset, without transferring WSA data or credentials. This validates app behavior, not x86 translation or WSA timings. On a suitable host, a Google Play x86-64 API 33 AVD is a fallback, but the currently observed PC is below the published Windows CPU/VRAM minimum for Studio + Emulator; ARM translation behavior also need not match WSA. The stock package is not debuggable, and a separate device does not grant attach permission: for method-level observation use a vendor-authorized debug/instrumented build or compatible endpoint that is already supported. No second VM or device was started, no Frida server setup, and no security or network changes. [Google Emulator requirements](https://developer.android.com/studio/install#windows) · [AVDs](https://developer.android.com/studio/run/managing-avds) · [Supported Android debugging](https://developer.android.com/studio/debug).

Removed the isolated host scratch (428 MB) including the APK, tools and decompiled classes. No raw APK, app source, user data or production code was committed.

## Targeted ApplyState runtime test: run-mxxarciz

**Negative for the tested Logcat signal.** One worker, one bundled test JPEG, profile 0, display 2, “Молочный тон”, ordinary template application and export on the unchanged executable (reported base `68b7df8ba703`, working-tree qualification retained). No retry, rebuild, Frida, APK edit, security change, or new emulator.

The exact `ToolMainView:V *:S` tag stream started at host UTC 13:15:00.427. The `--pid=5756` stream started at host UTC 13:15:17.987, before the editor first-display event and well before template application; the simultaneous host probe reported guest epoch 1797858917.642250200. The same Android boot records profile-0 PID 5756 process start at guest epoch 1797858916.836, first display of `IMGMainActivity` at 1797858920.630 and normal scoped process stop at 1797858964.167. Both live streams closed at host UTC 13:17:32, with **zero** matching tag lines. A separate exact-PID buffer read immediately after export also returned zero tag lines. No `ApplyState`, `SUCCESS` or status code was observable in this run.

| Point | Evidence |
| --- | --- |
| Template tap | Exact wall-time not recorded. Apricot began waiting on the marker after its tap command returned. |
| Applied marker | Confirmed after 11.602 s of marker waiting. This is Apricot's selected-card observation, not an internal Meitu transition. |
| Loader disappearance | No independently timestamped observation captured. |
| Ready preview | Apricot confirmed fresh changed/stable ROI over 0.444 s after marker confirmation; ROI delta 10.29. First actually ready frame could have been earlier. |
| Saved JPEG | File last-write host UTC 13:16:03.671. Apricot save/transfer/store 6.461 s, confirmation 0.010 s. |
| End-to-end | 85.58 s, 1/1 saved, no recovery, warnings, failures or pending cleanup. |

Both this output and the previously validated run-mxx9zal1 output were decoded locally at 1919 × 2560. **All 4,912,640 decoded RGB pixels match exactly.** The JPEG files are not byte-identical. No photos or raw user logs were published.

The static state machine still exists, but this release did not expose a usable signal through the tested logging path in this attempt. That does not establish that the internal state is absent or never emitted. No change to hierarchy, visual waits, or Save is justified by this result. The experiment stopped after this single run.
