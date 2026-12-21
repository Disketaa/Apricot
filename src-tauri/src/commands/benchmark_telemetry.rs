// Lightweight benchmark telemetry: once-per-second sampling of Windows system
// counters through kernel32/psapi (no subprocess polling, no WMI loops, no
// disk writes). One shared sampler serves an entire benchmark run.
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::Serialize;

const SAMPLE_INTERVAL: Duration = Duration::from_secs(1);

#[cfg(windows)]
mod windows_counters {
    use std::collections::HashSet;
    use std::ffi::c_void;

    // Native process identifiers for WSA: the app host process and the WSA VM
    // process. Exact matches only (the ".exe" suffix is stripped before
    // comparing), so unrelated Vmmem instances (WSL/Hyper-V) and helper
    // processes (WsaService, WSACrashUploader) are never attributed to WSA.
    // The VM process appears in snapshots as "vmmemWSA[.exe]".
    const WSA_HOST_PROCESS: &str = "wsaclient";
    const WSA_VM_PROCESS: &str = "vmmemwsa";

    type Handle = *mut c_void;
    type Dword = u32;
    type Word = u16;

    pub const PROCESS_QUERY_LIMITED_INFORMATION: Dword = 0x1000;
    pub const INVALID_HANDLE_VALUE: Handle = -1isize as Handle;
    pub const TH32CS_SNAPPROCESS: Dword = 0x2;

    #[repr(C)]
    #[derive(Default)]
    struct FileTime {
        low: Dword,
        high: Dword,
    }

    impl FileTime {
        fn as_u64(&self) -> u64 {
            (self.high as u64) << 32 | self.low as u64
        }
    }

    #[repr(C)]
    struct ProcessMemoryCounters {
        cb: Dword,
        page_fault_count: Dword,
        peak_working_set_size: usize,
        working_set_size: usize,
        quota_peak_paged_pool_usage: usize,
        quota_paged_pool_usage: usize,
        quota_peak_non_paged_pool_usage: usize,
        quota_non_paged_pool_usage: usize,
        pagefile_usage: usize,
        peak_pagefile_usage: usize,
    }

    #[repr(C)]
    struct ProcessEntry32W {
        size: Dword,
        usage: Dword,
        process_id: Dword,
        default_heap_id: usize,
        module_id: Dword,
        threads: Dword,
        parent_process_id: Dword,
        priority_base: i32,
        flags: Dword,
        exe_file: [Word; 260],
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetSystemTimes(idle: *mut FileTime, kernel: *mut FileTime, user: *mut FileTime) -> i32;
        fn GetProcessTimes(
            process: Handle,
            creation: *mut FileTime,
            exit: *mut FileTime,
            kernel: *mut FileTime,
            user: *mut FileTime,
        ) -> i32;
        fn OpenProcess(access: Dword, inherit: i32, pid: Dword) -> Handle;
        fn CloseHandle(handle: Handle) -> i32;
        fn CreateToolhelp32Snapshot(flags: Dword, pid: Dword) -> Handle;
        fn Process32FirstW(snapshot: Handle, entry: *mut ProcessEntry32W) -> i32;
        fn Process32NextW(snapshot: Handle, entry: *mut ProcessEntry32W) -> i32;
    }

    #[link(name = "psapi")]
    unsafe extern "system" {
        fn GetProcessMemoryInfo(
            process: Handle,
            counters: *mut ProcessMemoryCounters,
            size: Dword,
        ) -> i32;
    }

    fn now_file_times() -> (u64, u64, u64) {
        let (mut idle, mut kernel, mut user) = (
            FileTime::default(),
            FileTime::default(),
            FileTime::default(),
        );
        // Returns 0 only on unsupported platforms; Windows always supports it.
        unsafe { GetSystemTimes(&mut idle, &mut kernel, &mut user) };
        (idle.as_u64(), kernel.as_u64(), user.as_u64())
    }

    pub struct SystemCpuTimes {
        pub idle: u64,
        pub kernel: u64,
        pub user: u64,
    }

    pub fn system_cpu_times() -> SystemCpuTimes {
        let (idle, kernel, user) = now_file_times();
        SystemCpuTimes { idle, kernel, user }
    }

    impl SystemCpuTimes {
        // Busy share of all logical processors over the interval, 0-100,
        // matching Windows Task Manager's total CPU methodology: kernel time
        // already includes idle, so busy = (kernel - idle) + user.
        pub fn busy_percent_since(&self, previous: &SystemCpuTimes) -> Option<f64> {
            let idle = self.idle.saturating_sub(previous.idle);
            let kernel = self.kernel.saturating_sub(previous.kernel);
            let user = self.user.saturating_sub(previous.user);
            let total = kernel.saturating_add(user);
            if total == 0 {
                return None;
            }
            let busy = total.saturating_sub(idle);
            Some((busy as f64 / total as f64 * 100.0).clamp(0.0, 100.0))
        }
    }

    #[derive(Clone, Copy)]
    pub struct ProcessCpuTimes {
        pub kernel: u64,
        pub user: u64,
    }

    impl ProcessCpuTimes {
        // CPU ticks accumulated between `previous` (older) and `self` (newer).
        // Counter resets (newer < older) degrade to 0 instead of wrapping.
        pub fn cpu_since(&self, previous: &ProcessCpuTimes) -> u64 {
            self.kernel
                .saturating_sub(previous.kernel)
                .saturating_add(self.user.saturating_sub(previous.user))
        }
    }

    fn process_cpu_times(handle: Handle) -> Option<ProcessCpuTimes> {
        let (mut creation, mut exit, mut kernel, mut user) = (
            FileTime::default(),
            FileTime::default(),
            FileTime::default(),
            FileTime::default(),
        );
        let ok =
            unsafe { GetProcessTimes(handle, &mut creation, &mut exit, &mut kernel, &mut user) };
        if ok == 0 {
            return None;
        }
        Some(ProcessCpuTimes {
            kernel: kernel.as_u64(),
            user: user.as_u64(),
        })
    }

    fn process_working_set(handle: Handle) -> Option<u64> {
        let mut counters = ProcessMemoryCounters {
            cb: std::mem::size_of::<ProcessMemoryCounters>() as Dword,
            page_fault_count: 0,
            peak_working_set_size: 0,
            working_set_size: 0,
            quota_peak_paged_pool_usage: 0,
            quota_paged_pool_usage: 0,
            quota_peak_non_paged_pool_usage: 0,
            quota_non_paged_pool_usage: 0,
            pagefile_usage: 0,
            peak_pagefile_usage: 0,
        };
        let ok = unsafe { GetProcessMemoryInfo(handle, &mut counters, counters.cb) };
        if ok == 0 {
            return None;
        }
        Some(counters.working_set_size as u64)
    }

    fn with_process(pid: Dword, action: impl FnOnce(Handle) -> Option<u64>) -> Option<u64> {
        let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if handle.is_null() {
            return None;
        }
        let result = action(handle);
        unsafe { CloseHandle(handle) };
        result
    }

    fn exe_file_name(entry: &ProcessEntry32W) -> String {
        let len = entry
            .exe_file
            .iter()
            .position(|character| *character == 0)
            .unwrap_or(entry.exe_file.len());
        String::from_utf16_lossy(&entry.exe_file[..len]).to_ascii_lowercase()
    }

    fn process_ids() -> Vec<(Dword, String)> {
        let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
        if snapshot == INVALID_HANDLE_VALUE || snapshot.is_null() {
            return Vec::new();
        }
        let mut entries = Vec::new();
        let mut entry = ProcessEntry32W {
            size: std::mem::size_of::<ProcessEntry32W>() as Dword,
            usage: 0,
            process_id: 0,
            default_heap_id: 0,
            module_id: 0,
            threads: 0,
            parent_process_id: 0,
            priority_base: 0,
            flags: 0,
            exe_file: [0; 260],
        };
        let mut ok = unsafe { Process32FirstW(snapshot, &mut entry) };
        while ok != 0 {
            if entry.process_id != 0 {
                entries.push((entry.process_id, exe_file_name(&entry)));
            }
            ok = unsafe { Process32NextW(snapshot, &mut entry) };
        }
        unsafe { CloseHandle(snapshot) };
        entries
    }

    // One snapshot per tick: pids of the WSA host and VM processes by exact
    // exe name and this process's own id. The VM is tracked separately so
    // missing attribution can be reported instead of silently undercounting.
    pub struct ProcessSnapshot {
        pub wsa_host_pids: Vec<Dword>,
        pub wsa_vm_pids: Vec<Dword>,
        pub own_pid: Dword,
    }

    pub fn process_snapshot(own_pid: Dword) -> ProcessSnapshot {
        let mut wsa_host_pids = Vec::new();
        let mut wsa_vm_pids = Vec::new();
        let mut seen = HashSet::new();
        for (pid, name) in process_ids() {
            // Snapshot names keep the ".exe" suffix for regular images; strip
            // it so "vmmemWSA" (no suffix on some builds) also matches.
            let base = name.trim_end_matches(".exe");
            if !seen.insert(pid) {
                continue;
            }
            if base == WSA_HOST_PROCESS {
                wsa_host_pids.push(pid);
            } else if base == WSA_VM_PROCESS {
                wsa_vm_pids.push(pid);
            }
        }
        ProcessSnapshot {
            wsa_host_pids,
            wsa_vm_pids,
            own_pid,
        }
    }

    pub struct ProcessSample {
        pub cpu_times: Option<ProcessCpuTimes>,
        pub working_set_bytes: Option<u64>,
    }

    pub fn read_process(pid: Dword) -> ProcessSample {
        let mut sample = ProcessSample {
            cpu_times: None,
            working_set_bytes: None,
        };
        with_process(pid, |handle| {
            sample.cpu_times = process_cpu_times(handle);
            sample.working_set_bytes = process_working_set(handle);
            Some(0)
        });
        sample
    }
}

#[cfg(windows)]
fn own_pid() -> u32 {
    unsafe extern "system" {
        fn GetCurrentProcessId() -> u32;
    }
    unsafe { GetCurrentProcessId() }
}

#[cfg(not(windows))]
mod windows_counters {
    // Non-Windows builds keep the same shapes so the crate compiles; the
    // sampler records no samples there.
    #[allow(dead_code)]
    pub struct SystemCpuTimes;

    #[allow(dead_code)]
    pub fn system_cpu_times() -> SystemCpuTimes {
        SystemCpuTimes
    }

    impl SystemCpuTimes {
        pub fn busy_percent_since(&self, _previous: &SystemCpuTimes) -> Option<f64> {
            None
        }
    }

    pub struct ProcessSnapshot;

    #[allow(dead_code)]
    pub fn process_snapshot(_own_pid: u32) -> ProcessSnapshot {
        ProcessSnapshot
    }

    #[allow(dead_code)]
    pub struct ProcessSample;

    #[allow(dead_code)]
    pub fn read_process(_pid: u32) -> ProcessSample {
        ProcessSample
    }

    #[allow(dead_code)]
    pub struct ProcessCpuTimes;

    impl ProcessCpuTimes {
        #[allow(dead_code)]
        pub fn cpu_since(&self, _previous: &ProcessCpuTimes) -> u64 {
            0
        }
    }
}

#[cfg(not(windows))]
fn own_pid() -> u32 {
    0
}

// Pure aggregation helpers, unit-tested below.

// Normalizes a per-logical-processor busy ratio (1.0 = one full processor)
// to the 0-100% total-CPU scale used by Windows Task Manager.
fn normalize_process_cpu(per_core_ratio: f64, logical_processors: f64) -> f64 {
    if logical_processors <= 0.0 {
        return 0.0;
    }
    ((per_core_ratio / logical_processors) * 100.0).clamp(0.0, 100.0)
}

#[derive(Clone, Default)]
struct MetricAggregate {
    sum: f64,
    peak: f64,
    count: u64,
}

impl MetricAggregate {
    fn push(&mut self, value: f64) {
        self.sum += value;
        self.peak = self.peak.max(value);
        self.count += 1;
    }

    fn average(&self) -> f64 {
        if self.count == 0 {
            0.0
        } else {
            self.sum / self.count as f64
        }
    }
}

#[derive(Clone, Default)]
struct Aggregates {
    total_cpu: MetricAggregate,
    wsa_cpu: MetricAggregate,
    apricot_cpu: MetricAggregate,
    wsa_memory_mb: MetricAggregate,
    // VM-only memory; None while the VM process was never observed.
    wsa_vm_memory_mb: MetricAggregate,
    wsa_vm_detected: bool,
    samples: u64,
}

fn photos_per_minute(exported_photos: u32, duration_seconds: f64) -> f64 {
    if duration_seconds <= 0.0 {
        return 0.0;
    }
    exported_photos as f64 * 60.0 / duration_seconds
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct BenchmarkTelemetry {
    pub elapsed_seconds: f64,
    pub samples: u64,
    pub total_cpu_percent: f64,
    pub wsa_cpu_percent: f64,
    pub apricot_cpu_percent: f64,
    pub wsa_memory_mb: f64,
    pub total_cpu_avg: f64,
    pub total_cpu_peak: f64,
    pub wsa_cpu_avg: f64,
    pub wsa_cpu_peak: f64,
    pub apricot_cpu_avg: f64,
    pub apricot_cpu_peak: f64,
    pub wsa_memory_avg_mb: f64,
    pub wsa_memory_peak_mb: f64,
    // Memory of the WSA VM process (vmmemWSA) alone; None when attribution
    // was unavailable for the whole run, so totals are not misleading.
    pub wsa_vm_memory_avg_mb: Option<f64>,
    pub wsa_vm_memory_peak_mb: Option<f64>,
    pub wsa_vm_detected: bool,
    // Aggregated device-side counters, sampled once at stop; None when no
    // project display was active for the run.
    pub display_acquired_frames: Option<u64>,
    pub display_converted_frames: Option<u64>,
    pub display_conversion_seconds: Option<f64>,
    pub workers: u32,
    pub monitoring: bool,
    pub completed_exports: u32,
    pub photos_per_minute: f64,
}

struct Sampler {
    aggregates: Mutex<Aggregates>,
    started: Instant,
    workers: u32,
    monitoring: bool,
    stop: Mutex<bool>,
}

impl Sampler {
    fn report(
        &self,
        completed_exports: u32,
        display_counters: Option<super::meitu_display::DisplayCounters>,
    ) -> BenchmarkTelemetry {
        let aggregates = self
            .aggregates
            .lock()
            .map(|a| a.clone())
            .unwrap_or_default();
        let elapsed_seconds = self.started.elapsed().as_secs_f64();
        BenchmarkTelemetry {
            elapsed_seconds,
            samples: aggregates.samples,
            total_cpu_percent: aggregates.total_cpu.average(),
            wsa_cpu_percent: aggregates.wsa_cpu.average(),
            apricot_cpu_percent: aggregates.apricot_cpu.average(),
            wsa_memory_mb: aggregates.wsa_memory_mb.average(),
            total_cpu_avg: aggregates.total_cpu.average(),
            total_cpu_peak: aggregates.total_cpu.peak,
            wsa_cpu_avg: aggregates.wsa_cpu.average(),
            wsa_cpu_peak: aggregates.wsa_cpu.peak,
            apricot_cpu_avg: aggregates.apricot_cpu.average(),
            apricot_cpu_peak: aggregates.apricot_cpu.peak,
            wsa_memory_avg_mb: aggregates.wsa_memory_mb.average(),
            wsa_memory_peak_mb: aggregates.wsa_memory_mb.peak,
            wsa_vm_memory_avg_mb: aggregates
                .wsa_vm_detected
                .then_some(aggregates.wsa_vm_memory_mb.average()),
            wsa_vm_memory_peak_mb: aggregates
                .wsa_vm_detected
                .then_some(aggregates.wsa_vm_memory_mb.peak),
            wsa_vm_detected: aggregates.wsa_vm_detected,
            display_acquired_frames: display_counters.map(|c| c.acquired_frames),
            display_converted_frames: display_counters.map(|c| c.converted_frames),
            display_conversion_seconds: display_counters
                .map(|c| c.conversion_micros as f64 / 1_000_000.0),
            workers: self.workers,
            monitoring: self.monitoring,
            completed_exports,
            photos_per_minute: photos_per_minute(completed_exports, elapsed_seconds),
        }
    }

    fn sample_once(&self, previous: &mut SampleBaseline) {
        let mut aggregates = match self.aggregates.lock() {
            Ok(guard) => guard,
            Err(_) => return,
        };
        let system_now = windows_counters::system_cpu_times();
        if let Some(previous_system) = previous.system.as_ref()
            && let Some(percent) = system_now.busy_percent_since(previous_system)
        {
            aggregates.total_cpu.push(percent);
        }
        previous.system = Some(system_now);

        let snapshot = windows_counters::process_snapshot(own_pid());
        let elapsed = SAMPLE_INTERVAL.as_secs_f64();
        let read_group = |pids: &[u32], previous: &mut SampleBaseline| {
            let mut ticks = 0u64;
            let mut memory = 0u64;
            let mut memory_seen = false;
            let mut baselined = false;
            for pid in pids {
                let sample = windows_counters::read_process(*pid);
                if let Some(bytes) = sample.working_set_bytes {
                    memory += bytes;
                    memory_seen = true;
                }
                if let Some(times) = sample.cpu_times {
                    if let Some(previous_times) = previous.processes.get(pid) {
                        // The newer snapshot is the receiver: delta = new - old.
                        ticks += times.cpu_since(previous_times);
                        baselined = true;
                    }
                    previous.processes.insert(*pid, times);
                }
            }
            (ticks, memory, memory_seen, baselined)
        };
        let (host_ticks, host_memory_bytes, host_seen, host_baselined) =
            read_group(&snapshot.wsa_host_pids, previous);
        let (vm_ticks, vm_memory_bytes, vm_seen, vm_baselined) =
            read_group(&snapshot.wsa_vm_pids, previous);
        let wsa_cpu_ticks = host_ticks + vm_ticks;
        let wsa_baselined = host_baselined || vm_baselined;
        // Drop baselines of exited processes to keep the map bounded.
        previous.processes.retain(|pid, _| {
            snapshot.wsa_host_pids.contains(pid) || snapshot.wsa_vm_pids.contains(pid)
        });
        if host_seen || vm_seen {
            aggregates
                .wsa_memory_mb
                .push((host_memory_bytes + vm_memory_bytes) as f64 / (1024.0 * 1024.0));
        }
        if vm_seen {
            aggregates
                .wsa_vm_memory_mb
                .push(vm_memory_bytes as f64 / (1024.0 * 1024.0));
        }
        aggregates.wsa_vm_detected |= vm_seen;
        let own_sample = windows_counters::read_process(snapshot.own_pid);
        if let Some(times) = own_sample.cpu_times {
            let previous_times = previous.own.replace(times);
            if let Some(previous_times) = previous_times
                && let Ok(logical) = std::thread::available_parallelism()
            {
                let ratio = times.cpu_since(&previous_times) as f64 / (elapsed * 10_000_000.0); // FILETIME ticks per second
                aggregates
                    .apricot_cpu
                    .push(normalize_process_cpu(ratio, logical.get() as f64));
            }
        }
        // Zero-usage ticks are valid samples and stay in the average; only
        // ticks without a baseline are skipped.
        if wsa_baselined && let Ok(logical) = std::thread::available_parallelism() {
            let ratio = wsa_cpu_ticks as f64 / (elapsed * 10_000_000.0);
            aggregates
                .wsa_cpu
                .push(normalize_process_cpu(ratio, logical.get() as f64));
        }
        aggregates.samples += 1;
    }
}

#[derive(Default)]
struct SampleBaseline {
    system: Option<windows_counters::SystemCpuTimes>,
    processes: HashMap<u32, windows_counters::ProcessCpuTimes>,
    own: Option<windows_counters::ProcessCpuTimes>,
}

static SAMPLER: Mutex<Option<(std::sync::Arc<Sampler>, std::thread::JoinHandle<()>)>> =
    Mutex::new(None);

pub(super) fn monitored_single_worker_active() -> bool {
    SAMPLER.try_lock().is_ok_and(|guard| {
        guard
            .as_ref()
            .is_some_and(|(sampler, _)| sampler.workers == 1 && sampler.monitoring)
    })
}

#[tauri::command]
pub fn benchmark_telemetry_start(workers: u32, monitoring: bool) -> Result<(), String> {
    let mut slot = SAMPLER.lock().map_err(|error| error.to_string())?;
    if slot.is_some() {
        return Err("Замер производительности уже запущен".into());
    }
    let sampler = std::sync::Arc::new(Sampler {
        aggregates: Mutex::new(Aggregates::default()),
        started: Instant::now(),
        workers,
        monitoring,
        stop: Mutex::new(false),
    });
    let thread_sampler = sampler.clone();
    let handle = std::thread::spawn(move || {
        let mut baseline = SampleBaseline {
            system: Some(windows_counters::system_cpu_times()),
            ..SampleBaseline::default()
        };
        loop {
            std::thread::sleep(SAMPLE_INTERVAL);
            if *thread_sampler
                .stop
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
            {
                break;
            }
            thread_sampler.sample_once(&mut baseline);
        }
    });
    *slot = Some((sampler, handle));
    Ok(())
}

#[tauri::command]
pub fn benchmark_telemetry_sample() -> Result<BenchmarkTelemetry, String> {
    let slot = SAMPLER.lock().map_err(|error| error.to_string())?;
    let (sampler, _) = slot.as_ref().ok_or("Замер производительности не запущен")?;
    Ok(sampler.report(0, None))
}

#[tauri::command]
pub fn benchmark_telemetry_stop(completed_exports: u32) -> Result<BenchmarkTelemetry, String> {
    let (sampler, handle) = {
        let mut slot = SAMPLER.lock().map_err(|error| error.to_string())?;
        let (sampler, handle) = slot.take().ok_or("Замер производительности не запущен")?;
        (sampler, handle)
    };
    if let Ok(mut stop) = sampler.stop.lock() {
        *stop = true;
    }
    let _ = handle.join();
    // Device-side counters are read once per run, at stop, not per frame.
    let display_counters = super::meitu_live_capture::project_display_counters();
    let summary = sampler.report(completed_exports, display_counters);
    // One structured summary line per run.
    eprintln!(
        "[benchmark.perf] {}",
        serde_json::json!({
            "elapsed_seconds": (summary.elapsed_seconds * 1000.0).round() / 1000.0,
            "samples": summary.samples,
            "workers": summary.workers,
            "monitoring": summary.monitoring,
            "total_cpu_avg": summary.total_cpu_avg,
            "total_cpu_peak": summary.total_cpu_peak,
            "wsa_cpu_avg": summary.wsa_cpu_avg,
            "wsa_cpu_peak": summary.wsa_cpu_peak,
            "apricot_cpu_avg": summary.apricot_cpu_avg,
            "apricot_cpu_peak": summary.apricot_cpu_peak,
        "wsa_memory_avg_mb": summary.wsa_memory_avg_mb,
        "wsa_memory_peak_mb": summary.wsa_memory_peak_mb,
        "wsa_vm_memory_avg_mb": summary.wsa_vm_memory_avg_mb,
        "wsa_vm_memory_peak_mb": summary.wsa_vm_memory_peak_mb,
        "wsa_vm_detected": summary.wsa_vm_detected,
            "display_acquired_frames": summary.display_acquired_frames,
            "display_converted_frames": summary.display_converted_frames,
            "display_conversion_seconds": summary.display_conversion_seconds,
            "completed_exports": summary.completed_exports,
            "photos_per_minute": summary.photos_per_minute,
        })
    );
    Ok(summary)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Deterministic regression tests on synthetic counter snapshots. They do
    // not rely on live CPU activity being greater than zero.

    #[cfg(windows)]
    mod synthetic {
        use super::windows_counters::{ProcessCpuTimes, SystemCpuTimes};
        use super::*;

        fn system(idle: u64, kernel: u64, user: u64) -> SystemCpuTimes {
            SystemCpuTimes { idle, kernel, user }
        }

        fn process(kernel: u64, user: u64) -> ProcessCpuTimes {
            ProcessCpuTimes { kernel, user }
        }

        #[test]
        fn system_busy_percent_positive_usage() {
            // 10 idle ticks of 150 total ticks: kernel time includes idle, so
            // busy = (kernel + user) - idle.
            let older = system(1000, 2000, 500);
            let newer = system(1010, 2100, 550);
            let percent = newer.busy_percent_since(&older).unwrap();
            assert!((percent - 140.0 / 150.0 * 100.0).abs() < 1e-9);
        }

        #[test]
        fn system_busy_percent_zero_usage_is_a_valid_sample() {
            // All progress is idle time: the sample is valid and equals 0%.
            let older = system(1000, 2000, 500);
            let newer = system(1100, 2100, 500);
            assert_eq!(newer.busy_percent_since(&older), Some(0.0));
        }

        #[test]
        fn system_busy_percent_unchanged_counters_are_skipped() {
            let unchanged = system(1000, 2000, 500);
            assert_eq!(unchanged.busy_percent_since(&unchanged), None);
        }

        #[test]
        fn system_busy_percent_counter_reset_is_skipped() {
            // A reset makes the newer snapshot smaller; saturating arithmetic
            // yields zero deltas, so the sample is unavailable, not 0%.
            let older = system(1000, 2000, 500);
            let newer = system(900, 1900, 400);
            assert_eq!(newer.busy_percent_since(&older), None);
        }

        #[test]
        fn process_cpu_delta_positive_zero_and_reset() {
            let older = process(1000, 250);
            // Positive usage: half a core-second across the interval.
            let newer = process(2000, 500);
            assert_eq!(newer.cpu_since(&older), 1250);
            // Zero usage keeps the sample valid at 0 ticks.
            assert_eq!(newer.cpu_since(&newer), 0);
            // Counter reset degrades to 0 instead of wrapping.
            assert_eq!(older.cpu_since(&newer), 0);
        }

        #[test]
        fn process_cpu_normalization_uses_newer_minus_older() {
            // Regression guard for the inverted call order: one busy processor
            // worth of ticks on an 8-core machine must normalize to 12.5%.
            let older = process(1_000_000, 0);
            let newer = process(11_000_000, 0);
            let percent = normalize_process_cpu(newer.cpu_since(&older) as f64 / 10_000_000.0, 8.0);
            assert!((percent - 12.5).abs() < 1e-9);
        }
    }

    // Optional live smoke test: run explicitly with `cargo test -- --ignored`
    // on a real Windows machine. It checks that the sampler records samples at
    // all, never that live CPU usage is above zero.
    #[test]
    #[ignore = "live smoke test: requires a real Windows session, run with --ignored"]
    fn live_counters_sample_without_cpu_activity_assumption() {
        let sampler = Sampler {
            aggregates: Mutex::new(Aggregates::default()),
            started: Instant::now(),
            workers: 1,
            monitoring: false,
            stop: Mutex::new(false),
        };
        let mut baseline = SampleBaseline {
            system: Some(windows_counters::system_cpu_times()),
            ..SampleBaseline::default()
        };
        sampler.sample_once(&mut baseline);
        std::thread::sleep(Duration::from_millis(1200));
        sampler.sample_once(&mut baseline);
        let aggregates = sampler.aggregates.lock().unwrap().clone();
        println!(
            "total_cpu={} wsa_cpu={} apricot_cpu={} wsa_memory_mb={} wsa_vm_detected={}",
            aggregates.total_cpu.peak,
            aggregates.wsa_cpu.peak,
            aggregates.apricot_cpu.peak,
            aggregates.wsa_memory_mb.peak,
            aggregates.wsa_vm_detected
        );
        assert_eq!(aggregates.samples, 2, "sampler must record both ticks");
        // System-level counters always advance between ticks, so the first
        // real delta must be recorded regardless of how busy the machine is.
        assert!(aggregates.total_cpu.count >= 1, "total CPU never sampled");
        assert!(
            aggregates.apricot_cpu.count >= 1,
            "apricot CPU never sampled"
        );
        if aggregates.wsa_vm_detected {
            assert!(
                aggregates.wsa_vm_memory_mb.count >= 1,
                "WSA VM seen but its memory was not recorded"
            );
        } else {
            println!("WSA VM attribution unavailable in this session");
        }
    }

    #[test]
    fn normalizes_process_cpu_across_logical_processors() {
        // One busy processor on an 8-core machine is 12.5% total.
        assert!((normalize_process_cpu(1.0, 8.0) - 12.5).abs() < 1e-9);
        // All eight busy processors are 100%.
        assert!((normalize_process_cpu(8.0, 8.0) - 100.0).abs() < 1e-9);
        // Half of four processors is 50%.
        assert!((normalize_process_cpu(2.0, 4.0) - 50.0).abs() < 1e-9);
        // Oversubscription clamps to 100%.
        assert!((normalize_process_cpu(16.0, 8.0) - 100.0).abs() < 1e-9);
        assert_eq!(normalize_process_cpu(1.0, 0.0), 0.0);
    }

    #[test]
    fn aggregates_average_and_peak() {
        let mut metric = MetricAggregate::default();
        assert_eq!(metric.average(), 0.0);
        assert_eq!(metric.peak, 0.0);
        for value in [10.0, 42.0, 5.0, 30.0] {
            metric.push(value);
        }
        assert!((metric.average() - 21.75).abs() < 1e-9);
        assert!((metric.peak - 42.0).abs() < 1e-9);
        assert_eq!(metric.count, 4);
    }

    #[test]
    fn calculates_photos_per_minute() {
        // 3 photos in 90 seconds = 2 per minute.
        assert!((photos_per_minute(3, 90.0) - 2.0).abs() < 1e-9);
        // 1 photo in 60 seconds = 1 per minute.
        assert!((photos_per_minute(1, 60.0) - 1.0).abs() < 1e-9);
        // Zero duration never divides by zero.
        assert_eq!(photos_per_minute(5, 0.0), 0.0);
        assert_eq!(photos_per_minute(5, -1.0), 0.0);
        assert_eq!(photos_per_minute(0, 120.0), 0.0);
    }
}
