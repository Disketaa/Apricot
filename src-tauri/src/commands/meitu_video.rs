use std::{
    io::Read,
    net::{Shutdown, TcpStream},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
};

pub(super) const WIDTH: u32 = 374;
pub(super) const HEIGHT: u32 = 806;

// scrcpy 5.1 Streamer.java: codec id, followed by session and frame packets.
const SESSION: u32 = 1 << 31;
static NEXT_SEQUENCE: AtomicU64 = AtomicU64::new(1);
const MAX_PACKET: usize = 4 * 1024 * 1024;

#[derive(Default, Clone)]
pub(super) struct LatestFrame {
    pub rgba: Vec<u8>,
    pub sequence: u64,
    pub received: Option<std::time::Instant>,
    pub error: Option<String>,
}

pub(super) fn receive(socket: TcpStream, latest: Arc<Mutex<LatestFrame>>, display_id: u32) {
    if let Err(error) = decode(&socket, &latest) {
        let _ = socket.shutdown(Shutdown::Both);
        eprintln!("[android] display={display_id} video ended: {error}");
        if let Ok(mut frame) = latest.lock() {
            frame.rgba.clear();
            frame.error = Some(error.to_string());
        }
    }
}

fn decode(
    mut socket: &TcpStream,
    latest: &Mutex<LatestFrame>,
) -> Result<(), Box<dyn std::error::Error>> {
    use openh264::formats::YUVSource;

    let mut codec = [0; 4];
    socket.read_exact(&mut codec)?;
    if &codec != b"h264" {
        return Err(format!("Unexpected scrcpy codec: {codec:?}").into());
    }

    let mut decoder = openh264::decoder::Decoder::new()?;
    let mut rgba = vec![0; WIDTH as usize * HEIGHT as usize * 4];
    let mut packet = Vec::new();
    let mut dimensions_validated = false;
    loop {
        let mut header = [0; 12];
        socket.read_exact(&mut header)?;
        let flags = u32::from_be_bytes(header[..4].try_into()?);
        let middle = u32::from_be_bytes(header[4..8].try_into()?);
        let last = u32::from_be_bytes(header[8..].try_into()?);
        if flags & SESSION != 0 {
            if (middle, last) != (WIDTH, HEIGHT) {
                return Err(format!("Unexpected scrcpy frame size: {middle}x{last}").into());
            }
            dimensions_validated = true;
            continue;
        }
        let length = last as usize;
        if !dimensions_validated || length == 0 || length > MAX_PACKET {
            return Err(format!("Invalid scrcpy packet: length={length}").into());
        }
        packet.resize(length, 0);
        socket.read_exact(&mut packet)?;
        if let Some(image) = decoder.decode(&packet)? {
            if image.dimensions() != (WIDTH as usize, HEIGHT as usize) {
                return Err(format!("Unexpected decoded size: {:?}", image.dimensions()).into());
            }
            write_rgba(&image, &mut rgba)?;
            let mut frame = latest.lock().map_err(|error| error.to_string())?;
            if frame.sequence == 0 {
                eprintln!("[android] video.ready width={WIDTH} height={HEIGHT}");
                frame.rgba.resize(rgba.len(), 0);
            }
            std::mem::swap(&mut frame.rgba, &mut rgba);
            frame.sequence = NEXT_SEQUENCE.fetch_add(1, Ordering::Relaxed);
            frame.received = Some(std::time::Instant::now());
        }
    }
}

fn write_rgba(
    image: &impl openh264::formats::YUVSource,
    rgba: &mut [u8],
) -> Result<(), yuv::YuvError> {
    let (y_stride, u_stride, v_stride) = image.strides();
    let (width, height) = image.dimensions();
    yuv::yuv420_to_rgba(
        &yuv::YuvPlanarImage {
            y_plane: image.y(),
            y_stride: y_stride as u32,
            u_plane: image.u(),
            u_stride: u_stride as u32,
            v_plane: image.v(),
            v_stride: v_stride as u32,
            width: width as u32,
            height: height as u32,
        },
        rgba,
        width as u32 * 4,
        // Keep the color range and matrix used by OpenH264's converter.
        yuv::YuvRange::Limited,
        yuv::YuvStandardMatrix::Bt601,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use openh264::formats::YUVSlices;

    #[test]
    fn converts_strided_limited_range_bt601_to_opaque_rgba() {
        let width = WIDTH as usize;
        let stride = width + 2;
        let chroma_stride = stride / 2;
        let mut luma = vec![16; stride * 2];
        for row in luma.chunks_exact_mut(stride) {
            row[1] = 235;
            row[width - 2..width].fill(81);
            row[width..].fill(255);
        }
        let mut cb = vec![128; chroma_stride];
        let mut cr = vec![128; chroma_stride];
        cb[width / 2 - 1] = 90;
        cr[width / 2 - 1] = 240;
        let image = YUVSlices::new(
            (&luma, &cb, &cr),
            (width, 2),
            (stride, chroma_stride, chroma_stride),
        );
        let mut rgba = vec![0; width * 2 * 4];

        write_rgba(&image, &mut rgba).unwrap();

        for row in rgba.chunks_exact(width * 4) {
            assert_eq!(&row[..8], &[0, 0, 0, 255, 255, 255, 255, 255]);
            for red in row[(width - 2) * 4..].as_chunks::<4>().0 {
                assert!(red[0] >= 250 && red[1] <= 2 && red[2] <= 2);
                assert_eq!(red[3], 255);
            }
        }
    }
}
