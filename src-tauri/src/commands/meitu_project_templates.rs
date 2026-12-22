use super::meitu_template_probe::{MAX_TITLE_BYTES, SampledReference, sample_reference};
use image::ImageDecoder;
use serde::Deserialize;
use std::{
    collections::HashSet,
    fs::File,
    io::{BufRead, BufReader, Seek},
};

type Display = (u32, u32, String);

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ProjectTemplatePhotoIdentity {
    pub project_id: String,
    pub photo_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectTemplatePhotoRequest {
    pub run_id: String,
    pub project_id: String,
    pub photo_id: String,
    pub template_names: Vec<String>,
}

impl ProjectTemplatePhotoRequest {
    pub(super) fn validate(&self) -> Result<(), String> {
        if self.project_id.is_empty()
            || self.photo_id.is_empty()
            || self.template_names.is_empty()
            || self.template_names.len() > 200
        {
            return Err("Meitu: an exact project photo and template order are required".into());
        }
        let mut unique = HashSet::new();
        for title in &self.template_names {
            if title.trim().is_empty()
                || title.len() > MAX_TITLE_BYTES
                || !unique.insert(title.trim())
            {
                return Err(
                    "Meitu: a project template chain must contain different exact card names"
                        .into(),
                );
            }
        }
        Ok(())
    }
}

pub(super) fn decode_original(file: &File) -> Result<SampledReference, String> {
    decode_original_image(BufReader::new(file))
}

fn decode_original_image(source: impl BufRead + Seek) -> Result<SampledReference, String> {
    let decoder_error = |error| format!("Meitu: cannot decode the project original: {error}");
    let mut reader = image::ImageReader::new(source)
        .with_guessed_format()
        .map_err(|error| decoder_error(error.to_string()))?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(16_384);
    limits.max_image_height = Some(16_384);
    limits.max_alloc = Some(256 * 1024 * 1024);
    reader.limits(limits);
    let mut decoder = reader
        .into_decoder()
        .map_err(|error| decoder_error(error.to_string()))?;
    if decoder.total_bytes() > 256 * 1024 * 1024 {
        return Err(
            "Meitu: decoded project original is too large for reference verification".into(),
        );
    }
    let orientation = decoder
        .orientation()
        .map_err(|error| decoder_error(error.to_string()))?;
    let mut image = image::DynamicImage::from_decoder(decoder)
        .map_err(|error| decoder_error(error.to_string()))?;
    image.apply_orientation(orientation);
    let width = u64::from(image.width());
    let height = u64::from(image.height());
    // sample_reference only has valid neighbours when its 160x200
    // thumbnail can hold the entire interior sampling grid.
    if width.min(height) < 11 || width * 11 > height * 160 || height * 11 > width * 200 {
        return Err("Meitu: project original dimensions cannot support the reference grid".into());
    }
    Ok(sample_reference(&image))
}

pub(super) struct ProjectTemplateStep {
    index: usize,
    pub(super) source: SampledReference,
    pub(super) cursor: u64,
}

impl ProjectTemplateStep {
    pub(super) fn is_continuation(&self) -> bool {
        self.index != 0
    }
}

pub(super) struct ProjectTemplateBinding {
    request: ProjectTemplatePhotoRequest,
    display: Display,
    input_path: String,
    source: SampledReference,
    cursor: u64,
    completed: usize,
    in_flight: bool,
    cancelled: bool,
}

impl ProjectTemplateBinding {
    pub(super) fn new(
        request: ProjectTemplatePhotoRequest,
        display: Display,
        input_path: String,
        source: SampledReference,
        cursor: u64,
    ) -> Self {
        Self {
            request,
            display,
            input_path,
            source,
            cursor,
            completed: 0,
            in_flight: false,
            cancelled: false,
        }
    }

    fn same_editor(&self, display: &Display, input_path: Option<&str>) -> bool {
        self.display == *display && Some(self.input_path.as_str()) == input_path
    }

    pub(super) fn begin(
        &mut self,
        identity: &ProjectTemplatePhotoIdentity,
        run: &str,
        title: &str,
        display: &Display,
        input_path: Option<&str>,
    ) -> Result<ProjectTemplateStep, String> {
        if self.cancelled
            || self.in_flight
            || self.request.run_id != run
            || self.request.project_id != identity.project_id
            || self.request.photo_id != identity.photo_id
            || !self.same_editor(display, input_path)
            || self
                .request
                .template_names
                .get(self.completed)
                .map(String::as_str)
                != Some(title)
        {
            return Err(
                "Meitu: project template is not the next proven card of this editor".into(),
            );
        }
        // An error or lost acknowledgement after admission must not allow us
        // to repeat the card or save a partial/unknown chain.
        self.in_flight = true;
        Ok(ProjectTemplateStep {
            index: self.completed,
            source: self.source.clone(),
            cursor: self.cursor,
        })
    }

    pub(super) fn complete(
        &mut self,
        step: ProjectTemplateStep,
        display: &Display,
        input_path: Option<&str>,
        verified: SampledReference,
        cursor: u64,
    ) -> Result<(), String> {
        if self.cancelled
            || !self.in_flight
            || step.index != self.completed
            || step.cursor != self.cursor
            || !self.same_editor(display, input_path)
            || cursor <= self.cursor
        {
            return Err("Meitu: verified project template no longer owns this editor".into());
        }
        self.source = verified;
        self.cursor = cursor;
        self.completed += 1;
        self.in_flight = false;
        Ok(())
    }

    pub(super) fn retry_identity(
        &self,
        run: &str,
        display: &Display,
        input_path: Option<&str>,
    ) -> Option<ProjectTemplatePhotoIdentity> {
        (!self.cancelled
            && self.in_flight
            && self.request.run_id == run
            && self.same_editor(display, input_path))
        .then(|| ProjectTemplatePhotoIdentity {
            project_id: self.request.project_id.clone(),
            photo_id: self.request.photo_id.clone(),
        })
    }

    pub(super) fn cancel(&mut self, run: Option<&str>) {
        if run.is_none_or(|run| run == self.request.run_id) {
            self.cancelled = true;
        }
    }

    pub(super) fn can_export(&self, display: &Display, input_path: Option<&str>) -> bool {
        !self.cancelled
            && !self.in_flight
            && self.completed == self.request.template_names.len()
            && self.same_editor(display, input_path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(titles: &[&str]) -> ProjectTemplatePhotoRequest {
        ProjectTemplatePhotoRequest {
            run_id: "project-run".into(),
            project_id: "project".into(),
            photo_id: "photo".into(),
            template_names: titles.iter().map(|title| (*title).to_owned()).collect(),
        }
    }

    fn source(value: u8) -> SampledReference {
        sample_reference(&image::DynamicImage::ImageRgb8(
            image::RgbImage::from_pixel(48, 48, image::Rgb([value, value, value])),
        ))
    }

    fn identity(photo: &str) -> ProjectTemplatePhotoIdentity {
        ProjectTemplatePhotoIdentity {
            project_id: "project".into(),
            photo_id: photo.into(),
        }
    }

    fn target(epoch: &str) -> Display {
        (4, 0, epoch.into())
    }

    #[test]
    fn native_project_chain_is_single_use_ordered_and_export_requires_all_cards() {
        let display = target("current");
        let input = Some("input-current");
        let mut binding = ProjectTemplateBinding::new(
            request(&["first", "second"]),
            display.clone(),
            "input-current".into(),
            source(50),
            3,
        );
        assert!(!binding.can_export(&display, input));
        assert!(
            binding
                .begin(&identity("photo"), "project-run", "second", &display, input)
                .is_err()
        );
        assert!(
            binding
                .begin(&identity("other"), "project-run", "first", &display, input)
                .is_err()
        );
        assert!(
            binding
                .begin(
                    &identity("photo"),
                    "different-run",
                    "first",
                    &display,
                    input
                )
                .is_err()
        );
        assert!(
            binding
                .begin(
                    &identity("photo"),
                    "project-run",
                    "first",
                    &target("old"),
                    input
                )
                .is_err()
        );
        let first = binding
            .begin(&identity("photo"), "project-run", "first", &display, input)
            .unwrap();
        assert!(!first.is_continuation());
        assert!(
            binding
                .begin(&identity("photo"), "project-run", "first", &display, input)
                .is_err()
        );
        binding
            .complete(first, &display, input, source(80), 12)
            .unwrap();
        assert!(!binding.can_export(&display, input));
        let next = binding
            .begin(&identity("photo"), "project-run", "second", &display, input)
            .unwrap();
        assert!(next.is_continuation());
        assert_eq!(next.cursor, 12);
        assert!(
            super::super::meitu_template_probe::separate_benchmark_references(
                &next.source,
                &source(50)
            )
        );
        assert!(
            !super::super::meitu_template_probe::separate_benchmark_references(
                &next.source,
                &source(80)
            )
        );
        binding
            .complete(next, &display, input, source(92), 16)
            .unwrap();
        assert!(binding.can_export(&display, input));
        assert!(!binding.can_export(&display, Some("different-input")));
        assert!(!binding.can_export(&target("old"), input));
        assert!(
            binding
                .begin(&identity("photo"), "project-run", "second", &display, input)
                .is_err()
        );
    }

    #[test]
    fn native_project_reference_accepts_normal_originals_and_rejects_bad_geometry() {
        let photo = image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
            120,
            80,
            image::Rgb([54, 100, 166]),
        ));
        for format in [
            image::ImageFormat::Png,
            image::ImageFormat::Jpeg,
            image::ImageFormat::WebP,
        ] {
            let mut input = std::io::Cursor::new(Vec::new());
            photo.write_to(&mut input, format).unwrap();
            input.set_position(0);
            assert!(decode_original_image(input).is_ok());
        }
        let tiny = image::DynamicImage::new_rgb8(4, 4);
        let mut input = std::io::Cursor::new(Vec::new());
        tiny.write_to(&mut input, image::ImageFormat::Png).unwrap();
        input.set_position(0);
        assert!(decode_original_image(input).is_err());
    }

    #[test]
    fn native_project_chain_fail_closed_on_stale_frame_duplicate_card_or_cancellation() {
        assert!(request(&["same", " same "]).validate().is_err());
        let display = target("current");
        let mut binding = ProjectTemplateBinding::new(
            request(&["first"]),
            display.clone(),
            "input".into(),
            source(50),
            10,
        );
        let step = binding
            .begin(
                &identity("photo"),
                "project-run",
                "first",
                &display,
                Some("input"),
            )
            .unwrap();
        assert!(
            binding
                .complete(step, &display, Some("input"), source(80), 10)
                .is_err()
        );
        assert!(!binding.can_export(&display, Some("input")));
        assert!(
            binding
                .begin(
                    &identity("photo"),
                    "project-run",
                    "first",
                    &display,
                    Some("input")
                )
                .is_err()
        );
        let mut fresh = ProjectTemplateBinding::new(
            request(&["first"]),
            display.clone(),
            "input".into(),
            source(50),
            10,
        );
        let step = fresh
            .begin(
                &identity("photo"),
                "project-run",
                "first",
                &display,
                Some("input"),
            )
            .unwrap();
        fresh.cancel(Some("project-run"));
        assert!(
            fresh
                .complete(step, &display, Some("input"), source(80), 11)
                .is_err()
        );
        assert!(!fresh.can_export(&display, Some("input")));
    }
}
