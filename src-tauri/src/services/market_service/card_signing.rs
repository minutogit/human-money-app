use super::storage::*;
use crate::models::{FieldAudience, FrontendError, FrontendSyncDescriptor, StoredOwnMarketProfile};
#[cfg(test)]
use crate::settings::StoredPublicSync;
use crate::state::AppState;
use human_money_core::app_service::AppService;

pub struct ShareArtifacts {
    pub file_wire: String,
    pub share_uri: String,
    pub qr_svg: Option<String>,
    pub qr_is_partial: bool,
}

pub(crate) fn build_envelope_share_uri_and_qr(
    envelope: &humoco_market::CardEnvelope,
) -> Result<(String, String, Option<String>), FrontendError> {
    let envelope_json = serde_json::to_string(envelope)
        .map_err(|e| FrontendError::from(format!("Failed to serialize CardEnvelope: {}", e)))?;
    let share_uri = format!(
        "humoco://card?env={}",
        human_money_core::crypto::encode_base64(envelope_json.as_bytes())
    );
    let qr_svg = if share_uri.len() <= humoco_market::MAX_SCREEN_QR_BYTES {
        humoco_market::encode_qr_svg(share_uri.as_bytes()).ok()
    } else {
        None
    };
    Ok((envelope_json, share_uri, qr_svg))
}

pub fn build_share_artifacts(
    card: &humoco_market::SdCard,
) -> Result<ShareArtifacts, FrontendError> {
    let raw_file_wire = humoco_market::render_wire(card, 1, humoco_market::WireFilter::Full)
        .ok_or_else(|| FrontendError::from("Failed to render full wire".to_string()))?;

    let file_env = humoco_market::own_envelope(raw_file_wire.clone());
    let file_wire = serde_json::to_string_pretty(&file_env).map_err(|e| {
        FrontendError::from(format!("Failed to serialize file CardEnvelope: {}", e))
    })?;

    if let Some(qr_wire) = humoco_market::render_wire(
        card,
        1,
        humoco_market::WireFilter::FitBytes(humoco_market::MAX_SCREEN_QR_BYTES),
    ) {
        let qr_env = humoco_market::own_envelope(qr_wire.clone());
        let (_, qr_share_uri, qr_svg) = build_envelope_share_uri_and_qr(&qr_env)?;
        if qr_svg.is_some() {
            return Ok(ShareArtifacts {
                file_wire,
                share_uri: qr_share_uri,
                qr_svg,
                qr_is_partial: qr_wire.len() < raw_file_wire.len(),
            });
        }
    }

    let (_, full_share_uri, _) = build_envelope_share_uri_and_qr(&file_env)?;
    Ok(ShareArtifacts {
        file_wire,
        share_uri: full_share_uri,
        qr_svg: None,
        qr_is_partial: false,
    })
}

pub(crate) fn build_card_drops_for_policy(
    security_policy: &crate::settings::SecurityPolicy,
    own_sync: Option<&FrontendSyncDescriptor>,
    my_prefix: Option<&str>,
) -> Vec<humoco_market::DropDescriptor> {
    crate::services::sync_endpoints::resolve_active_prioritized_sync_descriptors(
        security_policy,
        own_sync,
        &[],
        my_prefix,
        Some("card"),
        Some(humoco_market::MAX_CARD_DROPS),
    )
    .into_iter()
    .map(Into::into)
    .collect()
}

#[cfg(test)]
pub(crate) fn build_card_drops(
    selected_syncs: &[FrontendSyncDescriptor],
    public_syncs: &[StoredPublicSync],
    my_prefix: Option<&str>,
) -> Vec<humoco_market::DropDescriptor> {
    let policy = crate::settings::SecurityPolicy {
        market_selected_syncs: selected_syncs.to_vec(),
        public_syncs: public_syncs.to_vec(),
        ..Default::default()
    };
    build_card_drops_for_policy(&policy, None, my_prefix)
}

pub(crate) fn sign_unpublish_tombstone_card(
    service: &mut AppService,
    stored: &mut StoredOwnMarketProfile,
    now: u64,
) -> Result<(), FrontendError> {
    let Some(ref prev) = stored.last_card else {
        return Ok(());
    };
    let my_signing_key = service
        .with_wallet_and_identity(|_w, id| id.signing_key.clone())
        .map_err(FrontendError::from)?;
    let card_did = prev.payload.recipient_id().to_string();

    let prev_hops = prev.payload.max_hops.clamp(1, 3);
    let active_hops = if now < stored.shrink_until {
        prev_hops.max(stored.shrink_hops).clamp(1, 3)
    } else {
        prev_hops
    };
    stored.shrink_hops = active_hops;
    stored.shrink_until = now.saturating_add(30 * 86_400);

    let v = humoco_market::next_card_version(Some(prev.payload.v), now);
    let valid_until = now.saturating_add(30 * 86_400);
    let payload_input = humoco_market::CardPayloadInput {
        did: card_did,
        v,
        valid_until,
        max_hops: active_hops,
        ad_count: 0,
        allow_inquiries: false,
        drops: Vec::new(),
        cosigner_veto_pub: None,
    };
    let tombstone = humoco_market::sign_sd_card(payload_input, Vec::new(), &my_signing_key)
        .map_err(|e| FrontendError::from(format!("Failed to sign tombstone SD card: {}", e)))?;
    stored.last_card = Some(tombstone);
    Ok(())
}

/// Re-signs `last_card` with a strictly higher version `v` so evicted contacts
/// accept and apply the `<jws>~` empty-shell tombstone over cached disclosures.
pub(crate) fn bump_own_card_version_for_eviction(
    state: &AppState,
    service: &mut AppService,
    password: Option<&str>,
) {
    let mut stored = match load_own_market_profile_for_write(service, password) {
        Ok(s) => s,
        Err(_) => return,
    };
    if stored.last_card.is_none() {
        return;
    }
    let now = chrono::Utc::now().timestamp().max(0) as u64;
    let res = if stored.published {
        let Ok(drops) = load_drops_from_settings(state, service, None, password) else {
            return;
        };
        rebuild_and_sign_own_card_with_drops(service, &mut stored, now, Some(drops), password)
    } else {
        sign_unpublish_tombstone_card(service, &mut stored, now)
    };
    if res.is_ok() {
        let _ = save_own_market_profile_state(state, service, &stored, password);
    }
}

pub(crate) fn prepare_own_card_max_hops_for_write(
    state: &AppState,
    service: &mut AppService,
    max_hops: u8,
    bump_for_eviction: bool,
    password: Option<&str>,
) -> Result<StoredOwnMarketProfile, FrontendError> {
    service
        .require_access_mode(human_money_core::AccessMode::DailyPay, password)
        .map_err(FrontendError::from)?;
    let clamped = max_hops.clamp(1, 3);
    let mut stored = load_own_market_profile_for_write(service, password)?;

    let now = chrono::Utc::now().timestamp().max(0) as u64;
    update_shrink_window(&mut stored, clamped, now);
    stored.max_hops = clamped;
    if stored.published {
        let drops = load_drops_from_settings(state, service, None, password)?;
        rebuild_and_sign_own_card_with_drops(service, &mut stored, now, Some(drops), password)?;
    } else if bump_for_eviction && stored.last_card.is_some() {
        sign_unpublish_tombstone_card(service, &mut stored, now)?;
    }

    Ok(stored)
}

pub fn set_card_max_hops_impl(
    max_hops: u8,
    password: Option<String>,
    state: &AppState,
) -> Result<u8, FrontendError> {
    if !(1..=3).contains(&max_hops) {
        return Err(FrontendError::from(
            "maxHops must be between 1 and 3".to_string(),
        ));
    }

    let wake_market = {
        let (mut service, resolved_pw) = state.authorize_and_lock_secret(
            crate::state::RequiredAccess::DailyPay,
            password.as_deref(),
        )?;
        let pw = resolved_pw.as_deref().map(String::as_str);
        let stored = prepare_own_card_max_hops_for_write(state, &mut service, max_hops, false, pw)?;
        let wake_market = stored.published;
        save_own_market_profile_state(state, &mut service, &stored, pw)?;
        wake_market
    };
    super::profile::wake_market_and_backup(state, wake_market);
    Ok(max_hops)
}

pub fn sync_own_card_drops_on_settings_change(
    state: &AppState,
    service: &mut AppService,
    syncs: &[FrontendSyncDescriptor],
    password: Option<&str>,
) {
    if let Ok(mut existing) = load_own_market_profile_for_write(service, password) {
        if existing.published {
            let now_unix = chrono::Utc::now().timestamp().max(0) as u64;
            let Ok(drops) = load_drops_from_settings(state, service, Some(syncs), password) else {
                return;
            };
            let _ = rebuild_and_sign_own_card_with_drops(
                service,
                &mut existing,
                now_unix,
                Some(drops),
                password,
            );
            let _ = save_own_market_profile_state(state, service, &existing, password);
        }
    }
}

pub fn rebuild_and_sign_own_card(
    service: &mut AppService,
    stored: &mut StoredOwnMarketProfile,
    now: u64,
    password: Option<&str>,
) -> Result<(), FrontendError> {
    rebuild_and_sign_own_card_with_drops(service, stored, now, None, password)
}

pub fn rebuild_and_sign_own_card_with_drops(
    service: &mut AppService,
    stored: &mut StoredOwnMarketProfile,
    now: u64,
    override_drops: Option<Vec<humoco_market::DropDescriptor>>,
    password: Option<&str>,
) -> Result<(), FrontendError> {
    rebuild_and_sign_own_card_with_drops_and_profile_and_coords(
        service,
        stored,
        now,
        override_drops,
        None,
        None,
        password,
    )
}

fn audience_distance(aud: FieldAudience, max_hops: u8) -> Option<u8> {
    match aud {
        FieldAudience::Everyone => Some(max_hops),
        FieldAudience::Contacts => Some(1),
        FieldAudience::Nobody => None,
    }
}

fn push_optional_trimmed_card_item(
    items: &mut Vec<(humoco_market::CardItem, u8)>,
    value: Option<&String>,
    aud: FieldAudience,
    max_hops: u8,
    build: impl FnOnce(String) -> humoco_market::CardItem,
) {
    let Some(raw) = value else {
        return;
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return;
    }
    if let Some(dist) = audience_distance(aud, max_hops) {
        items.push((build(trimmed.to_string()), dist));
    }
}

fn append_profile_address_card_items(
    items: &mut Vec<(humoco_market::CardItem, u8)>,
    addr: &human_money_core::Address,
    visibility: &crate::models::CardFieldVisibility,
    max_hops: u8,
) {
    let zip = (!addr.zip_code.trim().is_empty()).then(|| addr.zip_code.trim().to_string());
    let city = (!addr.city.trim().is_empty()).then(|| addr.city.trim().to_string());
    let country = (!addr.country.trim().is_empty()).then(|| addr.country.trim().to_string());
    if zip.is_some() || city.is_some() || country.is_some() {
        if let Some(dist) = audience_distance(visibility.city, max_hops) {
            items.push((
                humoco_market::CardItem::City {
                    zip_code: zip,
                    city,
                    country,
                },
                dist,
            ));
        }
    }
    let street_trimmed = addr.street.trim();
    if !street_trimmed.is_empty() {
        if let Some(dist) = audience_distance(visibility.street, max_hops) {
            let house_num = (!addr.house_number.trim().is_empty())
                .then(|| addr.house_number.trim().to_string());
            items.push((
                humoco_market::CardItem::Street {
                    street: street_trimmed.to_string(),
                    house_number: house_num,
                },
                dist,
            ));
        }
    }
}

fn collect_profile_card_items_with_coords(
    profile: &human_money_core::models::profile::PublicProfile,
    coordinates: Option<&str>,
    stored: &StoredOwnMarketProfile,
    max_hops: u8,
) -> Vec<(humoco_market::CardItem, u8)> {
    let mut items = Vec::new();

    let first_name = profile
        .first_name
        .as_ref()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let last_name = profile
        .last_name
        .as_ref()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    if first_name.is_some() || last_name.is_some() {
        if let Some(dist) = audience_distance(stored.visibility.name, max_hops) {
            items.push((
                humoco_market::CardItem::Name {
                    first_name,
                    last_name,
                },
                dist,
            ));
        }
    }

    push_optional_trimmed_card_item(
        &mut items,
        profile.organization.as_ref(),
        stored.visibility.organization,
        max_hops,
        humoco_market::CardItem::Organization,
    );
    push_optional_trimmed_card_item(
        &mut items,
        profile.community.as_ref(),
        stored.visibility.community,
        max_hops,
        humoco_market::CardItem::Community,
    );
    if let Some(ref addr) = profile.address {
        append_profile_address_card_items(&mut items, addr, &stored.visibility, max_hops);
    }
    let coords_owned = coordinates.map(str::to_string);
    push_optional_trimmed_card_item(
        &mut items,
        coords_owned.as_ref(),
        stored.visibility.coordinates,
        max_hops,
        humoco_market::CardItem::Coordinates,
    );
    push_optional_trimmed_card_item(
        &mut items,
        profile.email.as_ref(),
        stored.visibility.email,
        max_hops,
        humoco_market::CardItem::Email,
    );
    push_optional_trimmed_card_item(
        &mut items,
        profile.phone.as_ref(),
        stored.visibility.phone,
        max_hops,
        humoco_market::CardItem::Phone,
    );
    push_optional_trimmed_card_item(
        &mut items,
        profile.url.as_ref(),
        stored.visibility.url,
        max_hops,
        humoco_market::CardItem::Url,
    );
    push_optional_trimmed_card_item(
        &mut items,
        profile.picture_url.as_ref(),
        stored.visibility.picture,
        max_hops,
        humoco_market::CardItem::Picture,
    );
    push_optional_trimmed_card_item(
        &mut items,
        profile.gender.as_ref(),
        stored.visibility.gender,
        max_hops,
        humoco_market::CardItem::Gender,
    );

    items
}

pub(crate) fn has_disclosable_card_items_with_coords(
    profile: &human_money_core::models::profile::PublicProfile,
    coordinates: Option<&str>,
    stored: &StoredOwnMarketProfile,
    now: u64,
) -> bool {
    let max_hops = stored.max_hops.clamp(1, 3);
    !collect_profile_card_items_with_coords(profile, coordinates, stored, max_hops).is_empty()
        || !stored.skills.is_empty()
        || stored.ads.iter().any(|a| a.is_published_active(now))
}

pub(crate) fn has_disclosable_card_items(
    profile: &human_money_core::models::profile::PublicProfile,
    stored: &StoredOwnMarketProfile,
    now: u64,
) -> bool {
    has_disclosable_card_items_with_coords(profile, None, stored, now)
}

pub(crate) fn rebuild_and_sign_own_card_with_drops_and_profile_and_coords(
    service: &mut AppService,
    stored: &mut StoredOwnMarketProfile,
    now: u64,
    override_drops: Option<Vec<humoco_market::DropDescriptor>>,
    draft_profile: Option<&human_money_core::models::profile::PublicProfile>,
    draft_coordinates: Option<Option<&str>>,
    password: Option<&str>,
) -> Result<(), FrontendError> {
    let (my_identity, my_signing_key) = service
        .with_wallet_and_identity(|_w, id| (id.clone(), id.signing_key.clone()))
        .map_err(FrontendError::from)?;
    let my_account_id = humoco_market::canonicalize_owner_account_id(&my_identity.user_id)
        .map_err(FrontendError::from)?;

    let (wallet_profile, wallet_coords) = service
        .with_wallet(|w| (w.profile.to_public_profile(), w.profile.coordinates.clone()))
        .map_err(FrontendError::from)?;
    let profile = draft_profile.cloned().unwrap_or(wallet_profile);
    let coordinates: Option<String> = match draft_coordinates {
        Some(c) => c.map(str::to_string),
        None => wallet_coords,
    };

    let max_hops = stored.max_hops.clamp(1, 3);
    let envelope_max_hops = if now < stored.shrink_until {
        max_hops.max(stored.shrink_hops).clamp(1, 3)
    } else {
        max_hops
    };

    // Maintainer Decision 7 & Rule 2: DO NOT include service_offer or needs as CardItem!
    let mut items =
        collect_profile_card_items_with_coords(&profile, coordinates.as_deref(), stored, max_hops);

    for skill in &stored.skills {
        items.push((humoco_market::CardItem::Skill(skill.clone()), max_hops));
    }

    // Active published Ads (local drafts remain excluded from signed card)
    let mut active_ad_count = 0u8;
    for entry in &stored.ads {
        if entry.is_published_active(now) {
            items.push((humoco_market::CardItem::Ad(entry.ad.clone()), max_hops));
            active_ad_count += 1;
        }
    }

    let last_v = stored.last_card.as_ref().map(|c| c.payload.v);
    let v = humoco_market::next_card_version(last_v, now);
    let validity_years = stored.validity_years.clamp(1, 3) as u64;
    let valid_until = now.saturating_add(validity_years * 365 * 86_400);

    let drops = override_drops.unwrap_or_else(|| {
        stored
            .last_card
            .as_ref()
            .map(|c| c.payload.drops.clone())
            .unwrap_or_default()
    });

    let cosigner_veto_pub = match crate::l2_lifecycle::load_lifecycle_state(service, password) {
        Ok(mut lc_state) => {
            let (_veto_sk, veto_pub_hex, veto_created) =
                crate::l2_lifecycle::ensure_active_cosigner_veto_keypair(
                    &mut lc_state,
                    &my_identity,
                )?;
            if veto_created {
                match crate::l2_lifecycle::save_lifecycle_state(service, &lc_state, password) {
                    Ok(()) => Some(veto_pub_hex),
                    Err(err)
                        if password.is_none()
                            && matches!(
                                err.code.as_str(),
                                "error.auth.sessionNotActive"
                                    | "error.auth.sessionTimeout"
                                    | "error.auth.accessDenied"
                            ) =>
                    {
                        log::debug!(
                            "Skipping unpersisted cosigner veto key while session cannot seal: {}",
                            err.message
                        );
                        stored
                            .last_card
                            .as_ref()
                            .and_then(|c| c.payload.cosigner_veto_pub.clone())
                    }
                    Err(err) => return Err(err),
                }
            } else {
                Some(veto_pub_hex)
            }
        }
        Err(err)
            if password.is_none()
                && matches!(
                    err.code.as_str(),
                    "error.auth.sessionNotActive"
                        | "error.auth.sessionTimeout"
                        | "error.auth.accessDenied"
                ) =>
        {
            stored
                .last_card
                .as_ref()
                .and_then(|c| c.payload.cosigner_veto_pub.clone())
        }
        Err(err) => return Err(err),
    };

    let payload_input = humoco_market::CardPayloadInput {
        did: my_account_id,
        v,
        valid_until,
        max_hops: envelope_max_hops,
        ad_count: active_ad_count,
        allow_inquiries: stored.allow_inquiries,
        drops,
        cosigner_veto_pub,
    };

    let signed_card = humoco_market::sign_sd_card(payload_input, items, &my_signing_key)
        .map_err(|e| FrontendError::from(format!("Failed to sign SD card: {}", e)))?;

    stored.last_card = Some(signed_card);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_envelope(raw_wire: String) -> humoco_market::CardEnvelope {
        humoco_market::own_envelope(raw_wire)
    }

    #[test]
    fn build_envelope_share_uri_and_qr_respects_550b_limit_without_error() {
        let small_env = sample_envelope("x".repeat(50));
        let (_json_small, uri_small, qr_small) =
            build_envelope_share_uri_and_qr(&small_env).unwrap();
        assert!(uri_small.len() <= humoco_market::MAX_SCREEN_QR_BYTES);
        assert!(
            qr_small
                .as_deref()
                .is_some_and(|svg| svg.contains("<svg") && svg.contains("</svg>")),
            "Envelope URI within {} B limit must produce a valid QR SVG",
            humoco_market::MAX_SCREEN_QR_BYTES
        );

        let large_env = sample_envelope("y".repeat(600));
        let (_json_large, uri_large, qr_large) =
            build_envelope_share_uri_and_qr(&large_env).unwrap();
        assert!(uri_large.len() > humoco_market::MAX_SCREEN_QR_BYTES);
        assert!(
            qr_large.is_none(),
            "Envelope URI exceeding {} B ({} B) must omit QR cleanly instead of erroring or emitting dense unscan-friendly SVG",
            humoco_market::MAX_SCREEN_QR_BYTES,
            uri_large.len()
        );
    }
}
