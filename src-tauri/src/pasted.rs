//! Clipboard of the terminals. Programs in a terminal only receive text, so a pasted image is saved
//! to a file and its path is what gets pasted: coding agents turn it back into an image.
use portopus_core::{Error, ErrorCode, Result, new_id};
use serde::Serialize;
use std::fs::{File, OpenOptions};
use std::io::BufWriter;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// An agent may read the image again when a conversation is resumed.
const KEEP: Duration = Duration::from_secs(7 * 24 * 60 * 60);
const PREFIX: &str = "image-";

#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", tag = "type")]
pub enum Clip {
    Empty,
    Text { text: String },
    Files { paths: Vec<String> },
}

#[derive(Clone)]
pub struct PastedImages {
    dir: PathBuf,
}

fn failed(e: impl std::fmt::Display) -> Error {
    Error::new(ErrorCode::Io, format!("clipboard: {e}"))
}

/// A format the clipboard does not have is not a failure.
fn available<T>(got: Result<T, arboard::Error>) -> Result<Option<T>> {
    match got {
        Ok(value) => Ok(Some(value)),
        Err(arboard::Error::ContentNotAvailable) => Ok(None),
        Err(e) => Err(failed(e)),
    }
}

impl PastedImages {
    pub fn new(dir: PathBuf) -> Self {
        remove_older(&dir, KEEP);
        Self { dir }
    }

    /// Files come first, because some systems also offer their names as text. Text comes before the
    /// image, because spreadsheets offer a picture of the copied cells.
    pub fn read_clipboard(&self) -> Result<Clip> {
        let mut clipboard = arboard::Clipboard::new().map_err(failed)?;
        let files = available(clipboard.get().file_list())?.unwrap_or_default();
        if !files.is_empty() {
            let paths = files.iter().map(|p| p.to_string_lossy().into()).collect();
            return Ok(Clip::Files { paths });
        }
        if let Some(text) = available(clipboard.get_text())?.filter(|t| !t.is_empty()) {
            return Ok(Clip::Text { text });
        }
        let Some(image) = available(clipboard.get_image())? else {
            return Ok(Clip::Empty);
        };
        let path = self.save(image.width, image.height, &image.bytes)?;
        Ok(Clip::Files {
            paths: vec![path.to_string_lossy().into()],
        })
    }

    fn save(&self, width: usize, height: usize, rgba: &[u8]) -> Result<PathBuf> {
        let size = |n: usize| u32::try_from(n).map_err(failed);
        let (width, height) = (size(width)?, size(height)?);
        std::fs::create_dir_all(&self.dir)?;
        let path = self.dir.join(format!("{PREFIX}{}.png", new_id()));
        let written = write_png(private_file(&path)?, width, height, rgba);
        if written.is_err() {
            let _ = std::fs::remove_file(&path);
        }
        written.map(|()| path)
    }
}

fn private_file(path: &Path) -> Result<File> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    Ok(options.open(path)?)
}

fn write_png(file: File, width: u32, height: u32, rgba: &[u8]) -> Result<()> {
    let mut encoder = png::Encoder::new(BufWriter::new(file), width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::Fast);
    let mut writer = encoder.write_header().map_err(failed)?;
    writer.write_image_data(rgba).map_err(failed)?;
    writer.finish().map_err(failed)
}

fn remove_older(dir: &Path, age: Duration) {
    let Ok(items) = std::fs::read_dir(dir) else {
        return;
    };
    for item in items.flatten() {
        let ours = item.file_name().to_string_lossy().starts_with(PREFIX);
        let old = item
            .metadata()
            .and_then(|m| m.modified())
            .is_ok_and(|m| SystemTime::now().duration_since(m).is_ok_and(|d| d >= age));
        if ours
            && old
            && let Err(e) = std::fs::remove_file(item.path())
        {
            tracing::debug!("could not remove an old pasted image: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp() -> PathBuf {
        std::env::temp_dir().join(format!("portopus-pasted-{}", new_id()))
    }

    #[test]
    fn saves_the_same_pixels() {
        let images = PastedImages::new(temp());
        let rgba: Vec<u8> = (0..3 * 2 * 4).collect();
        let path = images.save(3, 2, &rgba).unwrap();
        let file = std::io::BufReader::new(File::open(&path).unwrap());
        let mut reader = png::Decoder::new(file).read_info().unwrap();
        let mut out = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut out).unwrap();
        assert_eq!((info.width, info.height), (3, 2));
        assert_eq!(out, rgba);
        std::fs::remove_dir_all(&images.dir).unwrap();
    }

    #[test]
    fn a_bad_image_leaves_nothing_behind() {
        let images = PastedImages::new(temp());
        assert!(images.save(10, 10, &[0; 4]).is_err());
        assert_eq!(std::fs::read_dir(&images.dir).unwrap().count(), 0);
        std::fs::remove_dir_all(&images.dir).unwrap();
    }

    #[test]
    fn cleaning_only_touches_old_images() {
        let dir = temp();
        std::fs::create_dir_all(&dir).unwrap();
        for name in ["image-1.png", "other.txt"] {
            std::fs::write(dir.join(name), "x").unwrap();
        }
        remove_older(&dir, KEEP);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2);
        remove_older(&dir, Duration::ZERO);
        assert!(!dir.join("image-1.png").exists());
        assert!(dir.join("other.txt").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
