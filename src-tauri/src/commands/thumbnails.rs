use std::io::BufReader;
use std::path::Path;

#[tauri::command]
pub async fn generate_thumbnail(
    project_id: String,
    photo_id: String,
    source_path: String,
) -> Result<tauri::ipc::Response, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let (current, pin) = super::projects::pin_project_current(&project_id, &photo_id)?;
        if std::fs::canonicalize(Path::new(&source_path)).map_err(|error| error.to_string())?
            != current
        {
            return Err("The project photo changed before thumbnail generation".into());
        }
        let image = image::ImageReader::new(BufReader::new(pin))
            .with_guessed_format()
            .map_err(|error| error.to_string())?
            .decode()
            .map_err(|error| error.to_string())?;
        let thumbnail = image.thumbnail(256, 256).to_rgb8();
        let mut bytes = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 85)
            .encode_image(&thumbnail)
            .map_err(|error| error.to_string())?;
        Ok(tauri::ipc::Response::new(bytes))
    })
    .await
    .map_err(|error| error.to_string())?
}
