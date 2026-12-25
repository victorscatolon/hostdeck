use crate::{DesktopReceiver, DesktopSession, DesktopTarget};
use hostdeck_core::ssh::{BoxStream, SshDelegate};
use hostdeck_core::{Error, ErrorCode, Result};
use std::sync::Arc;

pub(crate) async fn open(
    _stream: BoxStream,
    _target: DesktopTarget,
    _delegate: Arc<dyn SshDelegate>,
) -> Result<(DesktopSession, DesktopReceiver)> {
    Err(Error::new(ErrorCode::Unsupported, "not implemented"))
}
