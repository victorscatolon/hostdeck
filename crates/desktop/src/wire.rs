//! Binary messages for the UI. Little-endian; the first byte says what comes:
//!
//! ```text
//! 1 frame   u8 1, u8 encoding (0 = RGBA), u16 rects, u16 screen width, u16 screen height,
//!           then per rect: u16 x, u16 y, u16 width, u16 height, pixels
//! 2 sound   u8 2, u8 channels, u16 0, u32 samples per second, then PCM s16le, interleaved
//! 3 cursor  u8 3, u8 0, u16 hotspot x, u16 hotspot y, u16 width, u16 height, then RGBA.
//!           Width 0 hides it
//! ```
//!
//! Only frames are acknowledged.
use crate::Rect;

const FRAME: u8 = 1;
const SOUND: u8 = 2;
const CURSOR: u8 = 3;
const RGBA: u8 = 0;

pub(crate) fn frame_header(rects: u16, width: u16, height: u16, capacity: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(8 + capacity);
    out.extend([FRAME, RGBA]);
    for n in [rects, width, height] {
        out.extend(n.to_le_bytes());
    }
    out
}

pub(crate) fn rect_header(out: &mut Vec<u8>, r: Rect) {
    for n in [r.x, r.y, r.width, r.height] {
        out.extend(n.to_le_bytes());
    }
}

pub fn sound(channels: u8, rate: u32, pcm: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(8 + pcm.len());
    out.extend([SOUND, channels, 0, 0]);
    out.extend(rate.to_le_bytes());
    out.extend(pcm);
    out
}

/// `rgba` with straight alpha. A picture of the wrong size becomes a hidden cursor.
pub fn cursor(hot_x: u16, hot_y: u16, width: u16, height: u16, rgba: &[u8]) -> Vec<u8> {
    let whole = rgba.len() == usize::from(width) * usize::from(height) * 4;
    let (width, height, rgba) = if whole {
        (width, height, rgba)
    } else {
        (0, 0, &[][..])
    };
    let mut out = Vec::with_capacity(10 + rgba.len());
    out.extend([CURSOR, 0]);
    for n in [hot_x, hot_y, width, height] {
        out.extend(n.to_le_bytes());
    }
    out.extend(rgba);
    out
}
