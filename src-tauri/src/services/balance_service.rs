use crate::models::FrontendError;
use crate::AppState;

pub const FIXED_SCALE: i128 = 100_000_000;

pub fn get_active_asset_classes_impl(
    state: &AppState,
) -> Result<Vec<crate::models::FrontendAssetClassSummary>, FrontendError> {
    let service = state.authorize_and_lock(crate::state::RequiredAccess::Unlocked, None)?;
    let asset_classes = service
        .with_wallet(|w| w.get_active_asset_classes())
        .map_err(FrontendError::from)?;
    Ok(asset_classes.into_iter().map(|s| s.into()).collect())
}

pub fn get_user_profile_impl(
    state: &AppState,
) -> Result<crate::models::FrontendUserProfile, FrontendError> {
    let service = state.authorize_and_lock(crate::state::RequiredAccess::Unlocked, None)?;
    let profile = service
        .with_wallet(|w| {
            crate::models::FrontendUserProfile::from_user_profile(&w.profile, Some(w.get_user_id()))
        })
        .map_err(FrontendError::from)?;
    Ok(profile)
}

pub fn get_user_id_impl(state: &AppState) -> Result<String, FrontendError> {
    let service = state.authorize_and_lock(crate::state::RequiredAccess::Unlocked, None)?;
    service
        .with_wallet(|w| w.get_user_id().to_string())
        .map_err(FrontendError::from)
}

pub fn parse_fixed_point(amount_str: &str) -> Option<i128> {
    let s = amount_str.trim().replace(',', ".");
    if s.is_empty() {
        return None;
    }
    let (is_negative, num_str) = if let Some(rest) = s.strip_prefix('-') {
        (true, rest)
    } else if let Some(rest) = s.strip_prefix('+') {
        (false, rest)
    } else {
        (false, s.as_str())
    };
    if num_str.is_empty() {
        return None;
    }

    let mut parts = num_str.splitn(2, '.');
    let int_part_str = parts.next()?;
    let frac_part_str = parts.next().unwrap_or("");

    if int_part_str.is_empty() && frac_part_str.is_empty() {
        return None;
    }
    if !int_part_str.bytes().all(|b| b.is_ascii_digit())
        || !frac_part_str.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }

    let int_part = if int_part_str.is_empty() {
        0i128
    } else {
        int_part_str.parse::<i128>().ok()?
    };

    let mut frac_val = 0i128;
    if !frac_part_str.is_empty() {
        let mut padded = frac_part_str[..frac_part_str.len().min(8)].to_string();
        while padded.len() < 8 {
            padded.push('0');
        }
        frac_val = padded.parse::<i128>().ok()?;
    }

    let total = int_part.checked_mul(FIXED_SCALE)?.checked_add(frac_val)?;
    if is_negative {
        total.checked_neg()
    } else {
        Some(total)
    }
}

pub fn format_fixed_point(val: i128) -> String {
    if val == 0 {
        return "0".to_string();
    }
    let is_negative = val < 0;
    let scale = FIXED_SCALE as u128;
    let abs_val = val.unsigned_abs();
    let int_part = abs_val / scale;
    let frac_part = abs_val % scale;

    let sign = if is_negative { "-" } else { "" };
    if frac_part == 0 {
        format!("{}{}", sign, int_part)
    } else {
        let frac_str = format!("{:08}", frac_part);
        let trimmed_frac = frac_str.trim_end_matches('0');
        format!("{}{}.{}", sign, int_part, trimmed_frac)
    }
}

fn canonical_asset_unit(nv: &human_money_core::models::voucher::ValueDefinition) -> String {
    let trimmed_unit = nv.unit.trim();
    if !trimmed_unit.is_empty() {
        trimmed_unit.to_string()
    } else {
        nv.abbreviation.as_deref().unwrap_or("").trim().to_string()
    }
}

pub fn calculate_aggregated_balances(
    w: &human_money_core::wallet::Wallet,
    id: &human_money_core::models::profile::UserIdentity,
) -> Vec<crate::models::FrontendAggregatedBalance> {
    use std::collections::{HashMap, HashSet};

    struct AssetClassMeta {
        standard_name: String,
        standard_uuid: String,
        unit: String,
        is_test_voucher: bool,
        display_currency: String,
        display_standard_name: String,
    }

    #[derive(Default, Clone)]
    struct Amounts {
        received_amount: i128,
        own_available_amount: i128,
        own_held_active_amount: i128,
    }

    let mut meta_map: HashMap<(String, String, bool), AssetClassMeta> = HashMap::new();
    let mut amounts_map: HashMap<(String, String, bool), Amounts> = HashMap::new();

    // 1. Sum up active spendable vouchers using Core's unified spendability predicate, while
    //    separately tracking own unredeemed `Active` holdings even when temporarily locked by an
    //    unresolved L2 send intent so they are never counted as circulating debt.
    let summaries = w.list_vouchers(Some(id), None, None, None);
    for s in summaries {
        let Some(inst) = w.voucher_store.vouchers.get(&s.local_instance_id) else {
            continue;
        };

        let unit = canonical_asset_unit(&inst.voucher.nominal_value);
        let key = (
            s.voucher_standard_uuid.clone(),
            unit.clone(),
            s.is_test_voucher,
        );
        let amount = parse_fixed_point(&s.current_amount).unwrap_or(0);
        let is_own_active = s.creator_id == id.user_id
            && matches!(
                s.status,
                human_money_core::wallet::instance::VoucherStatus::Active
            );
        if is_own_active {
            meta_map
                .entry(key.clone())
                .or_insert_with(|| AssetClassMeta {
                    standard_name: s.raw_standard_name.clone(),
                    standard_uuid: s.voucher_standard_uuid.clone(),
                    unit: unit.clone(),
                    is_test_voucher: s.is_test_voucher,
                    display_currency: s.display_currency.clone(),
                    display_standard_name: s.display_standard_name.clone(),
                });
            let entry = amounts_map.entry(key.clone()).or_default();
            entry.own_held_active_amount = entry.own_held_active_amount.saturating_add(amount);
        }

        if !w.is_instance_spendable(&s.local_instance_id, inst, None) {
            continue;
        }

        meta_map
            .entry(key.clone())
            .or_insert_with(|| AssetClassMeta {
                standard_name: s.raw_standard_name.clone(),
                standard_uuid: s.voucher_standard_uuid.clone(),
                unit: unit.clone(),
                is_test_voucher: s.is_test_voucher,
                display_currency: s.display_currency.clone(),
                display_standard_name: s.display_standard_name.clone(),
            });

        let entry = amounts_map.entry(key).or_default();
        if s.creator_id == id.user_id {
            entry.own_available_amount = entry.own_available_amount.saturating_add(amount);
        } else {
            entry.received_amount = entry.received_amount.saturating_add(amount);
        }
    }

    // 2. Calculate own circulating amounts across all root vouchers created by this user
    let mut root_nominal_by_asset: HashMap<(String, String, bool), HashMap<String, i128>> =
        HashMap::new();
    let mut redeemed_by_asset: HashMap<(String, String, bool), i128> = HashMap::new();
    let mut seen_redeemed_tx: HashMap<(String, String, bool), HashSet<(String, String)>> =
        HashMap::new();

    for instance in w.voucher_store.vouchers.values() {
        let is_own = instance.voucher.creator_profile.id.as_deref() == Some(&id.user_id);
        if !is_own {
            continue;
        }
        if matches!(
            instance.status,
            human_money_core::wallet::instance::VoucherStatus::Incomplete { .. }
                | human_money_core::wallet::instance::VoucherStatus::Expired
                | human_money_core::wallet::instance::VoucherStatus::PendingReconciliation {
                    restore_status:
                        human_money_core::wallet::instance::PendingRestoreStatus::Incomplete { .. }
                            | human_money_core::wallet::instance::PendingRestoreStatus::Expired,
                    ..
                }
        ) {
            continue;
        }
        if instance.voucher.is_expired(None) {
            continue;
        }

        let unit = canonical_asset_unit(&instance.voucher.nominal_value);
        let is_test = instance.voucher.non_redeemable_test_voucher;
        let key = (
            instance.voucher.voucher_standard.uuid.clone(),
            unit.clone(),
            is_test,
        );

        meta_map.entry(key.clone()).or_insert_with(|| {
            let std_name = instance.voucher.voucher_standard.name.clone();
            let raw_display_currency = instance
                .voucher
                .nominal_value
                .abbreviation
                .clone()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| unit.clone());
            let display_currency = if is_test && !raw_display_currency.starts_with("TEST-") {
                format!("TEST-{}", raw_display_currency)
            } else {
                raw_display_currency
            };
            let display_standard_name = if is_test && !std_name.starts_with("TEST-") {
                format!("TEST-{}", std_name)
            } else {
                std_name.clone()
            };
            AssetClassMeta {
                standard_name: std_name,
                standard_uuid: instance.voucher.voucher_standard.uuid.clone(),
                unit: unit.clone(),
                is_test_voucher: is_test,
                display_currency,
                display_standard_name,
            }
        });

        // Record unique root nominal amount
        let nominal = parse_fixed_point(&instance.voucher.nominal_value.amount).unwrap_or(0);
        root_nominal_by_asset
            .entry(key.clone())
            .or_default()
            .entry(instance.voucher.voucher_id.clone())
            .or_insert(nominal);

        // Record redeemed txs
        for tx in &instance.voucher.transactions {
            if tx.t_type == "redeem" {
                let tx_key = (instance.voucher.voucher_id.clone(), tx.t_id.clone());
                if seen_redeemed_tx
                    .entry(key.clone())
                    .or_default()
                    .insert(tx_key)
                {
                    let redeemed = redeemed_by_asset.entry(key.clone()).or_default();
                    *redeemed = redeemed.saturating_add(parse_fixed_point(&tx.amount).unwrap_or(0));
                }
            }
        }
    }

    // 3. Assemble frontend aggregated balance entries
    let mut result = Vec::new();
    for (key, meta) in meta_map {
        let amounts = amounts_map.get(&key).cloned().unwrap_or_default();
        let received_amount = amounts.received_amount;
        let own_available_amount = amounts.own_available_amount;
        let own_held_active_amount = amounts.own_held_active_amount;

        let nominal_total: i128 = root_nominal_by_asset
            .get(&key)
            .map(|m| m.values().copied().fold(0i128, i128::saturating_add))
            .unwrap_or(0);
        let redeemed_amount = redeemed_by_asset.get(&key).copied().unwrap_or(0);

        let own_circulating_amount = nominal_total
            .saturating_sub(redeemed_amount)
            .saturating_sub(own_held_active_amount)
            .max(0);
        let total_amount = received_amount.saturating_add(own_available_amount);
        let net_balance = received_amount.saturating_sub(own_circulating_amount);

        if total_amount > 0 || own_circulating_amount > 0 {
            result.push(crate::models::FrontendAggregatedBalance {
                standard_name: meta.standard_name,
                standard_uuid: meta.standard_uuid,
                unit: meta.unit,
                total_amount: format_fixed_point(total_amount),
                display_currency: meta.display_currency,
                display_standard_name: meta.display_standard_name,
                is_test_voucher: meta.is_test_voucher,
                received_amount: format_fixed_point(received_amount),
                own_available_amount: format_fixed_point(own_available_amount),
                own_circulating_amount: format_fixed_point(own_circulating_amount),
                net_balance: format_fixed_point(net_balance),
            });
        }
    }

    result.sort_by(|a, b| a.standard_name.cmp(&b.standard_name));
    result
}

pub fn get_total_balance_by_currency_impl(
    state: &AppState,
) -> Result<Vec<crate::models::FrontendAggregatedBalance>, FrontendError> {
    let service = state.authorize_and_lock(crate::state::RequiredAccess::Unlocked, None)?;
    let balances = service
        .with_wallet_and_identity(calculate_aggregated_balances)
        .map_err(FrontendError::from)?;
    Ok(balances)
}

pub fn get_voucher_summaries_impl(
    test_filter: Option<bool>,
    state: &AppState,
) -> Result<Vec<crate::models::FrontendVoucherSummary>, FrontendError> {
    let service = state.authorize_and_lock(crate::state::RequiredAccess::Unlocked, None)?;
    let summaries = service
        .with_wallet_and_identity(|w, id| {
            let raw_summaries = w.list_vouchers(Some(id), None, None, test_filter);
            let mut enriched = Vec::with_capacity(raw_summaries.len());
            for s in raw_summaries {
                let mut summary: crate::models::FrontendVoucherSummary = s.into();
                if summary.status == "active"
                    && parse_fixed_point(&summary.current_amount) == Some(0)
                {
                    summary.status = "archived".to_string();
                }
                if let Some(instance) = w.voucher_store.vouchers.get(&summary.local_instance_id) {
                    summary.has_layer2_anchor = instance.voucher.layer2_anchor.is_some();
                    summary.description = instance
                        .voucher
                        .nominal_value
                        .description
                        .clone()
                        .or_else(|| instance.voucher.creator_profile.service_offer.clone())
                        .unwrap_or_default();
                    summary.trust = state.evaluate_voucher_trust(
                        w,
                        &summary.creator_id,
                        &instance.voucher.signatures,
                    );
                }
                enriched.push(summary);
            }
            enriched
        })
        .map_err(FrontendError::from)?;
    Ok(summaries)
}

pub(crate) fn build_enriched_voucher_details(
    state: &AppState,
    w: &human_money_core::wallet::Wallet,
    id: &human_money_core::models::profile::UserIdentity,
    local_id: &str,
) -> Result<crate::models::FrontendVoucherDetails, human_money_core::Error> {
    let raw_details = w.get_voucher_details(local_id)?;
    let mut frontend_details: crate::models::FrontendVoucherDetails = raw_details.clone().into();
    frontend_details.current_amount = if matches!(
        raw_details.status,
        human_money_core::VoucherStatus::Archived
            | human_money_core::VoucherStatus::Endorsed { .. }
    ) || raw_details
        .voucher
        .transactions
        .iter()
        .any(|tx| tx.t_type == "redeem" || tx.t_type == "claim")
    {
        "0".to_string()
    } else {
        w.resolve_last_tx_spendable_amount(Some(id), &raw_details.voucher)
            .unwrap_or_else(|| "0".to_string())
    };
    if frontend_details.status == "active"
        && parse_fixed_point(&frontend_details.current_amount) == Some(0)
    {
        frontend_details.status = "archived".to_string();
    }
    let creator_id = raw_details
        .voucher
        .creator_profile
        .id
        .as_deref()
        .unwrap_or("");
    let now_utc = chrono::DateTime::parse_from_rfc3339(
        &human_money_core::services::utils::get_current_timestamp(),
    )
    .map(|dt| dt.with_timezone(&chrono::Utc))
    .unwrap_or_else(|_| chrono::Utc::now());
    let now_rfc3339 = now_utc.to_rfc3339();
    let is_expired = matches!(
        raw_details.status,
        human_money_core::wallet::instance::VoucherStatus::Expired
    ) || raw_details.voucher.is_expired(Some(&now_rfc3339));
    let has_terminal_tx = raw_details
        .voucher
        .transactions
        .iter()
        .any(|tx| tx.t_type == "redeem" || tx.t_type == "claim");
    let can_courtesy_redeem = is_expired
        && matches!(
            raw_details.status,
            human_money_core::wallet::instance::VoucherStatus::Active
                | human_money_core::wallet::instance::VoucherStatus::Expired
        )
        && !raw_details.voucher.is_to_creator(&id.user_id)
        && !has_terminal_tx
        && parse_fixed_point(&frontend_details.current_amount).is_some_and(|v| v > 0)
        && !raw_details
            .voucher
            .is_past_courtesy_redeem_grace(Some(&now_rfc3339));
    let expired_days = if is_expired {
        chrono::DateTime::parse_from_rfc3339(&raw_details.voucher.valid_until)
            .map(|dt| (now_utc - dt.with_timezone(&chrono::Utc)).num_days().max(0) as u64)
            .unwrap_or(0)
    } else {
        0
    };
    let manifest_opt = raw_details
        .voucher
        .layer2_anchor
        .and_then(|anchor_id| w.profile.l2_anchor_manifests.get(&hex::encode(anchor_id)));
    let now_ms = now_utc.timestamp_millis().max(0) as u64;
    let past_l2_retention = human_money_core::services::l2_gateway::is_past_l2_retention_ms(
        &raw_details.voucher,
        manifest_opt,
        now_ms,
    )
    .unwrap_or(true);

    frontend_details.is_expired = is_expired;
    frontend_details.expired_days = expired_days;
    frontend_details.past_l2_retention = past_l2_retention;
    frontend_details.can_courtesy_redeem = can_courtesy_redeem;
    frontend_details.trust =
        state.evaluate_voucher_trust(w, creator_id, &raw_details.voucher.signatures);
    if let Some(manifest) = manifest_opt {
        frontend_details.reduced_guarantor_protection =
            manifest.has_reduced_cosigner_protection().unwrap_or(false);
        frontend_details.manifest_revision = Some(manifest.revision);
    }
    Ok(frontend_details)
}

pub fn compute_creator_balances(
    w: &human_money_core::wallet::Wallet,
    id: &human_money_core::models::profile::UserIdentity,
) -> Vec<crate::models::FrontendCreatorBalanceSummary> {
    use human_money_core::wallet::instance::VoucherStatus;
    use std::collections::BTreeMap;

    #[derive(Default)]
    struct Bucket {
        standard_uuid: String,
        unit: String,
        abbreviation: Option<String>,
        is_test_voucher: bool,
        active_val: i128,
        expired_val: i128,
        active_count: usize,
        expired_count: usize,
    }

    let mut by_creator: BTreeMap<String, BTreeMap<(String, String, bool), Bucket>> =
        BTreeMap::new();

    for inst in w.voucher_store.vouchers.values() {
        if !matches!(inst.status, VoucherStatus::Active | VoucherStatus::Expired) {
            continue;
        }
        if inst.voucher.is_to_creator(&id.user_id) {
            continue;
        }
        if inst
            .voucher
            .transactions
            .iter()
            .any(|tx| tx.t_type == "redeem" || tx.t_type == "claim")
        {
            continue;
        }
        let Some(raw_creator) = inst.voucher.creator_profile.id.as_deref() else {
            continue;
        };
        let creator_did = crate::state::canonicalize_did(raw_creator)
            .unwrap_or_else(|_| raw_creator.trim().to_string());
        if creator_did.is_empty() {
            continue;
        }

        let is_expired =
            matches!(inst.status, VoucherStatus::Expired) || inst.voucher.is_expired(None);

        let val = w
            .resolve_last_tx_spendable_amount(Some(id), &inst.voucher)
            .as_deref()
            .and_then(parse_fixed_point)
            .unwrap_or(0);
        if val <= 0 {
            continue;
        }

        let unit = canonical_asset_unit(&inst.voucher.nominal_value);
        let is_test = inst.voucher.non_redeemable_test_voucher;
        let std_uuid = inst.voucher.voucher_standard.uuid.clone();
        let abbr = inst.voucher.nominal_value.abbreviation.clone();

        let buckets = by_creator.entry(creator_did).or_default();
        let entry = buckets
            .entry((std_uuid.clone(), unit.clone(), is_test))
            .or_insert_with(|| Bucket {
                standard_uuid: std_uuid,
                unit,
                abbreviation: abbr,
                is_test_voucher: is_test,
                ..Default::default()
            });

        if is_expired {
            entry.expired_val = entry.expired_val.saturating_add(val);
            entry.expired_count += 1;
        } else if matches!(inst.status, VoucherStatus::Active) {
            entry.active_val = entry.active_val.saturating_add(val);
            entry.active_count += 1;
        }
    }

    by_creator
        .into_iter()
        .filter_map(|(creator_did, buckets)| {
            let balances: Vec<crate::models::FrontendCreatorCurrencyBalance> = buckets
                .into_values()
                .filter(|b| b.active_count > 0 || b.expired_count > 0)
                .map(|b| crate::models::FrontendCreatorCurrencyBalance {
                    standard_uuid: b.standard_uuid,
                    unit: b.unit,
                    abbreviation: b.abbreviation,
                    is_test_voucher: b.is_test_voucher,
                    active_amount: format_fixed_point(b.active_val),
                    expired_amount: format_fixed_point(b.expired_val),
                    active_count: b.active_count,
                    expired_count: b.expired_count,
                })
                .collect();
            if balances.is_empty() {
                None
            } else {
                Some(crate::models::FrontendCreatorBalanceSummary {
                    creator_did,
                    balances,
                })
            }
        })
        .collect()
}

pub fn get_creator_balances_impl(
    state: &AppState,
) -> Result<Vec<crate::models::FrontendCreatorBalanceSummary>, FrontendError> {
    let service = state.authorize_and_lock(crate::state::RequiredAccess::Unlocked, None)?;
    let list = service
        .with_wallet_and_identity(compute_creator_balances)
        .map_err(FrontendError::from)?;
    Ok(list)
}

pub fn get_voucher_details_impl(
    local_id: String,
    state: &AppState,
) -> Result<crate::models::FrontendVoucherDetails, FrontendError> {
    let service = state.authorize_and_lock(crate::state::RequiredAccess::Unlocked, None)?;
    let details = service
        .with_wallet_and_identity(|w, id| build_enriched_voucher_details(state, w, id, &local_id))
        .map_err(FrontendError::from)?
        .map_err(FrontendError::from)?;
    Ok(details)
}

pub fn get_double_spend_conflicts_impl(
    state: &AppState,
) -> Result<Vec<crate::models::FrontendProofOfDoubleSpendSummary>, FrontendError> {
    let service = state.authorize_and_lock(crate::state::RequiredAccess::Unlocked, None)?;
    let conflicts = service.list_conflicts().map_err(FrontendError::from)?;
    Ok(conflicts.into_iter().map(|s| s.into()).collect())
}

pub(crate) fn conflict_role_str(
    role: human_money_core::models::conflict::ConflictRole,
) -> &'static str {
    match role {
        human_money_core::models::conflict::ConflictRole::Victim => "victim",
        human_money_core::models::conflict::ConflictRole::Witness => "witness",
    }
}

pub fn get_proof_of_double_spend_impl(
    proof_id: String,
    state: &AppState,
) -> Result<crate::models::FullProofDetails, FrontendError> {
    let mut service = state.authorize_and_lock(crate::state::RequiredAccess::Unlocked, None)?;
    if state.cache_wot().is_none() {
        let _ = state.get_or_load_wot_register(&mut service, None);
    }
    if state.cache_contacts().is_none() {
        let _ = state.load_contacts(&mut service, None);
    }
    let summaries = service.list_conflicts().map_err(FrontendError::from)?;
    let summary = summaries
        .into_iter()
        .find(|s| s.proof_id == proof_id)
        .ok_or_else(|| FrontendError::from(format!("Conflict proof {} not found", proof_id)))?;

    let proof = service
        .get_proof_of_double_spend(&proof_id)
        .map_err(FrontendError::from)?;

    let conflict_role = conflict_role_str(summary.conflict_role);
    let mut frontend_proof: crate::models::FrontendProofOfDoubleSpend = proof.into();
    frontend_proof.affected_voucher_name = summary
        .display_affected_voucher_name
        .or(summary.affected_voucher_name);
    frontend_proof.voucher_standard_uuid = summary.voucher_standard_uuid;
    frontend_proof.non_redeemable_test_voucher = summary.is_test_voucher;

    let (has_own_endorsement, can_endorse) = service
        .with_wallet(|wallet| {
            if let Some(ref mut resolutions) = frontend_proof.resolutions {
                for res in resolutions.iter_mut() {
                    let (endorser_name, is_own_identity, wot_trust) =
                        state.evaluate_did_trust_for_endorsement(wallet, &res.endorser_id);
                    res.endorser_name = endorser_name;
                    res.is_own_identity = is_own_identity;
                    res.wot_trust = wot_trust;
                }
                resolutions.sort_by(|a, b| {
                    b.is_own_identity
                        .cmp(&a.is_own_identity)
                        .then_with(|| {
                            a.wot_trust
                                .blocked_by_offender
                                .cmp(&b.wot_trust.blocked_by_offender)
                        })
                        .then_with(|| b.wot_trust.trust_percent.cmp(&a.wot_trust.trust_percent))
                        .then_with(|| {
                            a.wot_trust
                                .shortest_hops
                                .unwrap_or(u8::MAX)
                                .cmp(&b.wot_trust.shortest_hops.unwrap_or(u8::MAX))
                        })
                        .then_with(|| b.resolution_timestamp.cmp(&a.resolution_timestamp))
                });
            }

            let has_own = frontend_proof
                .resolutions
                .as_ref()
                .is_some_and(|r| r.iter().any(|item| item.is_own_identity));
            let own_pk =
                human_money_core::crypto::get_pubkey_from_user_id(wallet.get_user_id()).ok();
            let is_own_offender = own_pk.is_some()
                && human_money_core::crypto::get_pubkey_from_user_id(&frontend_proof.offender_id)
                    .ok()
                    == own_pk;
            let can_end =
                frontend_proof.is_cryptographically_attributed && !is_own_offender && !has_own;
            (has_own, can_end)
        })
        .map_err(FrontendError::from)?;

    Ok(crate::models::FullProofDetails {
        proof: frontend_proof,
        local_override: summary.local_override,
        local_note: summary.local_note,
        conflict_role: conflict_role.to_string(),
        can_endorse,
        has_own_endorsement,
    })
}

pub fn get_proof_id_for_voucher_impl(
    local_id: String,
    state: &AppState,
) -> Result<Option<String>, FrontendError> {
    let service = state.authorize_and_lock(crate::state::RequiredAccess::Unlocked, None)?;
    service
        .get_proof_id_for_voucher(&local_id)
        .map_err(FrontendError::from)
}

pub fn check_reputation_impl(
    offender_id: String,
    state: &AppState,
) -> Result<crate::models::FrontendTrustStatus, FrontendError> {
    let offender_id = offender_id.trim().to_string();
    let service = state.authorize_and_lock(crate::state::RequiredAccess::Unlocked, None)?;
    let status = service
        .with_wallet(|w| w.check_reputation(&offender_id))
        .map_err(FrontendError::from)?;
    Ok(status.into())
}

const EVENTS_CACHE_PAGE_SIZE: usize = 50;

pub fn get_event_history_impl(
    offset: usize,
    limit: usize,
    state: &AppState,
) -> Result<Vec<crate::models::FrontendWalletEvent>, FrontendError> {
    state.authorize(crate::state::RequiredAccess::Unlocked, None)?;
    if limit == 0 {
        return Ok(Vec::new());
    }
    let requested_end = offset.saturating_add(limit);
    let events_cache = state.cache_events();
    if let Some(events) = events_cache.as_ref() {
        let cache_covers_page =
            requested_end <= events.len() || events.len() < EVENTS_CACHE_PAGE_SIZE;
        if cache_covers_page {
            let start = offset.min(events.len());
            let end = requested_end.min(events.len());
            return Ok(events[start..end]
                .iter()
                .map(|e| e.clone().into())
                .collect());
        }
    }
    let mut service = state.authorize_and_lock(crate::state::RequiredAccess::Unlocked, None)?;
    let events = service
        .get_event_history(offset, limit, None)
        .map_err(FrontendError::from)?;
    Ok(events.into_iter().map(Into::into).collect())
}

/// Returns a role- and standard-separated overview of given and received endorsements,
/// enriching counterparty display names from the local address book (canonical pubkey match)
/// before falling back to embedded signature profile details.
pub fn get_endorsement_overview_impl(
    state: &AppState,
) -> Result<crate::models::FrontendEndorsementOverview, FrontendError> {
    let (mut service, resolved_pw) =
        state.authorize_and_lock_secret(crate::state::RequiredAccess::Unlocked, None)?;
    let core_overview = service
        .get_endorsement_overview()
        .map_err(FrontendError::from)?;

    let contacts = state
        .get_cached_contacts()
        .or_else(|_| state.load_contacts(&mut service, resolved_pw.as_deref().map(|s| s.as_str())))
        .unwrap_or_default();

    let mut name_by_pk: std::collections::HashMap<[u8; 32], String> =
        std::collections::HashMap::new();
    for contact in &contacts {
        if let Some(name) = crate::state::format_contact_display_name(contact) {
            if let Ok(validated) = human_money_core::ValidatedUserId::parse(&contact.did) {
                name_by_pk
                    .entry(validated.public_key_bytes())
                    .or_insert(name);
            }
        }
    }

    let resolve_counterparty_name = |did: &str, core_fallback: Option<String>| -> Option<String> {
        if let Ok(validated) = human_money_core::ValidatedUserId::parse(did) {
            if let Some(local_name) = name_by_pk.get(&validated.public_key_bytes()) {
                return Some(local_name.clone());
            }
        }
        core_fallback
    };

    let mut fe_overview: crate::models::FrontendEndorsementOverview = core_overview.into();
    for group in &mut fe_overview.groups {
        let mut resolved_by_pk: std::collections::HashMap<[u8; 32], String> =
            std::collections::HashMap::new();
        for cp in &mut group.counterparties {
            let resolved =
                resolve_counterparty_name(&cp.counterparty_did, cp.counterparty_name.take());
            cp.counterparty_name = resolved.clone();
            if let (Some(name), Ok(validated)) = (
                resolved.as_ref(),
                human_money_core::ValidatedUserId::parse(&cp.counterparty_did),
            ) {
                resolved_by_pk
                    .entry(validated.public_key_bytes())
                    .or_insert_with(|| name.clone());
            }
            for entry in &mut cp.entries {
                let entry_resolved = resolve_counterparty_name(
                    &entry.counterparty_did,
                    entry.counterparty_name.take(),
                );
                entry.counterparty_name = entry_resolved.or_else(|| resolved.clone());
            }
        }
        for entry in &mut group.all_entries {
            let entry_resolved =
                resolve_counterparty_name(&entry.counterparty_did, entry.counterparty_name.take());
            let group_fallback = entry_resolved.or_else(|| {
                human_money_core::ValidatedUserId::parse(&entry.counterparty_did)
                    .ok()
                    .and_then(|v| resolved_by_pk.get(&v.public_key_bytes()).cloned())
            });
            entry.counterparty_name = group_fallback;
        }
    }
    Ok(fe_overview)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;
    use human_money_core::models::wallet_event::{WalletEvent, WalletEventType};
    use human_money_core::test_utils::{self, ACTORS};

    struct TempDirGuard(std::path::PathBuf);
    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn test_get_endorsement_overview_rejects_locked_and_enriches_contact_names() {
        let dir = TempDirGuard(crate::test_support::temp_test_dir(
            "balance_endorsement_overview",
        ));
        let pw = "pw-endorsements";
        let (mut svc_locked, _) =
            test_utils::setup_service_with_profile(&dir.0.join("bob"), &ACTORS.bob, "Bob", pw);
        svc_locked.logout();
        let locked_state = AppState::new(svc_locked);

        let locked_err = get_endorsement_overview_impl(&locked_state)
            .expect_err("Locked wallet must reject get_endorsement_overview_impl");
        assert_eq!(locked_err.code, "error.wallet.locked");

        let (mut alice_svc, _) = test_utils::setup_service_with_profile(
            &dir.0.join("alice"),
            &ACTORS.alice,
            "Alice",
            pw,
        );
        alice_svc.unlock_session(pw, 600).unwrap();
        let alice_did = alice_svc
            .with_wallet(|w| w.get_user_id().to_string())
            .unwrap();
        let minuto_toml =
            test_utils::generate_signed_standard_toml("voucher_standards/minuto_v1/standard.toml");
        let draft = alice_svc
            .create_new_voucher(
                &minuto_toml,
                human_money_core::NewVoucherData {
                    creator_profile: human_money_core::models::profile::PublicProfile {
                        id: Some(alice_did.clone()),
                        first_name: Some("Alice".into()),
                        last_name: Some("Creator".into()),
                        ..Default::default()
                    },
                    nominal_value: human_money_core::models::voucher::ValueDefinition {
                        amount: "50".into(),
                        ..Default::default()
                    },
                    validity_duration: Some("P3Y".into()),
                    ..Default::default()
                },
                Some(pw),
            )
            .unwrap();

        let (mut bob_svc, _) = test_utils::setup_service_with_profile(
            &dir.0.join("bob_unlocked"),
            &ACTORS.bob,
            "Bob",
            pw,
        );
        bob_svc.unlock_session(pw, 600).unwrap();
        bob_svc
            .create_detached_signature_response_bundle(
                &draft,
                "witness",
                Some("Seen at city hall"),
                None,
                human_money_core::ContainerConfig::TargetDid(
                    alice_did.clone(),
                    human_money_core::PrivacyMode::TrialDecryption,
                ),
                Some(pw),
            )
            .unwrap();

        let bob_state = AppState::new(bob_svc);
        // Save a local contact override with bare `did:key:...` (different DID form, same 32-byte pubkey)
        let raw_pk_part = alice_did.split('@').next_back().unwrap_or(&alice_did);
        let bare_alice_did = raw_pk_part.to_string();
        let contact = crate::models::FrontendContact {
            did: bare_alice_did,
            profile: crate::models::FrontendUserProfile {
                first_name: Some("AliceLocal".into()),
                last_name: Some("AddressBook".into()),
                ..Default::default()
            },
            tags: vec![],
            added_at: Utc::now().to_rfc3339(),
            notes: None,
            trust_level: Some(1),
            desired_hops: None,
            has_peer_list: false,
            peer_list_updated_at: None,
            syncs: vec![],
            cosigner_veto_pub: None,
        };
        {
            let mut s = bob_state.service.lock().unwrap();
            bob_state.save_contact(&mut s, contact, Some(pw)).unwrap();
        }

        let overview = get_endorsement_overview_impl(&bob_state)
            .expect("Unlocked wallet should return overview");
        assert_eq!(overview.groups.len(), 1);
        let g = &overview.groups[0];
        assert_eq!(g.role, "witness");
        assert!(!g.carries_liability);
        assert_eq!(g.counterparties.len(), 1);
        assert_eq!(
            g.counterparties[0].counterparty_name.as_deref(),
            Some("AliceLocal AddressBook")
        );
        assert_eq!(
            g.counterparties[0].entries[0].counterparty_name.as_deref(),
            Some("AliceLocal AddressBook")
        );
        assert_eq!(
            g.all_entries[0].counterparty_name.as_deref(),
            Some("AliceLocal AddressBook")
        );
        assert_eq!(
            g.counterparties[0].entries[0].statement.as_deref(),
            Some("Seen at city hall")
        );
    }

    #[test]
    fn test_get_event_history_uses_cache() {
        let dir = TempDirGuard(crate::test_support::temp_test_dir("balance_event_history"));
        let pw = "pw-events";
        let (mut svc, _) =
            test_utils::setup_service_with_profile(&dir.0, &ACTORS.alice, "Alice", pw);
        svc.unlock_session(pw, 600).unwrap();
        let state = AppState::new(svc);

        let mk_event = |id: &str| WalletEvent {
            event_id: id.to_string(),
            event_type: WalletEventType::VoucherActivated,
            timestamp: Utc::now(),
            local_instance_id: format!("local_{id}"),
            voucher_id: format!("vid_{id}"),
            bff_data: Default::default(),
        };
        state.set_cached_events(Some(vec![
            mk_event("ev-1"),
            mk_event("ev-2"),
            mk_event("ev-3"),
        ]));

        assert!(get_event_history_impl(0, 0, &state).unwrap().is_empty());

        let page = get_event_history_impl(1, 2, &state).unwrap();
        let ids: Vec<&str> = page.iter().map(|e| e.event_id.as_str()).collect();
        assert_eq!(ids, vec!["ev-2", "ev-3"]);

        assert!(get_event_history_impl(10, 5, &state).unwrap().is_empty());

        state.set_cached_events(None);
        let uncached = get_event_history_impl(0, 10, &state).unwrap();
        assert!(uncached.is_empty());

        state.service.lock().unwrap().logout();
        let err = get_event_history_impl(0, 2, &state)
            .expect_err("Locked wallet must be rejected by get_event_history_impl");
        assert_eq!(err.code, "error.wallet.locked");
    }

    #[test]
    fn test_fixed_point_parse_and_format() {
        assert_eq!(parse_fixed_point("100"), Some(100 * FIXED_SCALE));
        assert_eq!(format_fixed_point(100 * FIXED_SCALE), "100");

        assert_eq!(parse_fixed_point("12.345"), Some(1234500000));
        assert_eq!(format_fixed_point(1234500000), "12.345");

        assert_eq!(parse_fixed_point("-300"), Some(-300 * FIXED_SCALE));
        assert_eq!(format_fixed_point(-300 * FIXED_SCALE), "-300");

        assert_eq!(parse_fixed_point("0"), Some(0));
        assert_eq!(format_fixed_point(0), "0");

        assert_eq!(parse_fixed_point("-0.5"), Some(-50000000));
        assert_eq!(format_fixed_point(-50000000), "-0.5");

        assert_eq!(parse_fixed_point("10,50"), Some(1050000000));
        assert_eq!(format_fixed_point(1050000000), "10.5");

        assert_eq!(parse_fixed_point("+12.5"), Some(1250000000));
        assert_eq!(parse_fixed_point(".5"), Some(50000000));
        assert_eq!(parse_fixed_point("1.123456789"), Some(112345678));
        assert_eq!(parse_fixed_point("-"), None);
        assert_eq!(parse_fixed_point("+"), None);
        assert_eq!(parse_fixed_point("abc"), None);
        assert_eq!(parse_fixed_point("1.ab"), None);
        assert_eq!(parse_fixed_point("++2.1"), None);
        assert_eq!(parse_fixed_point("1.+2"), None);
        assert_eq!(
            parse_fixed_point("9999999999999999999999999999999999"),
            None
        );
        assert_eq!(format_fixed_point(1), "0.00000001");
        assert_eq!(format_fixed_point(-100_000_000), "-1");
    }

    fn mint_ft_voucher(
        svc: &mut human_money_core::app_service::AppService,
        ft_toml: &str,
        creator_id: &str,
        amount: &str,
        description: Option<&str>,
        pw: &str,
    ) -> (String, String, String) {
        use human_money_core::models::profile::PublicProfile;
        use human_money_core::models::voucher::ValueDefinition;
        use human_money_core::NewVoucherData;
        let v = svc
            .create_new_voucher(
                ft_toml,
                NewVoucherData {
                    creator_profile: PublicProfile {
                        id: Some(creator_id.to_string()),
                        ..Default::default()
                    },
                    nominal_value: ValueDefinition {
                        amount: amount.into(),
                        unit: "Taler".into(),
                        description: description.map(str::to_string),
                        ..Default::default()
                    },
                    ..Default::default()
                },
                Some(pw),
            )
            .unwrap();
        let local_id =
            human_money_core::wallet::Wallet::calculate_local_instance_id(&v, creator_id).unwrap();
        (local_id, v.voucher_id, v.voucher_standard.uuid)
    }

    fn transfer_ft(
        sender: &mut human_money_core::app_service::AppService,
        recipient: &mut human_money_core::app_service::AppService,
        recipient_id: &str,
        local_id: &str,
        amount: &str,
        standards: &std::collections::HashMap<String, String>,
        pw: &str,
    ) {
        use human_money_core::wallet::types::{MultiTransferRequest, SourceTransfer};
        let sent = sender
            .create_transfer_bundle(
                MultiTransferRequest {
                    recipient_id: recipient_id.to_string(),
                    sources: vec![SourceTransfer {
                        local_instance_id: local_id.to_string(),
                        amount_to_send: amount.into(),
                    }],
                    notes: None,
                    sender_profile_name: None,
                    use_privacy_mode: Some(false),
                    wot_sync_json: None,
                    contact_card_json: None,
                },
                standards,
                None,
                Some(pw),
            )
            .unwrap();
        recipient
            .receive_bundle(&sent.bundle_bytes, standards, None, Some(pw), false)
            .unwrap();
    }

    #[test]
    fn test_balance_arithmetic_scenarios() {
        use human_money_core::models::voucher::Transaction;
        use human_money_core::wallet::instance::VoucherStatus;
        use std::collections::HashMap;

        let dir = TempDirGuard(crate::test_support::temp_test_dir("balance_scenarios"));
        let pw = "pw-scenarios";
        let (mut svc_alice, _) = test_utils::setup_service_with_profile(
            &dir.0.join("alice"),
            &ACTORS.alice,
            "Alice",
            pw,
        );
        let (mut svc_bob, _) =
            test_utils::setup_service_with_profile(&dir.0.join("bob"), &ACTORS.bob, "Bob", pw);
        svc_alice.unlock_session(pw, 600).unwrap();
        svc_bob.unlock_session(pw, 600).unwrap();

        let alice_id = svc_alice
            .with_wallet(|w| w.get_user_id().to_string())
            .unwrap();
        let bob_id = svc_bob
            .with_wallet(|w| w.get_user_id().to_string())
            .unwrap();
        let ft_toml = human_money_core::test_utils::REGULAR_TEST_STANDARD_TOML.clone();

        let (alice_local_id, alice_voucher_id, std_uuid) =
            mint_ft_voucher(&mut svc_alice, &ft_toml, &alice_id, "60", None, pw);
        let mut standards = HashMap::new();
        standards.insert(std_uuid, ft_toml.clone());

        // Scenario 1: Own voucher minted 60, not yet spent
        let b1 = svc_alice
            .with_wallet_and_identity(calculate_aggregated_balances)
            .unwrap();
        assert_eq!(b1.len(), 1);
        assert_eq!(b1[0].own_available_amount, "60");
        assert_eq!(b1[0].own_circulating_amount, "0");
        assert_eq!(b1[0].received_amount, "0");
        assert_eq!(b1[0].total_amount, "60");
        assert_eq!(b1[0].net_balance, "0");

        // Scenario 2: Alice sends 20 to Bob (40 own remaining), Bob mints & sends 15 to Alice
        transfer_ft(
            &mut svc_alice,
            &mut svc_bob,
            &bob_id,
            &alice_local_id,
            "20",
            &standards,
            pw,
        );
        let (bob_local_id, _, _) = mint_ft_voucher(&mut svc_bob, &ft_toml, &bob_id, "15", None, pw);
        transfer_ft(
            &mut svc_bob,
            &mut svc_alice,
            &alice_id,
            &bob_local_id,
            "15",
            &standards,
            pw,
        );

        let b2 = svc_alice
            .with_wallet_and_identity(calculate_aggregated_balances)
            .unwrap();
        assert_eq!(b2.len(), 1);
        assert_eq!(b2[0].own_available_amount, "40");
        assert_eq!(b2[0].own_circulating_amount, "20");
        assert_eq!(b2[0].received_amount, "15");
        assert_eq!(b2[0].total_amount, "55");
        assert_eq!(b2[0].net_balance, "-5");

        // Scenario 3: Redeem tx (5) reduces own_circulating from 20 to 15 (deduped across instances)
        let b3 = svc_alice
            .with_wallet_and_identity(|w, id| {
                let mut w_redeemed = w.clone();
                let mut archived_redeem = w_redeemed
                    .voucher_store
                    .vouchers
                    .values()
                    .find(|v| v.voucher.voucher_id == alice_voucher_id)
                    .unwrap()
                    .clone();
                archived_redeem.status = VoucherStatus::Archived;
                archived_redeem.voucher.transactions.push(Transaction {
                    t_id: "redeem-1".into(),
                    t_type: "redeem".into(),
                    amount: "5".into(),
                    ..Default::default()
                });
                archived_redeem.voucher.transactions.push(Transaction {
                    t_id: "non-redeem-1".into(),
                    t_type: "transfer".into(),
                    amount: "99".into(),
                    ..Default::default()
                });
                let mut dup_redeem = archived_redeem.clone();
                dup_redeem.voucher.transactions = vec![Transaction {
                    t_id: "redeem-1".into(),
                    t_type: "redeem".into(),
                    amount: "5".into(),
                    ..Default::default()
                }];
                w_redeemed
                    .voucher_store
                    .vouchers
                    .insert("archived-redeem-a".into(), archived_redeem);
                w_redeemed
                    .voucher_store
                    .vouchers
                    .insert("archived-redeem-b".into(), dup_redeem);
                calculate_aggregated_balances(&w_redeemed, id)
            })
            .unwrap();
        assert_eq!(b3.len(), 1);
        assert_eq!(b3[0].own_available_amount, "40");
        assert_eq!(b3[0].own_circulating_amount, "15");
        assert_eq!(b3[0].received_amount, "15");
        assert_eq!(b3[0].total_amount, "55");
        assert_eq!(b3[0].net_balance, "0");
    }

    #[test]
    fn test_conflict_role_str_is_lowercase() {
        use human_money_core::models::conflict::ConflictRole;
        assert_eq!(conflict_role_str(ConflictRole::Victim), "victim");
        assert_eq!(conflict_role_str(ConflictRole::Witness), "witness");
    }

    #[test]
    fn s06_f5_fixed_point_rejects_malformed_utf8_and_formats_i128_min() {
        assert_eq!(parse_fixed_point(""), None);
        assert_eq!(parse_fixed_point("."), None);
        assert_eq!(parse_fixed_point("-."), None);
        assert_eq!(parse_fixed_point("+."), None);
        assert_eq!(parse_fixed_point("1.2.3"), None);
        // Must NOT panic on multi-byte UTF-8 boundary slicing
        assert_eq!(parse_fixed_point("1.éééééééé"), None);
        assert_eq!(parse_fixed_point("1.23é456789"), None);
        // Must NOT overflow on i128::MIN
        let formatted_min = format_fixed_point(i128::MIN);
        assert!(
            formatted_min.starts_with("-1701411834604692317316873037158."),
            "unexpected i128::MIN formatting: {}",
            formatted_min
        );
    }

    #[test]
    fn s06_f6_calculate_aggregated_balances_unit_key_test_prefix_and_expired_handling() {
        use human_money_core::wallet::instance::VoucherStatus;
        use human_money_core::NewVoucherData;

        let dir = TempDirGuard(crate::test_support::temp_test_dir("s06_f6_balances"));
        let pw = "pw-s06-f6";
        let (mut svc, _) =
            test_utils::setup_service_with_profile(&dir.0, &ACTORS.alice, "Alice", pw);
        svc.unlock_session(pw, 600).unwrap();

        let minuto_toml =
            test_utils::generate_signed_standard_toml("voucher_standards/minuto_v1/standard.toml");
        let ft_toml = test_utils::generate_signed_standard_toml(
            "voucher_standards/freetaler_v1/standard.toml",
        );
        let user_id = svc.with_wallet(|w| w.get_user_id().to_string()).unwrap();

        // Mint an own voucher with unit != abbreviation ("Minuto" vs "m") and activate it directly.
        let mut v_data = test_utils::create_minuto_voucher_data(
            human_money_core::models::profile::PublicProfile {
                id: Some(user_id.clone()),
                ..Default::default()
            },
        );
        v_data.nominal_value.amount = "60".into();
        let voucher = svc
            .create_new_voucher(&minuto_toml, v_data, Some(pw))
            .unwrap();
        let local_id =
            human_money_core::wallet::Wallet::calculate_local_instance_id(&voucher, &user_id)
                .unwrap();

        // Also mint an own test voucher to check TEST- prefix and an expired/corrupt-date voucher
        let test_v = svc
            .create_new_voucher(
                &ft_toml,
                NewVoucherData {
                    creator_profile: human_money_core::models::profile::PublicProfile {
                        id: Some(user_id.clone()),
                        ..Default::default()
                    },
                    nominal_value: human_money_core::models::voucher::ValueDefinition {
                        amount: "50".into(),
                        ..Default::default()
                    },
                    non_redeemable_test_voucher: true,
                    ..Default::default()
                },
                Some(pw),
            )
            .unwrap();
        let test_local_id =
            human_money_core::wallet::Wallet::calculate_local_instance_id(&test_v, &user_id)
                .unwrap();

        let balances = svc
            .with_wallet_and_identity(|w, id| {
                let mut w = w.clone();
                // Make the minuto voucher Active and give it distinct unit vs abbreviation
                if let Some(inst) = w.voucher_store.vouchers.get_mut(&local_id) {
                    inst.status = VoucherStatus::Active;
                    inst.voucher.nominal_value.unit = "Minutos".into();
                    inst.voucher.nominal_value.abbreviation = Some("MIN".into());
                }
                // Make an expired clone of the own test voucher + corrupt-date clone (both Archived)
                // plus archive the original test voucher so Loop 2 creates the meta entry.
                let mut archived_test = w
                    .voucher_store
                    .vouchers
                    .get(&test_local_id)
                    .unwrap()
                    .clone();
                archived_test.status = VoucherStatus::Archived;
                w.voucher_store
                    .vouchers
                    .insert(test_local_id.clone(), archived_test.clone());

                let mut expired_v = archived_test.clone();
                expired_v.status = VoucherStatus::Expired;
                expired_v.voucher.voucher_id = "expired-vid".into();
                w.voucher_store
                    .vouchers
                    .insert("expired-local".into(), expired_v);

                let mut corrupt_date_v = archived_test;
                corrupt_date_v.status = VoucherStatus::Archived;
                corrupt_date_v.voucher.voucher_id = "corrupt-date-vid".into();
                corrupt_date_v.voucher.valid_until = "not-an-rfc3339-date".into();
                w.voucher_store
                    .vouchers
                    .insert("corrupt-date-local".into(), corrupt_date_v);

                calculate_aggregated_balances(&w, id)
            })
            .unwrap();

        // Minuto must have a SINGLE entry (keyed by unit "Minutos", NOT duplicated under "MIN")
        let minuto_entries: Vec<_> = balances
            .iter()
            .filter(|b| b.standard_uuid == voucher.voucher_standard.uuid)
            .collect();
        assert_eq!(
            minuto_entries.len(),
            1,
            "Loop 1 and Loop 2 must share the exact same unit key; got: {:?}",
            minuto_entries
        );
        assert_eq!(minuto_entries[0].own_available_amount, "60");
        assert_eq!(minuto_entries[0].own_circulating_amount, "0");

        // Test voucher: must use "TEST-" hyphen prefix, and exclude Expired + unparseable valid_until
        let test_entries: Vec<_> = balances
            .iter()
            .filter(|b| b.standard_uuid == test_v.voucher_standard.uuid && b.is_test_voucher)
            .collect();
        assert_eq!(test_entries.len(), 1);
        assert!(
            test_entries[0].display_currency.starts_with("TEST-"),
            "Expected TEST- hyphen prefix, got: {}",
            test_entries[0].display_currency
        );
        assert!(
            test_entries[0].display_standard_name.starts_with("TEST-"),
            "Expected TEST- hyphen prefix, got: {}",
            test_entries[0].display_standard_name
        );
        assert_eq!(
            test_entries[0].own_circulating_amount, "50",
            "Expired and corrupt-date vouchers must NOT inflate own_circulating_amount"
        );
    }

    #[test]
    fn test_voucher_summary_and_details_archive_zero_amount_and_canonical_unit() {
        use human_money_core::models::profile::PublicProfile;
        use human_money_core::models::voucher::ValueDefinition;
        use human_money_core::wallet::instance::VoucherStatus;
        use human_money_core::NewVoucherData;

        assert_eq!(
            canonical_asset_unit(&ValueDefinition {
                unit: "  Minuto  ".into(),
                abbreviation: Some("MIN".into()),
                ..Default::default()
            }),
            "Minuto"
        );
        assert_eq!(
            canonical_asset_unit(&ValueDefinition {
                unit: "   ".into(),
                abbreviation: Some("  FT ".into()),
                ..Default::default()
            }),
            "FT"
        );
        assert_eq!(
            canonical_asset_unit(&ValueDefinition {
                unit: "".into(),
                abbreviation: None,
                ..Default::default()
            }),
            ""
        );

        let dir = TempDirGuard(crate::test_support::temp_test_dir("balance_zero_archive"));
        let pw = "pw-zero-archive";
        let (mut svc, _) =
            test_utils::setup_service_with_profile(&dir.0, &ACTORS.alice, "Alice", pw);
        svc.unlock_session(pw, 600).unwrap();
        let user_id = svc.with_wallet(|w| w.get_user_id().to_string()).unwrap();
        let ft_toml = human_money_core::test_utils::REGULAR_TEST_STANDARD_TOML.clone();

        let active_v = svc
            .create_new_voucher(
                &ft_toml,
                NewVoucherData {
                    creator_profile: PublicProfile {
                        id: Some(user_id.clone()),
                        ..Default::default()
                    },
                    nominal_value: ValueDefinition {
                        amount: "25".into(),
                        unit: "Taler".into(),
                        description: Some("Baking Hours".into()),
                        ..Default::default()
                    },
                    ..Default::default()
                },
                Some(pw),
            )
            .unwrap();
        let active_id =
            human_money_core::wallet::Wallet::calculate_local_instance_id(&active_v, &user_id)
                .unwrap();

        let zero_id = "zero-active-local".to_string();
        {
            let wallet = svc.get_wallet_mut().unwrap();
            let mut zero_inst = wallet
                .voucher_store
                .vouchers
                .get(&active_id)
                .unwrap()
                .clone();
            zero_inst.status = VoucherStatus::Active;
            zero_inst.voucher.voucher_id = "vid-zero-active".into();
            zero_inst.voucher.nominal_value.amount = "0".into();
            zero_inst.voucher.nominal_value.description = None;
            zero_inst.voucher.creator_profile.service_offer = Some("Repair Fallback".into());
            zero_inst.voucher.transactions.clear();
            wallet
                .voucher_store
                .vouchers
                .insert(zero_id.clone(), zero_inst);
        }

        let state = AppState::new(svc);

        let summaries = get_voucher_summaries_impl(None, &state).unwrap();
        assert_eq!(summaries.len(), 2);
        let active_s = summaries
            .iter()
            .find(|s| s.local_instance_id == active_id)
            .unwrap();
        assert_eq!(active_s.status, "active");
        assert_eq!(active_s.current_amount, "25.00");
        assert_eq!(active_s.description, "Baking Hours");
        assert!(!active_s.has_layer2_anchor);

        let zero_s = summaries
            .iter()
            .find(|s| s.local_instance_id == zero_id)
            .unwrap();
        assert_eq!(zero_s.status, "archived");
        assert_eq!(zero_s.current_amount, "0");
        assert_eq!(zero_s.description, "Repair Fallback");

        let zero_details = get_voucher_details_impl(zero_id, &state).unwrap();
        assert_eq!(zero_details.status, "archived");
        assert_eq!(zero_details.current_amount, "0");

        let active_details = get_voucher_details_impl(active_id, &state).unwrap();
        assert_eq!(active_details.status, "active");
        assert_eq!(active_details.current_amount, "25.00");

        state.service.lock().unwrap().logout();
        let err = get_voucher_summaries_impl(None, &state)
            .expect_err("Locked wallet must be rejected by get_voucher_summaries_impl");
        assert_eq!(err.code, "error.wallet.locked");
    }

    #[test]
    fn past_l2_retention_uses_manifest_quarter_instead_of_init_deletable_at() {
        use ed25519_dalek::{Signer, SigningKey};
        use human_money_core::humoco_proto::{
            encode_quarter,
            manifest::{AnchorAuthority, AnchorManifest, GenesisTicket, NominatedBy},
        };
        use human_money_core::models::profile::PublicProfile;
        use human_money_core::models::voucher::ValueDefinition;
        use human_money_core::NewVoucherData;

        let dir = TempDirGuard(crate::test_support::temp_test_dir("balance_past_l2_ret"));
        let pw = "pw-l2-retention";
        let (mut svc, _) = test_utils::setup_service_with_profile(
            &dir.0.join("alice"),
            &ACTORS.alice,
            "Alice",
            pw,
        );
        svc.unlock_session(pw, 600).unwrap();
        let user_id = svc.with_wallet(|w| w.get_user_id().to_string()).unwrap();

        let register_anchor =
            |service: &mut human_money_core::app_service::AppService, seed: u8, year: u16| {
                let sk = SigningKey::from_bytes(&[seed; 32]);
                let nonce = [seed; 32];
                let creator_mig_pub = service
                    .with_wallet_and_identity(|_, id| {
                        human_money_core::services::l2_gateway::derive_anchor_mig_signing_key(
                            id, &nonce,
                        )
                        .map(|k| k.verifying_key().to_bytes())
                    })
                    .unwrap()
                    .unwrap();
                let retain_q = encode_quarter(year, 1).unwrap();
                let manifest = AnchorManifest {
                    revision: 1,
                    threshold: 1,
                    servers: vec![crate::sync_client::signed_server_entry_for_test(
                        "https://s1.example/sync.php",
                        "https://s1.example/d",
                        &sk,
                        sk.verifying_key().to_bytes(),
                        NominatedBy::Creator,
                    )],
                    authority: AnchorAuthority {
                        creator_mig_pub,
                        cosigner_mig_pubs: vec![],
                    },
                    migration_chain: vec![],
                    issued_at_ms: 1_760_000_000_000,
                    retain_until_quarter: retain_q,
                };
                let anchor_id = manifest.rev1_anchor_id().unwrap();
                let mut ticket = GenesisTicket {
                    anchor_id,
                    retain_until_quarter: retain_q,
                    issued_at: 1_760_000_000,
                    lock_pub: sk.verifying_key().to_bytes(),
                    sig: [0u8; 64],
                    bound_root_slot: None,
                };
                ticket.sig = sk.sign(&ticket.digest()).to_bytes();
                service
                    .register_l2_anchor_template_with_nonce(
                        manifest,
                        vec![ticket],
                        Some(&nonce),
                        Some(pw),
                    )
                    .unwrap();
                anchor_id
            };

        let anchor_future = register_anchor(&mut svc, 91, 2090);
        let anchor_past = register_anchor(&mut svc, 92, 2022);
        let ft_toml = human_money_core::test_utils::REGULAR_TEST_STANDARD_TOML.clone();

        let v_future = svc
            .create_new_voucher(
                &ft_toml,
                NewVoucherData {
                    creator_profile: PublicProfile {
                        id: Some(user_id.clone()),
                        ..Default::default()
                    },
                    nominal_value: ValueDefinition {
                        amount: "25".into(),
                        unit: "Taler".into(),
                        ..Default::default()
                    },
                    layer2_anchor: Some(anchor_future),
                    ..Default::default()
                },
                Some(pw),
            )
            .unwrap();
        let lid_future =
            human_money_core::wallet::Wallet::calculate_local_instance_id(&v_future, &user_id)
                .unwrap();

        let v_past = {
            struct MockTimeGuard;
            impl Drop for MockTimeGuard {
                fn drop(&mut self) {
                    human_money_core::services::utils::set_mock_time(None);
                }
            }
            let _mock_time = MockTimeGuard;
            human_money_core::services::utils::set_mock_time(Some(
                "2020-02-01T00:00:00.000000Z".to_string(),
            ));
            svc.create_new_voucher(
                &ft_toml,
                NewVoucherData {
                    creator_profile: PublicProfile {
                        id: Some(user_id.clone()),
                        ..Default::default()
                    },
                    nominal_value: ValueDefinition {
                        amount: "25".into(),
                        unit: "Taler".into(),
                        ..Default::default()
                    },
                    layer2_anchor: Some(anchor_past),
                    ..Default::default()
                },
                Some(pw),
            )
            .unwrap()
        };
        let lid_past =
            human_money_core::wallet::Wallet::calculate_local_instance_id(&v_past, &user_id)
                .unwrap();

        // Poison init.deletable_at in both directions to prove manifest retain_until_quarter wins.
        {
            let wallet = svc.get_wallet_mut().unwrap();
            wallet
                .voucher_store
                .vouchers
                .get_mut(&lid_future)
                .unwrap()
                .voucher
                .transactions[0]
                .deletable_at = Some("2020-01-01T00:00:00Z".into());
            wallet
                .voucher_store
                .vouchers
                .get_mut(&lid_past)
                .unwrap()
                .voucher
                .transactions[0]
                .deletable_at = Some("2090-01-01T00:00:00Z".into());
        }

        let state = AppState::new(svc);
        assert!(
            !get_voucher_details_impl(lid_future, &state)
                .unwrap()
                .past_l2_retention,
            "future manifest retain_until_quarter must report past_l2_retention=false even when init.deletable_at is in the past"
        );
        assert!(
            get_voucher_details_impl(lid_past, &state)
                .unwrap()
                .past_l2_retention,
            "expired manifest retain_until_quarter+30d must report past_l2_retention=true even when init.deletable_at is in the future"
        );
    }

    fn expire_single_active(
        svc: &mut human_money_core::app_service::AppService,
        past: &str,
    ) -> String {
        let lid = svc
            .with_wallet(|w| {
                w.voucher_store
                    .vouchers
                    .iter()
                    .find(|(_, inst)| {
                        matches!(inst.status, human_money_core::VoucherStatus::Active)
                    })
                    .unwrap()
                    .0
                    .clone()
            })
            .unwrap();
        let w = svc.get_wallet_mut().unwrap();
        let inst = w.voucher_store.vouchers.get_mut(&lid).unwrap();
        inst.status = human_money_core::VoucherStatus::Expired;
        inst.voucher.valid_until = past.to_string();
        lid
    }

    struct ExpiredStealthSplitFixture {
        _dir: crate::services::fs_helpers::TempDirGuard,
        bob: human_money_core::app_service::AppService,
        charlie: human_money_core::app_service::AppService,
        bob_change_lid: String,
        charlie_lid: String,
    }

    fn setup_expired_stealth_split_fixture() -> ExpiredStealthSplitFixture {
        use human_money_core::models::profile::PublicProfile;
        use human_money_core::models::voucher::ValueDefinition;
        use human_money_core::{NewVoucherData, Voucher, VoucherStatus};

        let dir = crate::services::fs_helpers::TempDirGuard(crate::test_support::temp_test_dir(
            "stealth_expired_split_bal",
        ));
        let pw = "pw-stealth-exp";
        let std_def = &human_money_core::test_utils::REGULAR_TEST_STANDARD.0;
        let std_hash = &human_money_core::test_utils::REGULAR_TEST_STANDARD.1;
        let std_toml = human_money_core::test_utils::REGULAR_TEST_STANDARD_TOML.clone();
        let standards = std::collections::HashMap::from([(
            std_def.immutable.identity.uuid.clone(),
            std_toml.clone(),
        )]);

        let setup_actor = |sub: &str, actor: &human_money_core::test_utils::TestUser| {
            let (mut s, _) = human_money_core::test_utils::setup_service_with_profile(
                &dir.0.join(sub),
                actor,
                sub,
                pw,
            );
            s.unlock_session(pw, 300).unwrap();
            let did = s.with_wallet(|w| w.get_user_id().to_string()).unwrap();
            (s, did)
        };
        let (mut alice, alice_did) =
            setup_actor("alice", &human_money_core::test_utils::ACTORS.alice);
        let (mut bob, bob_did) = setup_actor("bob", &human_money_core::test_utils::ACTORS.bob);
        let (mut charlie, charlie_did) =
            setup_actor("charlie", &human_money_core::test_utils::ACTORS.charlie);

        let v0 = alice
            .create_new_voucher(
                &std_toml,
                NewVoucherData {
                    creator_profile: PublicProfile {
                        id: Some(alice_did.clone()),
                        ..Default::default()
                    },
                    nominal_value: ValueDefinition {
                        amount: "100.00".into(),
                        ..Default::default()
                    },
                    validity_duration: Some("P2Y".into()),
                    ..Default::default()
                },
                Some(pw),
            )
            .unwrap();
        let alice_lid = alice
            .with_wallet(|w| {
                w.voucher_store
                    .vouchers
                    .values()
                    .find(|v| v.voucher.voucher_id == v0.voucher_id)
                    .unwrap()
                    .local_instance_id
                    .clone()
            })
            .unwrap();
        let mut req_bob = human_money_core::wallet::types::MultiTransferRequest::new(
            bob_did,
            vec![human_money_core::wallet::types::SourceTransfer {
                local_instance_id: alice_lid,
                amount_to_send: "100.00".into(),
            }],
        );
        req_bob.use_privacy_mode = Some(true);
        let to_bob = alice
            .create_transfer_bundle(req_bob, &standards, None, Some(pw))
            .unwrap();
        let bob_full_lid = bob
            .receive_bundle(&to_bob.bundle_bytes, &standards, None, Some(pw), false)
            .unwrap()
            .involved_vouchers[0]
            .clone();

        let mut req_charlie = human_money_core::wallet::types::MultiTransferRequest::new(
            charlie_did,
            vec![human_money_core::wallet::types::SourceTransfer {
                local_instance_id: bob_full_lid,
                amount_to_send: "40.00".into(),
            }],
        );
        req_charlie.use_privacy_mode = Some(true);
        let split_res = bob
            .create_transfer_bundle(req_charlie, &standards, None, Some(pw))
            .unwrap();
        let charlie_recv_lid = charlie
            .receive_bundle(&split_res.bundle_bytes, &standards, None, Some(pw), false)
            .unwrap()
            .involved_vouchers[0]
            .clone();

        let past = (chrono::Utc::now() - chrono::Duration::days(10)).to_rfc3339();
        let bob_change_lid = expire_single_active(&mut bob, &past);
        let charlie_lid = expire_single_active(&mut charlie, &past);
        assert_eq!(charlie_lid, charlie_recv_lid);

        let mut endorsed_v = Voucher::create_with_key(
            NewVoucherData {
                creator_profile: PublicProfile {
                    id: Some(alice_did),
                    ..Default::default()
                },
                nominal_value: ValueDefinition {
                    amount: "77.00".into(),
                    ..Default::default()
                },
                validity_duration: Some("P2Y".into()),
                ..Default::default()
            },
            std_def,
            std_hash,
            &human_money_core::test_utils::ACTORS
                .alice
                .identity
                .signing_key,
        )
        .unwrap();
        endorsed_v.valid_until = past;
        bob.get_wallet_mut().unwrap().add_voucher_instance(
            "endorsed-exp".into(),
            endorsed_v,
            VoucherStatus::Endorsed {
                role: "guarantor".into(),
            },
        );
        ExpiredStealthSplitFixture {
            _dir: dir,
            bob,
            charlie,
            bob_change_lid,
            charlie_lid,
        }
    }

    #[test]
    fn balance_service_resolves_expired_stealth_split_balances_and_excludes_endorsed() {
        let f = setup_expired_stealth_split_fixture();
        let bob_state = AppState::new(f.bob);
        let bob_bal = bob_state
            .lock_service()
            .unwrap()
            .with_wallet_and_identity(compute_creator_balances)
            .unwrap();
        assert_eq!(
            parse_fixed_point(&bob_bal[0].balances[0].expired_amount),
            parse_fixed_point("60")
        );
        assert_eq!(bob_bal[0].balances[0].expired_count, 1);

        let bob_sums = get_voucher_summaries_impl(None, &bob_state).unwrap();
        let bob_exp_sum = bob_sums
            .iter()
            .find(|s| s.local_instance_id == f.bob_change_lid)
            .unwrap();
        assert_eq!(bob_exp_sum.status, "expired");
        assert_eq!(
            parse_fixed_point(&bob_exp_sum.current_amount),
            parse_fixed_point("60")
        );

        let bob_det = bob_state
            .lock_service()
            .unwrap()
            .with_wallet_and_identity(|w, id| {
                build_enriched_voucher_details(&bob_state, w, id, &f.bob_change_lid)
            })
            .unwrap()
            .unwrap();
        assert_eq!(
            parse_fixed_point(&bob_det.current_amount),
            parse_fixed_point("60")
        );
        assert!(bob_state
            .lock_service()
            .unwrap()
            .with_wallet_and_identity(calculate_aggregated_balances)
            .unwrap()
            .is_empty());

        let ch_state = AppState::new(f.charlie);
        let ch_bal = ch_state
            .lock_service()
            .unwrap()
            .with_wallet_and_identity(compute_creator_balances)
            .unwrap();
        assert_eq!(
            parse_fixed_point(&ch_bal[0].balances[0].expired_amount),
            parse_fixed_point("40")
        );
        let ch_det = ch_state
            .lock_service()
            .unwrap()
            .with_wallet_and_identity(|w, id| {
                build_enriched_voucher_details(&ch_state, w, id, &f.charlie_lid)
            })
            .unwrap()
            .unwrap();
        assert_eq!(
            parse_fixed_point(&ch_det.current_amount),
            parse_fixed_point("40")
        );
    }

    #[test]
    fn build_enriched_voucher_details_fails_closed_on_corrupt_l2_retention() {
        let dir = TempDirGuard(crate::test_support::temp_test_dir(
            "bal_retention_fail_closed",
        ));
        let pw = "pw-bal-ret";
        let (mut svc, _) =
            test_utils::setup_service_with_profile(&dir.0, &test_utils::ACTORS.alice, "Alice", pw);
        svc.unlock_session(pw, 600).unwrap();
        let uid = svc.with_wallet(|w| w.get_user_id().to_string()).unwrap();
        let ft_toml = human_money_core::test_utils::REGULAR_TEST_STANDARD_TOML.clone();
        let mut v = svc
            .create_new_voucher(
                &ft_toml,
                human_money_core::NewVoucherData {
                    nominal_value: human_money_core::ValueDefinition {
                        amount: "10.00".into(),
                        ..Default::default()
                    },
                    creator_profile: human_money_core::models::profile::PublicProfile {
                        id: Some(uid.clone()),
                        ..Default::default()
                    },
                    non_redeemable_test_voucher: true,
                    ..Default::default()
                },
                Some(pw),
            )
            .unwrap();
        let lid = human_money_core::wallet::Wallet::calculate_local_instance_id(&v, &uid).unwrap();
        v.layer2_anchor = Some([0x22; 32]);
        v.transactions[0].deletable_at = Some("not-an-rfc3339-timestamp".into());
        svc.get_unlocked_mut_for_test()
            .0
            .voucher_store
            .vouchers
            .get_mut(&lid)
            .unwrap()
            .voucher = v;

        let state = AppState::new(svc);
        let det = state
            .lock_service()
            .unwrap()
            .with_wallet_and_identity(|w, id| build_enriched_voucher_details(&state, w, id, &lid))
            .unwrap()
            .unwrap();
        assert!(
            det.past_l2_retention,
            "#2c: corrupt init.deletable_at must fail closed to past_l2_retention = true"
        );
    }

    fn register_single_server_anchor_for_test(
        alice: &mut human_money_core::app_service::AppService,
        pw: &str,
    ) -> [u8; 32] {
        use ed25519_dalek::{Signer, SigningKey};
        use human_money_core::humoco_proto::{
            encode_quarter, AnchorAuthority, AnchorManifest, GenesisTicket, NominatedBy,
        };
        let srv_sk = SigningKey::from_bytes(&[0x77u8; 32]);
        let anchor_nonce = [0x77u8; 32];
        let creator_mig_pub = alice
            .with_wallet_and_identity(|_, id| {
                human_money_core::services::l2_gateway::derive_anchor_mig_signing_key(
                    id,
                    &anchor_nonce,
                )
                .unwrap()
                .verifying_key()
                .to_bytes()
            })
            .unwrap();
        let manifest = AnchorManifest {
            revision: 1,
            threshold: 1,
            servers: vec![test_utils::signed_server_entry(
                "https://m7b-app.example/sync.php",
                "https://m7b-app.example/read",
                &srv_sk,
                srv_sk.verifying_key().to_bytes(),
                NominatedBy::Creator,
            )],
            authority: AnchorAuthority {
                creator_mig_pub,
                cosigner_mig_pubs: vec![],
            },
            migration_chain: vec![],
            issued_at_ms: 1_760_000_000_000,
            retain_until_quarter: encode_quarter(2035, 4).unwrap(),
        };
        let aid = manifest.rev1_anchor_id().unwrap();
        let mut ticket = GenesisTicket {
            anchor_id: aid,
            retain_until_quarter: manifest.retain_until_quarter,
            issued_at: 1_760_000_000,
            lock_pub: srv_sk.verifying_key().to_bytes(),
            sig: [0u8; 64],
            bound_root_slot: None,
        };
        ticket.sig = srv_sk.sign(&ticket.digest()).to_bytes();
        alice
            .register_l2_anchor_template_with_nonce(
                manifest,
                vec![ticket],
                Some(&anchor_nonce),
                Some(pw),
            )
            .unwrap();
        aid
    }

    #[test]
    fn m7b_calculate_aggregated_balances_excludes_l2_intent_blocked_vouchers() {
        let dir = TempDirGuard(crate::test_support::temp_test_dir(
            "m7b_balance_l2_intent_parity",
        ));
        let pw = "pw-m7b-app";
        let (mut alice, _) =
            test_utils::setup_service_with_profile(&dir.0, &test_utils::ACTORS.alice, "Alice", pw);
        let alice_id = alice.with_wallet(|w| w.get_user_id().to_string()).unwrap();
        let bob_id = test_utils::ACTORS.bob.identity.user_id.clone();
        let std_def = &test_utils::REGULAR_TEST_STANDARD.0;
        let std_toml = test_utils::REGULAR_TEST_STANDARD_TOML.as_str();
        let stds = std::collections::HashMap::from([(
            std_def.immutable.identity.uuid.clone(),
            std_toml.to_string(),
        )]);
        let aid = register_single_server_anchor_for_test(&mut alice, pw);

        // Mint 50.00 unblocked + 30.00 anchored vouchers.
        alice
            .create_new_voucher(
                std_toml,
                human_money_core::NewVoucherData {
                    creator_profile: human_money_core::models::profile::PublicProfile {
                        id: Some(alice_id.clone()),
                        ..Default::default()
                    },
                    nominal_value: human_money_core::ValueDefinition {
                        amount: "50.00".into(),
                        ..Default::default()
                    },
                    ..Default::default()
                },
                Some(pw),
            )
            .unwrap();
        let v_anchored = alice
            .create_new_voucher(
                std_toml,
                human_money_core::NewVoucherData {
                    creator_profile: human_money_core::models::profile::PublicProfile {
                        id: Some(alice_id),
                        ..Default::default()
                    },
                    nominal_value: human_money_core::ValueDefinition {
                        amount: "30.00".into(),
                        ..Default::default()
                    },
                    layer2_anchor: Some(aid),
                    ..Default::default()
                },
                Some(pw),
            )
            .unwrap();
        let lid_anchored = alice
            .with_wallet(|w| {
                w.voucher_store
                    .vouchers
                    .values()
                    .find(|i| i.voucher.voucher_id == v_anchored.voucher_id)
                    .unwrap()
                    .local_instance_id
                    .clone()
            })
            .unwrap();

        // Positive baseline: before split, aggregated available balance is 80.00.
        let bal_before = alice
            .with_wallet_and_identity(calculate_aggregated_balances)
            .unwrap();
        assert_eq!(bal_before.len(), 1);
        assert_eq!(
            parse_fixed_point(&bal_before[0].total_amount),
            parse_fixed_point("80")
        );

        // Split 10.00 to Bob with DurableIntent -> leaves 20.00 Active change blocked by pending L2 intent.
        let mut req = human_money_core::wallet::types::MultiTransferRequest::new(
            bob_id,
            vec![human_money_core::wallet::types::SourceTransfer {
                local_instance_id: lid_anchored,
                amount_to_send: "10.00".into(),
            }],
        );
        req.use_privacy_mode = Some(true);
        let bundle_res = alice
            .create_transfer_bundle_with_l2_intents(req, &stds, None, Some(pw), 0)
            .unwrap();
        assert!(!bundle_res.bundle_bytes.is_empty());
        assert_eq!(
            alice
                .with_wallet(|w| w.profile.l2_send_intents.len())
                .unwrap(),
            1
        );

        // App aggregated balance must match Core spendable balance (50.00, excluding intent-blocked 20.00).
        let (app_after, core_after) = alice
            .with_wallet_and_identity(|w, id| {
                (
                    calculate_aggregated_balances(w, id),
                    w.get_total_balance_by_currency(Some(id)),
                )
            })
            .unwrap();
        assert_eq!(core_after.len(), 1);
        assert_eq!(
            parse_fixed_point(&core_after[0].total_amount),
            parse_fixed_point("50")
        );
        assert_eq!(app_after.len(), 1);
        assert_eq!(
            parse_fixed_point(&app_after[0].total_amount),
            parse_fixed_point("50"),
            "M7b: calculate_aggregated_balances must exclude Active vouchers blocked by unresolved L2 send intents"
        );
        assert_eq!(
            parse_fixed_point(&app_after[0].own_available_amount),
            parse_fixed_point("50")
        );
        // R3-1: The blocked 20.00 own Active change voucher is NOT circulating debt (only 10.00 sent to Bob is).
        assert_eq!(
            parse_fixed_point(&app_after[0].own_circulating_amount),
            parse_fixed_point("10"),
            "R3-1: intent-blocked own Active voucher must not inflate own_circulating_amount"
        );
        assert_eq!(
            parse_fixed_point(&app_after[0].net_balance),
            parse_fixed_point("-10"),
            "R3-1: net_balance must reflect 10.00 actually circulating, not 30.00"
        );
    }
}
