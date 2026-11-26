use super::card_signing::*;
use crate::models::{FrontendError, FrontendSyncDescriptor, StoredOwnMarketProfile};
use crate::state::{
    load_blob_opt, load_store_or_default, save_store, AppState, StorageTier,
    STORE_OWN_MARKET_PROFILE,
};
use human_money_core::app_service::AppService;

pub(crate) fn load_drops_from_settings(
    state: &AppState,
    service: &mut AppService,
    selected_override: Option<&[FrontendSyncDescriptor]>,
    password: Option<&str>,
) -> Result<Vec<humoco_market::DropDescriptor>, FrontendError> {
    let mut security_policy = state
        .get_or_load_security_policy(service, password)
        .map_err(FrontendError::from)?;
    let own_sync_fe = state
        .get_or_load_own_sync_descriptor(service, password)?
        .map(|d| {
            let mut fe: FrontendSyncDescriptor = d.into();
            if fe.status.trim().is_empty() {
                fe.status = "active".to_string();
            }
            fe
        });
    let my_prefix = service
        .with_wallet_and_identity(|_w, id| {
            human_money_core::crypto::get_prefix_from_user_id(&id.user_id).map(|s| s.to_string())
        })
        .ok()
        .flatten();
    if let Some(sel) = selected_override {
        security_policy.market_selected_syncs = sel.to_vec();
    }
    Ok(build_card_drops_for_policy(
        &security_policy,
        own_sync_fe.as_ref(),
        my_prefix.as_deref(),
    ))
}

pub(crate) fn load_own_market_profile_state(
    state: &AppState,
    service: &mut AppService,
    password: Option<&str>,
) -> Result<StoredOwnMarketProfile, FrontendError> {
    match load_store_or_default(service, STORE_OWN_MARKET_PROFILE, password) {
        Ok(stored) => {
            state.set_cached_own_market_profile_for_service(service, Some(stored.clone()));
            Ok(stored)
        }
        Err(
            human_money_core::app_service::AppFacadeError::SessionNotActive(_)
            | human_money_core::app_service::AppFacadeError::SessionExpired(_)
            | human_money_core::app_service::AppFacadeError::App(
                human_money_core::error::AppError::SessionNotActive { .. }
                | human_money_core::error::AppError::SessionExpired { .. },
            ),
        ) if password.is_none() => {
            if let Some(cached) = state.cache_own_market_profile() {
                return Ok(cached);
            }
            Err(FrontendError::from(
                human_money_core::app_service::AppFacadeError::App(
                    human_money_core::error::AppError::SessionNotActive {
                        reason: "Password required. Please use 'unlock_session'.".to_string(),
                    },
                ),
            ))
        }
        Err(e) => Err(FrontendError::from(e)),
    }
}

pub(super) fn load_own_market_profile_for_write(
    service: &mut AppService,
    password: Option<&str>,
) -> Result<StoredOwnMarketProfile, FrontendError> {
    load_store_or_default(service, STORE_OWN_MARKET_PROFILE, password).map_err(FrontendError::from)
}

pub(super) fn save_own_market_profile_state(
    state: &AppState,
    service: &mut AppService,
    stored: &StoredOwnMarketProfile,
    password: Option<&str>,
) -> Result<(), FrontendError> {
    save_store(service, STORE_OWN_MARKET_PROFILE, stored, password).map_err(FrontendError::from)?;
    state.set_cached_own_market_profile_for_service(service, Some(stored.clone()));
    Ok(())
}

pub(super) fn encode_media_data_uri(media_bytes: &[u8]) -> String {
    use base64::engine::general_purpose::STANDARD;
    use base64::Engine;
    let prefix = humoco_market::detect_media_data_uri_prefix(media_bytes);
    format!("{}{}", prefix, STANDARD.encode(media_bytes))
}

pub(super) fn try_load_media_bytes(
    service: &mut AppService,
    tier: StorageTier,
    storage_key: &str,
    password: Option<&str>,
) -> Result<Option<Vec<u8>>, FrontendError> {
    let media_bytes_opt =
        load_blob_opt(service, tier, storage_key, password).map_err(FrontendError::from)?;
    let Some(media_bytes) = media_bytes_opt else {
        return Ok(None);
    };
    if media_bytes.is_empty() || humoco_market::validate_ad_media(&media_bytes).is_err() {
        return Ok(None);
    }
    Ok(Some(media_bytes))
}

pub(crate) fn get_own_card_max_hops_inner(
    state: &AppState,
    service: &mut AppService,
    password: Option<&str>,
) -> Result<u8, FrontendError> {
    load_own_market_profile_state(state, service, password).map(|s| s.max_hops.clamp(1, 3))
}

pub(crate) fn update_shrink_window(
    stored: &mut StoredOwnMarketProfile,
    new_max_hops: u8,
    now: u64,
) {
    const SHRINK_PROPAGATION_SECS: u64 = 30 * 86_400;
    let prev_signed = stored
        .last_card
        .as_ref()
        .map(|c| c.payload.max_hops.clamp(1, 3))
        .unwrap_or(0);
    let active_prev = if now < stored.shrink_until {
        prev_signed.max(stored.shrink_hops)
    } else {
        prev_signed
    };
    if active_prev > new_max_hops {
        stored.shrink_hops = active_prev;
        stored.shrink_until = now.saturating_add(SHRINK_PROPAGATION_SECS);
    } else {
        stored.shrink_hops = 0;
        stored.shrink_until = 0;
    }
}
