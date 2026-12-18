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

#[derive(Default)]
pub(super) struct LatestFrame {
    pub rgba: Vec<u8>,
    pub sequence: u64,
    pub received: Option<std::time::Instant>,
    pub error: Option<String>,
}

pub(super) fn receive(socket: TcpStream, latest: Arc<Mutex<LatestFrame>>) {
    if let Err(error) = decode(&socket, &latest) {
        let _ = socket.shutdown(Shutdown::Both);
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
            image.write_rgba8(&mut rgba);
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
