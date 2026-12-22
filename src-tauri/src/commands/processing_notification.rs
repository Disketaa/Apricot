use std::{collections::VecDeque, sync::Mutex};

use serde::Deserialize;
use tauri::AppHandle;
use unicode_segmentation::UnicodeSegmentation;

const MAX_REMEMBERED_RUNS: usize = 256;
const MAX_LABEL_GRAPHEMES: usize = 26;
const MAX_LABEL_BYTES: usize = 1024;
#[cfg(windows)]
#[path = "processing_notification_windows.rs"]
mod windows;

#[derive(Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
enum ProcessingKind {
    Benchmark,
    Project,
}

impl ProcessingKind {
    fn label(self) -> &'static str {
        match self {
            Self::Benchmark => "Бенчмарк",
            Self::Project => "Проект",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
enum ProcessingOutcome {
    Finished,
    Critical,
    Cancelled,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
enum StopReason {
    AndroidDisconnected,
    SessionFinalizeFailed,
    UnconfirmedExports,
    QueueFailed,
}

impl StopReason {
    fn text(self) -> &'static str {
        match self {
            Self::AndroidDisconnected => "Потеряно подключение к Android",
            Self::SessionFinalizeFailed => "Не удалось завершить сессию",
            Self::UnconfirmedExports => "Не все экспорты подтверждены",
            Self::QueueFailed => "Обработка остановлена из-за сбоя",
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalProcessingSummary {
    run_id: String,
    kind: ProcessingKind,
    label: Option<String>,
    successful: u32,
    failed: u32,
    total: u32,
    elapsed_ms: u64,
    outcome: ProcessingOutcome,
    reason: Option<StopReason>,
    restore_failed: bool,
}

#[derive(Debug, PartialEq, Eq)]
struct Toast {
    title: &'static str,
    body: String,
}

fn compact_label(label: Option<&str>) -> Option<String> {
    let source = label?;
    // Only display a user-facing name, never a path, URL, or copied error line.
    let relative_drive_path = source
        .trim_start()
        .as_bytes()
        .get(..2)
        .is_some_and(|drive| drive[0].is_ascii_alphabetic() && drive[1] == b':');
    if source.len() > MAX_LABEL_BYTES
        || source.contains(['/', '\\'])
        || source.contains('\0')
        || relative_drive_path
    {
        return None;
    }
    let plain = source
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .filter(|&ch| {
            !ch.is_control() && !matches!(ch, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
        .collect::<String>();
    let plain = plain.graphemes(true)
        .filter(|cluster| !cluster.chars().any(|ch| {
            matches!(ch, '\u{1f000}'..='\u{1faff}' | '\u{2600}'..='\u{27bf}' | '\u{fe0f}' | '\u{20e3}')
        }))
        .collect::<String>();
    let plain = plain.trim();
    if plain.is_empty() {
        return None;
    }
    let mut graphemes = plain.graphemes(true);
    let mut compact = graphemes
        .by_ref()
        .take(MAX_LABEL_GRAPHEMES)
        .collect::<String>();
    if graphemes.next().is_some() {
        compact.push('…');
    }
    Some(compact)
}

fn elapsed_text(ms: u64) -> String {
    let seconds = ms / 1_000;
    let hours = seconds / 3_600;
    let minutes = (seconds / 60) % 60;
    let seconds = seconds % 60;
    if hours > 0 {
        format!("{hours} ч {minutes} мин")
    } else if minutes > 0 {
        format!("{minutes} мин {seconds} с")
    } else if ms > 0 && seconds == 0 {
        "меньше 1 с".into()
    } else {
        format!("{seconds} с")
    }
}

fn errors_text(count: u32) -> String {
    let form = if (11..=14).contains(&(count % 100)) {
        "ошибок"
    } else {
        match count % 10 {
            1 => "ошибка",
            2..=4 => "ошибки",
            _ => "ошибок",
        }
    };
    format!("{count} {form}")
}

fn format_toast(summary: &TerminalProcessingSummary) -> Option<Toast> {
    if summary.outcome == ProcessingOutcome::Cancelled && !summary.restore_failed {
        return None;
    }
    let label =
        compact_label(summary.label.as_deref()).unwrap_or_else(|| summary.kind.label().into());
    let successful = summary.successful.min(summary.total);
    let failed = summary.failed.min(summary.total.saturating_sub(successful));
    let photos = format!("{successful} из {} фото", summary.total);
    let elapsed = elapsed_text(summary.elapsed_ms);
    let success = summary.outcome == ProcessingOutcome::Finished
        && summary.reason.is_none()
        && summary.total > 0
        && summary.successful == summary.total
        && summary.failed == 0;

    // Restoration is part of the terminal result, not a second toast. Preserve
    // the confirmed count even when the session itself needs intervention.
    if summary.restore_failed {
        return Some(Toast {
            title: "Требуется внимание",
            body: format!("{label} · {photos}\nАнимации Android не восстановлены"),
        });
    }
    if summary.outcome == ProcessingOutcome::Critical || summary.reason.is_some() {
        let reason = summary.reason.unwrap_or(StopReason::QueueFailed).text();
        return Some(Toast {
            title: "Обработка прервана",
            body: format!("{label} · {photos}\n{reason} · {elapsed}"),
        });
    }
    if !success {
        let remainder = if failed == 0 {
            "Не все результаты подтверждены".to_owned()
        } else {
            errors_text(failed)
        };
        return Some(Toast {
            title: "Обработка завершена с ошибками",
            body: format!("{label} · {photos}\n{remainder} · {elapsed}"),
        });
    }
    Some(match summary.kind {
        ProcessingKind::Benchmark => {
            let time_per_photo = format!(
                "{:.1}",
                summary.elapsed_ms as f64 / 1000.0 / f64::from(successful)
            )
            .replace('.', ",");
            Toast {
                title: "Обработка завершена",
                body: format!("{label} · {photos}\n{elapsed} · {time_per_photo} с/фото"),
            }
        }
        ProcessingKind::Project => Toast {
            title: "Проект обработан",
            body: format!("{label} · {photos}\n{elapsed} · Результаты сохранены"),
        },
    })
}

#[derive(Default)]
struct SentRuns(VecDeque<(ProcessingKind, String)>);

impl SentRuns {
    fn claim(&mut self, kind: ProcessingKind, run_id: &str) -> bool {
        if run_id.is_empty()
            || run_id.len() > 96
            || !run_id
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
            || self
                .0
                .iter()
                .any(|(sent_kind, sent_id)| *sent_kind == kind && sent_id == run_id)
        {
            return false;
        }
        if self.0.len() == MAX_REMEMBERED_RUNS {
            self.0.pop_front();
        }
        self.0.push_back((kind, run_id.into()));
        true
    }
}

static SENT_RUNS: Mutex<SentRuns> = Mutex::new(SentRuns(VecDeque::new()));

#[tauri::command]
pub async fn notify_processing_terminal(app: AppHandle, summary: TerminalProcessingSummary) {
    if !cfg!(target_os = "windows") {
        return;
    }
    // Mark before dispatch: even cancellation or an OS/plugin error cannot
    // be followed by a duplicate terminal toast from another callback.
    if !SENT_RUNS
        .lock()
        .is_ok_and(|mut sent| sent.claim(summary.kind, &summary.run_id))
    {
        return;
    }
    let Some(toast) = format_toast(&summary) else {
        return;
    };
    if let Err(error) = send_toast(app, toast).await {
        eprintln!("[processing.notification] could not dispatch native toast: {error}");
    }
}

pub(crate) fn set_process_identity() {
    #[cfg(windows)]
    windows::set_process_identity();
}

async fn send_toast(app: AppHandle, toast: Toast) -> Result<(), String> {
    #[cfg(windows)]
    {
        tauri::async_runtime::spawn_blocking(move || {
            // Keep Shell/WinRT apartment setup off Tauri's WebView/window thread.
            std::thread::Builder::new()
                .name("apricot-toast".into())
                .spawn(move || windows::show(app, toast.title, toast.body))
                .map_err(|error| error.to_string())?
                .join()
                .map_err(|_| "Windows notification task failed".to_owned())?
        })
        .await
        .map_err(|error| error.to_string())?
    }
    #[cfg(not(windows))]
    {
        let _ = (app, toast);
        Err("Нативные уведомления доступны только в Windows".into())
    }
}

#[tauri::command]
pub async fn test_processing_notification(app: AppHandle) -> Result<(), String> {
    if !tauri::is_dev() {
        return Err("Тест уведомления доступен только в режиме разработки".into());
    }
    // A user-triggered test is not a processing result and has no run ID.
    send_toast(
        app,
        Toast {
            title: "Тест уведомления",
            body: "Уведомления Apricot работают".into(),
        },
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn summary() -> TerminalProcessingSummary {
        TerminalProcessingSummary {
            run_id: "run-test".into(),
            kind: ProcessingKind::Benchmark,
            label: Some("Молочный тон".into()),
            successful: 20,
            failed: 0,
            total: 20,
            elapsed_ms: 474_000,
            outcome: ProcessingOutcome::Finished,
            reason: None,
            restore_failed: false,
        }
    }

    #[test]
    fn successful_notification_uses_confirmed_count_and_queue_timing() {
        assert_eq!(
            format_toast(&summary()).unwrap(),
            Toast {
                title: "Обработка завершена",
                body: "Молочный тон · 20 из 20 фото\n7 мин 54 с · 23,7 с/фото".into(),
            },
        );
        let mut project = summary();
        project.kind = ProcessingKind::Project;
        project.label = Some("Летняя фотосессия".into());
        project.total = 200;
        project.successful = 200;
        project.elapsed_ms = 4_680_000;
        assert_eq!(
            format_toast(&project).unwrap().body,
            "Летняя фотосессия · 200 из 200 фото\n1 ч 18 мин · Результаты сохранены"
        );
    }

    #[test]
    fn partial_notification_cannot_claim_unconfirmed_exports() {
        let mut value = summary();
        value.successful = 18;
        value.failed = 2;
        assert_eq!(
            format_toast(&value).unwrap(),
            Toast {
                title: "Обработка завершена с ошибками",
                body: "Молочный тон · 18 из 20 фото\n2 ошибки · 7 мин 54 с".into(),
            },
        );
        value.failed = 0;
        assert!(
            format_toast(&value)
                .unwrap()
                .body
                .contains("Не все результаты подтверждены")
        );
    }

    #[test]
    fn critical_and_restore_failure_never_look_like_success() {
        let mut value = summary();
        value.outcome = ProcessingOutcome::Critical;
        value.reason = Some(StopReason::AndroidDisconnected);
        let toast = format_toast(&value).unwrap();
        assert_eq!(toast.title, "Обработка прервана");
        assert!(toast.body.contains("Потеряно подключение к Android"));
        value.restore_failed = true;
        let toast = format_toast(&value).unwrap();
        assert_eq!(toast.title, "Требуется внимание");
        assert!(toast.body.contains("20 из 20"));
        assert!(toast.body.contains("Анимации Android не восстановлены"));
        assert_eq!(toast.body.lines().count(), 2);
    }

    #[test]
    fn cancellation_is_silent_except_for_restore_failure() {
        let mut value = summary();
        value.outcome = ProcessingOutcome::Cancelled;
        assert!(format_toast(&value).is_none());
        value.restore_failed = true;
        assert_eq!(format_toast(&value).unwrap().title, "Требуется внимание");
    }

    #[test]
    fn long_names_keep_graphemes_and_paths_do_not_leak() {
        let combining = "е\u{301}";
        let long = combining.repeat(60);
        let truncated = compact_label(Some(&long)).unwrap();
        assert_eq!(
            truncated,
            format!("{}…", combining.repeat(MAX_LABEL_GRAPHEMES))
        );
        assert_eq!(compact_label(Some("C:\\Users\\Test\\macro")), None);
        assert_eq!(compact_label(Some("C:private")), None);
        assert_eq!(
            compact_label(Some("🍎 Летняя фотосессия")),
            Some("Летняя фотосессия".into())
        );
        assert_eq!(
            compact_label(Some("\nЛетняя\n фотосессия\t")),
            Some("Летняя фотосессия".into())
        );
    }

    #[test]
    fn a_terminal_notification_is_claimed_once_per_queue() {
        let mut sent = SentRuns::default();
        assert!(sent.claim(ProcessingKind::Benchmark, "run-test"));
        assert!(!sent.claim(ProcessingKind::Benchmark, "run-test"));
        assert!(sent.claim(ProcessingKind::Project, "run-test"));
        assert!(!sent.claim(ProcessingKind::Project, "run-test"));
        assert!(!sent.claim(ProcessingKind::Project, ""));
    }
}
