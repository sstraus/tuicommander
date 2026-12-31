//! Read-only, fileless story projection into mdkb. SQLite remains authoritative.
use super::{StoryStore, store::IngestVersion};
use crate::mdkb_client::{MdkbClient, has_mdkb_store};
use anyhow::{Result, anyhow, bail};
use std::collections::HashMap;
use std::sync::{Arc, LazyLock};
use std::time::Duration;
use tokio::sync::Notify;

const SOURCE: &str = "tuic-stories";
const RETRY_INTERVAL: Duration = Duration::from_secs(30);
static COMMITTED: LazyLock<Notify> = LazyLock::new(Notify::new);

pub(super) fn notify_committed() {
    COMMITTED.notify_one();
}

/// Desktop and headless hosts both own native story mutations. No daemon is
/// launched or restarted here; ingestion is optional and retries a missing one.
pub(crate) fn spawn() {
    tokio::spawn(async {
        let path = crate::db::path(crate::db::TUIC_DB);
        loop {
            if path.is_file() {
                match MdkbClient::connect().await {
                    Ok(mut client) => {
                        let db = path.clone();
                        let opened =
                            tokio::task::spawn_blocking(move || StoryStore::open_at(&db)).await;
                        match opened {
                            Ok(Ok(store)) => {
                                if let Err(error) = sync_store(Arc::new(store), &mut client).await {
                                    tracing::warn!("native story mdkb sync failed: {error:#}");
                                }
                            }
                            other => {
                                tracing::warn!("native story mdkb store unavailable: {other:?}")
                            }
                        }
                    }
                    Err(error) => tracing::debug!("native story mdkb sync deferred: {error}"),
                }
            }
            tokio::select! {
                () = COMMITTED.notified() => {},
                () = tokio::time::sleep(RETRY_INTERVAL) => {},
            }
        }
    });
}

/// Reconcile id+revision inventories on every connection. Reading the document
/// just before sending also catches mutations committed during the inventory RPC.
/// A stale in-flight write cannot overwrite a newer one (mdkb's revision check).
pub(super) async fn sync_store(store: Arc<StoryStore>, client: &mut MdkbClient) -> Result<()> {
    let inventory_store = store.clone();
    let roots = tokio::task::spawn_blocking(move || inventory_store.ingest_ids())
        .await?
        .map_err(|error| anyhow!(error))?;
    let mut failure = None;
    for (root, ids) in roots {
        // One refused root must not stop other admitted projects from syncing.
        if let Err(error) = sync_root(store.clone(), client, &root, ids).await {
            tracing::warn!(project = root, "native story mdkb push failed: {error:#}");
            failure = Some(error);
        }
    }
    failure.map_or(Ok(()), Err)
}

async fn sync_root(
    store: Arc<StoryStore>,
    client: &mut MdkbClient,
    root: &str,
    ids: Vec<IngestVersion>,
) -> Result<()> {
    // The durable ledger outlives checkouts. Keep it for restoration, but do not
    // send roots mdkb cannot resolve or turn removed projects into user warnings.
    if !has_mdkb_store(root) {
        return Ok(());
    }
    let remote: HashMap<_, _> = client
        .external_list(root, SOURCE)
        .await?
        .into_iter()
        .map(|record| (record.id.clone(), record))
        .collect();
    let mut failure = None;
    for version in ids {
        let id = version.id;
        if remote
            .get(&id)
            .is_some_and(|current| current.revision == version.revision)
        {
            continue;
        }
        let item_store = store.clone();
        let item_id = id.clone();
        let record = tokio::task::spawn_blocking(move || item_store.ingest_document(&item_id))
            .await?
            .map_err(|error| anyhow!(error))?;
        if let Some(current) = remote.get(&id) {
            if current.revision > record.revision {
                // Fail visibly rather than overwrite a newer owner's record after
                // restoring an older story database. Ordinary reconnects never rebase.
                failure = Some(anyhow!("mdkb has a newer revision for story {id}"));
                continue;
            }
            if current.revision == record.revision {
                if current.deleted != record.document.is_none() {
                    failure = Some(anyhow!("mdkb has a conflicting story tombstone for {id}"));
                }
                continue;
            }
        }
        let result = match record.document {
            Some(document) => {
                client
                    .external_upsert(root, SOURCE, &id, record.revision, document)
                    .await
            }
            None => {
                client
                    .external_delete(root, SOURCE, &id, record.revision)
                    .await
            }
        };
        if let Err(error) = result {
            // A rejected/oversized document must not starve sibling stories.
            tracing::warn!(story_id = id, "native story mdkb write deferred: {error:#}");
            failure = Some(error);
        }
    }
    // Unknown daemon IDs are not ours to delete: another isolated TUIC instance
    // may index the same root. Only our durable deletion ledger owns tombstones.
    if let Some(error) = failure {
        bail!(error);
    }
    Ok(())
}
