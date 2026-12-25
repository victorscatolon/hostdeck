//! Binary messages for the UI. Little-endian; the first byte says what comes:
//!
//! ```text
//! 1 frame   u8 1, u8 encoding, u16 rects, u16 screen width, u16 screen height, then the rects.
//!           Encoding 0: per rect, u16 x, u16 y, u16 width, u16 height, RGB pixels.
//!           Encoding 1: u32 size of the rects, then the same rects as one LZ4 block
//! 2 sound   u8 2, u8 channels, u16 0, u32 samples per second, then PCM s16le, interleaved
//! 3 cursor  u8 3, u8 0, u16 hotspot x, u16 hotspot y, u16 width, u16 height, then RGBA.
//!           Width 0 hides it
//! ```
//!
//! Only frames are acknowledged.
use crate::Rect;
use lz4_flex::block::{compress_into, get_maximum_output_size};

const FRAME: u8 = 1;
const SOUND: u8 = 2;
const CURSOR: u8 = 3;
/// Three bytes per pixel: the transparency has no use, and the way to the UI is what limits the rate.
const RGB: u8 = 0;
const RGB_LZ4: u8 = 1;
const HEADER: usize = 8;
/// Below this, crossing to the UI takes less than a millisecond.
const MIN_COMPRESSED: usize = 128 * 1024;

pub(crate) fn frame_header(rects: u16, width: u16, height: u16, capacity: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(8 + capacity);
    out.extend([FRAME, RGB]);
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

/// Compresses a frame, unless it is small or would hardly get smaller, as with a video.
pub(crate) fn compress(frame: Vec<u8>) -> Vec<u8> {
    let Some((header, rects)) = frame.split_at_checked(HEADER) else {
        return frame;
    };
    let Ok(size) = u32::try_from(rects.len()) else {
        return frame;
    };
    if rects.len() < MIN_COMPRESSED {
        return frame;
    }
    let start = HEADER + 4;
    let mut out = vec![0; start + get_maximum_output_size(rects.len())];
    out[..HEADER].copy_from_slice(header);
    out[1] = RGB_LZ4;
    out[HEADER..start].copy_from_slice(&size.to_le_bytes());
    match compress_into(rects, &mut out[start..]) {
        // Undoing it also takes time, on the thread that draws.
        Ok(n) if n < rects.len() / 4 * 3 => {
            out.truncate(start + n);
            out
        }
        _ => frame,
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

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(size: usize, byte: impl Fn(usize) -> u8) -> Vec<u8> {
        let mut out = frame_header(1, 640, 480, size);
        out.extend((0..size).map(byte));
        out
    }

    #[test]
    fn only_a_large_frame_that_shrinks_is_compressed() {
        let plain = frame(MIN_COMPRESSED, |i| (i / 999) as u8);
        let packed = compress(plain.clone());
        assert!(packed.len() < plain.len() / 10);
        assert_eq!((packed[0], packed[1]), (FRAME, RGB_LZ4));
        assert_eq!(packed[2..HEADER], plain[2..HEADER]);
        let rects = lz4_flex::block::decompress(&packed[12..], MIN_COMPRESSED).unwrap();
        assert_eq!(rects, plain[HEADER..]);

        let small = frame(MIN_COMPRESSED - 1, |_| 0);
        assert_eq!(compress(small.clone()), small);
        let mut seed = 1u32;
        let noise: Vec<u8> = std::iter::repeat_with(|| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 24) as u8
        })
        .take(MIN_COMPRESSED)
        .collect();
        let video = frame(MIN_COMPRESSED, |i| noise[i]);
        assert_eq!(compress(video.clone()), video);
    }
}
