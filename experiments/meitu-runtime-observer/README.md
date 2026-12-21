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
