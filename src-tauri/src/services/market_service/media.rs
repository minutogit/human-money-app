use super::storage::*;
use crate::models::FrontendError;
use crate::state::AppState;
use crate::sync_client;

pub(super) enum AdImageLookup {
    Cached(String),
    RemoteUrls(Vec<String>),
}

pub(super) const MEDIA_NEG_CACHE_PERMANENT_TTL_SECS: u64 = 86_400;
pub(super) const MEDIA_NEG_CACHE_TRANSIENT_TTL_SECS: u64 = 60;

pub async fn get_ad_image_impl(
    owner_did: String,
    image_token: String,
    password: Option<String>,
    state: &AppState,
) -> Result<Option<String>, FrontendError> {
    let (session, resolved_pw) = state.authorize_and_begin_session_secret(
        crate::state::RequiredAccess::Unlocked,
        password.as_deref(),
    )?;
    let pw = resolved_pw.as_deref().map(String::as_str);
    if !humoco_market::is_valid_image_token(&image_token) {
        return Ok(None);
    }

    let blob_id = match humoco_market::derive_media_blob_id(&image_token) {
        Ok(id) => id,
        Err(_) => return Ok(None),
    };

    let own_hit = state.with_session(&session, |service| {
        if !(service.is_session_active() || pw.is_some()) {
            return Ok(None);
        }
        let own_key = crate::state::own_media_storage_key(&image_token);
        try_load_media_bytes(service, crate::state::StorageTier::Sealed, &own_key, pw)
            .map(|opt| opt.map(|bytes| encode_media_data_uri(&bytes)))
    })?;
    if let Some(Some(uri)) = own_hit {
        return Ok(Some(uri));
    }

    let validated_owner = human_money_core::ValidatedUserId::parse(&owner_did)
        .map_err(|e| FrontendError::from(format!("Invalid owner DID: {}", e)))?;
    let canonical_owner = validated_owner.into_string();

    let lookup = match state.with_session(&session, |service| {
        let can_decrypt_storage = service.is_session_active() || pw.is_some();
        if can_decrypt_storage {
            let cache_key = crate::state::cached_media_storage_key(&blob_id);
            if let Some(bytes) =
                try_load_media_bytes(service, crate::state::StorageTier::Cache, &cache_key, pw)?
            {
                if humoco_market::compute_image_token(&canonical_owner, &bytes)
                    .ok()
                    .as_deref()
                    == Some(image_token.as_str())
                {
                    return Ok(AdImageLookup::Cached(encode_media_data_uri(&bytes)));
                }
            }
        }

        let mut candidate_urls = Vec::new();

        let card_store = state
            .load_card_store_or_cached(service, pw)
            .map_err(FrontendError::from)?;
        if let Some(stored_card) = card_store.cards.get(canonical_owner.as_str()) {
            for d in &stored_card.card.payload.drops {
                if !d.read_url.trim().is_empty() {
                    candidate_urls.push(d.read_url.clone());
                }
            }
        } else if human_money_core::crypto::get_prefix_from_user_id(&canonical_owner).is_none() {
            if let Ok(pk) = human_money_core::crypto::get_pubkey_from_user_id(&canonical_owner) {
                for stored_card in card_store.cards.values() {
                    if human_money_core::crypto::get_prefix_from_user_id(
                        stored_card.card.payload.recipient_id(),
                    )
                    .is_none()
                        && human_money_core::crypto::get_pubkey_from_user_id(
                            &stored_card.card.payload.did,
                        )
                        .ok()
                        .as_ref()
                            == Some(&pk)
                    {
                        for d in &stored_card.card.payload.drops {
                            if !d.read_url.trim().is_empty() {
                                candidate_urls.push(d.read_url.clone());
                            }
                        }
                    }
                }
            }
        }

        let security_policy = state
            .get_or_load_security_policy(service, pw)
            .map_err(FrontendError::from)?;

        for s in &security_policy.market_selected_syncs {
            if !s.read_url.trim().is_empty() {
                candidate_urls.push(s.read_url.clone());
            }
        }
        for p in &security_policy.public_syncs {
            if p.enabled && !p.read_url.trim().is_empty() {
                candidate_urls.push(p.read_url.clone());
            }
        }

        let mut seen = std::collections::HashSet::new();
        candidate_urls.retain(|u| seen.insert(u.clone()));
        Ok(AdImageLookup::RemoteUrls(candidate_urls))
    })? {
        Some(res) => res,
        None => return Ok(None),
    };

    let read_urls = match lookup {
        AdImageLookup::Cached(uri) => return Ok(Some(uri)),
        AdImageLookup::RemoteUrls(urls) => urls,
    };

    if read_urls.is_empty() {
        return Ok(None);
    }

    let now = chrono::Utc::now().timestamp().max(0) as u64;
    let client = sync_client::create_sync_http_client();
    for read_url in &read_urls {
        if state.is_media_negatively_cached(&session, &blob_id, read_url, now) {
            continue;
        }
        let ttl_secs = match sync_client::get_media_blob(&client, read_url, &blob_id).await {
            Ok(Some(ciphertext)) => {
                if let Ok(media_bytes) =
                    humoco_market::open_media_blob(&canonical_owner, &image_token, &ciphertext)
                {
                    let cache_key = crate::state::cached_media_storage_key(&blob_id);
                    let session_valid = state
                        .with_session(&session, |service| {
                            if service.is_session_active() || pw.is_some() {
                                let _ = crate::state::save_blob_bytes(
                                    service,
                                    crate::state::StorageTier::Cache,
                                    &cache_key,
                                    &media_bytes,
                                    pw,
                                );
                            }
                            Ok(())
                        })?
                        .is_some();
                    if !session_valid {
                        return Ok(None);
                    }
                    return Ok(Some(encode_media_data_uri(&media_bytes)));
                }
                MEDIA_NEG_CACHE_PERMANENT_TTL_SECS
            }
            Ok(None) => MEDIA_NEG_CACHE_PERMANENT_TTL_SECS,
            Err(_) => MEDIA_NEG_CACHE_TRANSIENT_TTL_SECS,
        };
        state.record_media_negative_cache(
            &session,
            blob_id.clone(),
            read_url.clone(),
            now,
            ttl_secs,
        );
    }

    Ok(None)
}

pub(crate) const MEDIA_CACHE_SOFT_CAP_BYTES: u64 = 256 * 1024 * 1024;
pub(crate) const MEDIA_CACHE_TARGET_BYTES: u64 = 205 * 1024 * 1024;
pub(crate) const MEDIA_ORPHAN_GRACE_SECS: u64 = 3_600;

/// Prunes unreferenced and over-budget (`> 256 MiB -> <= 205 MiB`) marketplace media blobs
/// from `StorageTier::Cache`. Quietly skips when `AccessMode::DailyPay` is not satisfied.
pub(crate) fn prune_media_cache(
    service: &mut human_money_core::app_service::AppService,
    card_store: &humoco_market::CardStore,
    now_secs: u64,
    password: Option<&str>,
) -> Result<usize, FrontendError> {
    prune_media_cache_with_limits(
        service,
        card_store,
        now_secs,
        MEDIA_CACHE_SOFT_CAP_BYTES,
        MEDIA_CACHE_TARGET_BYTES,
        MEDIA_ORPHAN_GRACE_SECS,
        password,
    )
}

/// Configurable-limit implementation of [`prune_media_cache`].
pub(crate) fn prune_media_cache_with_limits(
    service: &mut human_money_core::app_service::AppService,
    card_store: &humoco_market::CardStore,
    now_secs: u64,
    soft_cap_bytes: u64,
    target_bytes: u64,
    orphan_grace_secs: u64,
    password: Option<&str>,
) -> Result<usize, FrontendError> {
    if service
        .require_access_mode(human_money_core::AccessMode::DailyPay, password)
        .is_err()
    {
        return Ok(0);
    }

    let mut referenced_keys = std::collections::HashSet::new();
    for sc in card_store.cards.values() {
        for ad in humoco_market::active_ads(&sc.card, 0) {
            if let Some(ref token) = ad.image_token {
                if let Ok(blob_id) = humoco_market::derive_media_blob_id(token) {
                    referenced_keys.insert(crate::state::cached_media_storage_key(&blob_id));
                }
            }
        }
    }

    let cache_entries = service
        .list_blobs(crate::state::StorageTier::Cache)
        .map_err(FrontendError::from)?;
    let mut to_delete: Vec<String> = Vec::new();
    let mut retained = Vec::new();
    let mut remaining_bytes: u64 = 0;

    for entry in cache_entries {
        if !entry.name.starts_with(crate::state::MEDIA_CACHE_PREFIX) {
            continue;
        }
        let is_orphan = !referenced_keys.contains(&entry.name)
            && now_secs.saturating_sub(entry.modified_at_secs) >= orphan_grace_secs;
        if is_orphan {
            to_delete.push(entry.name);
        } else {
            remaining_bytes = remaining_bytes.saturating_add(entry.size_bytes);
            retained.push(entry);
        }
    }

    if remaining_bytes > soft_cap_bytes {
        retained.sort_by(|a, b| {
            a.modified_at_secs
                .cmp(&b.modified_at_secs)
                .then_with(|| a.name.cmp(&b.name))
        });
        for entry in retained {
            if remaining_bytes <= target_bytes {
                break;
            }
            remaining_bytes = remaining_bytes.saturating_sub(entry.size_bytes);
            to_delete.push(entry.name);
        }
    }

    if to_delete.is_empty() {
        return Ok(0);
    }
    let delete_refs: Vec<&str> = to_delete.iter().map(String::as_str).collect();
    service
        .delete_blobs(crate::state::StorageTier::Cache, &delete_refs, password)
        .map_err(FrontendError::from)?;
    Ok(to_delete.len())
}
