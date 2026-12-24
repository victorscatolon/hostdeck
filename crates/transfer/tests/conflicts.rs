//! Conflicts between local folders, without any server.
use async_trait::async_trait;
use hostdeck_core::files::*;
use hostdeck_core::ssh::SshChannels;
use hostdeck_core::{Error, Result};
use hostdeck_transfer::{Files, RemoteProvider, TransferManager, TransferOptions};
use std::sync::Arc;
use std::time::{Duration, Instant};

struct NoServer;

#[async_trait]
impl RemoteProvider for NoServer {
    async fn channels(&self, _: &str) -> Result<Arc<dyn SshChannels>> {
        Err(Error::internal("no server"))
    }
}

/// The answer arrives while the other transfers are still checking their targets. None of them may
/// ask again.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn apply_to_all_reaches_transfers_still_being_checked() {
    let dir = tempfile::tempdir().unwrap();
    let manager = TransferManager::new(
        Files::new(Arc::new(NoServer)),
        TransferOptions {
            parallel: 4,
            auto_retries: 0,
        },
    );
    let at = |path: String| FileRef {
        side: FileSide::Local,
        path: dir.path().join(path).to_string_lossy().into_owned(),
    };
    for round in 0..150 {
        let requests = (0..4).map(|i| {
            let (source, target) = (at(format!("s{round}-{i}")), at(format!("t{round}-{i}")));
            std::fs::write(&source.path, "new").unwrap();
            std::fs::write(&target.path, "old").unwrap();
            TransferRequest {
                source,
                target,
                policy: OverwritePolicy::Ask,
            }
        });
        let ids = manager.enqueue(requests.collect());
        let limit = Instant::now() + Duration::from_secs(10);
        let state = |id: &str| {
            let list = manager.list();
            list.into_iter().find(|t| t.id == id).unwrap().state
        };
        let first = loop {
            let stopped = ids
                .iter()
                .find(|id| state(id.as_str()) == TransferState::Conflict);
            if let Some(id) = stopped {
                break id;
            }
            assert!(Instant::now() < limit, "no conflict in round {round}");
            tokio::task::yield_now().await;
        };
        manager
            .resolve(first, OverwritePolicy::Overwrite, true)
            .unwrap();
        while !ids.iter().all(|id| state(id) == TransferState::Done) {
            let states: Vec<_> = ids.iter().map(|id| state(id)).collect();
            assert!(Instant::now() < limit, "round {round}: {states:?}");
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        for i in 0..4 {
            let target = at(format!("t{round}-{i}"));
            assert_eq!(std::fs::read(target.path).unwrap(), b"new");
        }
        manager.clear_finished();
    }
}
