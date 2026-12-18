use super::meitu_video::{HEIGHT, WIDTH};

#[derive(Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum TouchAction {
    Down = 0,
    Up = 1,
    Move = 2,
    Cancel = 3,
}

pub(super) fn touch_packet(action: TouchAction, (x, y): (i32, i32)) -> [u8; 32] {
    // scrcpy 5.1 INJECT_TOUCH_EVENT, with a single persistent finger ID.
    let mut packet = [0; 32];
    packet[0] = 2;
    packet[1] = action as u8;
    packet[10..14].copy_from_slice(&x.to_be_bytes());
    packet[14..18].copy_from_slice(&y.to_be_bytes());
    packet[18..20].copy_from_slice(&(WIDTH as u16).to_be_bytes());
    packet[20..22].copy_from_slice(&(HEIGHT as u16).to_be_bytes());
    if matches!(action, TouchAction::Down | TouchAction::Move) {
        packet[22..24].fill(0xff);
    }
    packet
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_scrcpy_5_1_touch_actions() {
        for (action, code, pressure) in [
            (TouchAction::Down, 0, [255, 255]),
            (TouchAction::Move, 2, [255, 255]),
            (TouchAction::Up, 1, [0, 0]),
            (TouchAction::Cancel, 3, [0, 0]),
        ] {
            assert_eq!(
                touch_packet(action, (373, 804)),
                [
                    2,
                    code,
                    0,
                    0,
                    0,
                    0,
                    0,
                    0,
                    0,
                    0,
                    0,
                    0,
                    1,
                    117,
                    0,
                    0,
                    3,
                    36,
                    1,
                    118,
                    3,
                    38,
                    pressure[0],
                    pressure[1],
                    0,
                    0,
                    0,
                    0,
                    0,
                    0,
                    0,
                    0,
                ]
            );
        }
    }
}
