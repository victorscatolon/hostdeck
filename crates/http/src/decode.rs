//! Removes `Content-Encoding` as the body arrives, without ever producing more than allowed.
use flate2::write::{DeflateDecoder, MultiGzDecoder, ZlibDecoder};
use ruzstd::decoding::errors::{FrameDecoderError, ReadFrameHeaderError};
use ruzstd::decoding::{BlockDecodingStrategy, FrameDecoder};
use std::io::{self, Write};

/// More layers than this only exist to waste time.
const MAX_LAYERS: usize = 4;
const WINDOW: u64 = 32 << 20;

/// End of the chain: keeps up to `room` bytes.
#[derive(Default)]
struct Tap {
    out: Vec<u8>,
    room: usize,
    full: bool,
}

trait Stage: Send {
    fn feed(&mut self, data: &[u8]) -> io::Result<()>;
    /// Nothing else comes: fails if what came is incomplete.
    fn end(&mut self) -> io::Result<()>;
    fn tap(&mut self) -> &mut Tap;
}

impl Stage for Tap {
    fn feed(&mut self, data: &[u8]) -> io::Result<()> {
        let fits = self.room.min(data.len());
        self.out.extend_from_slice(&data[..fits]);
        self.room -= fits;
        if fits < data.len() {
            self.full = true;
            return Err(io::Error::other("over the limit"));
        }
        Ok(())
    }
    fn end(&mut self) -> io::Result<()> {
        Ok(())
    }
    fn tap(&mut self) -> &mut Tap {
        self
    }
}

struct Next(Box<dyn Stage>);

impl Write for Next {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.0.feed(data)?;
        Ok(data.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

struct Gzip(MultiGzDecoder<Next>);
impl Stage for Gzip {
    fn feed(&mut self, data: &[u8]) -> io::Result<()> {
        self.0.write_all(data)?;
        self.0.flush()
    }
    fn end(&mut self) -> io::Result<()> {
        self.0.try_finish()?;
        self.0.get_mut().0.end()
    }
    fn tap(&mut self) -> &mut Tap {
        self.0.get_mut().0.tap()
    }
}

/// "deflate" is zlib by the letter, and raw in some servers.
enum Deflate {
    Start(Vec<u8>, Option<Next>),
    Zlib(ZlibDecoder<Next>),
    Raw(DeflateDecoder<Next>),
}
impl Stage for Deflate {
    fn feed(&mut self, data: &[u8]) -> io::Result<()> {
        if let Self::Start(start, next) = self {
            start.extend_from_slice(data);
            let [first, second, ..] = start[..] else {
                return Ok(());
            };
            let Some(next) = next.take() else {
                return Ok(());
            };
            let start = std::mem::take(start);
            let zlib = first & 0x0f == 8 && u16::from_be_bytes([first, second]).is_multiple_of(31);
            *self = if zlib {
                Self::Zlib(ZlibDecoder::new(next))
            } else {
                Self::Raw(DeflateDecoder::new(next))
            };
            return self.feed(&start);
        }
        match self {
            Self::Start(..) => Ok(()),
            Self::Zlib(d) => d.write_all(data).and_then(|()| d.flush()),
            Self::Raw(d) => d.write_all(data).and_then(|()| d.flush()),
        }
    }
    fn end(&mut self) -> io::Result<()> {
        match self {
            Self::Start(start, _) if start.is_empty() => Ok(()),
            Self::Start(..) => Err(io::ErrorKind::UnexpectedEof.into()),
            Self::Zlib(d) => d.try_finish().and_then(|()| d.get_mut().0.end()),
            Self::Raw(d) => d.try_finish().and_then(|()| d.get_mut().0.end()),
        }
    }
    fn tap(&mut self) -> &mut Tap {
        match self {
            Self::Start(_, Some(next)) => next.0.tap(),
            // Only while `feed` replaces it; there is always one.
            Self::Start(_, next @ None) => next.insert(Next(Box::<Tap>::default())).0.tap(),
            Self::Zlib(d) => d.get_mut().0.tap(),
            Self::Raw(d) => d.get_mut().0.tap(),
        }
    }
}

struct Brotli(Box<brotli::DecompressorWriter<Next>>);
impl Stage for Brotli {
    fn feed(&mut self, data: &[u8]) -> io::Result<()> {
        self.0.write_all(data)?;
        self.0.flush()
    }
    fn end(&mut self) -> io::Result<()> {
        self.0.close()?;
        self.0.get_mut().0.end()
    }
    fn tap(&mut self) -> &mut Tap {
        self.0.get_mut().0.tap()
    }
}

struct Zstd {
    decoder: FrameDecoder,
    /// Received and not decoded: less than one block.
    input: Vec<u8>,
    in_frame: bool,
    /// The frame ends with a checksum.
    checksum: bool,
    skip: usize,
    next: Next,
}
impl Zstd {
    /// Size of the next block with its header, and whether it is the last.
    fn block(&self) -> Option<(usize, bool)> {
        let [a, b, c, ..] = self.input[..] else {
            return None;
        };
        let header = u32::from_le_bytes([a, b, c, 0]);
        // A run-length block has a single byte.
        let size = if header >> 1 & 3 == 1 { 1 } else { header >> 3 };
        Some((3 + size as usize, header & 1 == 1))
    }
}
impl Stage for Zstd {
    fn feed(&mut self, data: &[u8]) -> io::Result<()> {
        self.input.extend_from_slice(data);
        loop {
            let skipped = self.skip.min(self.input.len());
            self.input.drain(..skipped);
            self.skip -= skipped;
            if self.input.is_empty() {
                return Ok(());
            }
            if !self.in_frame {
                let mut source = &self.input[..];
                match self.decoder.reset(&mut source) {
                    Ok(()) => {
                        let used = self.input.len() - source.len();
                        self.checksum = self.input[4] & 4 != 0;
                        self.input.drain(..used);
                        self.in_frame = true;
                    }
                    Err(FrameDecoderError::ReadFrameHeaderError(
                        ReadFrameHeaderError::SkipFrame { length, .. },
                    )) => {
                        self.input.drain(..8);
                        self.skip = length as usize;
                        continue;
                    }
                    // The longest header has 18 bytes.
                    Err(_) if self.input.len() < 18 => return Ok(()),
                    Err(e) => return Err(io::Error::other(e)),
                }
            }
            let Some((size, last)) = self.block() else {
                return Ok(());
            };
            if size > (128 << 10) + 3 {
                return Err(io::ErrorKind::InvalidData.into());
            }
            let need = size + if last && self.checksum { 4 } else { 0 };
            if self.input.len() < need {
                return Ok(());
            }
            let mut source = &self.input[..need];
            self.decoder
                .decode_blocks(&mut source, BlockDecodingStrategy::UptoBlocks(1))
                .map_err(io::Error::other)?;
            self.input.drain(..need);
            self.decoder.collect_to_writer(&mut self.next)?;
            if last {
                self.in_frame = false;
            }
        }
    }
    fn end(&mut self) -> io::Result<()> {
        if self.in_frame || self.skip > 0 || !self.input.is_empty() {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        self.next.0.end()
    }
    fn tap(&mut self) -> &mut Tap {
        self.next.0.tap()
    }
}

pub(crate) struct Decoder {
    chain: Box<dyn Stage>,
    received: bool,
    plain: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Decoded {
    More,
    /// The limit was reached: the rest is not wanted.
    Full,
}

impl Decoder {
    /// An unknown encoding is left as it came.
    pub fn new(encodings: &str) -> Self {
        let names: Vec<String> = encodings
            .split(',')
            .map(|e| e.trim().to_ascii_lowercase())
            .filter(|e| !e.is_empty() && e != "identity")
            .collect();
        let known =
            |e: &String| matches!(e.as_str(), "gzip" | "x-gzip" | "deflate" | "br" | "zstd");
        let mut chain: Box<dyn Stage> = Box::<Tap>::default();
        let supported = names.len() <= MAX_LAYERS && names.iter().all(known);
        let plain = names.is_empty() || !supported;
        if !plain {
            // The last one applied is the first to come out.
            for name in &names {
                let next = Next(chain);
                chain = match name.as_str() {
                    "gzip" | "x-gzip" => Box::new(Gzip(MultiGzDecoder::new(next))),
                    "deflate" => Box::new(Deflate::Start(Vec::new(), Some(next))),
                    "br" => Box::new(Brotli(Box::new(brotli::DecompressorWriter::new(
                        next,
                        16 << 10,
                    )))),
                    _ => {
                        let mut decoder = FrameDecoder::new();
                        decoder.set_max_window_size(WINDOW);
                        Box::new(Zstd {
                            decoder,
                            input: Vec::new(),
                            in_frame: false,
                            checksum: false,
                            skip: 0,
                            next,
                        })
                    }
                };
            }
        }
        Self {
            chain,
            received: false,
            plain,
        }
    }

    /// Adds to `out` at most `room` bytes.
    pub fn push(&mut self, data: &[u8], out: &mut Vec<u8>, room: usize) -> io::Result<Decoded> {
        self.received |= !data.is_empty();
        self.run(out, room, |chain| chain.feed(data))
    }

    pub fn finish(&mut self, out: &mut Vec<u8>, room: usize) -> io::Result<Decoded> {
        if !self.received || self.plain {
            return Ok(Decoded::More);
        }
        self.run(out, room, |chain| chain.end())
    }

    fn run(
        &mut self,
        out: &mut Vec<u8>,
        room: usize,
        step: impl FnOnce(&mut dyn Stage) -> io::Result<()>,
    ) -> io::Result<Decoded> {
        let tap = self.chain.tap();
        tap.room = room;
        // Avoids copying: the output is the one of the caller.
        std::mem::swap(&mut tap.out, out);
        let result = step(&mut *self.chain);
        let tap = self.chain.tap();
        std::mem::swap(&mut tap.out, out);
        if tap.full {
            return Ok(Decoded::Full);
        }
        result.map(|()| Decoded::More)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::Compression;
    use flate2::write::{DeflateEncoder, GzEncoder, ZlibEncoder};
    use ruzstd::encoding::{CompressionLevel, compress_to_vec};

    fn gzip(data: &[u8]) -> Vec<u8> {
        let mut e = GzEncoder::new(Vec::new(), Compression::default());
        e.write_all(data).unwrap();
        e.finish().unwrap()
    }
    fn samples(data: &[u8]) -> Vec<(&'static str, Vec<u8>)> {
        let mut zlib = ZlibEncoder::new(Vec::new(), Compression::default());
        zlib.write_all(data).unwrap();
        let mut raw = DeflateEncoder::new(Vec::new(), Compression::default());
        raw.write_all(data).unwrap();
        let mut br = Vec::new();
        {
            let mut e = brotli::CompressorWriter::new(&mut br, 4096, 5, 22);
            e.write_all(data).unwrap();
        }
        let zstd = compress_to_vec(data, CompressionLevel::Fastest);
        vec![
            ("gzip", gzip(data)),
            ("deflate", zlib.finish().unwrap()),
            ("Deflate", raw.finish().unwrap()),
            ("br", br),
            ("zstd", zstd.clone()),
            ("zstd, gzip", gzip(&zstd)),
        ]
    }
    fn decode(
        encoding: &str,
        data: &[u8],
        piece: usize,
        room: usize,
    ) -> io::Result<(Vec<u8>, Decoded)> {
        let mut decoder = Decoder::new(encoding);
        let mut out = Vec::new();
        for chunk in data.chunks(piece) {
            let left = room - out.len();
            if decoder.push(chunk, &mut out, left)? == Decoded::Full {
                return Ok((out, Decoded::Full));
            }
        }
        let left = room - out.len();
        let end = decoder.finish(&mut out, left)?;
        Ok((out, end))
    }
    fn text() -> Vec<u8> {
        (0..60_000)
            .flat_map(|i| format!("line {}\n", i * 7919 % 10007).into_bytes())
            .collect()
    }

    #[test]
    fn decodes_in_any_pieces() {
        for data in [text(), b"x".to_vec(), Vec::new()] {
            for (encoding, packed) in samples(&data) {
                for piece in [1, 7, 4096, usize::MAX] {
                    if piece == 1 && packed.len() > 100_000 {
                        continue;
                    }
                    let (out, _) = decode(encoding, &packed, piece, 1 << 30)
                        .unwrap_or_else(|e| panic!("{encoding} {piece}: {e}"));
                    assert!(
                        out == data,
                        "{encoding} {piece} {} {}",
                        out.len(),
                        data.len()
                    );
                }
            }
        }
    }

    #[test]
    fn a_bomb_stops_at_the_limit() {
        let zeros = vec![0u8; 16 << 20];
        for (encoding, packed) in samples(&zeros) {
            assert!(packed.len() < 400_000, "{encoding}");
            let (out, end) = decode(encoding, &packed, 16 << 10, 1 << 20).unwrap();
            assert_eq!((out.len(), end), (1 << 20, Decoded::Full), "{encoding}");
            assert!(out.capacity() < 8 << 20);
        }
    }

    #[test]
    fn incomplete_and_invalid_data_fail() {
        for (encoding, packed) in samples(&text()) {
            let cut = &packed[..packed.len() / 2];
            assert!(decode(encoding, cut, 1000, 1 << 30).is_err(), "{encoding}");
            assert!(
                decode(
                    encoding,
                    b"certainly not compressed data at all",
                    9,
                    1 << 30
                )
                .is_err(),
                "{encoding}"
            );
        }
    }

    #[test]
    fn each_piece_comes_out_as_it_arrives() {
        // As in a stream of events: nothing may be held until the end.
        let mut e = GzEncoder::new(Vec::new(), Compression::default());
        e.write_all(b"data: 1\n\n").unwrap();
        e.flush().unwrap();
        let mut decoder = Decoder::new("gzip");
        let mut out = Vec::new();
        decoder.push(e.get_ref(), &mut out, 1 << 20).unwrap();
        assert_eq!(out, b"data: 1\n\n");
        let mut br = brotli::CompressorWriter::new(Vec::new(), 4096, 5, 22);
        br.write_all(b"data: 1\n\n").unwrap();
        br.flush().unwrap();
        let mut decoder = Decoder::new("br");
        out.clear();
        decoder.push(br.get_ref(), &mut out, 1 << 20).unwrap();
        assert_eq!(out, b"data: 1\n\n");
    }

    #[test]
    fn unknown_encodings_pass() {
        assert_eq!(decode("aes128gcm", b"abc", 1, 9).unwrap().0, b"abc");
        assert_eq!(
            decode("identity", b"abc", 1, 2).unwrap(),
            (b"ab".to_vec(), Decoded::Full)
        );
    }
}
