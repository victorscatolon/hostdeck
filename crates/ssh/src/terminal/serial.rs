use super::{
    Backend, Finite, FlowOptions, Source, TerminalReceiver, TerminalSession, create, ending,
    run_once,
};
use bytes::Bytes;
use hostdeck_core::model::{SerialFlow, SerialParity};
use hostdeck_core::ssh::{SerialPort as PortInfo, TerminalEvent, TerminalSize};
use hostdeck_core::{Error, ErrorCode, Result};
use serial2_tokio::{CharSize, FlowControl, Parity, SerialPort, Settings, StopBits};
use std::io::ErrorKind;
use std::path::Path;
use std::sync::Arc;

#[derive(Debug, Clone)]
pub struct SerialOptions {
    /// "COM3" or "/dev/ttyUSB0".
    pub port: String,
    pub baud_rate: u32,
    pub data_bits: u8,
    pub stop_bits: u8,
    pub parity: SerialParity,
    pub flow_control: SerialFlow,
    pub flow: FlowOptions,
}

fn open(options: &SerialOptions) -> Result<SerialPort> {
    let size = match options.data_bits {
        5 => CharSize::Bits5,
        6 => CharSize::Bits6,
        7 => CharSize::Bits7,
        8 => CharSize::Bits8,
        n => return Err(Error::invalid(format!("invalid number of data bits: {n}"))),
    };
    let stop = match options.stop_bits {
        1 => StopBits::One,
        2 => StopBits::Two,
        n => return Err(Error::invalid(format!("invalid number of stop bits: {n}"))),
    };
    if options.baud_rate == 0 {
        return Err(Error::invalid("the speed of the serial port is zero"));
    }
    let port = &options.port;
    let settings = |mut settings: Settings| {
        settings.set_raw();
        settings.set_baud_rate(options.baud_rate)?;
        settings.set_char_size(size);
        settings.set_stop_bits(stop);
        settings.set_parity(match options.parity {
            SerialParity::None => Parity::None,
            SerialParity::Odd => Parity::Odd,
            SerialParity::Even => Parity::Even,
        });
        settings.set_flow_control(match options.flow_control {
            SerialFlow::None => FlowControl::None,
            SerialFlow::Software => FlowControl::XonXoff,
            SerialFlow::Hardware => FlowControl::RtsCts,
        });
        Ok(settings)
    };
    let open = SerialPort::open(port, settings).map_err(|e| {
        let (code, message) = match e.kind() {
            ErrorKind::NotFound => (
                ErrorCode::NotFound,
                format!("the serial port {port} was not found"),
            ),
            ErrorKind::PermissionDenied => (
                ErrorCode::PermissionDenied,
                format!("the serial port {port} is in use or your user may not open it"),
            ),
            _ => (
                ErrorCode::Io,
                format!("could not open the serial port {port} with these settings"),
            ),
        };
        Error::new(code, message).with_detail(e.to_string())
    })?;
    // Many devices only talk when they see a terminal ready. Adapters without these lines refuse.
    let _ = open.set_dtr(true);
    if options.flow_control != SerialFlow::Hardware {
        let _ = open.set_rts(true);
    }
    Ok(open)
}

struct Reader {
    port: Arc<SerialPort>,
    buf: Vec<u8>,
    error: Option<std::io::Error>,
}

impl Source for Reader {
    async fn next(&mut self) -> Option<Bytes> {
        match self.port.read(&mut self.buf).await {
            Ok(n @ 1..) => Some(Bytes::copy_from_slice(&self.buf[..n])),
            // A serial line has no end: the adapter was unplugged.
            Ok(_) => {
                self.error = Some(std::io::Error::other("the serial port was disconnected"));
                None
            }
            Err(e) => {
                self.error = Some(e);
                None
            }
        }
    }
}

impl Finite for Reader {
    fn end(self) -> TerminalEvent {
        ending(self.error)
    }
}

/// Opens a serial port of this computer. The size of the terminal has no use on a serial line.
pub async fn open_serial_terminal(
    options: SerialOptions,
) -> Result<(TerminalSession, TerminalReceiver)> {
    // Opening may take seconds, such as on a Bluetooth port.
    let (port, flow) =
        tokio::task::spawn_blocking(move || open(&options).map(|port| (port, options.flow)))
            .await
            .map_err(|_| Error::internal("the opening of the serial port was interrupted"))??;
    let port = Arc::new(port);
    let (session, receiver, io) = create(TerminalSize { cols: 80, rows: 24 }, flow);
    let Backend {
        mut input,
        output,
        connected,
        stop,
        size: _,
    } = io;
    let reader = Reader {
        port: port.clone(),
        buf: vec![0; 8 * 1024],
        error: None,
    };
    let feed = async move {
        while let Some(data) = input.recv().await {
            if port.write_all(&data).await.is_err() {
                break;
            }
        }
        std::future::pending::<()>().await;
    };
    tokio::spawn(run_once(stop, connected, output, reader, feed));
    Ok((session, receiver))
}

/// Serial ports of this computer. Blocking.
pub fn serial_ports() -> Result<Vec<PortInfo>> {
    let mut ports: Vec<PortInfo> = SerialPort::available_ports()?
        .iter()
        .map(|path| PortInfo {
            name: path.to_string_lossy().into_owned(),
            description: description(path),
        })
        .collect();
    // COM2 before COM10.
    ports.sort_by(|a, b| (a.name.len(), &a.name).cmp(&(b.name.len(), &b.name)));
    Ok(ports)
}

/// Name of the USB adapter, which Linux keeps a few folders above the port.
fn description(port: &Path) -> Option<String> {
    let device = Path::new("/sys/class/tty")
        .join(port.file_name()?)
        .join("device");
    let device = device.canonicalize().ok()?;
    device.ancestors().take(4).find_map(|dir| {
        let name = std::fs::read_to_string(dir.join("product")).ok()?;
        Some(name.trim().to_owned()).filter(|n| !n.is_empty())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn options(port: &str) -> SerialOptions {
        SerialOptions {
            port: port.into(),
            baud_rate: 115_200,
            data_bits: 8,
            stop_bits: 1,
            parity: SerialParity::None,
            flow_control: SerialFlow::None,
            flow: FlowOptions::default(),
        }
    }

    #[tokio::test]
    async fn refuses_what_does_not_exist() {
        let code = async |o| open_serial_terminal(o).await.err().unwrap().code;
        let missing = options(if cfg!(windows) {
            "COM250"
        } else {
            "/dev/ttyNONE"
        });
        assert_eq!(code(missing.clone()).await, ErrorCode::NotFound);
        for bad in [
            SerialOptions {
                data_bits: 9,
                ..missing.clone()
            },
            SerialOptions {
                stop_bits: 0,
                ..missing.clone()
            },
            SerialOptions {
                baud_rate: 0,
                ..missing.clone()
            },
        ] {
            assert_eq!(code(bad).await, ErrorCode::InvalidInput);
        }
        serial_ports().unwrap();
    }

    /// A pseudo-terminal behaves like a port, without the speed.
    #[cfg(unix)]
    #[tokio::test]
    async fn talks_over_a_port() {
        use super::super::TerminalOutput;
        use hostdeck_core::ssh::ConnectionState;
        use portable_pty::{PtySize, native_pty_system};
        use std::io::{Read, Write};

        let pair = native_pty_system().openpty(PtySize::default()).unwrap();
        let name = pair.master.tty_name().unwrap();
        let mut device = pair.master.try_clone_reader().unwrap();
        let mut keys = pair.master.take_writer().unwrap();
        let (session, mut rx) = open_serial_terminal(options(&name.to_string_lossy()))
            .await
            .unwrap();
        drop(pair.slave);
        session.write(b"at\r").await.unwrap();
        let (device, got) = tokio::task::spawn_blocking(move || {
            let mut got = [0; 3];
            device.read_exact(&mut got).unwrap();
            (device, got)
        })
        .await
        .unwrap();
        // Raw: the CR is not translated.
        assert_eq!(&got, b"at\r");
        keys.write_all(b"\xffok\r\n").unwrap();
        let Some(TerminalOutput::Data(data)) = rx.recv().await else {
            panic!("no output");
        };
        assert_eq!(data, b"\xffok\r\n");
        // Unplugged.
        drop((device, keys, pair.master));
        let end = rx.recv().await;
        assert!(
            matches!(
                end,
                Some(TerminalOutput::Event(TerminalEvent::Connection {
                    state: ConnectionState::Disconnected { reason: Some(_) }
                }))
            ),
            "{end:?}"
        );
    }
}
