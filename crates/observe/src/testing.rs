//! The recorded server of `hostdeck-client`, as a source.
use hostdeck_core::Secret;
use hostdeck_core::observe::{ObserveSource, SourceKind, SourceOptions};
use std::ops::Deref;

pub use hostdeck_client::testing::{DirectChannels, Request};

pub struct Server(hostdeck_client::testing::Server);

impl Deref for Server {
    type Target = hostdeck_client::testing::Server;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl Server {
    pub async fn start<const N: usize>(routes: [(&str, u16, &str); N]) -> Self {
        Self(hostdeck_client::testing::Server::start(routes).await)
    }

    /// Source of this kind pointing here, with the token `test-token`.
    pub fn config(&self, kind: SourceKind, options: SourceOptions) -> crate::SourceConfig {
        crate::SourceConfig {
            source: ObserveSource {
                id: "s1".into(),
                name: "test".into(),
                kind,
                url: self.url(),
                options,
                ..ObserveSource::default()
            },
            secret: Some(Secret::new("test-token")),
            channels: None,
        }
    }
}
