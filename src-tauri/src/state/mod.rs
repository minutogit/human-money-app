// src-tauri/src/state/mod.rs
mod contacts_repo;
mod profile_cache;
mod session_auth;
mod storage;
mod store_registry;
#[cfg(test)]
mod tests;
mod wot_repo;

use crate::session::ActiveProfileCaches;
use human_money_core::app_service::{AppFacadeError, AppService};
use std::sync::Mutex;

use session_auth::OneShotPinGrant;

pub use crate::models::SyncRevocationFields;
pub use crate::services::sync_endpoints::sync_endpoint_key;
pub(crate) use contacts_repo::{
    apply_card_coordinates_to_contact, apply_card_cosigner_veto_pub_to_contact,
    apply_contact_sync_health_batch, apply_contact_update_from_card,
    clear_contact_picture_on_card_tombstone, find_card_in_store,
    find_contact_in_book, format_contact_display_name, format_public_profile_name,
    lookup_contact_name, resolve_display_name,
};
pub use contacts_repo::{
    apply_card_profile_to_contact, apply_revocation_notice,
    apply_revocation_notice_to_address_book, clear_revocation, is_revocation_effective,
    merge_contact_syncs,
};
pub(crate) use profile_cache::{active_own_sync_descriptor, ProfileBatchCommit};
pub use session_auth::{PendingProfileLock, ProfileSessionLock, RequiredAccess};
pub(crate) use storage::{apply_app_notices_update, merge_btree_map_3way, merge_sync_state_3way};
pub use storage::{
    get_outgoing_bundle_bytes, load_known_head_receipts_for_anchor, load_outgoing_bundles,
    prepare_outgoing_history_and_bundle_companions, prepare_receive_history_companion,
    record_known_head_receipts, BackupMirrorState, CompanionBlobBatch, KnownLockHeadsState,
    OutboxMessageClass, OutgoingCompanionBatch, PostOutboxEntry, StoredBackupSyncState,
    StoredPendingTolerancePayment, StoredPostPollCache, StoredPostState, StoredPrecommitL2Evidence,
    StoredSyncAdmin, StoredSyncState,
};
pub use store_registry::*;
pub use wot_repo::{canonicalize_did, DidWotSigner};

#[cfg(test)]
use wot_repo::truncate_did;

pub(in crate::state) fn app_state_err(message: String) -> AppFacadeError {
    AppFacadeError::App(human_money_core::error::AppError::StateConflict { message })
}

#[derive(Debug, Clone)]
pub struct PendingCheckoutCatchup {
    pub session_generation: u64,
    pub anchor_id: [u8; 32],
    pub manifest: human_money_core::humoco_proto::manifest::AnchorManifest,
    pub init_t_id: Option<String>,
    pub probe_cache:
        std::collections::BTreeMap<String, crate::sync_client::FrontendLockServerProbeResult>,
    pub dispatch: crate::gateway_resolver::CommitteeDispatchResult,
}

pub const MAX_APP_NOTICES: usize = 50;
pub const BUNDLE_RETENTION_DAYS: i64 = 90;
pub const ONE_SHOT_PIN_GRANT_PREFIX: &str = "hmc_grant_";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SyncWakeRequest {
    #[serde(default)]
    pub seal: bool,
    #[serde(default)]
    pub local_backup: bool,
    #[serde(default)]
    pub sync_backup: bool,
    #[serde(default)]
    pub sync_backup_force: bool,
    #[serde(default)]
    pub post: bool,
    #[serde(default)]
    pub market: bool,
    #[serde(default)]
    pub market_force_upload: bool,
    #[serde(default)]
    pub sync_members: bool,
}

impl SyncWakeRequest {
    pub fn merge(&mut self, other: Self) {
        self.seal |= other.seal;
        self.local_backup |= other.local_backup;
        self.sync_backup |= other.sync_backup;
        self.sync_backup_force |= other.sync_backup_force;
        self.post |= other.post;
        self.market |= other.market;
        self.market_force_upload |= other.market_force_upload;
        self.sync_members |= other.sync_members;
    }

    pub fn is_empty(&self) -> bool {
        !(self.seal
            || self.local_backup
            || self.sync_backup
            || self.sync_backup_force
            || self.post
            || self.market
            || self.market_force_upload
            || self.sync_members)
    }
}

#[derive(Debug, Clone)]
pub struct SyncCoordinatorControl {
    pub is_online: bool,
    pub is_wifi: bool,
    pub is_visible: bool,
    pub visibility_changed_to_visible: bool,
    pub pending_wake: SyncWakeRequest,
    pub origin_cooldowns: std::collections::HashMap<String, std::time::Instant>,
    pub write_unauthorized_origins: std::collections::HashMap<String, std::time::Instant>,
}

impl Default for SyncCoordinatorControl {
    fn default() -> Self {
        Self {
            is_online: true,
            is_wifi: true,
            is_visible: true,
            visibility_changed_to_visible: false,
            pending_wake: SyncWakeRequest::default(),
            origin_cooldowns: std::collections::HashMap::new(),
            write_unauthorized_origins: std::collections::HashMap::new(),
        }
    }
}

/// Central application state shared across Tauri commands and background workers.
///
/// # Lock Ordering Invariant
/// Whenever multiple mutexes on `AppState` must be acquired simultaneously,
/// acquire them strictly in the following total order to prevent deadlocks:
/// `recovery_op_lock -> backup_op_lock -> post_op_lock -> market_op_lock -> service -> profile_caches`.
/// `active_profile_lock`, `sync_control`, and `one_shot_pin_grant` are leaf mutexes never held while acquiring `service` or across `.await`.
///
/// Never hold any `std::sync::MutexGuard` across an `.await` point.
pub struct AppState {
    pub service: Mutex<AppService>,
    pub profile_caches: Mutex<Option<ActiveProfileCaches>>,
    pub session_generation: std::sync::atomic::AtomicU64,
    pub(in crate::state) session_gen_tx: tokio::sync::watch::Sender<u64>,
    pub recovery_op_lock: tokio::sync::Mutex<()>,
    pub backup_op_lock: tokio::sync::Mutex<()>,
    pub post_op_lock: tokio::sync::Mutex<()>,
    pub market_op_lock: tokio::sync::Mutex<()>,
    pub startup_launch_items: Mutex<Vec<String>>,
    pub sync_control: Mutex<SyncCoordinatorControl>,
    pub sync_coordinator_wake: std::sync::Arc<tokio::sync::Notify>,
    pub intent_reconciliation_wake: std::sync::Arc<tokio::sync::Notify>,
    pub intent_reconciliation_in_flight: std::sync::Arc<Mutex<std::collections::HashSet<String>>>,
    pub pending_checkout_catchups: std::sync::Arc<Mutex<Vec<PendingCheckoutCatchup>>>,
    pub sync_connect_cancel: Mutex<Option<std::sync::Arc<std::sync::atomic::AtomicBool>>>,
    pub(in crate::state) session_lock_dir: Option<std::path::PathBuf>,
    pub(in crate::state) active_profile_lock: Mutex<Option<ProfileSessionLock>>,
    pub(in crate::state) one_shot_pin_grant: Mutex<Option<OneShotPinGrant>>,
}

impl AppState {
    pub fn new(service: AppService) -> Self {
        let (initial_gen, initial_caches) =
            match service.with_wallet(|w| w.get_user_id().to_string()) {
                Ok(owner_did) if service.is_wallet_unlocked() => {
                    (1u64, Some(ActiveProfileCaches::new(1, owner_did)))
                }
                _ => (0u64, None),
            };
        let (session_gen_tx, _) = tokio::sync::watch::channel(initial_gen);
        Self {
            service: Mutex::new(service),
            profile_caches: Mutex::new(initial_caches),
            session_generation: std::sync::atomic::AtomicU64::new(initial_gen),
            session_gen_tx,
            recovery_op_lock: tokio::sync::Mutex::new(()),
            backup_op_lock: tokio::sync::Mutex::new(()),
            post_op_lock: tokio::sync::Mutex::new(()),
            market_op_lock: tokio::sync::Mutex::new(()),
            startup_launch_items: Mutex::new(Vec::new()),
            sync_control: Mutex::new(SyncCoordinatorControl::default()),
            sync_coordinator_wake: std::sync::Arc::new(tokio::sync::Notify::new()),
            intent_reconciliation_wake: std::sync::Arc::new(tokio::sync::Notify::new()),
            intent_reconciliation_in_flight: std::sync::Arc::new(Mutex::new(
                std::collections::HashSet::new(),
            )),
            pending_checkout_catchups: std::sync::Arc::new(Mutex::new(Vec::new())),
            sync_connect_cancel: Mutex::new(None),
            session_lock_dir: None,
            active_profile_lock: Mutex::new(None),
            one_shot_pin_grant: Mutex::new(None),
        }
    }

    pub fn drain_pending_checkout_catchups(
        &self,
        service: &mut AppService,
        expected_generation: u64,
        password: Option<&str>,
    ) -> usize {
        if !self.is_generation_current(expected_generation)
            || (password.is_none() && !service.is_session_active())
        {
            return 0;
        }
        let items: Vec<PendingCheckoutCatchup> = {
            let Ok(mut guard) = self.pending_checkout_catchups.lock() else {
                return 0;
            };
            std::mem::take(&mut *guard)
        };
        if items.is_empty() {
            return 0;
        }
        let mut processed_count = 0usize;
        let mut wallet_changed = false;
        for item in items {
            if item.session_generation != expected_generation {
                continue;
            }
            processed_count += 1;
            if !item.dispatch.receipts.is_empty() {
                let _ = record_known_head_receipts(
                    service,
                    &item.anchor_id,
                    &item.dispatch.receipts,
                    password,
                );
            }
            if !item.dispatch.equivocation_proofs.is_empty() {
                let now_secs = crate::sync_client::current_unix_timestamp().max(1);
                for eq in &item.dispatch.equivocation_proofs {
                    if matches!(
                        crate::l2_lifecycle::record_equivocation_and_refresh_cache(
                            self,
                            service,
                            &item.probe_cache,
                            eq,
                            now_secs,
                            password,
                        ),
                        Ok(true)
                    ) {
                        wallet_changed = true;
                    }
                }
            }
            if let Some(ref init_key) = item.init_t_id {
                if matches!(
                    service.merge_l2_receipts_for_voucher(
                        init_key,
                        &item.anchor_id,
                        &item.manifest,
                        &item.dispatch.receipts,
                        password,
                    ),
                    Ok(true)
                ) {
                    wallet_changed = true;
                }
            }
        }
        if wallet_changed {
            self.wake_sync_coordinator(SyncWakeRequest {
                seal: true,
                ..Default::default()
            });
        }
        processed_count
    }

    /// Cancels any previous in-flight starter/list connect attempt and returns a fresh per-attempt flag.
    pub fn begin_sync_connect_attempt(&self) -> std::sync::Arc<std::sync::atomic::AtomicBool> {
        let token = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let mut guard = self
            .sync_connect_cancel
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if let Some(prev) = guard.replace(std::sync::Arc::clone(&token)) {
            prev.store(true, std::sync::atomic::Ordering::SeqCst);
        }
        token
    }

    /// Signals cancellation for whichever starter/list connect attempt is currently active.
    pub fn cancel_active_sync_connect(&self) {
        let guard = self
            .sync_connect_cancel
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if let Some(active) = guard.as_ref() {
            active.store(true, std::sync::atomic::Ordering::SeqCst);
        }
    }

    /// Clears the active cancel token slot only if it still points to `token`.
    pub fn finish_sync_connect_attempt(
        &self,
        token: &std::sync::Arc<std::sync::atomic::AtomicBool>,
    ) {
        let mut guard = self
            .sync_connect_cancel
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if guard
            .as_ref()
            .is_some_and(|active| std::sync::Arc::ptr_eq(active, token))
        {
            *guard = None;
        }
    }
}
