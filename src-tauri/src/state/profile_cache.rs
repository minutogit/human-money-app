// src-tauri/src/state/profile_cache.rs
use super::contacts_repo::{enrich_contact_with_card, enrich_contact_with_wot};
use super::store_registry::{
    serialize_store, StorageTier, StoreSpec, OWN_MEDIA_PREFIX, STORE_ADDRESS_BOOK,
    STORE_APP_NOTICES, STORE_BACKUP_SYNC_STATE, STORE_GUARDIAN_VAULT, STORE_INTERNAL_LIFECYCLE,
    STORE_KEY_SUCCESSORS, STORE_KNOWN_LOCK_HEADS, STORE_L2_LIFECYCLE, STORE_MARKET_CARDS,
    STORE_MARKET_SYNC, STORE_OUTGOING_BUNDLES, STORE_OWN_MARKET_PROFILE, STORE_POST_POLL_CACHE,
    STORE_POST_STATE, STORE_RECOVERY_OWNER, STORE_SECURITY_POLICY, STORE_SERVER_OFFENDERS,
    STORE_SYNC_ADMIN, STORE_TRANSACTION_HISTORY, STORE_UI_PREFERENCES, STORE_WOT_REGISTER,
};
use super::{
    app_state_err, AppState, KnownLockHeadsState, StoredBackupSyncState, StoredPostPollCache,
    StoredPostState, StoredSyncAdmin, StoredSyncState,
};
use crate::models::{FrontendAddressBook, FrontendContact, TransactionRecord};
use crate::session::{ActiveProfileCaches, SessionToken};
use crate::settings::{AppConfigDto, InternalLifecycleState, SecurityPolicy, UiPreferences};
use human_money_core::app_service::{AppFacadeError, AppService};

/// Returns the active own-sync `DropDescriptor` when configured and not revoked.
pub(crate) fn active_own_sync_descriptor(
    admin: Option<&StoredSyncAdmin>,
) -> Option<humoco_market::DropDescriptor> {
    admin
        .filter(|a| a.revocation.is_none())
        .map(|a| a.descriptor.clone())
}

/// Typed tier-aware batch persistence builder replacing `EncryptedBatchCommit`.
///
/// Groups staged stores (plus own-media writes and deletes) by [`StorageTier`],
/// serializes all payloads upfront, and commits fail-closed in strict tier order:
/// 1. `StorageTier::Sealed` (`commit_sealed_changes` — single atomic transaction)
/// 2. `StorageTier::DeviceState` (`save_blobs`)
/// 3. `StorageTier::Cache` (`save_blobs`)
/// 4. [`ActiveProfileCaches`] RAM update
///
/// If a later non-`Sealed` tier fails after an earlier tier already committed to disk,
/// the committed tiers' RAM slots are updated while the failed/skipped tiers' RAM slots
/// are invalidated (`None`) so subsequent reads stay consistent with disk.
#[derive(Default)]
pub(crate) struct ProfileBatchCommit {
    // Sealed stores
    pub security_policy: Option<SecurityPolicy>,
    pub ui_preferences: Option<UiPreferences>,
    pub own_market_profile: Option<crate::models::StoredOwnMarketProfile>,
    pub sync_admin: Option<Option<StoredSyncAdmin>>,
    pub wot: Option<humoco_wot::TrustRegister>,
    pub contacts: Option<FrontendAddressBook>,
    pub post_state: Option<StoredPostState>,
    pub outgoing_bundles: Option<crate::models::StoredOutgoingBundles>,
    pub history: Option<Vec<TransactionRecord>>,
    pub recovery_owner: Option<crate::models::recovery::RecoveryOwnerState>,
    pub guardian_vault: Option<humoco_market::GuardianVaultStore>,
    pub server_offenders: Option<humoco_wot::ServerOffenderList>,
    pub l2_lifecycle: Option<crate::l2_lifecycle::StoredL2LifecycleState>,
    pub key_successors: Option<Vec<humoco_wot::KeySuccessorAttestation>>,
    pub own_media_blobs: Vec<(String, Vec<u8>)>,
    pub sealed_deletes: Vec<String>,
    // DeviceState stores
    pub internal_lifecycle: Option<InternalLifecycleState>,
    pub backup_sync_state: Option<StoredBackupSyncState>,
    pub known_lock_heads: Option<KnownLockHeadsState>,
    // Cache stores
    pub card_store: Option<humoco_market::CardStore>,
    pub sync_state: Option<StoredSyncState>,
    pub post_poll_cache: Option<StoredPostPollCache>,
    pub app_notices: Option<crate::models::StoredAppNotices>,
}

impl ProfileBatchCommit {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_empty(&self) -> bool {
        self.security_policy.is_none()
            && self.ui_preferences.is_none()
            && self.own_market_profile.is_none()
            && self.sync_admin.is_none()
            && self.wot.is_none()
            && self.contacts.is_none()
            && self.post_state.is_none()
            && self.outgoing_bundles.is_none()
            && self.history.is_none()
            && self.recovery_owner.is_none()
            && self.guardian_vault.is_none()
            && self.server_offenders.is_none()
            && self.l2_lifecycle.is_none()
            && self.key_successors.is_none()
            && self.own_media_blobs.is_empty()
            && self.sealed_deletes.is_empty()
            && self.internal_lifecycle.is_none()
            && self.backup_sync_state.is_none()
            && self.known_lock_heads.is_none()
            && self.card_store.is_none()
            && self.sync_state.is_none()
            && self.post_poll_cache.is_none()
            && self.app_notices.is_none()
    }

    pub fn security_policy(&mut self, value: SecurityPolicy) -> &mut Self {
        self.security_policy = Some(value);
        self
    }

    pub fn ui_preferences(&mut self, value: UiPreferences) -> &mut Self {
        self.ui_preferences = Some(value);
        self
    }

    pub fn own_market_profile(
        &mut self,
        value: crate::models::StoredOwnMarketProfile,
    ) -> &mut Self {
        self.own_market_profile = Some(value);
        self
    }

    pub fn sync_admin(&mut self, value: StoredSyncAdmin) -> &mut Self {
        self.sync_admin = Some(Some(value));
        self
    }

    pub fn clear_sync_admin(&mut self) -> &mut Self {
        self.sync_admin = Some(None);
        self
    }

    pub fn wot(&mut self, value: humoco_wot::TrustRegister) -> &mut Self {
        self.wot = Some(value);
        self
    }

    pub fn contacts(&mut self, value: FrontendAddressBook) -> &mut Self {
        self.contacts = Some(value);
        self
    }

    pub fn card_store(&mut self, value: humoco_market::CardStore) -> &mut Self {
        self.card_store = Some(value);
        self
    }

    pub fn sync_state(&mut self, value: StoredSyncState) -> &mut Self {
        self.sync_state = Some(value);
        self
    }

    pub fn post_state(&mut self, value: StoredPostState) -> &mut Self {
        self.post_state = Some(value);
        self
    }

    pub fn post_poll_cache(&mut self, value: StoredPostPollCache) -> &mut Self {
        self.post_poll_cache = Some(value);
        self
    }

    pub fn app_notices(&mut self, value: crate::models::StoredAppNotices) -> &mut Self {
        self.app_notices = Some(value);
        self
    }

    pub fn outgoing_bundles(&mut self, value: crate::models::StoredOutgoingBundles) -> &mut Self {
        self.outgoing_bundles = Some(value);
        self
    }

    pub fn history(&mut self, value: Vec<TransactionRecord>) -> &mut Self {
        self.history = Some(value);
        self
    }

    pub fn recovery_owner(
        &mut self,
        value: crate::models::recovery::RecoveryOwnerState,
    ) -> &mut Self {
        self.recovery_owner = Some(value);
        self
    }

    #[allow(dead_code)]
    pub fn guardian_vault(&mut self, value: humoco_market::GuardianVaultStore) -> &mut Self {
        self.guardian_vault = Some(value);
        self
    }

    #[allow(dead_code)]
    pub fn server_offenders(&mut self, value: humoco_wot::ServerOffenderList) -> &mut Self {
        self.server_offenders = Some(value);
        self
    }

    #[allow(dead_code)]
    pub fn l2_lifecycle(
        &mut self,
        value: crate::l2_lifecycle::StoredL2LifecycleState,
    ) -> &mut Self {
        self.l2_lifecycle = Some(value);
        self
    }

    #[allow(dead_code)]
    pub fn key_successors(&mut self, value: Vec<humoco_wot::KeySuccessorAttestation>) -> &mut Self {
        self.key_successors = Some(value);
        self
    }

    pub fn internal_lifecycle(&mut self, value: InternalLifecycleState) -> &mut Self {
        self.internal_lifecycle = Some(value);
        self
    }

    #[allow(dead_code)]
    pub fn backup_sync_state(&mut self, value: StoredBackupSyncState) -> &mut Self {
        self.backup_sync_state = Some(value);
        self
    }

    #[allow(dead_code)]
    pub fn known_lock_heads(&mut self, value: KnownLockHeadsState) -> &mut Self {
        self.known_lock_heads = Some(value);
        self
    }

    pub fn own_media_blob(&mut self, storage_key: String, bytes: Vec<u8>) -> &mut Self {
        self.own_media_blobs.push((storage_key, bytes));
        self
    }

    pub fn delete_sealed_blob(&mut self, storage_key: String) -> &mut Self {
        self.sealed_deletes.push(storage_key);
        self
    }

    pub fn commit(
        mut self,
        state: &AppState,
        service: &mut AppService,
        password: Option<&str>,
    ) -> Result<(), AppFacadeError> {
        use std::borrow::Cow;

        if self.is_empty() {
            return Ok(());
        }

        fn push_spec<T: serde::Serialize>(
            spec: StoreSpec<T>,
            value: &T,
            sealed: &mut Vec<(Cow<'static, str>, Vec<u8>)>,
            device: &mut Vec<(Cow<'static, str>, Vec<u8>)>,
            cache: &mut Vec<(Cow<'static, str>, Vec<u8>)>,
        ) -> Result<(), AppFacadeError> {
            let entry = (Cow::Borrowed(spec.key), serialize_store(spec, value)?);
            match spec.tier {
                StorageTier::Sealed => sealed.push(entry),
                StorageTier::DeviceState => device.push(entry),
                StorageTier::Cache => cache.push(entry),
            }
            Ok(())
        }

        let mut sealed_writes: Vec<(Cow<'static, str>, Vec<u8>)> =
            Vec::with_capacity(14 + self.own_media_blobs.len());
        let mut device_writes: Vec<(Cow<'static, str>, Vec<u8>)> = Vec::with_capacity(3);
        let mut cache_writes: Vec<(Cow<'static, str>, Vec<u8>)> = Vec::with_capacity(4);

        if let Some(ref val) = self.security_policy {
            push_spec(
                STORE_SECURITY_POLICY,
                val,
                &mut sealed_writes,
                &mut device_writes,
                &mut cache_writes,
            )?;
        }
        if let Some(ref val) = self.ui_preferences {
            push_spec(
                STORE_UI_PREFERENCES,
                val,
                &mut sealed_writes,
                &mut device_writes,
                &mut cache_writes,
            )?;
        }
        if let Some(ref val) = self.own_market_profile {
            push_spec(
                STORE_OWN_MARKET_PROFILE,
                val,
                &mut sealed_writes,
                &mut device_writes,
                &mut cache_writes,
            )?;
        }
        if let Some(ref val) = self.sync_admin {
            push_spec(
                STORE_SYNC_ADMIN,
                val,
                &mut sealed_writes,
                &mut device_writes,
                &mut cache_writes,
            )?;
        }
        if let Some(ref val) = self.wot {
            push_spec(
                STORE_WOT_REGISTER,
                val,
                &mut sealed_writes,
                &mut device_writes,
                &mut cache_writes,
            )?;
        }
        if let Some(ref val) = self.contacts {
            push_spec(
                STORE_ADDRESS_BOOK,
                val,
                &mut sealed_writes,
                &mut device_writes,
                &mut cache_writes,
            )?;
        }
        if let Some(ref val) = self.post_state {
            push_spec(
                STORE_POST_STATE,
                val,
                &mut sealed_writes,
                &mut device_writes,
                &mut cache_writes,
            )?;
        }
        if let Some(ref val) = self.outgoing_bundles {
            push_spec(
                STORE_OUTGOING_BUNDLES,
                val,
                &mut sealed_writes,
                &mut device_writes,
                &mut cache_writes,
            )?;
        }
        if let Some(ref val) = self.history {
            push_spec(
                STORE_TRANSACTION_HISTORY,
                val,
                &mut sealed_writes,
                &mut device_writes,
                &mut cache_writes,
            )?;
        }
        if let Some(ref val) = self.recovery_owner {
            push_spec(
                STORE_RECOVERY_OWNER,
                val,
                &mut sealed_writes,
                &mut device_writes,
                &mut cache_writes,
            )?;
        }
        if let Some(ref val) = self.guardian_vault {
            push_spec(
                STORE_GUARDIAN_VAULT,
                val,
                &mut sealed_writes,
                &mut device_writes,
                &mut cache_writes,
            )?;
        }
        if let Some(ref val) = self.server_offenders {
            push_spec(
                STORE_SERVER_OFFENDERS,
                val,
                &mut sealed_writes,
                &mut device_writes,
                &mut cache_writes,
            )?;
        }
        if let Some(ref val) = self.l2_lifecycle {
            push_spec(
                STORE_L2_LIFECYCLE,
                val,
                &mut sealed_writes,
                &mut device_writes,
                &mut cache_writes,
            )?;
        }
        if let Some(ref val) = self.key_successors {
            push_spec(
                STORE_KEY_SUCCESSORS,
                val,
                &mut sealed_writes,
                &mut device_writes,
                &mut cache_writes,
            )?;
        }
        for (key, bytes) in std::mem::take(&mut self.own_media_blobs) {
            debug_assert!(
                key.starts_with(OWN_MEDIA_PREFIX),
                "own_media_blobs must only carry {OWN_MEDIA_PREFIX}* keys"
            );
            sealed_writes.push((Cow::Owned(key), bytes));
        }

        if let Some(ref val) = self.internal_lifecycle {
            push_spec(
                STORE_INTERNAL_LIFECYCLE,
                val,
                &mut sealed_writes,
                &mut device_writes,
                &mut cache_writes,
            )?;
        }
        if let Some(ref val) = self.backup_sync_state {
            push_spec(
                STORE_BACKUP_SYNC_STATE,
                val,
                &mut sealed_writes,
                &mut device_writes,
                &mut cache_writes,
            )?;
        }
        if let Some(ref val) = self.known_lock_heads {
            push_spec(
                STORE_KNOWN_LOCK_HEADS,
                val,
                &mut sealed_writes,
                &mut device_writes,
                &mut cache_writes,
            )?;
        }

        if let Some(ref val) = self.card_store {
            push_spec(
                STORE_MARKET_CARDS,
                val,
                &mut sealed_writes,
                &mut device_writes,
                &mut cache_writes,
            )?;
        }
        if let Some(ref val) = self.sync_state {
            push_spec(
                STORE_MARKET_SYNC,
                val,
                &mut sealed_writes,
                &mut device_writes,
                &mut cache_writes,
            )?;
        }
        if let Some(ref val) = self.post_poll_cache {
            push_spec(
                STORE_POST_POLL_CACHE,
                val,
                &mut sealed_writes,
                &mut device_writes,
                &mut cache_writes,
            )?;
        }
        if let Some(ref val) = self.app_notices {
            push_spec(
                STORE_APP_NOTICES,
                val,
                &mut sealed_writes,
                &mut device_writes,
                &mut cache_writes,
            )?;
        }

        let mut sealed_committed = false;
        let mut device_committed = false;

        if !sealed_writes.is_empty() || !self.sealed_deletes.is_empty() {
            let write_refs: Vec<(&str, &[u8])> = sealed_writes
                .iter()
                .map(|(k, v)| (k.as_ref(), v.as_slice()))
                .collect();
            let delete_refs: Vec<&str> = self.sealed_deletes.iter().map(String::as_str).collect();
            if let Err(err) = service.commit_sealed_changes(&write_refs, &delete_refs, password) {
                state.sync_if_core_locked(service);
                return Err(err);
            }
            sealed_committed = true;
        }

        if !device_writes.is_empty() {
            let device_refs: Vec<(&str, &[u8])> = device_writes
                .iter()
                .map(|(k, v)| (k.as_ref(), v.as_slice()))
                .collect();
            if let Err(err) = service.save_blobs(StorageTier::DeviceState, &device_refs, password) {
                state.sync_if_core_locked(service);
                if sealed_committed {
                    let invalidate_internal = self.internal_lifecycle.is_some();
                    let invalidate_card = self.card_store.is_some();
                    let invalidate_sync = self.sync_state.is_some();
                    let invalidate_poll = self.post_poll_cache.is_some();
                    let invalidate_notices = self.app_notices.is_some();
                    self.apply_sealed_ram(state, service);
                    state.write_caches_for_service(service, |caches| {
                        if invalidate_internal {
                            caches.internal_lifecycle = None;
                        }
                        if invalidate_card {
                            caches.card_store = None;
                        }
                        if invalidate_sync {
                            caches.sync_state = None;
                        }
                        if invalidate_poll {
                            caches.post_poll_cache = None;
                        }
                        if invalidate_notices {
                            caches.app_notices = None;
                        }
                    });
                }
                return Err(err);
            }
            device_committed = true;
        }

        if !cache_writes.is_empty() {
            let cache_refs: Vec<(&str, &[u8])> = cache_writes
                .iter()
                .map(|(k, v)| (k.as_ref(), v.as_slice()))
                .collect();
            if let Err(err) = service.save_blobs(StorageTier::Cache, &cache_refs, password) {
                state.sync_if_core_locked(service);
                if sealed_committed || device_committed {
                    let invalidate_card = self.card_store.is_some();
                    let invalidate_sync = self.sync_state.is_some();
                    let invalidate_poll = self.post_poll_cache.is_some();
                    let invalidate_notices = self.app_notices.is_some();
                    let internal_lifecycle = if device_committed {
                        self.internal_lifecycle.clone()
                    } else {
                        None
                    };
                    if sealed_committed {
                        self.apply_sealed_ram(state, service);
                    }
                    state.write_caches_for_service(service, |caches| {
                        if let Some(val) = internal_lifecycle {
                            caches.internal_lifecycle = Some(val);
                        }
                        if invalidate_card {
                            caches.card_store = None;
                        }
                        if invalidate_sync {
                            caches.sync_state = None;
                        }
                        if invalidate_poll {
                            caches.post_poll_cache = None;
                        }
                        if invalidate_notices {
                            caches.app_notices = None;
                        }
                    });
                }
                return Err(err);
            }
        }

        state.write_caches_for_service(service, |caches| {
            apply_sealed_fields(
                caches,
                self.security_policy,
                self.ui_preferences,
                self.own_market_profile,
                self.sync_admin,
                self.wot,
                self.contacts,
                self.post_state,
                self.outgoing_bundles,
                self.history,
                self.recovery_owner,
                self.guardian_vault,
                self.server_offenders,
            );
            if let Some(val) = self.internal_lifecycle {
                caches.internal_lifecycle = Some(val);
            }
            if let Some(val) = self.card_store {
                caches.card_store = Some(val);
            }
            if let Some(val) = self.sync_state {
                caches.sync_state = Some(val);
            }
            if let Some(val) = self.post_poll_cache {
                caches.post_poll_cache = Some(val);
            }
            if let Some(val) = self.app_notices {
                caches.app_notices = Some(val);
            }
        });
        Ok(())
    }

    fn apply_sealed_ram(self, state: &AppState, service: &AppService) {
        state.write_caches_for_service(service, |caches| {
            apply_sealed_fields(
                caches,
                self.security_policy,
                self.ui_preferences,
                self.own_market_profile,
                self.sync_admin,
                self.wot,
                self.contacts,
                self.post_state,
                self.outgoing_bundles,
                self.history,
                self.recovery_owner,
                self.guardian_vault,
                self.server_offenders,
            );
        });
    }
}

#[allow(clippy::too_many_arguments)]
fn apply_sealed_fields(
    caches: &mut ActiveProfileCaches,
    security_policy: Option<SecurityPolicy>,
    ui_preferences: Option<UiPreferences>,
    own_market_profile: Option<crate::models::StoredOwnMarketProfile>,
    sync_admin: Option<Option<StoredSyncAdmin>>,
    wot: Option<humoco_wot::TrustRegister>,
    contacts: Option<FrontendAddressBook>,
    post_state: Option<StoredPostState>,
    outgoing_bundles: Option<crate::models::StoredOutgoingBundles>,
    history: Option<Vec<TransactionRecord>>,
    recovery_owner: Option<crate::models::recovery::RecoveryOwnerState>,
    guardian_vault: Option<humoco_market::GuardianVaultStore>,
    server_offenders: Option<humoco_wot::ServerOffenderList>,
) {
    if let Some(val) = security_policy {
        caches.security_policy = Some(val);
    }
    if let Some(val) = ui_preferences {
        caches.ui_preferences = Some(val);
    }
    if let Some(val) = own_market_profile {
        caches.own_market_profile = Some(val);
    }
    if let Some(val) = sync_admin {
        caches.own_sync_descriptor = Some(active_own_sync_descriptor(val.as_ref()));
        caches.own_sync_unreachable_url = None;
    }
    if let Some(val) = wot {
        caches.wot = Some(val);
    }
    if let Some(val) = contacts {
        caches.contacts = Some(val);
    }
    if let Some(val) = post_state {
        caches.post_state = Some(val);
    }
    if let Some(val) = outgoing_bundles {
        caches.outgoing_bundles = Some(val);
    }
    if let Some(val) = history {
        caches.history = Some(val);
    }
    if let Some(val) = recovery_owner {
        caches.recovery_owner = Some(Some(val));
    }
    if let Some(val) = guardian_vault {
        caches.guardian_vault = Some(val);
    }
    if let Some(val) = server_offenders {
        caches.server_offenders = Some(val);
    }
}

impl AppState {
    pub fn is_media_negatively_cached(
        &self,
        session: &SessionToken,
        blob_id: &str,
        read_url: &str,
        now_secs: u64,
    ) -> bool {
        if self.current_session_generation() != session.generation {
            return false;
        }
        let key = (
            blob_id.to_string(),
            read_url.trim_end_matches('/').to_string(),
        );
        let guard = self.profile_caches.lock().unwrap();
        let Some(ref caches) = *guard else {
            return false;
        };
        if caches.generation != session.generation || caches.owner_did != session.owner_did {
            return false;
        }
        caches
            .media_negative_cache
            .get(&key)
            .is_some_and(|&expires_at| now_secs < expires_at)
    }

    pub fn record_media_negative_cache(
        &self,
        session: &SessionToken,
        blob_id: String,
        read_url: String,
        now_secs: u64,
        ttl_secs: u64,
    ) {
        if self.current_session_generation() != session.generation {
            return;
        }
        let key = (blob_id, read_url.trim_end_matches('/').to_string());
        let mut guard = self.profile_caches.lock().unwrap();
        let needs_init = guard
            .as_ref()
            .is_none_or(|c| c.generation != session.generation || c.owner_did != session.owner_did);
        if needs_init {
            *guard = Some(ActiveProfileCaches::new(
                session.generation,
                session.owner_did.clone(),
            ));
        }
        if let Some(ref mut caches) = *guard {
            if caches.media_negative_cache.len() >= 1024 {
                caches
                    .media_negative_cache
                    .retain(|_, &mut expires_at| expires_at > now_secs);
                if caches.media_negative_cache.len() >= 1024 {
                    caches.media_negative_cache.clear();
                }
            }
            caches
                .media_negative_cache
                .insert(key, now_secs.saturating_add(ttl_secs));
        }
    }

    // 2. Settings & Cache Helpers (Unified ActiveProfileCaches under single mutex)
    pub(super) fn get_cached_store<T: Clone>(
        &self,
        field: fn(&mut ActiveProfileCaches) -> &mut Option<T>,
        name: &str,
    ) -> Result<T, AppFacadeError> {
        let current_gen = self.current_session_generation();
        let mut guard = self.profile_caches.lock().unwrap();
        guard
            .as_mut()
            .filter(|c| c.generation == current_gen)
            .and_then(|c| field(c).clone())
            .ok_or_else(|| app_state_err(format!("{} not loaded", name)))
    }

    pub(crate) fn read_caches_for_service<R>(
        &self,
        service: &AppService,
        read: impl FnOnce(&ActiveProfileCaches) -> R,
    ) -> Option<R> {
        let current_gen = self.current_session_generation();
        let owner_did = service
            .with_wallet(|w| w.get_user_id().to_string())
            .unwrap_or_default();
        let guard = self.profile_caches.lock().unwrap();
        let caches = guard.as_ref()?;
        if caches.generation != current_gen
            || (!owner_did.is_empty() && caches.owner_did != owner_did)
        {
            return None;
        }
        Some(read(caches))
    }

    pub(crate) fn read_cache_slot_for_service<T: Clone>(
        &self,
        service: &AppService,
        field: fn(&ActiveProfileCaches) -> &Option<T>,
    ) -> Option<T> {
        self.read_caches_for_service(service, |caches| field(caches).clone())?
    }

    fn read_cache_slot_current_gen<T: Clone>(
        &self,
        field: fn(&ActiveProfileCaches) -> &Option<T>,
    ) -> Option<T> {
        let current_gen = self.current_session_generation();
        let guard = self.profile_caches.lock().unwrap();
        guard
            .as_ref()
            .filter(|c| c.generation == current_gen)
            .and_then(|c| field(c).clone())
    }

    pub(crate) fn write_caches_for_service(
        &self,
        service: &AppService,
        update: impl FnOnce(&mut ActiveProfileCaches),
    ) {
        let current_gen = self.current_session_generation();
        let owner_did = service
            .with_wallet(|w| w.get_user_id().to_string())
            .unwrap_or_default();
        let mut guard = self.profile_caches.lock().unwrap();
        let needs_reset = guard.as_ref().is_none_or(|c| {
            c.generation != current_gen || (!owner_did.is_empty() && c.owner_did != owner_did)
        });
        if needs_reset {
            *guard = Some(ActiveProfileCaches::new(current_gen, owner_did));
        }
        if let Some(ref mut caches) = *guard {
            update(caches);
        }
    }

    /// Updates `unreachable_public_sync_urls` for probed/polled public syncs without
    /// clobbering concurrent changes to unprobed entries, and prunes stale keys against
    /// `retain_policy` when supplied. Returns `true` if the set changed.
    pub(crate) fn update_public_sync_reachability(
        &self,
        service: &AppService,
        updates: &[(String, bool)],
        retain_policy: Option<&crate::settings::SecurityPolicy>,
    ) -> bool {
        let mut changed = false;
        let allowed_keys: Option<std::collections::HashSet<String>> = retain_policy.map(|policy| {
            let disabled_set: std::collections::HashSet<String> = policy
                .disabled_sync_urls
                .iter()
                .map(|u| crate::services::common::normalize_sync_url(u))
                .filter(|u| !u.is_empty())
                .collect();
            policy
                .public_syncs
                .iter()
                .filter(|ps| {
                    let nw = crate::services::common::normalize_sync_url(&ps.write_url);
                    let nr = crate::services::common::normalize_sync_url(&ps.read_url);
                    ps.enabled
                        && !crate::services::sync_endpoints::is_endpoint_revoked(&ps.status)
                        && !ps.status.trim().eq_ignore_ascii_case("pending_auth")
                        && !ps.authorized_channels.is_empty()
                        && (nw.is_empty() || !disabled_set.contains(&nw))
                        && (nr.is_empty() || !disabled_set.contains(&nr))
                })
                .map(|ps| {
                    crate::services::sync_engine::card_sync::canonical_own_sync_probe_key(
                        &ps.write_url,
                    )
                })
                .filter(|k| !k.is_empty())
                .collect()
        });

        self.write_caches_for_service(service, |caches| {
            if let Some(ref allowed) = allowed_keys {
                let prev_len = caches.unreachable_public_sync_urls.len();
                caches
                    .unreachable_public_sync_urls
                    .retain(|k| allowed.contains(k));
                if caches.unreachable_public_sync_urls.len() != prev_len {
                    changed = true;
                }
            }
            for (raw_key_or_url, is_unreachable) in updates {
                let key = crate::services::sync_engine::card_sync::canonical_own_sync_probe_key(
                    raw_key_or_url,
                );
                if key.is_empty() {
                    continue;
                }
                if *is_unreachable {
                    let is_allowed = allowed_keys
                        .as_ref()
                        .is_none_or(|allowed| allowed.contains(&key));
                    if is_allowed && caches.unreachable_public_sync_urls.insert(key) {
                        changed = true;
                    }
                } else if caches.unreachable_public_sync_urls.remove(&key) {
                    changed = true;
                }
            }
        });
        changed
    }

    pub fn update_sync_quota_exceeded(
        &self,
        write_url: &str,
        channel: &str,
        exceeded: bool,
    ) -> bool {
        let key = crate::services::sync_engine::card_sync::canonical_own_sync_probe_key(write_url);
        let clean_ch = channel.trim().to_ascii_lowercase();
        if key.is_empty() || clean_ch.is_empty() {
            return false;
        }
        let mut guard = self
            .profile_caches
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let Some(caches) = guard.as_mut() else {
            return false;
        };
        if exceeded {
            caches.quota_exceeded_sync_urls.insert((key, clean_ch))
        } else {
            caches.quota_exceeded_sync_urls.remove(&(key, clean_ch))
        }
    }

    pub fn clear_sync_quota_exceeded(&self, write_url: &str) -> bool {
        let key = crate::services::sync_engine::card_sync::canonical_own_sync_probe_key(write_url);
        if key.is_empty() {
            return false;
        }
        let mut guard = self
            .profile_caches
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let Some(caches) = guard.as_mut() else {
            return false;
        };
        let before = caches.quota_exceeded_sync_urls.len();
        caches.quota_exceeded_sync_urls.retain(|(u, _)| u != &key);
        caches.quota_exceeded_sync_urls.len() != before
    }

    pub fn quota_exceeded_sync_urls(&self) -> std::collections::HashSet<String> {
        let guard = self
            .profile_caches
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        guard
            .as_ref()
            .map(|c| {
                c.quota_exceeded_sync_urls
                    .iter()
                    .map(|(url, _)| url.clone())
                    .collect()
            })
            .unwrap_or_default()
    }

    pub(crate) fn write_cache_slot_for_service<T>(
        &self,
        service: &AppService,
        field: fn(&mut ActiveProfileCaches) -> &mut Option<T>,
        value: Option<T>,
    ) {
        self.write_caches_for_service(service, |caches| {
            *field(caches) = value;
        });
    }

    pub fn get_or_load_server_offender_list(
        &self,
        service: &mut AppService,
        password: Option<&str>,
    ) -> Result<humoco_wot::ServerOffenderList, crate::models::FrontendError> {
        if let Some(cached) = self.read_cache_slot_for_service(service, |c| &c.server_offenders) {
            return Ok(cached);
        }
        let list = crate::l2_lifecycle::load_server_offender_list(service, password)?;
        self.write_cache_slot_for_service(service, |c| &mut c.server_offenders, Some(list.clone()));
        Ok(list)
    }

    pub fn get_or_load_own_sync_descriptor(
        &self,
        service: &mut AppService,
        password: Option<&str>,
    ) -> Result<Option<humoco_market::DropDescriptor>, crate::models::FrontendError> {
        if let Some(cached) = self.read_cache_slot_for_service(service, |c| &c.own_sync_descriptor)
        {
            return Ok(cached);
        }
        let admin =
            crate::services::sync_engine::admin::load_stored_sync_admin_opt(service, password)?;
        let desc = active_own_sync_descriptor(admin.as_ref());
        self.write_cache_slot_for_service(
            service,
            |c| &mut c.own_sync_descriptor,
            Some(desc.clone()),
        );
        Ok(desc)
    }

    pub fn cache_contacts(&self) -> Option<FrontendAddressBook> {
        self.read_cache_slot_current_gen(|c| &c.contacts)
    }

    pub fn set_cached_contacts(&self, value: Option<FrontendAddressBook>) {
        self.set_cache_slot_direct(|c| &mut c.contacts, value);
    }

    pub fn set_cached_contacts_for_service(
        &self,
        service: &AppService,
        value: Option<FrontendAddressBook>,
    ) {
        self.write_cache_slot_for_service(service, |c| &mut c.contacts, value);
    }

    pub fn with_cached_contacts_mut<R>(
        &self,
        f: impl FnOnce(&mut Option<FrontendAddressBook>) -> R,
    ) -> R {
        let current_gen = self.current_session_generation();
        let mut guard = self.profile_caches.lock().unwrap();
        if let Some(ref mut caches) = *guard {
            if caches.generation == current_gen {
                return f(&mut caches.contacts);
            }
        }
        let mut none = None;
        f(&mut none)
    }

    pub fn cache_events(&self) -> Option<Vec<human_money_core::models::wallet_event::WalletEvent>> {
        self.read_cache_slot_current_gen(|c| &c.events)
    }

    pub fn set_cached_events(
        &self,
        value: Option<Vec<human_money_core::models::wallet_event::WalletEvent>>,
    ) {
        self.set_cache_slot_direct(|c| &mut c.events, value);
    }

    pub fn cache_wot(&self) -> Option<humoco_wot::TrustRegister> {
        self.read_cache_slot_current_gen(|c| &c.wot)
    }

    pub fn cache_ui_preferences(&self) -> Option<UiPreferences> {
        self.read_cache_slot_current_gen(|c| &c.ui_preferences)
    }

    pub fn set_cached_ui_preferences(&self, value: Option<UiPreferences>) {
        self.set_cache_slot_direct(|c| &mut c.ui_preferences, value);
    }

    pub fn set_cached_ui_preferences_for_service(
        &self,
        service: &AppService,
        value: Option<UiPreferences>,
    ) {
        self.write_cache_slot_for_service(service, |c| &mut c.ui_preferences, value);
    }

    pub fn set_cached_wot_for_service(
        &self,
        service: &AppService,
        value: Option<humoco_wot::TrustRegister>,
    ) {
        self.write_cache_slot_for_service(service, |c| &mut c.wot, value);
    }

    pub fn cache_security_policy(&self) -> Option<SecurityPolicy> {
        self.read_cache_slot_current_gen(|c| &c.security_policy)
    }

    pub fn set_cached_security_policy(&self, value: Option<SecurityPolicy>) {
        self.set_cache_slot_direct(|c| &mut c.security_policy, value);
    }

    pub fn cache_internal_lifecycle(&self) -> Option<InternalLifecycleState> {
        self.read_cache_slot_current_gen(|c| &c.internal_lifecycle)
    }

    pub fn set_cached_internal_lifecycle(&self, value: Option<InternalLifecycleState>) {
        self.set_cache_slot_direct(|c| &mut c.internal_lifecycle, value);
    }

    pub fn cache_history(&self) -> Option<Vec<TransactionRecord>> {
        self.read_cache_slot_current_gen(|c| &c.history)
    }

    pub fn set_cached_history(&self, value: Option<Vec<TransactionRecord>>) {
        self.set_cache_slot_direct(|c| &mut c.history, value);
    }

    pub fn cache_own_market_profile(&self) -> Option<crate::models::StoredOwnMarketProfile> {
        self.read_cache_slot_current_gen(|c| &c.own_market_profile)
    }

    pub fn set_cached_own_market_profile_for_service(
        &self,
        service: &AppService,
        value: Option<crate::models::StoredOwnMarketProfile>,
    ) {
        self.write_cache_slot_for_service(service, |c| &mut c.own_market_profile, value);
    }

    pub fn cache_recovery_owner(
        &self,
    ) -> Option<Option<crate::models::recovery::RecoveryOwnerState>> {
        self.read_cache_slot_current_gen(|c| &c.recovery_owner)
    }

    pub fn set_cached_recovery_owner_for_service(
        &self,
        service: &AppService,
        value: Option<Option<crate::models::recovery::RecoveryOwnerState>>,
    ) {
        self.write_cache_slot_for_service(service, |c| &mut c.recovery_owner, value);
    }

    pub fn cache_guardian_vault(&self) -> Option<humoco_market::GuardianVaultStore> {
        self.read_cache_slot_current_gen(|c| &c.guardian_vault)
    }

    pub fn set_cached_guardian_vault_for_service(
        &self,
        service: &AppService,
        value: Option<humoco_market::GuardianVaultStore>,
    ) {
        self.write_cache_slot_for_service(service, |c| &mut c.guardian_vault, value);
    }

    pub fn cache_app_notices(&self) -> Option<crate::models::StoredAppNotices> {
        self.read_cache_slot_current_gen(|c| &c.app_notices)
    }

    pub fn set_cached_card_store_for_service(
        &self,
        service: &AppService,
        value: Option<humoco_market::CardStore>,
    ) {
        self.write_cache_slot_for_service(service, |c| &mut c.card_store, value);
    }

    pub fn set_cached_sync_state_for_service(
        &self,
        service: &AppService,
        value: Option<StoredSyncState>,
    ) {
        self.write_cache_slot_for_service(service, |c| &mut c.sync_state, value);
    }

    fn set_cache_slot_direct<T>(
        &self,
        field: fn(&mut ActiveProfileCaches) -> &mut Option<T>,
        value: Option<T>,
    ) {
        let current_gen = self.current_session_generation();
        let mut guard = self.profile_caches.lock().unwrap();
        if value.is_some() && guard.is_none() {
            *guard = Some(ActiveProfileCaches::new(current_gen, String::new()));
        }
        if let Some(ref mut caches) = *guard {
            if caches.generation == current_gen {
                *field(caches) = value;
            }
        }
    }

    pub fn get_cached_ui_preferences(&self) -> Result<UiPreferences, AppFacadeError> {
        self.get_cached_store(|c| &mut c.ui_preferences, "UiPreferences")
    }

    pub fn get_cached_security_policy(&self) -> Result<SecurityPolicy, AppFacadeError> {
        self.get_cached_store(|c| &mut c.security_policy, "SecurityPolicy")
    }

    pub fn get_cached_internal_lifecycle(&self) -> Result<InternalLifecycleState, AppFacadeError> {
        self.get_cached_store(|c| &mut c.internal_lifecycle, "InternalLifecycleState")
    }

    pub fn get_cached_app_config(&self) -> Result<AppConfigDto, AppFacadeError> {
        let current_gen = self.current_session_generation();
        let guard = self.profile_caches.lock().unwrap();
        let caches = guard
            .as_ref()
            .filter(|c| c.generation == current_gen)
            .ok_or_else(|| app_state_err("AppConfig caches not loaded".to_string()))?;
        Ok(AppConfigDto {
            ui_preferences: caches.ui_preferences.clone().unwrap_or_default(),
            security_policy: caches
                .security_policy
                .clone()
                .ok_or_else(|| app_state_err("SecurityPolicy not loaded".to_string()))?,
            lifecycle: caches
                .internal_lifecycle
                .clone()
                .unwrap_or(InternalLifecycleState {
                    pending_restore_l2_reconciliation: true,
                    ..Default::default()
                })
                .into(),
        })
    }

    pub fn get_cached_contacts(&self) -> Result<Vec<FrontendContact>, AppFacadeError> {
        let current_gen = self.current_session_generation();
        let guard = self.profile_caches.lock().unwrap();
        let Some(caches) = guard.as_ref().filter(|c| c.generation == current_gen) else {
            return Err(app_state_err("Contacts cache not initialized".to_string()));
        };
        if let Some(book) = caches.contacts.as_ref() {
            let mut contacts: Vec<FrontendContact> = book.contacts.values().cloned().collect();
            for c in contacts.iter_mut() {
                enrich_contact_with_wot(c, caches.wot.as_ref());
                enrich_contact_with_card(c, caches.card_store.as_ref());
            }
            contacts.sort_by(|a, b| {
                let name_a = a.profile.first_name.as_deref().unwrap_or("");
                let name_b = b.profile.first_name.as_deref().unwrap_or("");
                name_a.to_lowercase().cmp(&name_b.to_lowercase())
            });
            Ok(contacts)
        } else {
            Err(app_state_err("Contacts cache not initialized".to_string()))
        }
    }

    pub fn get_cached_history(&self) -> Result<Vec<TransactionRecord>, AppFacadeError> {
        self.get_cached_store(|c| &mut c.history, "History cache")
    }
}
