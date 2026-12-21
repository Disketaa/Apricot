param(
  [ValidateSet('Logcat', 'Frida')][string]$Mode = 'Logcat',
  [string]$Adb = 'C:\Projects\Photoes\platform-tools\adb.exe',
  [string]$Device = '127.0.0.1:58526'
)
$ErrorActionPreference = 'Stop'
if ($Device -notmatch '^127\.0\.0\.1:[0-9]{1,5}$') { throw 'Expected the local WSA ADB device.' }
$node = Get-Command node.exe -CommandType Application | Select-Object -First 1
$adbExe = Get-Item -LiteralPath $Adb
if ($adbExe.Name -ne 'adb.exe') { throw 'Expected adb.exe.' }

# Bound each ADB call independently; an offline transition must not hang logcat.
$bounded = @'
const {spawnSync} = require("node:child_process");
const [exe, ...args] = process.argv.slice(2);
const r = spawnSync(exe, args, {encoding:"utf8", timeout:4500, windowsHide:true});
if (r.error || r.status !== 0) { console.error(r.error?.code || "ADB command failed"); process.exit(1); }
const log = args.includes("logcat");
for (const line of r.stdout.split(/\r?\n/)) {
  if (!log || /\bcom\.mt\.mtxx\.mtxx\b/.test(line)) console.log(line);
}
'@
function Invoke-ObserverAdb {
  $bounded | & $node.Source - $adbExe.FullName '-s' $Device @args
  if ($LASTEXITCODE -ne 0) { throw 'ADB offline or timed out; no automatic reconnect.' }
}

if ((Invoke-ObserverAdb get-state | Select-Object -First 1) -ne 'device') {
  throw 'WSA is not ready.'
}
if ($Mode -eq 'Logcat') {
  Invoke-ObserverAdb logcat -b events -d -t 800 -v epoch -s wm_on_create_called:I wm_on_resume_called:I wm_activity_launch_time:I am_activity_launch_time:I am_proc_start:I am_proc_died:I am_crash:I am_anr:I
  return
}

$frida = Get-Command frida.exe -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
if (-not $frida) { throw 'Frida CLI not available; no installation attempted.' }
$match = @(Invoke-ObserverAdb shell ps -A -o USER,PID,NAME | Where-Object { $_ -match '^u0_a[0-9]+\s+[0-9]+\s+com\.mt\.mtxx\.mtxx\s*$' })
if ($match.Count -ne 1) { throw 'Expected exactly one running Meitu main process in Android user 0.' }
$meituProcessId = ($match[0] -split '\s+')[1]
$observer = Join-Path $PSScriptRoot 'observer.js'
if (-not (Test-Path -LiteralPath $observer -PathType Leaf)) { throw 'observer.js missing.' }
# Interactive existing transport only. No server install, spawning, or retries.
& $frida.Source -D $Device -p $meituProcessId -l $observer
if ($LASTEXITCODE -ne 0) { throw 'Frida did not finish normally.' }
