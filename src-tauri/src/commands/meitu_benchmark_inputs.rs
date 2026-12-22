use std::{
    fs::{self, File, OpenOptions},
    io::{Cursor, Read, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};

use image::{DynamicImage, ImageDecoder, codecs::jpeg::JpegDecoder};
use serde::{Deserialize, Serialize};

use super::meitu_template_probe::{
    DistinctTemplateReferences, SampledReference, sample_reference, separate_benchmark_references,
};

const MAX_BYTES: u64 = 16 * 1024 * 1024;
const INPUTS: usize = 4;
static SELECTION: Mutex<Option<Selection>> = Mutex::new(None);

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BenchmarkInputRequest {
    pub selection_id: String,
    pub run_id: String,
    pub input_id: String,
    pub job: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct BenchmarkPhotoKey {
    pub request: (String, String, String, usize),
    pub attempt: u8,
    pub worker: usize,
    pub display: (u32, u32, String),
    pub input_path: String,
    pub media_uri: String,
    pub frame_cursor: u64,
}

pub(super) struct BenchmarkPhotoBinding {
    pub key: BenchmarkPhotoKey,
    pub reference: DistinctTemplateReferences,
    verified: bool,
    cancelled: bool,
}

impl BenchmarkPhotoBinding {
    pub(super) fn new(key: BenchmarkPhotoKey, reference: DistinctTemplateReferences) -> Self {
        Self {
            key,
            reference,
            verified: false,
            cancelled: false,
        }
    }

    pub(super) fn for_apply(
        &self,
        run_id: &str,
        worker: usize,
        display: &(u32, u32, String),
    ) -> bool {
        !self.cancelled
            && !self.verified
            && self.key.request.1 == run_id
            && self.matches_editor(worker, display)
    }

    fn matches_editor(&self, worker: usize, display: &(u32, u32, String)) -> bool {
        self.key.attempt == 1
            && worker == 0
            && self.key.worker == worker
            && display.1 == 0
            && display.0 != 0
            && &self.key.display == display
    }

    pub(super) fn verify(&mut self, completed: &BenchmarkPhotoKey) -> Result<(), String> {
        if self.cancelled || self.verified || &self.key != completed {
            return Err("Meitu: benchmark input proof does not match the active editor".into());
        }
        self.verified = true;
        Ok(())
    }

    pub(super) fn cancel(&mut self, run_id: Option<&str>) {
        if run_id.is_none_or(|run| run == self.key.request.1) {
            self.cancelled = true;
        }
    }

    pub(super) fn can_export(&self, worker: usize, display: &(u32, u32, String)) -> bool {
        !self.cancelled && self.verified && self.matches_editor(worker, display)
    }
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PickedBenchmarkInput {
    id: String,
    name: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PickedBenchmarkInputs {
    selection_id: String,
    inputs: Vec<PickedBenchmarkInput>,
}

struct Selection {
    id: String,
    run: Option<String>,
    next: usize,
    inputs: Vec<Fixture>,
}

struct Fixture {
    item: PickedBenchmarkInput,
    stage: Arc<StagedJpeg>,
    reference: SampledReference,
}

pub(super) struct StagedJpeg {
    pub path: PathBuf,
    file: Option<File>,
}

impl Drop for StagedJpeg {
    fn drop(&mut self) {
        drop(self.file.take());
        let _ = fs::remove_file(&self.path);
    }
}

fn describe_jpeg(data: &[u8]) -> Result<SampledReference, String> {
    let bad = || "Choose upright RGB JPEGs without EXIF or an embedded color profile".to_string();
    let mut decoder = JpegDecoder::new(Cursor::new(data)).map_err(|_| bad())?;
    let (w, h) = decoder.dimensions();
    if !(256..=4096).contains(&w)
        || !(256..=4096).contains(&h)
        || u64::from(w) * u64::from(h) > 16_000_000
        || (w as f64 / h as f64) < 0.62
        || (w as f64 / h as f64) > 1.65
    {
        return Err("Benchmark JPEG dimensions or aspect ratio are unsupported".into());
    }
    if decoder.color_type() != image::ColorType::Rgb8
        || decoder.exif_metadata().map_err(|_| bad())?.is_some()
        || decoder.icc_profile().map_err(|_| bad())?.is_some()
        || decoder.orientation().map_err(|_| bad())? != image::metadata::Orientation::NoTransforms
    {
        return Err(bad());
    }
    let decoded = DynamicImage::from_decoder(decoder).map_err(|_| bad())?;
    Ok(sample_reference(&decoded))
}

fn stage_jpeg(path: PathBuf, data: &[u8]) -> Result<Arc<StagedJpeg>, String> {
    use std::os::windows::fs::OpenOptionsExt;
    let mut write = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .map_err(|e| e.to_string())?;
    let mut stage = StagedJpeg { path, file: None };
    let written = write.write_all(data).and_then(|_| write.sync_all());
    drop(write);
    written.map_err(|e| e.to_string())?;
    // Keep a read-only handle denying replacement or modification until push
    // and the whole selected run finish. Recheck the bytes after opening it.
    let mut read = OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(&stage.path)
        .map_err(|e| e.to_string())?;
    let mut checked = Vec::new();
    (&mut read)
        .take(MAX_BYTES + 1)
        .read_to_end(&mut checked)
        .map_err(|e| e.to_string())?;
    if checked != data {
        return Err("Staged benchmark photo changed".into());
    }
    stage.file = Some(read);
    Ok(Arc::new(stage))
}

#[tauri::command]
pub async fn pick_meitu_benchmark_inputs(
    app: tauri::AppHandle,
) -> Result<Option<PickedBenchmarkInputs>, String> {
    use tauri::Manager;
    tauri::async_runtime::spawn_blocking(move || {
        let picked = super::super::fs_io::win32_dialog::open_image_files();
        if picked.is_empty() {
            return Ok(None);
        }
        if picked.len() != INPUTS {
            return Err("Select exactly four distinct JPEG files".into());
        }
        let root = app
            .path()
            .app_cache_dir()
            .map_err(|e| e.to_string())?
            .join("benchmark-inputs");
        fs::create_dir_all(&root).map_err(|e| e.to_string())?;
        let id = format!(
            "{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_err(|e| e.to_string())?
                .as_nanos()
        );
        let mut sources = Vec::new();
        let mut fixtures = Vec::new();
        for (index, selected) in picked.iter().enumerate() {
            let path = Path::new(selected);
            let mut data = Vec::new();
            File::open(path)
                .map_err(|_| "Cannot read a selected JPEG")?
                .take(MAX_BYTES + 1)
                .read_to_end(&mut data)
                .map_err(|_| "Cannot read a selected JPEG")?;
            if data.len() as u64 > MAX_BYTES || sources.contains(&data) {
                return Err("Benchmark JPEGs must fit 16 MiB and differ in content".into());
            }
            let reference = describe_jpeg(&data)?;
            if fixtures
                .iter()
                .any(|other: &Fixture| !separate_benchmark_references(&other.reference, &reference))
            {
                return Err(
                    "The selected photos are too visually similar for a safe identity check".into(),
                );
            }
            let input_id = format!("{id}-{index}");
            let stage = stage_jpeg(root.join(format!("{input_id}.jpg")), &data)?;
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("JPEG")
                .to_owned();
            let item = PickedBenchmarkInput { id: input_id, name };
            fixtures.push(Fixture {
                item,
                stage,
                reference,
            });
            sources.push(data);
        }
        let result = PickedBenchmarkInputs {
            selection_id: id.clone(),
            inputs: fixtures.iter().map(|f| f.item.clone()).collect(),
        };
        let mut selected = SELECTION.lock().map_err(|e| e.to_string())?;
        if selected.as_ref().is_some_and(|s| s.run.is_some()) {
            return Err("A distinct-input benchmark is already active".into());
        }
        *selected = Some(Selection {
            id,
            run: None,
            next: 0,
            inputs: fixtures,
        });
        Ok(Some(result))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn release_meitu_benchmark_inputs(selection_id: String, run_id: String) -> Result<(), String> {
    let mut selected = SELECTION.lock().map_err(|e| e.to_string())?;
    if selected
        .as_ref()
        .is_some_and(|s| s.id == selection_id && s.run.as_deref().is_none_or(|run| run == run_id))
    {
        selected.take();
    }
    Ok(())
}

// Read-only lookahead retains the immutable host fixture while preserving
// claim order; the actual open still consumes the original one-use claim.
pub(super) fn peek(request: &BenchmarkInputRequest) -> Result<Arc<StagedJpeg>, String> {
    let selected = SELECTION.lock().map_err(|error| error.to_string())?;
    selected
        .as_ref()
        .filter(|s| {
            s.id == request.selection_id
                && s.run.as_deref() == Some(request.run_id.as_str())
                && s.next == request.job
        })
        .and_then(|s| s.inputs.get(request.job))
        .filter(|fixture| fixture.item.id == request.input_id)
        .map(|fixture| Arc::clone(&fixture.stage))
        .ok_or_else(|| "Stale benchmark prefetch selection, run or job".into())
}

pub(super) fn claim(
    request: &BenchmarkInputRequest,
) -> Result<(Arc<StagedJpeg>, DistinctTemplateReferences), String> {
    if !request.run_id.strip_prefix("run-").is_some_and(|s| {
        !s.is_empty()
            && s.len() <= 24
            && s.bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
    }) {
        return Err("Invalid benchmark run ID".into());
    }
    let mut selected = SELECTION.lock().map_err(|e| e.to_string())?;
    let selection = selected
        .as_mut()
        .filter(|s| {
            s.id == request.selection_id
                && s.run.as_deref().is_none_or(|run| run == request.run_id)
                && s.next == request.job
        })
        .ok_or("Stale benchmark selection, run or job")?;
    let fixture = selection
        .inputs
        .get(request.job)
        .filter(|f| f.item.id == request.input_id)
        .ok_or("Wrong benchmark input identity")?;
    let competitors = selection
        .inputs
        .iter()
        .enumerate()
        .filter(|(index, _)| *index != request.job)
        .map(|(_, input)| input.reference.clone())
        .collect::<Vec<_>>()
        .try_into()
        .map_err(|_| "Distinct benchmark requires exactly three competing inputs")?;
    let fixture = (
        Arc::clone(&fixture.stage),
        DistinctTemplateReferences {
            expected: fixture.reference.clone(),
            competitors,
        },
    );
    selection.run = Some(request.run_id.clone());
    selection.next += 1;
    Ok(fixture)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageBuffer, Rgb, codecs::jpeg::JpegEncoder};

    fn test_jpeg(width: u32, height: u32) -> Vec<u8> {
        let mut encoded = Vec::new();
        let image = ImageBuffer::from_pixel(width, height, Rgb([120u8, 100, 80]));
        JpegEncoder::new(&mut encoded).encode_image(&image).unwrap();
        encoded
    }

    #[test]
    fn fixture_gate_rejects_bad_formats_geometries_and_metadata() {
        let clean = test_jpeg(400, 500);
        assert!(describe_jpeg(&clean).is_ok());
        assert!(describe_jpeg(b"not a JPEG").is_err());
        assert!(describe_jpeg(&clean[..16]).is_err());
        assert!(describe_jpeg(&test_jpeg(100, 500)).is_err());
        assert!(describe_jpeg(&test_jpeg(300, 900)).is_err());
        let mut exif = clean[..2].to_vec();
        // Empty little-endian first IFD, still an unsupported EXIF payload.
        exif.extend(b"\xFF\xE1\x00\x16Exif\0\0II\x2A\0\x08\0\0\0\0\0\0\0\0\0");
        exif.extend(&clean[2..]);
        assert!(describe_jpeg(&exif).is_err());
    }

    #[test]
    fn staged_copy_is_read_only_while_claimed_and_jobs_are_admitted_once_in_order() {
        let path = std::env::temp_dir().join(format!(
            "apricot-benchmark-input-test-{}-{}.jpg",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let bytes = test_jpeg(400, 500);
        let stage = stage_jpeg(path.clone(), &bytes).unwrap();
        assert_eq!(fs::read(&path).unwrap(), bytes);
        assert!(OpenOptions::new().write(true).open(&path).is_err());
        let reference = describe_jpeg(&bytes).unwrap();
        *SELECTION.lock().unwrap() = Some(Selection {
            id: "fixture-selection".into(),
            run: None,
            next: 0,
            inputs: (0..INPUTS)
                .map(|job| Fixture {
                    item: PickedBenchmarkInput {
                        id: format!("fixture-{job}"),
                        name: format!("{job}.jpg"),
                    },
                    stage: Arc::clone(&stage),
                    reference: reference.clone(),
                })
                .collect(),
        });
        let mut request = BenchmarkInputRequest {
            selection_id: "fixture-selection".into(),
            run_id: "run-fixture".into(),
            input_id: "fixture-0".into(),
            job: 1,
        };
        assert!(claim(&request).is_err());
        request.job = 0;
        request.input_id = "fixture-wrong".into();
        assert!(claim(&request).is_err());
        request.input_id = "fixture-0".into();
        assert!(claim(&request).is_ok());
        assert!(claim(&request).is_err());
        request.job = 1;
        request.input_id = "fixture-1".into();
        request.run_id = "run-foreign".into();
        assert!(claim(&request).is_err());
        request.run_id = "run-fixture".into();
        assert!(claim(&request).is_ok());
        release_meitu_benchmark_inputs("fixture-selection".into(), "run-foreign".into()).unwrap();
        request.job = 2;
        request.input_id = "fixture-2".into();
        assert!(claim(&request).is_ok());
        release_meitu_benchmark_inputs("fixture-selection".into(), "run-fixture".into()).unwrap();
        assert!(claim(&request).is_err());
        drop(stage);
        assert!(!path.exists());
    }

    #[test]
    fn proof_requires_same_run_worker_display_generation_path_uri_attempt_and_cursor() {
        let key = BenchmarkPhotoKey {
            request: (
                "selection-1".into(),
                "run-test123".into(),
                "input-1".into(),
                1,
            ),
            attempt: 1,
            worker: 0,
            display: (9, 0, "helper-epoch-1".into()),
            input_path: "/storage/emulated/0/Pictures/Apricot/apricot_0_123.jpg".into(),
            media_uri: "content://media/external/images/media/104".into(),
            frame_cursor: 245,
        };
        let sampled = describe_jpeg(&test_jpeg(400, 500)).unwrap();
        let mut binding = BenchmarkPhotoBinding::new(
            key.clone(),
            DistinctTemplateReferences {
                expected: sampled.clone(),
                competitors: std::array::from_fn(|_| sampled.clone()),
            },
        );
        assert!(binding.for_apply("run-test123", 0, &key.display));
        assert!(!binding.for_apply("run-other", 0, &key.display));
        assert!(!binding.for_apply("run-test123", 1, &key.display));
        assert!(!binding.for_apply("run-test123", 0, &(9, 0, "helper-epoch-2".into())));
        assert!(!binding.can_export(0, &key.display));
        let mismatches = [
            BenchmarkPhotoKey {
                attempt: 2,
                ..key.clone()
            },
            BenchmarkPhotoKey {
                frame_cursor: 244,
                ..key.clone()
            },
            BenchmarkPhotoKey {
                worker: 1,
                ..key.clone()
            },
            BenchmarkPhotoKey {
                input_path: "wrong-path".into(),
                ..key.clone()
            },
            BenchmarkPhotoKey {
                media_uri: "content://media/external/images/media/105".into(),
                ..key.clone()
            },
            BenchmarkPhotoKey {
                request: (
                    "other-selection".into(),
                    "run-test123".into(),
                    "input-1".into(),
                    1,
                ),
                ..key.clone()
            },
            BenchmarkPhotoKey {
                request: (
                    "selection-1".into(),
                    "run-test123".into(),
                    "input-1".into(),
                    2,
                ),
                ..key.clone()
            },
            BenchmarkPhotoKey {
                display: (9, 10, "helper-epoch-1".into()),
                ..key.clone()
            },
        ];
        for mismatch in mismatches {
            assert!(binding.verify(&mismatch).is_err());
            assert!(!binding.can_export(0, &key.display));
        }
        binding.verify(&key).unwrap();
        assert!(binding.can_export(0, &key.display));
        assert!(!binding.can_export(0, &(10, 0, "helper-epoch-1".into())));
        assert!(!binding.for_apply("run-test123", 0, &key.display));
        assert!(binding.verify(&key).is_err());
        binding.cancel(Some("run-unrelated"));
        assert!(binding.can_export(0, &key.display));
        binding.cancel(Some("run-test123"));
        assert!(!binding.can_export(0, &key.display));
    }
}
