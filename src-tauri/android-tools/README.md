The bundled scrcpy server is from the Windows x64 scrcpy 5.1 release.
Upstream source and protocol: https://github.com/Genymobile/scrcpy/tree/v5.1
Server SHA-256: 7adb82c9634e015df3b34d7eef44a2a0fde4cd2a5d302a886e438e47f15c1739

Apricot embeds the server and the hierarchy/display helpers. OpenH264 is linked
from source by Cargo. The bundled license files cover both upstream components.

ApricotHierarchy's `serve` mode uses one binary-safe, non-PTY ADB shell
for a display session. It emits `READY`, then handles one scoped `DUMP`
at a time. Each `RESULT` header ends with LF and is followed by the
declared number of UTF-8 bytes (no separator). The VM and handler thread
are reused; each request registers its own UiAutomation and releases it
before its response so other display sessions can acquire it.

To rebuild the bundled helpers with JDK and D8 8.3.37, run from
`src-tauri` in PowerShell. Use a fresh output directory so the class list
contains all generated nested classes and no stale or test classes:

```powershell
$classes = New-Item -ItemType Directory -Path (Join-Path $env:TEMP ("apricot-classes-" + [guid]::NewGuid()))
javac --release 8 -d $classes.FullName android-tools/ApricotHierarchy.java android-tools/ApricotDisplay.java
if ($LASTEXITCODE -ne 0) { throw 'javac failed' }
$inputs = @(Get-ChildItem -LiteralPath $classes.FullName -Recurse -Filter *.class | ForEach-Object FullName)
java -cp "$env:TEMP\r8-8.3.37.jar" com.android.tools.r8.D8 --min-api 33 --output resources/scrcpy/apricot-ui.jar $inputs
if ($LASTEXITCODE -ne 0) { throw 'D8 failed' }
```
