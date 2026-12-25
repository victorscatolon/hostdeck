//! Clipboard and sound: what their virtual channels tell the session.
use crate::wire;
use ironrdp::cliprdr::backend::CliprdrBackend;
use ironrdp::cliprdr::pdu::{
    ClipboardFormat, ClipboardFormatId, ClipboardGeneralCapabilityFlags, FileContentsRequest,
    FileContentsResponse, FormatDataRequest, FormatDataResponse, LockDataId,
};
use ironrdp::core::impl_as_any;
use ironrdp::rdpsnd::client::RdpsndClientHandler;
use ironrdp::rdpsnd::pdu::{AudioFormat, PitchPdu, VolumePdu, WaveFormat};
use std::borrow::Cow;
use std::fmt;
use tokio::sync::mpsc;

/// Longest text shared, in bytes of UTF-8.
pub const MAX_TEXT: usize = 1024 * 1024;
/// Only text is ever requested, but its size is known only when it arrives, and a longer message
/// ends the connection.
const MAX_MESSAGE: usize = 64 * 1024 * 1024;

/// Takes note of what the server asked, for the session to answer.
#[derive(Default)]
pub struct Clipboard {
    /// The server wants to know what is copied here.
    pub list: bool,
    /// The server has a new text.
    pub offered: bool,
    /// The server wants the text copied here.
    pub requests: Vec<ClipboardFormatId>,
    /// Text that arrived from the server.
    pub text: Option<String>,
}

impl_as_any!(Clipboard);

/// The libraries may log it, and what was copied is private.
impl fmt::Debug for Clipboard {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Clipboard")
    }
}

impl CliprdrBackend for Clipboard {
    fn max_message_size(&self) -> Option<usize> {
        Some(MAX_MESSAGE)
    }
    /// Only for files, which are not shared.
    fn temporary_directory(&self) -> &str {
        ""
    }
    fn client_capabilities(&self) -> ClipboardGeneralCapabilityFlags {
        ClipboardGeneralCapabilityFlags::USE_LONG_FORMAT_NAMES
    }
    fn on_ready(&mut self) {}
    fn on_request_format_list(&mut self) {
        self.list = true;
    }
    fn on_process_negotiated_capabilities(&mut self, _: ClipboardGeneralCapabilityFlags) {}
    fn on_remote_copy(&mut self, formats: &[ClipboardFormat]) {
        self.offered = formats
            .iter()
            .any(|f| f.id() == ClipboardFormatId::CF_UNICODETEXT);
    }
    fn on_format_data_request(&mut self, request: FormatDataRequest) {
        self.requests.push(request.format);
    }
    fn on_format_data_response(&mut self, response: FormatDataResponse<'_>) {
        if !response.is_error() {
            self.text = decode(response.data());
        }
    }
    fn on_file_contents_request(&mut self, _: FileContentsRequest) {}
    fn on_file_contents_response(&mut self, _: FileContentsResponse<'_>) {}
    fn on_lock(&mut self, _: LockDataId) {}
    fn on_unlock(&mut self, _: LockDataId) {}
}

/// UTF-16 up to the first NUL. `None` if there is nothing or if it is too long.
fn decode(data: &[u8]) -> Option<String> {
    let (units, _) = data.as_chunks::<2>();
    let units = units
        .iter()
        .map(|b| u16::from_le_bytes(*b))
        .take_while(|u| *u != 0);
    let mut text = String::new();
    for c in char::decode_utf16(units) {
        text.push(c.unwrap_or(char::REPLACEMENT_CHARACTER));
        if text.len() > MAX_TEXT {
            tracing::info!("text copied on the remote computer is too long and was ignored");
            return None;
        }
    }
    let text = text.replace("\r\n", "\n");
    (!text.is_empty()).then_some(text)
}

/// Windows expects CR-LF at the end of the lines.
pub fn with_crlf(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\n', "\r\n")
}

#[derive(Debug)]
pub struct Sound {
    /// Sound messages in the format of `wire`.
    pub out: mpsc::UnboundedSender<Vec<u8>>,
}

impl RdpsndClientHandler for Sound {
    fn get_formats(&self) -> &[AudioFormat] {
        &[]
    }
    /// A single one, so the server does not choose a worse one. Every Windows offers PCM.
    fn choose_formats(&self, server: &[AudioFormat]) -> Vec<AudioFormat> {
        let playable = |f: &&AudioFormat| {
            f.format == WaveFormat::PCM
                && f.bits_per_sample == 16
                && (1..=2).contains(&f.n_channels)
                && (8000..=48000).contains(&f.n_samples_per_sec)
        };
        server
            .iter()
            .filter(playable)
            .max_by_key(|f| (f.n_samples_per_sec, f.n_channels))
            .cloned()
            .into_iter()
            .collect()
    }
    fn wave(&mut self, format: &AudioFormat, _: u32, data: Cow<'_, [u8]>) {
        let channels = if format.n_channels == 2 { 2 } else { 1 };
        // Whole samples only.
        let len = data.len() - data.len() % (usize::from(channels) * 2);
        if len > 0 {
            let message = wire::sound(channels, format.n_samples_per_sec, &data[..len]);
            let _ = self.out.send(message);
        }
    }
    fn set_volume(&mut self, _: VolumePdu) {}
    fn set_pitch(&mut self, _: PitchPdu) {}
    fn close(&mut self) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    fn utf16(text: &str) -> Vec<u8> {
        text.encode_utf16().flat_map(u16::to_le_bytes).collect()
    }

    #[test]
    fn text_ends_at_the_nul_and_has_the_lines_of_the_browser() {
        assert_eq!(
            decode(&utf16("ação 🙂\r\nfim\0lixo")).as_deref(),
            Some("ação 🙂\nfim")
        );
        assert_eq!(decode(&utf16("\0")), None);
        assert_eq!(decode(&[]), None);
        // Half a character and half a surrogate pair.
        assert_eq!(decode(&[0x41, 0, 0x42]).as_deref(), Some("A"));
        assert_eq!(decode(&[0x00, 0xD8]).as_deref(), Some("\u{FFFD}"));
        assert_eq!(with_crlf("a\nb\r\nc"), "a\r\nb\r\nc");
    }

    #[test]
    fn text_over_the_limit_is_dropped() {
        assert_eq!(
            decode(&utf16(&"a".repeat(MAX_TEXT))).map(|t| t.len()),
            Some(MAX_TEXT)
        );
        assert_eq!(decode(&utf16(&"a".repeat(MAX_TEXT + 1))), None);
        assert_eq!(decode(&utf16(&"é".repeat(MAX_TEXT / 2 + 1))), None);
    }

    #[test]
    fn a_copied_text_never_appears_in_debug() {
        let clipboard = Clipboard {
            text: Some("segredo".into()),
            ..Default::default()
        };
        assert!(!format!("{clipboard:?}").contains("segredo"));
    }

    fn format(format: WaveFormat, channels: u16, rate: u32, bits: u16) -> AudioFormat {
        let align = channels * bits / 8;
        AudioFormat {
            format,
            n_channels: channels,
            n_samples_per_sec: rate,
            n_avg_bytes_per_sec: rate * u32::from(align),
            n_block_align: align,
            bits_per_sample: bits,
            data: None,
        }
    }

    #[test]
    fn picks_the_best_pcm_and_sends_whole_samples() {
        let (out, mut rx) = mpsc::unbounded_channel();
        let mut sound = Sound { out };
        let best = format(WaveFormat::PCM, 2, 44100, 16);
        let offered = [
            format(WaveFormat::ADPCM, 2, 48000, 16),
            format(WaveFormat::PCM, 1, 44100, 16),
            best.clone(),
            format(WaveFormat::PCM, 2, 22050, 16),
            format(WaveFormat::PCM, 2, 44100, 8),
            format(WaveFormat::PCM, 6, 48000, 16),
            format(WaveFormat::PCM, 2, 192_000, 16),
        ];
        assert_eq!(sound.choose_formats(&offered), std::slice::from_ref(&best));
        assert!(sound.choose_formats(&offered[..1]).is_empty());
        sound.wave(&best, 0, Cow::Borrowed(&[1, 2, 3, 4, 5]));
        assert_eq!(
            rx.try_recv().ok(),
            Some(wire::sound(2, 44100, &[1, 2, 3, 4]))
        );
        sound.wave(&best, 0, Cow::Borrowed(&[1]));
        assert!(rx.try_recv().is_err());
    }
}
