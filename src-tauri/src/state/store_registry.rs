// src-tauri/src/state/store_registry.rs
use core::marker::PhantomData;
use human_money_core::app_service::{AppFacadeError, AppService};
pub use human_money_core::StorageTier;

/// Typed specification binding a logical store key to its exact [`StorageTier`] and Rust payload type.
#[derive(Debug, PartialEq, Eq)]
pub struct StoreSpec<T> {
    pub tier: StorageTier,
    pub key: &'static str,
    _marker: PhantomData<fn() -> T>,
}

impl<T> Copy for StoreSpec<T> {}

impl<T> Clone for StoreSpec<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> StoreSpec<T> {
    pub const fn new(tier: StorageTier, key: &'static str) -> Self {
        Self {
            tier,
            key,
            _marker: PhantomData,
        }
    }
}

pub const OWN_MEDIA_PREFIX: &str = "own_media_";
pub const MEDIA_CACHE_PREFIX: &str = "media_";

pub fn own_media_storage_key(image_token: &str) -> String {
    format!("{OWN_MEDIA_PREFIX}{image_token}")
}

pub fn cached_media_storage_key(blob_id: &str) -> String {
    format!("{MEDIA_CACHE_PREFIX}{blob_id}")
}

// =============================================================================
// StorageTier::Sealed (14 encrypted stores included in WalletSeal & 3-way backup)
// =============================================================================

pub const STORE_TRANSACTION_HISTORY: StoreSpec<Vec<crate::models::TransactionRecord>> =
    StoreSpec::new(StorageTier::Sealed, "transaction_history");
pub const STORE_OUTGOING_BUNDLES: StoreSpec<crate::models::StoredOutgoingBundles> =
    StoreSpec::new(StorageTier::Sealed, "outgoing_bundles");
pub const STORE_ADDRESS_BOOK: StoreSpec<crate::models::FrontendAddressBook> =
    StoreSpec::new(StorageTier::Sealed, "address_book");
pub const STORE_WOT_REGISTER: StoreSpec<humoco_wot::TrustRegister> =
    StoreSpec::new(StorageTier::Sealed, "wot_register");
pub const STORE_KEY_SUCCESSORS: StoreSpec<Vec<humoco_wot::KeySuccessorAttestation>> =
    StoreSpec::new(StorageTier::Sealed, "wot_key_successors");
pub const STORE_SERVER_OFFENDERS: StoreSpec<humoco_wot::ServerOffenderList> =
    StoreSpec::new(StorageTier::Sealed, "l2_server_offenders");
pub const STORE_OWN_MARKET_PROFILE: StoreSpec<crate::models::StoredOwnMarketProfile> =
    StoreSpec::new(StorageTier::Sealed, "market_own_profile");
pub const STORE_SYNC_ADMIN: StoreSpec<Option<crate::state::StoredSyncAdmin>> =
    StoreSpec::new(StorageTier::Sealed, "market_sync_admin");
pub const STORE_SECURITY_POLICY: StoreSpec<crate::settings::SecurityPolicy> =
    StoreSpec::new(StorageTier::Sealed, "security_policy");
pub const STORE_UI_PREFERENCES: StoreSpec<crate::settings::UiPreferences> =
    StoreSpec::new(StorageTier::Sealed, "ui_preferences");
pub const STORE_RECOVERY_OWNER: StoreSpec<crate::models::recovery::RecoveryOwnerState> =
    StoreSpec::new(StorageTier::Sealed, "recovery_owner_state");
pub const STORE_GUARDIAN_VAULT: StoreSpec<humoco_market::GuardianVaultStore> =
    StoreSpec::new(StorageTier::Sealed, "recovery_guardian_vault");
pub const STORE_L2_LIFECYCLE: StoreSpec<crate::l2_lifecycle::StoredL2LifecycleState> =
    StoreSpec::new(StorageTier::Sealed, "l2_lifecycle_state");
pub const STORE_POST_STATE: StoreSpec<crate::state::StoredPostState> =
    StoreSpec::new(StorageTier::Sealed, "market_post_state");

// =============================================================================
// StorageTier::DeviceState (3 encrypted stores protected from backup & cache clear)
// =============================================================================

pub const STORE_BACKUP_SYNC_STATE: StoreSpec<crate::state::StoredBackupSyncState> =
    StoreSpec::new(StorageTier::DeviceState, "backup_sync_state");
pub const STORE_KNOWN_LOCK_HEADS: StoreSpec<crate::state::KnownLockHeadsState> =
    StoreSpec::new(StorageTier::DeviceState, "known_lock_heads");
pub const STORE_INTERNAL_LIFECYCLE: StoreSpec<crate::settings::InternalLifecycleState> =
    StoreSpec::new(StorageTier::DeviceState, "internal_lifecycle_state");

// =============================================================================
// StorageTier::Cache (4 encrypted local caches, excluded from backup, clearable)
// =============================================================================

pub const STORE_MARKET_CARDS: StoreSpec<humoco_market::CardStore> =
    StoreSpec::new(StorageTier::Cache, "market_card_store");
pub const STORE_MARKET_SYNC: StoreSpec<crate::state::StoredSyncState> =
    StoreSpec::new(StorageTier::Cache, "market_sync_state");
pub const STORE_POST_POLL_CACHE: StoreSpec<crate::state::StoredPostPollCache> =
    StoreSpec::new(StorageTier::Cache, "post_poll_cache");
pub const STORE_APP_NOTICES: StoreSpec<crate::models::StoredAppNotices> =
    StoreSpec::new(StorageTier::Cache, "app_notices");

/// Loads raw encrypted blob bytes from `tier`, returning `Ok(None)` only on `StorageError::NotFound`.
///
/// Propagates lock, session, authentication, and I/O errors without silent defaults.
pub fn load_blob_opt(
    service: &mut AppService,
    tier: StorageTier,
    key: &str,
    password: Option<&str>,
) -> Result<Option<Vec<u8>>, AppFacadeError> {
    match service.load_blob(tier, key, password) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(AppFacadeError::Storage(human_money_core::StorageError::NotFound)) => Ok(None),
        Err(e) => Err(e),
    }
}

/// Saves raw encrypted blob bytes into `tier`.
pub fn save_blob_bytes(
    service: &mut AppService,
    tier: StorageTier,
    key: &str,
    bytes: &[u8],
    password: Option<&str>,
) -> Result<(), AppFacadeError> {
    service.save_blob(tier, key, bytes, password)
}

/// Loads and deserializes a typed store from its registered [`StorageTier`],
/// returning `Ok(None)` on `StorageError::NotFound`.
///
/// For `StorageTier::Cache` only, an incompatible/corrupt JSON payload (e.g. after an app
/// schema upgrade) is logged, safely deleted, and treated as `Ok(None)` so the cache can
/// rebuild cleanly; `Sealed` and `DeviceState` stores remain strictly fail-closed.
pub fn load_store_opt<T: serde::de::DeserializeOwned>(
    service: &mut AppService,
    spec: StoreSpec<T>,
    password: Option<&str>,
) -> Result<Option<T>, AppFacadeError> {
    match load_blob_opt(service, spec.tier, spec.key, password)? {
        Some(bytes) => match serde_json::from_slice(&bytes) {
            Ok(parsed) => Ok(Some(parsed)),
            Err(e) if spec.tier == StorageTier::Cache => {
                log::info!(
                    "Resetting incompatible Cache store '{}' after JSON parse mismatch: {}",
                    spec.key,
                    e
                );
                let _ = service.delete_blob(StorageTier::Cache, spec.key, password);
                Ok(None)
            }
            Err(e) => Err(AppFacadeError::Json(format!(
                "Failed to parse {}: {}",
                spec.key, e
            ))),
        },
        None => Ok(None),
    }
}

/// Loads and deserializes a typed store, falling back to `T::default()` only on `StorageError::NotFound`.
pub fn load_store_or_default<T: serde::de::DeserializeOwned + Default>(
    service: &mut AppService,
    spec: StoreSpec<T>,
    password: Option<&str>,
) -> Result<T, AppFacadeError> {
    Ok(load_store_opt(service, spec, password)?.unwrap_or_default())
}

/// Serializes and saves `value` into its registered [`StorageTier`].
pub fn save_store<T: serde::Serialize>(
    service: &mut AppService,
    spec: StoreSpec<T>,
    value: &T,
    password: Option<&str>,
) -> Result<(), AppFacadeError> {
    let bytes = serialize_store(spec, value)?;
    service.save_blob(spec.tier, spec.key, &bytes, password)
}

/// Serializes `value` using `spec` validation for staged batch commits.
pub fn serialize_store<T: serde::Serialize>(
    spec: StoreSpec<T>,
    value: &T,
) -> Result<Vec<u8>, AppFacadeError> {
    serde_json::to_vec(value)
        .map_err(|e| AppFacadeError::Json(format!("Failed to serialize {}: {}", spec.key, e)))
}
