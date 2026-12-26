//! The recorded server of `portopus-client`, as a source.
use portopus_core::Secret;
use portopus_core::observe::{ObserveSource, SourceKind, SourceOptions};
use std::ops::Deref;

pub use portopus_client::testing::{DirectChannels, Request};

pub struct Server(portopus_client::testing::Server);

impl Deref for Server {
    type Target = portopus_client::testing::Server;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl Server {
    pub async fn start<const N: usize>(routes: [(&str, u16, &str); N]) -> Self {
        Self(portopus_client::testing::Server::start(routes).await)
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
