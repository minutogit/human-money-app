use super::card_signing::rebuild_and_sign_own_card;
use super::storage::*;
use crate::models::{
    FrontendBoardItem, FrontendError, FrontendForwardCardExport, FrontendImportCardResult,
    FrontendMarketPerson, FrontendMarketSnapshot, FrontendResolvedCardRecipient, FrontendTrustTier,
    StoredOwnMarketProfile,
};
use crate::state::{
    load_store_or_default, AppState, ProfileBatchCommit, STORE_ADDRESS_BOOK, STORE_MARKET_CARDS,
};
use human_money_core::app_service::AppService;

fn auto_renew_own_card_if_needed(
    state: &AppState,
    service: &mut AppService,
    stored_opt: &mut Option<StoredOwnMarketProfile>,
    can_persist: bool,
    pw: Option<&str>,
    now: u64,
) -> bool {
    if !can_persist {
        return false;
    }
    let Some(ref mut stored) = stored_opt else {
        return false;
    };
    if !stored.published {
        return false;
    }
    let active_user_id = service
        .with_wallet(|w| w.get_user_id().to_string())
        .ok()
        .unwrap_or_default();
    let Some(ref last_card) = stored.last_card else {
        return false;
    };
    let active_ads_count = stored
        .ads
        .iter()
        .filter(|a| a.is_published_active(now))
        .count() as u8;
    let time_left = last_card.payload.valid_until.saturating_sub(now);
    let recipient_changed = !active_user_id.trim().is_empty()
        && last_card.payload.recipient_id() != active_user_id.trim();
    if time_left < humoco_market::CARD_AUTO_RENEW_THRESHOLD_SECS
        || last_card.payload.ad_count != active_ads_count
        || recipient_changed
    {
        let has_items = service
            .with_wallet(|w| w.profile.to_public_profile())
            .ok()
            .is_none_or(|p| super::card_signing::has_disclosable_card_items(&p, stored, now));
        if !has_items {
            if super::card_signing::sign_unpublish_tombstone_card(service, stored, now).is_ok() {
                stored.published = false;
                return save_own_market_profile_state(state, service, stored, pw).is_ok();
            }
        } else if rebuild_and_sign_own_card(service, stored, now).is_ok() {
            return save_own_market_profile_state(state, service, stored, pw).is_ok();
        }
    }
    false
}

fn load_address_book_for_market(
    state: &AppState,
    service: &mut AppService,
    pw: Option<&str>,
) -> Result<crate::models::FrontendAddressBook, FrontendError> {
    match state.cache_contacts() {
        Some(ab) => Ok(ab),
        None => load_store_or_default(service, STORE_ADDRESS_BOOK, pw).map_err(FrontendError::from),
    }
}

fn wallet_owner_display_name(prof: &human_money_core::models::profile::PublicProfile) -> String {
    crate::state::format_public_profile_name(prof).unwrap_or_else(|| "Ich".to_string())
}

fn append_own_ads_and_sort_board(
    board: &mut Vec<FrontendBoardItem>,
    stored_opt: Option<&StoredOwnMarketProfile>,
    canonical_own_did: &str,
    own_did: &str,
    wallet_owner_name: &str,
    now: u64,
) {
    if let Some(stored) = stored_opt {
        if stored.published {
            for entry in &stored.ads {
                if entry.is_published_active(now) {
                    let days_left = entry.ad.expires_at.saturating_sub(now).div_ceil(86_400);
                    board.push(FrontendBoardItem {
                        owner_did: canonical_own_did.to_string(),
                        recipient_did: own_did.to_string(),
                        owner_name: wallet_owner_name.to_string(),
                        trust: FrontendTrustTier::Trusted,
                        ad: entry.ad.clone(),
                        days_left,
                        is_own: true,
                    });
                }
            }
        }
    }

    // Sort combined board vector descending by renewed_at / published_at
    board.sort_by(|a, b| {
        let time_a = a.ad.renewed_at.unwrap_or(a.ad.published_at);
        let time_b = b.ad.renewed_at.unwrap_or(b.ad.published_at);
        time_b.cmp(&time_a).then_with(|| a.ad.id.cmp(&b.ad.id))
    });
}

fn attach_sync_sources_to_persons(
    persons: &mut [FrontendMarketPerson],
    sync_sources_by_did: &std::collections::BTreeMap<String, String>,
) {
    for person in persons.iter_mut() {
        let can_did =
            crate::state::canonicalize_did(&person.did).unwrap_or_else(|_| person.did.clone());
        if let Some(read_url) = sync_sources_by_did
            .get(&person.recipient_did)
            .or_else(|| sync_sources_by_did.get(&person.did))
            .or_else(|| sync_sources_by_did.get(&can_did))
        {
            let sync_src = crate::models::FrontendEntrySource::Sync {
                read_url: read_url.clone(),
            };
            if !person.sources.contains(&sync_src) {
                person.sources.push(sync_src);
            }
        }
    }
}

pub fn get_market_view_impl(
    password: Option<String>,
    state: &AppState,
) -> Result<FrontendMarketSnapshot, FrontendError> {
    let now = chrono::Utc::now().timestamp().max(0) as u64;
    let (mut service, resolved_pw) = state
        .authorize_and_lock_secret(crate::state::RequiredAccess::Unlocked, password.as_deref())?;
    let pw = resolved_pw.as_deref().map(String::as_str);
    let can_persist = matches!(
        service.get_access_mode(),
        Ok(human_money_core::AccessMode::Full | human_money_core::AccessMode::DailyPay)
    ) && (service.is_session_active() || pw.is_some());

    // Auto-renew own card if published and (validity < 30 days OR active ads count changed)
    let mut stored_opt = load_own_market_profile_state(state, &mut service, pw).ok();
    let card_auto_mutated =
        auto_renew_own_card_if_needed(state, &mut service, &mut stored_opt, can_persist, pw, now);
    if card_auto_mutated {
        super::profile::wake_market_and_backup(state, true);
    }

    let ui_prefs = state
        .get_or_load_ui_preferences(&mut service, pw)
        .map_err(FrontendError::from)?;
    let reg = state.get_or_load_wot_register(&mut service, pw).ok();

    let mut store = state
        .load_card_store_or_cached(&mut service, pw)
        .map_err(FrontendError::from)?;
    let before_count = store.cards.len();
    store.cards.retain(|_, c| c.card.payload.valid_until > now);
    if store.cards.len() != before_count && can_persist {
        if let Err(e) = state.save_card_store(&mut service, &store, pw) {
            log::warn!("Failed to persist pruned expired market cards: {}", e);
        }
    }

    let cards_vec: Vec<humoco_market::StoredCard> = store.cards.values().cloned().collect();
    let sync_state = state
        .load_sync_state_or_cached(&mut service, pw)
        .map_err(FrontendError::from)?;
    let address_book = load_address_book_for_market(state, &mut service, pw)?;
    let known_contact_dids: std::collections::HashSet<String> = address_book
        .contacts
        .keys()
        .map(|k| crate::state::canonicalize_did(k).unwrap_or_else(|_| k.clone()))
        .collect();

    let muted_set: std::collections::HashSet<String> = ui_prefs
        .muted_market_dids
        .iter()
        .map(|d| crate::state::canonicalize_did(d).unwrap_or_else(|_| d.clone()))
        .filter(|d| !d.is_empty())
        .collect();

    let (raw_persons, own_did, wallet_owner_name) = service
        .with_wallet(|wallet| {
            let own_did = wallet.get_user_id().to_string();
            let can_own =
                crate::state::canonicalize_did(&own_did).unwrap_or_else(|_| own_did.clone());
            let prof = wallet.profile.to_public_profile();
            let owner_name = wallet_owner_display_name(&prof);
            let vouchers: Vec<&human_money_core::Voucher> = wallet
                .voucher_store
                .vouchers
                .values()
                .map(|vi| &vi.voucher)
                .collect();

            let classify = |did: &str| -> humoco_market::TrustTier {
                use human_money_core::models::conflict::TrustStatus;
                if matches!(wallet.check_reputation(did), TrustStatus::KnownOffender(_)) {
                    return humoco_market::TrustTier::Hidden;
                }

                let can_did =
                    crate::state::canonicalize_did(did).unwrap_or_else(|_| did.to_string());
                if can_did != can_own && muted_set.contains(&can_did) {
                    return humoco_market::TrustTier::Hidden;
                }

                if let Some(ref r) = reg {
                    if r.own_contacts.get(&can_did).is_some_and(|c| c.level >= 1) {
                        return humoco_market::TrustTier::Trusted;
                    }
                    if let Ok(eval) = r.evaluate_voucher(&can_did, &[], false, Some(now)) {
                        if eval.score > 0.0 {
                            return humoco_market::TrustTier::Trusted;
                        }
                    }
                }

                humoco_market::TrustTier::Unknown
            };

            let persons =
                humoco_market::build_market_view(vouchers, &cards_vec, &own_did, &classify, now);
            (persons, own_did, owner_name)
        })
        .map_err(FrontendError::from)?;

    let canonical_own_did =
        crate::state::canonicalize_did(&own_did).unwrap_or_else(|_| own_did.clone());

    let mut board: Vec<FrontendBoardItem> = humoco_market::build_ad_board(&raw_persons)
        .into_iter()
        .filter(|bi| ui_prefs.market_show_unknown || bi.trust == humoco_market::TrustTier::Trusted)
        .map(|bi| {
            let mut item = FrontendBoardItem::from_board_item(bi, now);
            if let Some(contact_name) =
                crate::state::lookup_contact_name(Some(&address_book), &item.recipient_did).or_else(
                    || crate::state::lookup_contact_name(Some(&address_book), &item.owner_did),
                )
            {
                item.owner_name = contact_name;
            } else if item.owner_name.trim().starts_with("did:")
                || item.owner_name.contains("@did:")
            {
                item.owner_name = String::new();
            }
            item
        })
        .collect();
    append_own_ads_and_sort_board(
        &mut board,
        stored_opt.as_ref(),
        &canonical_own_did,
        &own_did,
        &wallet_owner_name,
        now,
    );

    let mut persons: Vec<FrontendMarketPerson> = raw_persons
        .into_iter()
        .filter(|p| {
            if p.trust == humoco_market::TrustTier::Hidden {
                return false;
            }
            if ui_prefs.market_show_unknown || p.trust == humoco_market::TrustTier::Trusted {
                return true;
            }
            let can_did = crate::state::canonicalize_did(&p.did).unwrap_or_else(|_| p.did.clone());
            known_contact_dids.contains(&can_did)
        })
        .map(|p| {
            let mut fp = FrontendMarketPerson::from(p);
            if let Some(contact) =
                crate::state::find_contact_in_book(&address_book, &fp.recipient_did)
                    .or_else(|| crate::state::find_contact_in_book(&address_book, &fp.did))
            {
                fp.is_in_address_book = true;
                let has_contact_name = contact
                    .profile
                    .first_name
                    .as_deref()
                    .is_some_and(|s| !s.trim().is_empty())
                    || contact
                        .profile
                        .last_name
                        .as_deref()
                        .is_some_and(|s| !s.trim().is_empty())
                    || contact
                        .profile
                        .organization
                        .as_deref()
                        .is_some_and(|s| !s.trim().is_empty())
                    || contact
                        .profile
                        .community
                        .as_deref()
                        .is_some_and(|s| !s.trim().is_empty());
                if has_contact_name {
                    fp.profile.first_name = contact.profile.first_name.clone();
                    fp.profile.last_name = contact.profile.last_name.clone();
                    if contact
                        .profile
                        .organization
                        .as_deref()
                        .is_some_and(|s| !s.trim().is_empty())
                    {
                        fp.profile.organization = contact.profile.organization.clone();
                    }
                    if contact
                        .profile
                        .community
                        .as_deref()
                        .is_some_and(|s| !s.trim().is_empty())
                    {
                        fp.profile.community = contact.profile.community.clone();
                    }
                }
                if fp
                    .profile
                    .picture_url
                    .as_deref()
                    .is_none_or(|s| s.trim().is_empty())
                {
                    fp.profile.picture_url = contact.profile.picture_url.clone();
                }
            }
            fp
        })
        .collect();
    attach_sync_sources_to_persons(&mut persons, &sync_state.sync_sources_by_did);

    let mut muted_people = Vec::new();
    let mut seen_muted = std::collections::HashSet::new();
    for raw_did in &ui_prefs.muted_market_dids {
        let can_did = crate::state::canonicalize_did(raw_did).unwrap_or_else(|_| raw_did.clone());
        if can_did.is_empty() || can_did == canonical_own_did || !seen_muted.insert(can_did.clone())
        {
            continue;
        }
        let display_name = crate::state::lookup_contact_name(Some(&address_book), &can_did)
            .or_else(|| {
                crate::state::find_card_in_store(&store, &can_did).and_then(|sc| {
                    let prof = humoco_market::extract_public_profile(&sc.card);
                    crate::state::format_public_profile_name(&prof)
                })
            })
            .unwrap_or_default();
        muted_people.push(crate::models::FrontendMutedMarketPerson {
            did: can_did,
            display_name,
        });
    }

    Ok(FrontendMarketSnapshot {
        board,
        people: persons,
        stored_card_count: store.cards.len(),
        muted_people,
        now,
    })
}

pub fn get_known_card_names_impl(
    password: Option<String>,
    state: &AppState,
) -> Result<Vec<crate::models::FrontendKnownCardSummary>, FrontendError> {
    let now = chrono::Utc::now().timestamp().max(0) as u64;
    let (mut service, resolved_pw) = state
        .authorize_and_lock_secret(crate::state::RequiredAccess::Unlocked, password.as_deref())?;
    let pw = resolved_pw.as_deref().map(String::as_str);
    let store = state
        .load_card_store_or_cached(&mut service, pw)
        .map_err(FrontendError::from)?;
    let mut summaries = Vec::with_capacity(store.cards.len());
    for sc in store.cards.values() {
        if sc.card.disclosures.is_empty() || sc.card.payload.valid_until <= now {
            continue;
        }
        let prof = humoco_market::extract_public_profile(&sc.card);
        let display_name = crate::state::format_public_profile_name(&prof);
        let did = sc.card.payload.recipient_id().to_string();
        let canonical_did =
            crate::state::canonicalize_did(&sc.card.payload.did).unwrap_or_else(|_| did.clone());
        let active_ads_count = humoco_market::sd_card::active_ads(&sc.card, now).len();
        summaries.push(crate::models::FrontendKnownCardSummary {
            did,
            canonical_did,
            display_name,
            picture_url: prof.picture_url.filter(|s| !s.trim().is_empty()),
            active_ads_count,
        });
    }
    Ok(summaries)
}

pub fn export_forward_card_impl(
    did: String,
    password: Option<String>,
    state: &AppState,
) -> Result<FrontendForwardCardExport, FrontendError> {
    let (mut service, resolved_pw) = state
        .authorize_and_lock_secret(crate::state::RequiredAccess::Unlocked, password.as_deref())?;
    let pw = resolved_pw.as_deref().map(String::as_str);

    let store =
        load_store_or_default(&mut service, STORE_MARKET_CARDS, pw).map_err(FrontendError::from)?;

    let validated_did = human_money_core::ValidatedUserId::parse(&did)
        .map_err(|e| FrontendError::from(format!("Invalid DID: {}", e)))?;
    let ui_prefs = state
        .get_or_load_ui_preferences(&mut service, pw)
        .map_err(FrontendError::from)?;
    let target_can = crate::state::canonicalize_did(validated_did.as_str())
        .unwrap_or_else(|_| validated_did.as_str().to_string());
    if ui_prefs
        .muted_market_dids
        .iter()
        .any(|d| crate::state::canonicalize_did(d).unwrap_or_else(|_| d.clone()) == target_can)
    {
        return Err(FrontendError::from(
            "Cannot forward a hidden person's card".to_string(),
        ));
    }

    let stored = crate::state::find_card_in_store(&store, validated_did.as_str())
        .ok_or_else(|| FrontendError::from("Card not found in store".to_string()))?;

    let env = humoco_market::forward_envelope(stored)
        .ok_or_else(|| FrontendError::from("Card reached its maximum hop count".to_string()))?;

    let (envelope_json, share_uri, qr_svg) =
        super::card_signing::build_envelope_share_uri_and_qr(&env)?;

    Ok(FrontendForwardCardExport {
        did: stored.card.payload.recipient_id().to_string(),
        envelope_json,
        share_uri,
        qr_svg,
    })
}

pub(super) fn parse_card_envelope_payload(
    payload: &str,
) -> Result<humoco_market::CardEnvelope, FrontendError> {
    if payload.len() > 64 * 1024 {
        return Err(FrontendError::from(
            "Card envelope payload exceeds 64 KiB limit".to_string(),
        ));
    }
    const CARD_URI_PREFIX: &str = "humoco://card?";
    fn clean_wrappers(s: &str) -> &str {
        s.trim_matches(|c: char| {
            c.is_whitespace()
                || matches!(
                    c,
                    '<' | '>' | '"' | '\'' | '(' | ')' | '[' | ']' | '“' | '”' | '„' | '’' | '‘'
                )
        })
    }
    let unwrapped = clean_wrappers(payload);
    // Unwrap accidental line breaks/whitespace inside pasted card share URIs
    let compact: String = unwrapped.split_whitespace().collect();
    let card_token = if compact
        .get(..CARD_URI_PREFIX.len())
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(CARD_URI_PREFIX))
    {
        Some(compact.as_str())
    } else {
        unwrapped
            .split_whitespace()
            .map(clean_wrappers)
            .find(|tok| {
                tok.get(..CARD_URI_PREFIX.len())
                    .is_some_and(|prefix| prefix.eq_ignore_ascii_case(CARD_URI_PREFIX))
            })
    };
    let json_str = if let Some(uri_token) = card_token {
        let after_scheme = &uri_token[CARD_URI_PREFIX.len()..];
        let query_slice = after_scheme
            .split(['#', '"', '\'', '>', '<', '”', '’'])
            .next()
            .unwrap_or(after_scheme);
        let raw_b64 = query_slice
            .split('&')
            .filter_map(|pair| pair.split_once('='))
            .find(|(k, _)| k.eq_ignore_ascii_case("env"))
            .map(|(_, v)| {
                v.trim_end_matches([
                    '.', ',', ';', ':', '!', '?', ')', ']', '”', '’', '"', '\'', '>',
                ])
            })
            .filter(|v| !v.is_empty())
            .ok_or_else(|| {
                FrontendError::from("Card share URI is missing env query parameter".to_string())
            })?;
        // Normalize both standard and URL-safe Base64 without padding before decoding.
        let norm_b64 = raw_b64
            .replace('+', "-")
            .replace('/', "_")
            .trim_end_matches('=')
            .to_string();
        let bytes = human_money_core::crypto::decode_base64(&norm_b64).map_err(|e| {
            FrontendError::from(format!("Failed to decode card share URI base64: {}", e))
        })?;
        String::from_utf8(bytes)
            .map_err(|e| FrontendError::from(format!("Invalid UTF-8 in card share URI: {}", e)))?
    } else {
        unwrapped.to_string()
    };

    let json_trimmed = json_str.trim();
    if !json_trimmed.starts_with('{') {
        return Err(FrontendError::from(
            "Payload is not a valid CardEnvelope JSON".to_string(),
        ));
    }

    serde_json::from_str(json_trimmed)
        .map_err(|e| FrontendError::from(format!("Failed to parse CardEnvelope: {}", e)))
}

pub(super) fn format_card_display_name(
    profile: &human_money_core::models::profile::PublicProfile,
) -> Option<String> {
    crate::state::format_public_profile_name(profile)
}

pub fn resolve_card_recipient_impl(
    payload: String,
    state: &AppState,
) -> Result<FrontendResolvedCardRecipient, FrontendError> {
    state.authorize(crate::state::RequiredAccess::Unlocked, None)?;
    let env = parse_card_envelope_payload(&payload)?;
    let card = humoco_market::verify_sd_card(&env.card_wire)
        .map_err(|e| FrontendError::from(format!("Invalid contact card: {}", e)))?;
    let profile = humoco_market::extract_public_profile(&card);
    Ok(FrontendResolvedCardRecipient {
        recipient_id: card.payload.recipient_id().to_string(),
        did: card.payload.did,
        display_name: format_card_display_name(&profile),
    })
}

pub fn import_contact_card_impl(
    payload: String,
    password: Option<String>,
    state: &AppState,
) -> Result<FrontendImportCardResult, FrontendError> {
    let (mut service, resolved_pw) = state
        .authorize_and_lock_secret(crate::state::RequiredAccess::DailyPay, password.as_deref())?;
    let pw = resolved_pw.as_deref().map(String::as_str);

    let env = parse_card_envelope_payload(&payload)?;

    if let Ok(card) = humoco_market::verify_sd_card(&env.card_wire) {
        let is_own_root = service
            .with_wallet_and_identity(|_, id| {
                human_money_core::crypto::get_pubkey_from_user_id(&card.payload.did)
                    .ok()
                    .map(|pk| *pk.as_bytes())
                    == Some(*id.public_key.as_bytes())
            })
            .unwrap_or(false);
        if is_own_root {
            return Err(FrontendError::with_code(
                "error.market.ownCard",
                "Own business card cannot be imported as a contact.",
            ));
        }
    }

    let ui_prefs = state
        .get_or_load_ui_preferences(&mut service, pw)
        .map_err(FrontendError::from)?;
    let max_stored_cards = ui_prefs.max_stored_cards.clamp(100, 10_000);
    let now = chrono::Utc::now().timestamp().max(0) as u64;

    let mut store =
        load_store_or_default(&mut service, STORE_MARKET_CARDS, pw).map_err(FrontendError::from)?;

    let outcome = service
        .with_wallet(|wallet| {
            let is_offender = |did: &str| -> bool {
                use human_money_core::models::conflict::TrustStatus;
                matches!(wallet.check_reputation(did), TrustStatus::KnownOffender(_))
            };
            let own_coords = wallet
                .profile
                .coordinates
                .as_deref()
                .and_then(humoco_market::parse_coordinates_pair);
            humoco_market::accept_envelope_manual(
                &mut store,
                &env,
                now,
                max_stored_cards,
                own_coords,
                &is_offender,
            )
        })
        .map_err(FrontendError::from)?;

    match outcome {
        humoco_market::AcceptOutcome::Accepted { did, replaced } => {
            let mut updated_address_book: Option<crate::models::FrontendAddressBook> = None;
            let mut imported_profile: Option<crate::models::FrontendUserProfile> = None;
            let mut imported_syncs: Vec<crate::models::FrontendSyncDescriptor> = Vec::new();

            if let Some(stored) = store.cards.get(&did) {
                if !stored.card.disclosures.is_empty() {
                    let card_syncs =
                        crate::services::sync_endpoints::sanitize_untrusted_sync_descriptors(
                            &stored.card.payload.drops,
                            humoco_market::MAX_CARD_DROPS,
                        );
                    let card_profile = humoco_market::extract_public_profile(&stored.card);
                    let card_coords = humoco_market::extract_card_coordinates(&stored.card);
                    let card_veto_pub = stored.card.payload.cosigner_veto_pub.clone();
                    let mut fe_card_profile: crate::models::FrontendUserProfile =
                        card_profile.clone().into();
                    fe_card_profile.coordinates = card_coords.clone();
                    imported_profile = Some(fe_card_profile);
                    imported_syncs = card_syncs.clone();

                    let mut address_book =
                        load_store_or_default(&mut service, STORE_ADDRESS_BOOK, pw)
                            .map_err(FrontendError::from)?;

                    if crate::state::apply_contact_update_from_card(
                        &mut address_book,
                        &did,
                        &card_syncs,
                        Some(&card_profile),
                    ) {
                        updated_address_book = Some(address_book);
                    }
                    if let Some(coords) = card_coords.as_deref() {
                        let book_ref = updated_address_book.get_or_insert_with(|| {
                            load_store_or_default(&mut service, STORE_ADDRESS_BOOK, pw)
                                .unwrap_or_default()
                        });
                        if !crate::state::apply_card_coordinates_to_contact(
                            book_ref,
                            &did,
                            Some(coords),
                        ) && updated_address_book.is_none()
                        {
                            // no-op
                        }
                    }
                    if let Some(veto_pub) = card_veto_pub.as_deref() {
                        let book_ref = updated_address_book.get_or_insert_with(|| {
                            load_store_or_default(&mut service, STORE_ADDRESS_BOOK, pw)
                                .unwrap_or_default()
                        });
                        let _ = crate::state::apply_card_cosigner_veto_pub_to_contact(
                            book_ref,
                            &did,
                            Some(veto_pub),
                        );
                    }
                }
            }

            let mut batch = ProfileBatchCommit::new();
            batch.card_store(store);
            if let Some(ab) = updated_address_book {
                batch.contacts(ab);
            }
            batch
                .commit(state, &mut service, pw)
                .map_err(FrontendError::from)?;

            Ok(FrontendImportCardResult {
                status: "accepted".to_string(),
                did: Some(did),
                replaced,
                imported_profile,
                imported_syncs,
            })
        }
        humoco_market::AcceptOutcome::IgnoredStale => Ok(FrontendImportCardResult {
            status: "ignored_stale".to_string(),
            did: None,
            replaced: false,
            imported_profile: None,
            imported_syncs: Vec::new(),
        }),
        humoco_market::AcceptOutcome::RejectedExpired => Ok(FrontendImportCardResult {
            status: "rejected_expired".to_string(),
            did: None,
            replaced: false,
            imported_profile: None,
            imported_syncs: Vec::new(),
        }),
        humoco_market::AcceptOutcome::RejectedHops => Ok(FrontendImportCardResult {
            status: "rejected_hops".to_string(),
            did: None,
            replaced: false,
            imported_profile: None,
            imported_syncs: Vec::new(),
        }),
        humoco_market::AcceptOutcome::RejectedOffender => Ok(FrontendImportCardResult {
            status: "rejected_offender".to_string(),
            did: None,
            replaced: false,
            imported_profile: None,
            imported_syncs: Vec::new(),
        }),
        humoco_market::AcceptOutcome::Invalid(msg) => Ok(FrontendImportCardResult {
            status: format!("invalid: {}", msg),
            did: None,
            replaced: false,
            imported_profile: None,
            imported_syncs: Vec::new(),
        }),
    }
}

#[cfg(test)]
pub fn delete_foreign_contact_card_impl(
    did: String,
    password: Option<String>,
    state: &AppState,
) -> Result<(), FrontendError> {
    let (mut service, resolved_pw) = state
        .authorize_and_lock_secret(crate::state::RequiredAccess::DailyPay, password.as_deref())?;
    let pw = resolved_pw.as_deref().map(String::as_str);

    let mut store = state
        .load_card_store_or_cached(&mut service, pw)
        .map_err(FrontendError::from)?;

    let validated_did = human_money_core::ValidatedUserId::parse(&did)
        .map_err(|e| FrontendError::from(format!("Invalid DID: {}", e)))?;

    let mut removed_tombstones: Vec<(String, u64)> = Vec::new();
    if let Some(sc) = store.cards.remove(validated_did.as_str()) {
        removed_tombstones.push((
            sc.card.payload.recipient_id().to_string(),
            sc.card.payload.v,
        ));
    }
    if removed_tombstones.is_empty() && validated_did.as_str() == validated_did.canonical_did() {
        let target_pk = validated_did.public_key_bytes();
        store.cards.retain(|_, sc| {
            let matches_pk =
                human_money_core::crypto::get_pubkey_from_user_id(&sc.card.payload.did)
                    .ok()
                    .map(|k| k.to_bytes())
                    == Some(target_pk);
            if matches_pk {
                removed_tombstones.push((
                    sc.card.payload.recipient_id().to_string(),
                    sc.card.payload.v,
                ));
            }
            !matches_pk
        });
    }

    if !removed_tombstones.is_empty() {
        for (card_key, version) in removed_tombstones {
            humoco_market::mark_card_deleted(&mut store, &card_key, version);
        }
        state
            .save_card_store(&mut service, &store, pw)
            .map_err(FrontendError::from)?;
    }

    Ok(())
}
