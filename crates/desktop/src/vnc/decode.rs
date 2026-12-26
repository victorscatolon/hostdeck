//! Encodings of the pictures. Nothing is allocated from a length the server announces: buffers follow
//! the size of the screen, already checked, and compressed data is inflated as it arrives.
use super::{Canvas, closed, lost};
use crate::Rect;
use flate2::{Decompress, FlushDecompress};
use portopus_core::{Error, ErrorCode, Result};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt};

/// Rows decoded before each drawing. It is also the side of the tiles of ZRLE.
const BAND: u16 = 64;
/// Below this, Tight does not compress.
const TIGHT_PLAIN: usize = 12;

pub(super) fn incomplete() -> Error {
    Error::invalid("the server sent an incomplete picture")
}
fn bad() -> Error {
    Error::invalid("the server sent an invalid picture")
}

fn bands(r: Rect) -> impl Iterator<Item = Rect> {
    (0..r.height)
        .step_by(usize::from(BAND))
        .map(move |y| Rect::new(r.x, r.y + y, r.width, BAND.min(r.height - y)))
}

fn area(r: Rect) -> usize {
    usize::from(r.width) * usize::from(r.height)
}

fn rgba([r, g, b]: &[u8; 3]) -> [u8; 4] {
    [*r, *g, *b, 255]
}

/// A zlib stream that lasts the whole session; each rectangle brings one more piece.
struct Zlib {
    inflate: Decompress,
    out: Box<[u8]>,
    at: usize,
    end: usize,
    /// Compressed bytes of this rectangle still to come.
    left: usize,
}

impl Default for Zlib {
    fn default() -> Self {
        Self {
            inflate: Decompress::new(true),
            out: vec![0; 32 * 1024].into(),
            at: 0,
            end: 0,
            left: 0,
        }
    }
}

impl Zlib {
    fn reset(&mut self) {
        self.inflate.reset(true);
    }

    fn begin(&mut self, compressed: usize) {
        (self.at, self.end, self.left) = (0, 0, compressed);
    }

    /// Inflates a little more, over what was already read. Fails when nothing is left.
    async fn step(&mut self, input: &mut (impl AsyncBufRead + Unpin)) -> Result<()> {
        let ready = if self.left == 0 {
            &[]
        } else {
            let ready = input.fill_buf().await.map_err(lost)?;
            if ready.is_empty() {
                return Err(closed());
            }
            &ready[..ready.len().min(self.left)]
        };
        let (read, wrote) = (self.inflate.total_in(), self.inflate.total_out());
        self.inflate
            .decompress(ready, &mut self.out, FlushDecompress::None)
            .map_err(|_| bad())?;
        let read = usize::try_from(self.inflate.total_in() - read).map_err(|_| bad())?;
        let wrote = usize::try_from(self.inflate.total_out() - wrote).map_err(|_| bad())?;
        if read == 0 && wrote == 0 {
            return Err(incomplete());
        }
        input.consume(read);
        self.left -= read;
        (self.at, self.end) = (0, wrote);
        Ok(())
    }

    async fn u8(&mut self, input: &mut (impl AsyncBufRead + Unpin)) -> Result<u8> {
        while self.at == self.end {
            self.step(input).await?;
        }
        self.at += 1;
        Ok(self.out[self.at - 1])
    }

    async fn read(
        &mut self,
        input: &mut (impl AsyncBufRead + Unpin),
        mut target: &mut [u8],
    ) -> Result<()> {
        while !target.is_empty() {
            if self.at == self.end {
                self.step(input).await?;
                continue;
            }
            let n = target.len().min(self.end - self.at);
            let (now, rest) = target.split_at_mut(n);
            now.copy_from_slice(&self.out[self.at..self.at + n]);
            self.at += n;
            target = rest;
        }
        Ok(())
    }

    /// The next rectangle needs the stream to have seen all of this one.
    async fn finish(&mut self, input: &mut (impl AsyncBufRead + Unpin)) -> Result<()> {
        while self.left > 0 {
            self.step(input).await?;
        }
        Ok(())
    }
}

#[derive(Default)]
pub(super) struct Decoder {
    tight: [Zlib; 4],
    zrle: Zlib,
    /// As it came, and ready to draw.
    packed: Vec<u8>,
    pixels: Vec<u8>,
}

impl Decoder {
    pub(super) async fn raw(
        &mut self,
        input: &mut (impl AsyncBufRead + Unpin),
        r: Rect,
        canvas: &mut Canvas,
    ) -> Result<()> {
        for band in bands(r) {
            self.pixels.resize(area(band) * 4, 0);
            input.read_exact(&mut self.pixels).await.map_err(lost)?;
            canvas.draw(|s| s.draw(band, &self.pixels, false))?;
        }
        Ok(())
    }

    pub(super) async fn tight(
        &mut self,
        input: &mut (impl AsyncBufRead + Unpin),
        r: Rect,
        canvas: &mut Canvas,
    ) -> Result<()> {
        let control = input.read_u8().await.map_err(lost)?;
        for (i, stream) in self.tight.iter_mut().enumerate() {
            if control & (1 << i) != 0 {
                stream.reset();
            }
        }
        match control >> 4 {
            kind @ 0..=7 => {
                let filter = if kind & 4 == 0 {
                    0
                } else {
                    input.read_u8().await.map_err(lost)?
                };
                self.tight_basic(input, r, canvas, usize::from(kind & 3), filter)
                    .await
            }
            8 => {
                let mut colour = [0; 3];
                input.read_exact(&mut colour).await.map_err(lost)?;
                for band in bands(r) {
                    self.pixels.clear();
                    self.pixels.extend(rgba(&colour).repeat(area(band)));
                    canvas.draw(|s| s.draw(band, &self.pixels, false))?;
                    tokio::task::consume_budget().await;
                }
                Ok(())
            }
            9 => Err(Error::new(
                ErrorCode::Unsupported,
                "the server sent a JPEG picture, which we did not ask for",
            )),
            _ => Err(bad()),
        }
    }

    async fn tight_basic(
        &mut self,
        input: &mut (impl AsyncBufRead + Unpin),
        r: Rect,
        canvas: &mut Canvas,
        stream: usize,
        filter: u8,
    ) -> Result<()> {
        let width = usize::from(r.width);
        let mut palette = [[0; 4]; 256];
        let mut colours = 0;
        let line = match filter {
            0 | 2 => width * 3,
            1 => {
                colours = usize::from(input.read_u8().await.map_err(lost)?) + 1;
                let mut table = [0; 256 * 3];
                let table = &mut table[..colours * 3];
                input.read_exact(table).await.map_err(lost)?;
                for (c, rgb) in palette.iter_mut().zip(table.as_chunks::<3>().0) {
                    *c = rgba(rgb);
                }
                if colours <= 2 {
                    width.div_ceil(8)
                } else {
                    width
                }
            }
            _ => return Err(bad()),
        };
        let palette = &palette[..colours];
        let zlib = if line * usize::from(r.height) < TIGHT_PLAIN {
            None
        } else {
            let zlib = &mut self.tight[stream];
            zlib.begin(compact_length(input).await?);
            Some(zlib)
        };
        let mut zlib = zlib;
        // Of the gradient: the row above, starting in black.
        let mut above = vec![0u8; if filter == 2 { line } else { 0 }];
        for band in bands(r) {
            self.packed.resize(line * usize::from(band.height), 0);
            match &mut zlib {
                Some(z) => z.read(input, &mut self.packed).await?,
                None => {
                    input.read_exact(&mut self.packed).await.map_err(lost)?;
                }
            }
            self.pixels.clear();
            for row in self.packed.chunks_exact_mut(line.max(1)) {
                match filter {
                    0 => self
                        .pixels
                        .extend(row.as_chunks::<3>().0.iter().flat_map(rgba)),
                    1 if colours <= 2 => {
                        for x in 0..width {
                            let i = usize::from(row[x / 8] >> (7 - x % 8) & 1);
                            self.pixels.extend(palette.get(i).ok_or_else(bad)?);
                        }
                    }
                    1 => {
                        for i in row {
                            let colour = palette.get(usize::from(*i)).ok_or_else(bad)?;
                            self.pixels.extend(colour);
                        }
                    }
                    _ => {
                        ungradient(row, &above);
                        above.copy_from_slice(row);
                        self.pixels
                            .extend(row.as_chunks::<3>().0.iter().flat_map(rgba));
                    }
                }
            }
            canvas.draw(|s| s.draw(band, &self.pixels, false))?;
            tokio::task::consume_budget().await;
        }
        match zlib {
            Some(z) => z.finish(input).await,
            None => Ok(()),
        }
    }

    pub(super) async fn zrle(
        &mut self,
        input: &mut (impl AsyncBufRead + Unpin),
        r: Rect,
        canvas: &mut Canvas,
    ) -> Result<()> {
        let length = input.read_u32().await.map_err(lost)?;
        self.zrle.begin(usize::try_from(length).map_err(|_| bad())?);
        let mut tile = Vec::with_capacity(usize::from(BAND) * usize::from(BAND));
        let line = usize::from(r.width) * 4;
        for band in bands(r) {
            self.pixels.resize(area(band) * 4, 0);
            for x in (0..r.width).step_by(usize::from(BAND)) {
                let width = usize::from(BAND.min(r.width - x));
                self.zrle_tile(input, width, usize::from(band.height), &mut tile)
                    .await?;
                let start = usize::from(x) * 4;
                let rows = self.pixels.chunks_exact_mut(line);
                for (row, source) in rows.zip(tile.chunks_exact(width)) {
                    row[start..start + width * 4].copy_from_slice(source.as_flattened());
                }
            }
            canvas.draw(|s| s.draw(band, &self.pixels, false))?;
            tokio::task::consume_budget().await;
        }
        self.zrle.finish(input).await
    }

    async fn zrle_tile(
        &mut self,
        input: &mut (impl AsyncBufRead + Unpin),
        width: usize,
        height: usize,
        tile: &mut Vec<[u8; 4]>,
    ) -> Result<()> {
        let total = width * height;
        let z = &mut self.zrle;
        tile.clear();
        let kind = z.u8(input).await?;
        let colours = match kind {
            0 | 128 => 0,
            1..=16 => usize::from(kind),
            130..=255 => usize::from(kind - 128),
            _ => return Err(bad()),
        };
        let mut palette = [[0; 4]; 127];
        for colour in &mut palette[..colours] {
            *colour = zrle_colour(z, input).await?;
        }
        let palette = &palette[..colours];
        match kind {
            0 => {
                self.packed.resize(total * 3, 0);
                z.read(input, &mut self.packed).await?;
                tile.extend(self.packed.as_chunks::<3>().0.iter().map(rgba));
            }
            1 => tile.resize(total, palette[0]),
            2..=16 => {
                let bits = match colours {
                    2 => 1,
                    3..=4 => 2,
                    _ => 4,
                };
                let line = (width * bits).div_ceil(8);
                self.packed.resize(line * height, 0);
                z.read(input, &mut self.packed).await?;
                for row in self.packed.chunks_exact(line) {
                    for x in 0..width {
                        let shift = 8 - bits - x * bits % 8;
                        let i = usize::from(row[x * bits / 8] >> shift) & ((1 << bits) - 1);
                        tile.push(*palette.get(i).ok_or_else(bad)?);
                    }
                }
            }
            _ => {
                while tile.len() < total {
                    let (colour, repeats) = if kind == 128 {
                        (zrle_colour(z, input).await?, true)
                    } else {
                        let i = z.u8(input).await?;
                        let colour = palette.get(usize::from(i & 127)).ok_or_else(bad)?;
                        (*colour, i & 128 != 0)
                    };
                    let mut run = 1;
                    let mut more = if repeats { 255 } else { 0 };
                    while more == 255 {
                        more = z.u8(input).await?;
                        run += usize::from(more);
                        if run > total - tile.len() {
                            return Err(bad());
                        }
                    }
                    tile.resize(tile.len() + run, colour);
                }
            }
        }
        Ok(())
    }
}

async fn zrle_colour(z: &mut Zlib, input: &mut (impl AsyncBufRead + Unpin)) -> Result<[u8; 4]> {
    let mut rgb = [0; 3];
    z.read(input, &mut rgb).await?;
    Ok(rgba(&rgb))
}

/// One to three bytes, seven bits in each of the first two.
async fn compact_length(input: &mut (impl AsyncBufRead + Unpin)) -> Result<usize> {
    let mut length = 0;
    for shift in [0, 7, 14] {
        let byte = usize::from(input.read_u8().await.map_err(lost)?);
        if shift == 14 {
            return Ok(length | byte << shift);
        }
        length |= (byte & 127) << shift;
        if byte < 128 {
            break;
        }
    }
    Ok(length)
}

/// Each value came as the difference from what its neighbours suggest.
fn ungradient(row: &mut [u8], above: &[u8]) {
    for i in 0..row.len() {
        let (left, corner) = if i < 3 {
            (0, 0)
        } else {
            (row[i - 3], above[i - 3])
        };
        let guess = i16::from(left) + i16::from(above[i]) - i16::from(corner);
        row[i] = row[i].wrapping_add(guess.clamp(0, 255) as u8);
    }
}
