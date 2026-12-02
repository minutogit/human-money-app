//! Background worker driving mandatory `1..=N` committee completion for pending outbound Sync Lock sends.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::Utc;
use human_money_core::humoco_proto::{
    causal::LockEntry,
    crypto::DEFAULT_LOCK_POW_BASE_BITS,
    types::{LockPubKey, LockReceiptKind},
};
use human_money_core::models::l2_intent::L2SendIntent;
use tauri::Manager;

use crate::{models::FrontendError, settings::InternalLifecycleState, sync_client, AppState};

const RECONCILIATION_DELAY_MS: u64 = 30_000;
const TERMINAL_RETENTION_MS: u64 = 60_000;
const RECONCILIATION_INTERVAL_SECS: u64 = 15;
const INTENT_DISPATCH_TIMEOUT: Duration = Duration::from_secs(4);

fn now_ms() -> Result<u64, FrontendError> {
    u64::try_from(Utc::now().timestamp_millis())
        .map_err(|_| FrontendError::from("Invalid verification time".to_string()))
}

async fn reconcile_due_intent(
    state: &AppState,
    session: &crate::session::SessionToken,
    lifecycle: &mut InternalLifecycleState,
    intent: &L2SendIntent,
    now: u64,
) -> Result<(), FrontendError> {
    let local_id = &intent.local_instance_id;
    let mut active_nonce = crate::checkout::random_non_zero_nonce();

    let Some((request_chunks, creator_id, guarantor_dids)) =
        state.with_session(session, |service| {
            let known_heads = crate::state::load_known_head_receipts_for_anchor(
                service,
                &intent.anchor_id,
                None,
            )?;
            let reqs = service
                .build_intent_committee_request_chunks(local_id, &active_nonce, &known_heads, true)
                .map_err(FrontendError::from)?;
            let (creator_id, guarantor_dids) = service
                .with_wallet(|w| {
                    w.get_voucher_instance(local_id)
                        .map(|inst| {
                            let creator = inst.voucher.creator_profile.id.clone();
                            let guarantors = inst
                                .voucher
                                .signatures
                                .iter()
                                .filter(|s| s.role.eq_ignore_ascii_case("guarantor"))
                                .map(|s| s.signer_id.clone())
                                .collect::<Vec<_>>();
                            (creator, guarantors)
                        })
                        .unwrap_or((None, Vec::new()))
                })
                .map_err(FrontendError::from)?;
            Ok((reqs, creator_id, guarantor_dids))
        })?
    else {
        return Ok(());
    };

    if request_chunks.is_empty() {
        return Ok(());
    }

    let mut pow_bits = crate::services::common::max_pow_base_bits_for_servers(
        lifecycle,
        intent.manifest.servers.iter().map(|s| s.lock_pub),
    );
    let client = sync_client::create_sync_http_client();
    let mut dispatch = crate::gateway_resolver::dispatch_lock_committee_wave_chunks(
        &client,
        &request_chunks,
        INTENT_DISPATCH_TIMEOUT,
        &lifecycle.l2_probe_cache,
    )
    .await;
    if let Some(wave0) = request_chunks.first() {
        if dispatch
            .rejected_errors
            .iter()
            .any(|(_, status, err)| crate::gateway_resolver::is_missing_parent_422(*status, err))
        {
            if let Ok(Some(Some(catchup))) = state.with_session(session, |service| {
                Ok::<_, FrontendError>(crate::services::preflight::build_hop0_catchup_for_intent(
                    service, intent, pow_bits,
                ))
            }) {
                crate::gateway_resolver::retry_422_missing_parent_from_hop0(
                    &client,
                    INTENT_DISPATCH_TIMEOUT,
                    &lifecycle.l2_probe_cache,
                    wave0,
                    &mut dispatch,
                    || Some(catchup),
                )
                .await;
            }
        }
    }
    let mut all_competing_entries = dispatch.competing_entries.clone();
    let mut all_receipts_for_equiv = dispatch.receipts.clone();
    let mut all_equiv_proofs = dispatch.equivocation_proofs.clone();

    // Handle `409 epoch_frozen` (with or without inline manifest), `410 revoked` relocation,
    // and total committee unreachability via shared discovery/relocation path.
    let upgrade = crate::checkout::resolve_manifest_upgrade_after_dispatch(
        state,
        session,
        &client,
        &intent.anchor_id,
        creator_id.as_deref(),
        &guarantor_dids,
        lifecycle,
        &intent.manifest,
        &dispatch,
        None,
    )
    .await?;

    if upgrade.upgraded_manifest.is_some() || upgrade.relocated {
        if let Some((newer_manifest, upgraded_pow_bits)) = upgrade.upgraded_manifest {
            pow_bits = pow_bits.max(upgraded_pow_bits);
            let next_nonce = crate::checkout::random_non_zero_nonce();
            let upgraded_step = state.with_session(session, |service| {
                let updated_reqs = if service
                    .update_l2_anchor_manifest(newer_manifest.clone(), None)
                    .is_ok()
                {
                    let known_heads = crate::state::load_known_head_receipts_for_anchor(
                        service,
                        &intent.anchor_id,
                        None,
                    )?;
                    service
                        .build_intent_committee_request_chunks(
                            local_id,
                            &next_nonce,
                            &known_heads,
                            true,
                        )
                        .ok()
                } else {
                    None
                };
                let fresh_lc = state
                    .get_or_load_internal_lifecycle(service, None)
                    .map_err(FrontendError::from)?;
                Ok((fresh_lc, updated_reqs))
            })?;
            if let Some((fresh_lc, next_chunks_opt)) = upgraded_step {
                *lifecycle = fresh_lc;
                if let Some(next_chunks) = next_chunks_opt {
                    active_nonce = next_nonce;
                    if !next_chunks.is_empty() {
                        let mut dispatch2 =
                            crate::gateway_resolver::dispatch_lock_committee_wave_chunks(
                                &client,
                                &next_chunks,
                                INTENT_DISPATCH_TIMEOUT,
                                &lifecycle.l2_probe_cache,
                            )
                            .await;
                        if let Some(wave0) = next_chunks.first() {
                            if dispatch2.rejected_errors.iter().any(|(_, status, err)| {
                                crate::gateway_resolver::is_missing_parent_422(*status, err)
                            }) {
                                if let Ok(Some(Some(catchup))) =
                                    state.with_session(session, |service| {
                                        Ok::<_, FrontendError>(
                                            crate::services::preflight::build_hop0_catchup_for_intent(
                                                service, intent, pow_bits,
                                            ),
                                        )
                                    })
                                {
                                    crate::gateway_resolver::retry_422_missing_parent_from_hop0(
                                        &client,
                                        INTENT_DISPATCH_TIMEOUT,
                                        &lifecycle.l2_probe_cache,
                                        wave0,
                                        &mut dispatch2,
                                        || Some(catchup),
                                    )
                                    .await;
                                }
                            }
                        }
                        all_competing_entries.extend(dispatch2.competing_entries.iter().cloned());
                        all_receipts_for_equiv.extend(dispatch2.receipts.iter().cloned());
                        all_equiv_proofs.extend(dispatch2.equivocation_proofs.iter().cloned());
                        dispatch = dispatch2;
                    } else {
                        dispatch = crate::gateway_resolver::CommitteeDispatchResult::default();
                    }
                }
            }
        } else {
            if let Some(fresh_lc) = state.with_session(session, |service| {
                state
                    .get_or_load_internal_lifecycle(service, None)
                    .map_err(FrontendError::from)
            })? {
                *lifecycle = fresh_lc;
            }
            let pending_retry_pubs: HashSet<LockPubKey> = dispatch
                .pending_retries
                .iter()
                .map(|(s, _)| s.lock_pub)
                .collect();
            let mut retried_pubs: HashSet<LockPubKey> = upgrade.relocated_lock_pubs.clone();
            retried_pubs.extend(pending_retry_pubs);
            let retry_chunks: Vec<Vec<_>> = request_chunks
                .iter()
                .map(|wave| {
                    wave.iter()
                        .filter(|(s, _)| retried_pubs.contains(&s.lock_pub))
                        .cloned()
                        .collect::<Vec<_>>()
                })
                .filter(|wave| !wave.is_empty())
                .collect();
            if !retry_chunks.is_empty() {
                let mut dispatch2 = crate::gateway_resolver::dispatch_lock_committee_wave_chunks(
                    &client,
                    &retry_chunks,
                    INTENT_DISPATCH_TIMEOUT,
                    &lifecycle.l2_probe_cache,
                )
                .await;
                if let Some(wave0) = retry_chunks.first() {
                    if dispatch2.rejected_errors.iter().any(|(_, status, err)| {
                        crate::gateway_resolver::is_missing_parent_422(*status, err)
                    }) {
                        if let Ok(Some(Some(catchup))) = state.with_session(session, |service| {
                            Ok::<_, FrontendError>(
                                crate::services::preflight::build_hop0_catchup_for_intent(
                                    service, intent, pow_bits,
                                ),
                            )
                        }) {
                            crate::gateway_resolver::retry_422_missing_parent_from_hop0(
                                &client,
                                INTENT_DISPATCH_TIMEOUT,
                                &lifecycle.l2_probe_cache,
                                wave0,
                                &mut dispatch2,
                                || Some(catchup),
                            )
                            .await;
                        }
                    }
                }
                all_competing_entries.extend(dispatch2.competing_entries.iter().cloned());
                all_receipts_for_equiv.extend(dispatch2.receipts.iter().cloned());
                all_equiv_proofs.extend(dispatch2.equivocation_proofs.iter().cloned());
                crate::checkout::merge_receipts_dedup(&mut dispatch.receipts, dispatch2.receipts);
                crate::gateway_resolver::replace_retried_pending_retries(
                    &mut dispatch,
                    &retried_pubs,
                    dispatch2.pending_retries,
                );
            }
        }
    }

    let hit_limit = dispatch
        .rejected_errors
        .iter()
        .any(|(_, s, e)| *s == 507 && e == "bucket_entry_limit_reached");
    if dispatch.had_retention_expired
        && all_competing_entries.is_empty()
        && dispatch.receipts.is_empty()
    {
        let _ = state.with_session(session, |service| {
            let _ = service.expire_intent_if_overdue(local_id, now, None);
            let _ = service.cleanup_terminal_intents(TERMINAL_RETENTION_MS, now, None);
            Ok(())
        });
        return Ok(());
    }
    if dispatch.receipts.is_empty()
        && all_competing_entries.is_empty()
        && all_receipts_for_equiv.is_empty()
        && all_equiv_proofs.is_empty()
        && !hit_limit
    {
        return Ok(());
    }

    let Some(mut service) = state
        .lock_service()
        .ok()
        .filter(|s| state.is_session_current(session, s))
    else {
        return Ok(());
    };
    crate::services::preflight::record_series_dispatch_feedback(
        &mut service,
        intent,
        &dispatch,
        None,
    );
    crate::state::record_known_head_receipts(
        &mut service,
        &intent.anchor_id,
        &all_receipts_for_equiv,
        None,
    )?;

    if let Some(proof) =
        human_money_core::services::l2_gateway::detect_equivocation(&all_receipts_for_equiv)
    {
        all_equiv_proofs.push(proof);
    }
    if !all_equiv_proofs.is_empty() {
        let now_secs = sync_client::current_unix_timestamp().max(1);
        for proof in &all_equiv_proofs {
            log::error!(
                "EquivocationProof detected during L2 send intent {} on server {}",
                local_id,
                hex::encode(proof.receipt_a.lock_pub)
            );
            if let Err(e) = crate::l2_lifecycle::record_equivocation_and_refresh_cache(
                state,
                &mut service,
                &lifecycle.l2_probe_cache,
                proof,
                now_secs,
                None,
            ) {
                log::warn!("Failed to record server equivocation proof: {}", e.message);
            }
        }
    }

    let offenders = state.get_or_load_server_offender_list(&mut service, None)?;
    let Ok(current_intent) = service.pending_l2_send_intent(local_id) else {
        return Ok(());
    };
    let voucher_opt = service
        .with_wallet(|w| {
            let mut v_opt = current_intent
                .created_change_local_id
                .as_deref()
                .and_then(|cid| w.get_voucher_instance(cid))
                .or_else(|| w.get_voucher_instance(local_id))
                .map(|i| i.voucher.clone());
            if let (Some(ref mut v), Ok(intent_tx)) = (
                &mut v_opt,
                serde_json::from_slice::<human_money_core::models::voucher::Transaction>(
                    &current_intent.transaction_bytes,
                ),
            ) {
                if !v.transactions.iter().any(|t| t.t_id == intent_tx.t_id) {
                    v.transactions.push(intent_tx);
                }
            }
            v_opt
        })
        .map_err(FrontendError::from)?;

    // Verify all candidate competing entries using historical DEFAULT_LOCK_POW_BASE_BITS so one
    // forged competing entry at index 0 cannot mask a valid conflict or roll back the tx.
    type CompetingEntryKey = ([u8; 32], [u8; 32], [u8; 32]);
    let mut verified_competing_by_key: HashMap<CompetingEntryKey, LockEntry> = HashMap::new();
    if let Some(ref voucher) = voucher_opt {
        for ce in &all_competing_entries {
            let Ok(ce_hash) = ce.entry_hash() else {
                continue;
            };
            let valid = voucher.transactions.iter().rev().any(|hop_tx| {
                let Ok(ds_tag) =
                    human_money_core::services::l2_gateway::derive_challenge_tag_bytes(hop_tx)
                else {
                    return false;
                };
                if human_money_core::humoco_proto::derive_slot(&intent.anchor_id, &ds_tag)
                    != ce.slot
                {
                    return false;
                }
                let Ok(local_t_id) =
                    human_money_core::crypto::decode_bs58_fixed::<32>(&hop_tx.t_id, "hop.t_id")
                else {
                    return false;
                };
                if ce.child_lock == local_t_id {
                    return false;
                }
                human_money_core::services::l2_gateway::verify_competing_entry_and_build_fingerprint(
                    &intent.anchor_id,
                    &ds_tag,
                    ce,
                    voucher,
                    Some(&current_intent.manifest.authority.creator_mig_pub),
                    DEFAULT_LOCK_POW_BASE_BITS,
                )
                .is_ok()
            });
            if valid {
                verified_competing_by_key
                    .entry((ce.slot, ce.child_lock, ce_hash))
                    .or_insert_with(|| ce.clone());
            }
        }
    }

    let Ok(committee) = current_intent.manifest.committee() else {
        return Ok(());
    };
    let admin_by_lock: HashMap<LockPubKey, [u8; 32]> = current_intent
        .manifest
        .servers
        .iter()
        .map(|s| (s.lock_pub, s.admin_pub))
        .collect();

    // Filter across ALL slots in `current_intent.entries` (never only `.last()`), rejecting
    // malformed, revoked, or unverified-conflict receipts so 1 rogue server cannot abort the tx.
    let mut filtered_receipts = Vec::new();
    let mut chosen_competing: Option<LockEntry> = None;
    for r in &dispatch.receipts {
        let Some(matched_entry) = current_intent.entries.iter().find(|e| e.slot == r.slot) else {
            continue;
        };
        let Ok(matched_entry_hash) = matched_entry.entry_hash() else {
            continue;
        };
        if !committee.contains(&r.lock_pub)
            || crate::l2_lifecycle::is_server_key_revoked(
                &offenders,
                &r.lock_pub,
                admin_by_lock.get(&r.lock_pub),
            )
            || r.bucket
                != human_money_core::humoco_proto::derive_bucket(&intent.anchor_id, &r.lock_pub)
            || r.recipient_nonce != active_nonce
            || r.write_seq == 0
            || r.retain_until_quarter != current_intent.manifest.retain_until_quarter
            || !r.verify_signature()
        {
            continue;
        }
        let is_conflict = r.kind == LockReceiptKind::ConflictSeen
            || r.child_lock != matched_entry.child_lock
            || (r.kind == LockReceiptKind::FirstWrite && r.entry_hash != matched_entry_hash);
        if is_conflict {
            let Some(verified_ce) =
                verified_competing_by_key.get(&(r.slot, r.child_lock, r.entry_hash))
            else {
                continue;
            };
            if chosen_competing.is_none() {
                chosen_competing = Some(verified_ce.clone());
            }
        }
        filtered_receipts.push(r.clone());
    }

    if filtered_receipts.is_empty() {
        return Ok(());
    }

    let (resolution_opt, equivocation_opt) = service
        .record_intent_server_receipts(
            local_id,
            &active_nonce,
            &filtered_receipts,
            chosen_competing.as_ref(),
            DEFAULT_LOCK_POW_BASE_BITS,
            now,
            None,
        )
        .map_err(FrontendError::from)?;

    if let Some(proof) = equivocation_opt {
        log::error!(
            "EquivocationProof detected for L2 send intent {} on server {}",
            local_id,
            hex::encode(proof.receipt_a.lock_pub)
        );
        let now_secs = sync_client::current_unix_timestamp().max(1);
        if let Err(e) = crate::l2_lifecycle::record_equivocation_and_refresh_cache(
            state,
            &mut service,
            &lifecycle.l2_probe_cache,
            &proof,
            now_secs,
            None,
        ) {
            log::warn!("Failed to record server equivocation proof: {}", e.message);
        }
    }
    if let Some(res) = resolution_opt {
        if matches!(
            res,
            human_money_core::models::l2_intent::IntentTerminalResolution::Confirmed { .. }
        ) && intent.manifest.authority.cosigner_mig_pubs.is_empty()
        {
            crate::l2_lifecycle::record_series_anchor_usage(
                &mut service,
                &hex::encode(intent.anchor_id),
                u32::try_from(intent.entries.len().max(1)).unwrap_or(1),
                None,
            );
        }
        log::info!(
            "L2 send intent {} reached terminal state: {:?}",
            local_id,
            res
        );
    }
    let _ = service.cleanup_terminal_intents(TERMINAL_RETENTION_MS, now, None);

    Ok(())
}

pub async fn reconcile_due_intents(
    state: &AppState,
    in_flight: &Arc<Mutex<HashSet<String>>>,
) -> Result<usize, FrontendError> {
    let now = now_ms()?;

    let (session, intents) = {
        let mut service = state.lock_service()?;
        let session = match state.session_token_for_service(&service) {
            Ok(session) => session,
            Err(_) => return Ok(0),
        };
        state.drain_pending_checkout_catchups(&mut service, session.generation, None);
        if let Err(error) = service.cleanup_terminal_intents(TERMINAL_RETENTION_MS, now, None) {
            log::debug!("Failed to clean up terminal L2 send intents: {}", error);
        }
        let intents = service
            .unresolved_l2_send_intents()
            .map_err(FrontendError::from)?;
        (session, intents)
    };

    if intents.is_empty() {
        return Ok(0);
    }

    let mut lifecycle_opt: Option<InternalLifecycleState> = None;
    let mut handled = 0usize;

    for intent in intents {
        if !state.is_generation_current(session.generation) {
            break;
        }
        let local_id = intent.local_instance_id.clone();

        let deadline_ms = intent
            .retention_deadline_ms()
            .unwrap_or(intent.root_valid_until_ms)
            .max(intent.root_valid_until_ms);
        if now >= deadline_ms {
            let expired = state.with_session(&session, |service| {
                if let Err(error) = service.expire_intent_if_overdue(&local_id, now, None) {
                    log::debug!("Failed to expire L2 send intent {}: {}", local_id, error);
                }
                if let Err(error) =
                    service.cleanup_terminal_intents(TERMINAL_RETENTION_MS, now, None)
                {
                    log::debug!("Failed to clean up terminal L2 send intents: {}", error);
                }
                Ok(())
            })?;
            if expired.is_none() {
                break;
            }
            handled += 1;
            continue;
        }

        if now < intent.created_at_ms.saturating_add(RECONCILIATION_DELAY_MS) {
            continue;
        }

        if lifecycle_opt.is_none() {
            let loaded = state.with_session(&session, |service| {
                state
                    .get_or_load_internal_lifecycle(service, None)
                    .map_err(FrontendError::from)
            })?;
            let Some(lc) = loaded else {
                break;
            };
            lifecycle_opt = Some(lc);
        }
        let lifecycle = lifecycle_opt
            .as_mut()
            .expect("lifecycle initialized before dispatch");

        {
            let mut in_flight_guard = in_flight.lock().map_err(|_| {
                FrontendError::from("Intent reconciliation state unavailable".to_string())
            })?;
            if !in_flight_guard.insert(local_id.clone()) {
                continue;
            }
        }

        let result = reconcile_due_intent(state, &session, lifecycle, &intent, now).await;

        if let Ok(mut in_flight_guard) = in_flight.lock() {
            in_flight_guard.remove(&local_id);
        }

        match result {
            Ok(()) => handled += 1,
            Err(error) => log::warn!(
                "L2 send intent reconciliation failed for {}: {}",
                local_id,
                error.message
            ),
        }
    }

    Ok(handled)
}

pub(crate) fn drain_pending_checkout_catchups_now(state: &AppState) -> usize {
    let Ok(mut service) = state.lock_service() else {
        return 0;
    };
    let Ok(session) = state.session_token_for_service(&service) else {
        return 0;
    };
    state.drain_pending_checkout_catchups(&mut service, session.generation, None)
}

async fn run_reconciliation_tick_or_wake(
    state: &AppState,
    in_flight: &Arc<Mutex<HashSet<String>>>,
    interval: &mut tokio::time::Interval,
    wake: &tokio::sync::Notify,
) -> usize {
    tokio::select! {
        _ = interval.tick() => {
            match reconcile_due_intents(state, in_flight).await {
                Ok(0) => {}
                Ok(count) => log::info!("Reconciled {} unresolved L2 send intent(s)", count),
                Err(error) => log::debug!("L2 intent reconciliation failed: {}", error.message),
            }
            crate::l2_lifecycle::maybe_run_background_lifecycle_tick(state).await;
            0
        }
        _ = wake.notified() => {
            drain_pending_checkout_catchups_now(state)
        }
    }
}

pub fn spawn_intent_reconciliation_worker(app: tauri::AppHandle) {
    tauri::async_runtime::spawn(async move {
        let in_flight = Arc::new(Mutex::new(HashSet::new()));
        let mut interval =
            tokio::time::interval(std::time::Duration::from_secs(RECONCILIATION_INTERVAL_SECS));
        interval.tick().await;
        let wake = Arc::clone(&app.state::<AppState>().intent_reconciliation_wake);
        loop {
            let state = app.state::<AppState>();
            let _ =
                run_reconciliation_tick_or_wake(state.inner(), &in_flight, &mut interval, &wake)
                    .await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};
    use human_money_core::{
        app_service::AppService,
        humoco_proto::{
            crypto::DEFAULT_LOCK_POW_BASE_BITS,
            encode_quarter,
            manifest::{AnchorAuthority, AnchorManifest, GenesisTicket, NominatedBy},
        },
        models::{
            l2_intent::IntentTerminalResolution, profile::PublicProfile, voucher::ValueDefinition,
        },
        services::l2_gateway,
        test_utils::{self, ACTORS},
        NewVoucherData,
    };
    use std::path::{Path, PathBuf};

    struct TempDirGuard(PathBuf);
    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn temp_guard() -> TempDirGuard {
        TempDirGuard(std::env::temp_dir().join(format!(
            "human-money-app-intent-reconciliation-{}",
            uuid::Uuid::new_v4()
        )))
    }

    fn state_with(service: AppService, lifecycle: Option<InternalLifecycleState>) -> AppState {
        let state = AppState::new(service);
        state.set_cached_internal_lifecycle(lifecycle);
        state
    }

    fn unlocked_fixture(path: &Path, password: &str) -> (AppState, String) {
        let (mut service, _) = test_utils::setup_service_with_profile(
            path,
            &ACTORS.test_user,
            "Intent Reconciliation",
            password,
        );
        service.unlock_session(password, 600).unwrap();

        let anchor_nonce = [55u8; 32];
        let creator_mig_pub = service
            .with_wallet_and_identity(|_, id| {
                l2_gateway::derive_anchor_mig_signing_key(id, &anchor_nonce)
                    .map(|k| k.verifying_key().to_bytes())
            })
            .unwrap()
            .unwrap();
        let sk1 = SigningKey::from_bytes(&[81u8; 32]);
        let retain_q = encode_quarter(2035, 4).unwrap();
        let manifest = AnchorManifest {
            revision: 1,
            threshold: 1,
            servers: vec![crate::sync_client::signed_server_entry_for_test(
                "https://s1.example/sync.php",
                "https://s1.example/d",
                &sk1,
                sk1.verifying_key().to_bytes(),
                NominatedBy::Creator,
            )],
            successors: vec![],
            authority: AnchorAuthority {
                creator_mig_pub,
                cosigner_mig_pubs: vec![],
            },
            migration_chain: vec![],
            issued_at_ms: 1_760_000_000_000,
            retain_until_quarter: retain_q,
        };
        let anchor_id = manifest.rev1_anchor_id().unwrap();
        let mut t = GenesisTicket {
            anchor_id,
            retain_until_quarter: retain_q,
            issued_at: 1_760_000_000,
            lock_pub: sk1.verifying_key().to_bytes(),
            sig: [0u8; 64],
            bound_root_slot: None,
        };
        t.sig = sk1.sign(&t.digest()).to_bytes();
        service
            .register_l2_anchor_template_with_nonce(
                manifest,
                vec![t],
                Some(&anchor_nonce),
                Some(password),
            )
            .unwrap();

        let user = service
            .with_wallet(|wallet| wallet.get_user_id().to_string())
            .unwrap();
        let standard = human_money_core::test_utils::REGULAR_TEST_STANDARD_TOML.clone();
        service
            .create_new_voucher(
                &standard,
                NewVoucherData {
                    creator_profile: PublicProfile {
                        id: Some(user),
                        ..Default::default()
                    },
                    nominal_value: ValueDefinition {
                        amount: "100".into(),
                        ..Default::default()
                    },
                    layer2_anchor: Some(anchor_id),
                    ..Default::default()
                },
                Some(password),
            )
            .unwrap();

        let local_id = service
            .with_wallet_and_identity(|wallet, identity| {
                wallet.list_vouchers(Some(identity), None, None, None)
            })
            .unwrap()[0]
            .local_instance_id
            .clone();
        service
            .prepare_l2_send_intent(&local_id, DEFAULT_LOCK_POW_BASE_BITS, Some(password))
            .unwrap();

        (
            state_with(service, Some(InternalLifecycleState::default())),
            local_id,
        )
    }

    #[tokio::test]
    async fn skips_locked_wallets() {
        let path = temp_guard();
        let state = state_with(AppService::new(&path.0).unwrap(), None);
        let in_flight = Arc::new(Mutex::new(HashSet::new()));

        let handled = reconcile_due_intents(&state, &in_flight)
            .await
            .expect("locked wallet reconciliation must be a no-op");

        assert_eq!(handled, 0);
        assert!(in_flight.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn skips_intents_younger_than_thirty_seconds() {
        let path = temp_guard();
        let password = "young-intent-password";
        let (state, local_id) = unlocked_fixture(&path.0, password);
        let in_flight = Arc::new(Mutex::new(HashSet::new()));

        let handled = reconcile_due_intents(&state, &in_flight).await.unwrap();

        assert_eq!(handled, 0);
        let service = state.service.lock().unwrap();
        let intent = service.pending_l2_send_intent(&local_id).unwrap();
        assert!(intent.terminal_resolution.is_none());
        assert!(now_ms().unwrap() < intent.created_at_ms.saturating_add(RECONCILIATION_DELAY_MS));
    }

    #[tokio::test]
    async fn skips_intent_already_in_flight() {
        let path = temp_guard();
        let password = "in-flight-intent-password";
        let (state, local_id) = unlocked_fixture(&path.0, password);
        {
            let mut service = state.service.lock().unwrap();
            let wallet = service.get_wallet_mut().unwrap();
            let intent = wallet.profile.l2_send_intents.get_mut(&local_id).unwrap();
            intent.created_at_ms = now_ms().unwrap().saturating_sub(60_000);
        }
        let in_flight = Arc::new(Mutex::new(HashSet::from([local_id.clone()])));

        let handled = reconcile_due_intents(&state, &in_flight).await.unwrap();
        assert_eq!(handled, 0);
        assert!(in_flight.lock().unwrap().contains(&local_id));
    }

    #[tokio::test]
    async fn handles_expired_intents() {
        let path = temp_guard();
        let password = "expired-intent-password";
        let (state, local_id) = unlocked_fixture(&path.0, password);

        {
            let mut service = state.service.lock().unwrap();
            let wallet = service.get_wallet_mut().unwrap();
            let intent = wallet.profile.l2_send_intents.get_mut(&local_id).unwrap();
            intent.root_valid_until_ms = now_ms().unwrap().saturating_sub(1_000);
            intent.manifest.retain_until_quarter = encode_quarter(2020, 1).unwrap();
        }

        let in_flight = Arc::new(Mutex::new(HashSet::new()));
        let handled = reconcile_due_intents(&state, &in_flight).await.unwrap();

        assert_eq!(handled, 1);
        let service = state.service.lock().unwrap();
        let intent = service.pending_l2_send_intent(&local_id).unwrap();
        assert!(matches!(
            intent.terminal_resolution,
            Some(IntentTerminalResolution::Expired { .. })
        ));
    }

    #[tokio::test]
    async fn cleans_up_terminal_intents_without_unresolved_intents() {
        let path = temp_guard();
        let password = "terminal-intent-password";
        let (state, local_id) = unlocked_fixture(&path.0, password);
        let now = now_ms().unwrap();

        {
            let mut service = state.service.lock().unwrap();
            let wallet = service.get_wallet_mut().unwrap();
            let intent = wallet.profile.l2_send_intents.get_mut(&local_id).unwrap();
            intent.root_valid_until_ms = now.saturating_add(60_000);
            intent.terminal_resolution = Some(IntentTerminalResolution::Confirmed {
                resolved_at_ms: now.saturating_sub(61_000),
            });
        }

        {
            let service = state.service.lock().unwrap();
            assert!(service.unresolved_l2_send_intents().unwrap().is_empty());
            assert!(service
                .with_wallet(|wallet| wallet.profile.l2_send_intents.contains_key(&local_id))
                .unwrap());
        }

        let in_flight = Arc::new(Mutex::new(HashSet::new()));
        let handled = reconcile_due_intents(&state, &in_flight).await.unwrap();

        assert_eq!(handled, 0);
        let service = state.service.lock().unwrap();
        assert!(!service
            .with_wallet(|wallet| wallet.profile.l2_send_intents.contains_key(&local_id))
            .unwrap());
    }

    #[tokio::test]
    async fn test_s04_f5_expires_overdue_intent_even_when_lifecycle_cache_empty() {
        let path = temp_guard();
        let password = "s04-f5-expired-no-cache";
        let (state, local_id) = unlocked_fixture(&path.0, password);

        state.set_cached_internal_lifecycle(None);
        {
            let mut service = state.service.lock().unwrap();
            let wallet = service.get_wallet_mut().unwrap();
            let intent = wallet.profile.l2_send_intents.get_mut(&local_id).unwrap();
            intent.root_valid_until_ms = now_ms().unwrap().saturating_sub(1_000);
            intent.manifest.retain_until_quarter = encode_quarter(2020, 1).unwrap();
        }

        let in_flight = Arc::new(Mutex::new(HashSet::new()));
        let handled = reconcile_due_intents(&state, &in_flight)
            .await
            .expect("S04-F5: overdue intent must expire even when lifecycle cache is unpopulated");
        assert_eq!(handled, 1);

        let service = state.service.lock().unwrap();
        let intent = service.pending_l2_send_intent(&local_id).unwrap();
        assert!(matches!(
            intent.terminal_resolution,
            Some(IntentTerminalResolution::Expired { .. })
        ));
    }

    fn copy_recursive(src: &Path, dst: &Path) {
        std::fs::create_dir_all(dst).unwrap();
        for e in std::fs::read_dir(src).unwrap() {
            let e = e.unwrap();
            let target = dst.join(e.file_name());
            if e.file_type().unwrap().is_dir() {
                copy_recursive(&e.path(), &target);
            } else {
                std::fs::copy(e.path(), target).unwrap();
            }
        }
    }

    struct ConflictFixture {
        _dir_alice: TempDirGuard,
        _dir_alice_clone: TempDirGuard,
        _dir_bob: TempDirGuard,
        svc_alice: AppService,
        _svc_clone: AppService,
        _svc_bob: AppService,
        sk1: SigningKey,
        sk2: SigningKey,
        l1: tokio::net::TcpListener,
        l2: tokio::net::TcpListener,
        p1: u16,
        retain_q: u16,
        forged_comp: LockEntry,
        valid_comp: LockEntry,
        intent_id: String,
    }

    async fn setup_two_server_conflict_fixture() -> ConflictFixture {
        use human_money_core::models::voucher_standard_definition::VoucherStandardDefinition;
        use human_money_core::wallet::types::{MultiTransferRequest, SourceTransfer};

        let dir_alice = temp_guard();
        let dir_alice_clone = temp_guard();
        let dir_bob = temp_guard();
        let pw = "s04-f5-forged-conflict-pw";

        let (mut svc_alice, _) =
            test_utils::setup_service_with_profile(&dir_alice.0, &ACTORS.alice, "Alice", pw);
        let (svc_bob, _) =
            test_utils::setup_service_with_profile(&dir_bob.0, &ACTORS.bob, "Bob", pw);
        svc_alice.unlock_session(pw, 600).unwrap();

        let alice_id = svc_alice
            .with_wallet(|w| w.get_user_id().to_string())
            .unwrap();
        let bob_id = svc_bob
            .with_wallet(|w| w.get_user_id().to_string())
            .unwrap();
        let std_toml = human_money_core::test_utils::REGULAR_TEST_STANDARD_TOML.clone();
        let (std_def, _) = VoucherStandardDefinition::from_toml(&std_toml).unwrap();
        let standards = HashMap::from([(std_def.immutable.identity.uuid, std_toml.clone())]);

        let sk1 = SigningKey::from_bytes(&[91u8; 32]);
        let sk2 = SigningKey::from_bytes(&[92u8; 32]);
        let l1 = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let p1 = l1.local_addr().unwrap().port();
        let l2 = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let p2 = l2.local_addr().unwrap().port();

        let anchor_nonce = [93u8; 32];
        let creator_mig_pub = svc_alice
            .with_wallet_and_identity(|_, id| {
                l2_gateway::derive_anchor_mig_signing_key(id, &anchor_nonce)
                    .map(|k| k.verifying_key().to_bytes())
            })
            .unwrap()
            .unwrap();
        let retain_q = encode_quarter(2035, 4).unwrap();
        let manifest = AnchorManifest {
            revision: 1,
            threshold: 2,
            servers: [(&sk1, p1), (&sk2, p2)]
                .into_iter()
                .map(|(sk, port)| {
                    crate::sync_client::signed_server_entry_for_test(
                        format!("http://127.0.0.1:{}/sync.php", port),
                        format!("http://127.0.0.1:{}/d", port),
                        sk,
                        sk.verifying_key().to_bytes(),
                        NominatedBy::Creator,
                    )
                })
                .collect(),
            successors: vec![],
            authority: AnchorAuthority {
                creator_mig_pub,
                cosigner_mig_pubs: vec![],
            },
            migration_chain: vec![],
            issued_at_ms: 1_760_000_000_000,
            retain_until_quarter: retain_q,
        };
        let anchor_id = manifest.rev1_anchor_id().unwrap();
        let tickets: Vec<GenesisTicket> = [&sk1, &sk2]
            .into_iter()
            .map(|sk| {
                let mut t = GenesisTicket {
                    anchor_id,
                    retain_until_quarter: retain_q,
                    issued_at: 1_760_000_000,
                    lock_pub: sk.verifying_key().to_bytes(),
                    sig: [0u8; 64],
                    bound_root_slot: None,
                };
                t.sig = sk.sign(&t.digest()).to_bytes();
                t
            })
            .collect();
        svc_alice
            .register_l2_anchor_template_with_nonce(
                manifest,
                tickets,
                Some(&anchor_nonce),
                Some(pw),
            )
            .unwrap();
        svc_alice
            .create_new_voucher(
                &std_toml,
                NewVoucherData {
                    creator_profile: PublicProfile {
                        id: Some(alice_id),
                        ..Default::default()
                    },
                    nominal_value: ValueDefinition {
                        amount: "50".into(),
                        ..Default::default()
                    },
                    layer2_anchor: Some(anchor_id),
                    ..Default::default()
                },
                Some(pw),
            )
            .unwrap();
        let local_id = svc_alice
            .with_wallet_and_identity(|w, id| w.list_vouchers(Some(id), None, None, None))
            .unwrap()[0]
            .local_instance_id
            .clone();

        copy_recursive(&dir_alice.0, &dir_alice_clone.0);
        let mut svc_clone = AppService::new(&dir_alice_clone.0).unwrap();
        let folder = svc_alice.list_profiles().unwrap()[0].folder_name.clone();
        svc_clone
            .login(&folder, pw, false, "test-id".into())
            .unwrap();

        let alt_bundle = svc_clone
            .create_transfer_bundle(
                MultiTransferRequest {
                    recipient_id: ACTORS.charlie.identity.user_id.clone(),
                    sources: vec![SourceTransfer {
                        local_instance_id: local_id.clone(),
                        amount_to_send: "20".into(),
                    }],
                    notes: None,
                    sender_profile_name: None,
                    use_privacy_mode: None,
                    wot_sync_json: None,
                    contact_card_json: None,
                },
                &standards,
                None,
                Some(pw),
            )
            .unwrap();
        let opened_alt = human_money_core::services::bundle_processor::open_and_verify_bundle(
            &ACTORS.charlie.identity,
            &alt_bundle.bundle_bytes,
        )
        .unwrap();
        let valid_comp = l2_gateway::build_voucher_lock_batch(
            &opened_alt.vouchers[0],
            0,
            &opened_alt.causal_outputs,
            opened_alt.vouchers[0]
                .transactions
                .first()
                .and_then(|t| opened_alt.root_mig_sig_for(&t.t_id)),
            DEFAULT_LOCK_POW_BASE_BITS,
        )
        .unwrap()
        .into_iter()
        .last()
        .unwrap();
        let mut forged_comp = valid_comp.clone();
        forged_comp.causal_sig = [0x42u8; 64];

        let created = svc_alice
            .create_transfer_bundle_with_l2_intents_and_companions(
                MultiTransferRequest {
                    recipient_id: bob_id,
                    sources: vec![SourceTransfer {
                        local_instance_id: local_id,
                        amount_to_send: "20".into(),
                    }],
                    notes: None,
                    sender_profile_name: None,
                    use_privacy_mode: None,
                    wot_sync_json: None,
                    contact_card_json: None,
                },
                &standards,
                None,
                Some(pw),
                DEFAULT_LOCK_POW_BASE_BITS,
                |_, _| Ok(vec![]),
            )
            .unwrap();
        assert!(!created.bundle_bytes.is_empty());
        let intent_id = svc_alice.unresolved_l2_send_intents().unwrap()[0]
            .local_instance_id
            .clone();
        svc_alice
            .get_wallet_mut()
            .unwrap()
            .profile
            .l2_send_intents
            .get_mut(&intent_id)
            .unwrap()
            .created_at_ms = now_ms().unwrap().saturating_sub(60_000);

        ConflictFixture {
            _dir_alice: dir_alice,
            _dir_alice_clone: dir_alice_clone,
            _dir_bob: dir_bob,
            svc_alice,
            _svc_clone: svc_clone,
            _svc_bob: svc_bob,
            sk1,
            sk2,
            l1,
            l2,
            p1,
            retain_q,
            forged_comp,
            valid_comp,
            intent_id,
        }
    }

    fn spawn_conflict_lock_server(
        listener: tokio::net::TcpListener,
        sk: SigningKey,
        comp: LockEntry,
        retain_q: u16,
    ) -> tokio::task::JoinHandle<()> {
        use human_money_core::humoco_proto::{
            causal::LOCK_ENTRY_WIRE_LEN,
            decode_hex_fixed,
            types::{LockReceipt, LockReceiptKind},
        };
        use human_money_core::models::layer2_api::{
            SyncLockBatchRequest, SyncLockBatchResponse, SyncLockConflict,
        };
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        tokio::spawn(async move {
            if let Ok((mut stream, _)) = listener.accept().await {
                let mut raw_bytes = Vec::with_capacity(4096);
                let mut chunk = [0u8; 4096];
                let header_end = loop {
                    if let Some(pos) = raw_bytes.windows(4).position(|w| w == b"\r\n\r\n") {
                        break Some(pos + 4);
                    }
                    match stream.read(&mut chunk).await {
                        Ok(0) | Err(_) => break None,
                        Ok(n) => raw_bytes.extend_from_slice(&chunk[..n]),
                    }
                }
                .expect("HTTP request headers must terminate cleanly");
                let headers = String::from_utf8_lossy(&raw_bytes[..header_end]);
                let content_len = headers
                    .lines()
                    .find_map(|l| {
                        let (k, v) = l.split_once(':')?;
                        if k.eq_ignore_ascii_case("content-length") {
                            v.trim().parse::<usize>().ok()
                        } else {
                            None
                        }
                    })
                    .unwrap_or(0);
                while raw_bytes.len() < header_end + content_len {
                    let n = stream.read(&mut chunk).await.unwrap_or(0);
                    if n == 0 {
                        break;
                    }
                    raw_bytes.extend_from_slice(&chunk[..n]);
                }
                let body_slice =
                    &raw_bytes[header_end..(header_end + content_len).min(raw_bytes.len())];
                let req: SyncLockBatchRequest = serde_json::from_slice(body_slice).unwrap();
                let entry_bytes = decode_hex_fixed::<LOCK_ENTRY_WIRE_LEN>(&req.entries[0]).unwrap();
                assert_eq!(entry_bytes.len(), LOCK_ENTRY_WIRE_LEN);
                let mut r = LockReceipt {
                    kind: LockReceiptKind::ConflictSeen,
                    lock_pub: sk.verifying_key().to_bytes(),
                    bucket: req.bucket,
                    slot: comp.slot,
                    child_lock: comp.child_lock,
                    entry_hash: comp.entry_hash().unwrap(),
                    retain_until_quarter: retain_q,
                    manifest_revision: 1,
                    write_seq: 1,
                    bucket_head: [7u8; 32],
                    recipient_nonce: req.recipient_nonce,
                    sig: [0u8; 64],
                };
                r.sig = sk.sign(&r.digest()).to_bytes();
                let resp = serde_json::to_string(&SyncLockBatchResponse {
                    status: "conflict".to_string(),
                    bucket: req.bucket,
                    retain_until_quarter: retain_q,
                    receipts: vec![],
                    conflict: Some(SyncLockConflict {
                        entry_index: 0,
                        slot: comp.slot,
                        receipt: r,
                        competing_entry: comp.to_wire_hex().unwrap(),
                    }),
                })
                .unwrap();
                let http = format!(
                    "HTTP/1.1 409 Conflict\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                    resp.len(),
                    resp
                );
                stream
                    .write_all(http.as_bytes())
                    .await
                    .expect("mock conflict HTTP write must succeed");
            }
        })
    }

    #[tokio::test]
    async fn test_s04_f5_skips_forged_competing_entry_and_reconciles_valid_conflict_at_default_pow()
    {
        let fx = setup_two_server_conflict_fixture().await;
        let h1 = spawn_conflict_lock_server(fx.l1, fx.sk1.clone(), fx.forged_comp, fx.retain_q);
        let h2 = spawn_conflict_lock_server(fx.l2, fx.sk2, fx.valid_comp, fx.retain_q);

        // High live pow_base_bits=18 in probe cache must NOT prevent verifying 8-bit historical conflict.
        let mut lc = InternalLifecycleState::default();
        let sk1_hex = hex::encode(fx.sk1.verifying_key().as_bytes());
        lc.l2_probe_cache.insert(
            sk1_hex.clone(),
            sync_client::FrontendLockServerProbeResult {
                write_url: format!("http://127.0.0.1:{}/sync.php", fx.p1),
                read_url: format!("http://127.0.0.1:{}/d", fx.p1),
                drop_pub: sk1_hex.clone(),
                admin_pub: sk1_hex.clone(),
                lock_pub: sk1_hex,
                delegation_valid: true,
                waf_probe_passed: true,
                selftest_passed: true,
                key_leak_safe: true,
                passed: true,
                latency_ms: 5,
                max_retention_quarter: fx.retain_q,
                pow_base_bits: 18,
                allow_pow_tickets: true,
                ticket_pow_bits: 16,
                inode_warning: false,
                used_inodes: 0,
                max_inodes: 50000,
                probed_at_secs: 1,
                delegation: None,
                error: None,
                max_entries_per_bucket: None,
                max_entries_per_bound_bucket: None,
            },
        );
        let state = state_with(fx.svc_alice, Some(lc));
        let in_flight = Arc::new(Mutex::new(HashSet::new()));

        let handled = reconcile_due_intents(&state, &in_flight).await.unwrap();
        assert_eq!(handled, 1);

        let service = state.service.lock().unwrap();
        let intent = service.pending_l2_send_intent(&fx.intent_id).unwrap();
        assert!(
            matches!(
                intent.terminal_resolution,
                Some(IntentTerminalResolution::Conflicted { .. })
            ),
            "S04-F5: intent must transition to Conflicted using valid entry at index 1 despite forged index 0 and high live PoW; got {:?}",
            intent.terminal_resolution
        );

        h1.abort();
        h2.abort();
    }

    #[tokio::test]
    async fn retention_expired_410_does_not_prematurely_expire_unexpired_intent() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let path = temp_guard();
        let password = "intent-410-real-now";
        let (state, local_id) = unlocked_fixture(&path.0, password);

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let srv_410 = tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let mut buf = [0u8; 4096];
                if stream.read(&mut buf).await.is_err() {
                    break;
                }
                let body = r#"{"error":"retention_expired"}"#;
                let resp = format!(
                    "HTTP/1.1 410 Gone\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                    body.len(),
                    body
                );
                if stream.write_all(resp.as_bytes()).await.is_err() {
                    break;
                }
            }
        });

        let future_ms = now_ms().unwrap().saturating_add(600_000);
        {
            let mut service = state.service.lock().unwrap();
            let wallet = service.get_wallet_mut().unwrap();
            let intent = wallet.profile.l2_send_intents.get_mut(&local_id).unwrap();
            intent.root_valid_until_ms = future_ms;
            intent.manifest.retain_until_quarter = encode_quarter(2090, 1).unwrap();
            let sk = SigningKey::from_bytes(&[81u8; 32]);
            let lp = sk.verifying_key().to_bytes();
            intent.manifest.servers = vec![crate::sync_client::signed_server_entry_for_test(
                format!("http://127.0.0.1:{port}/sync.php"),
                format!("http://127.0.0.1:{port}/d"),
                &sk,
                lp,
                NominatedBy::Creator,
            )];
        }
        state.set_cached_internal_lifecycle(Some(InternalLifecycleState::default()));

        let in_flight = Arc::new(Mutex::new(HashSet::new()));
        let handled_unexpired = reconcile_due_intents(&state, &in_flight).await.unwrap();
        assert_eq!(handled_unexpired, 0);
        {
            let service = state.service.lock().unwrap();
            let intent = service.pending_l2_send_intent(&local_id).unwrap();
            assert!(
                intent.terminal_resolution.is_none(),
                "unauthenticated 410 must NOT expire intent whose real deadline ({future_ms}) is still in the future; got {:?}",
                intent.terminal_resolution
            );
        }

        // Now advance past genuine expiry: real now > root_valid_until_ms expires cleanly.
        {
            let mut service = state.service.lock().unwrap();
            let wallet = service.get_wallet_mut().unwrap();
            let intent = wallet.profile.l2_send_intents.get_mut(&local_id).unwrap();
            intent.root_valid_until_ms = now_ms().unwrap().saturating_sub(1_000);
            intent.manifest.retain_until_quarter = encode_quarter(2020, 1).unwrap();
        }
        let handled_expired = reconcile_due_intents(&state, &in_flight).await.unwrap();
        assert_eq!(handled_expired, 1);
        {
            let service = state.service.lock().unwrap();
            let intent = service.pending_l2_send_intent(&local_id).unwrap();
            assert!(
                matches!(
                    intent.terminal_resolution,
                    Some(IntentTerminalResolution::Expired { .. })
                ),
                "genuinely overdue intent must still transition to Expired on 410"
            );
        }

        srv_410.abort();
    }

    #[tokio::test]
    async fn checkout_catchup_wake_drains_immediately_and_merges_receipt_even_when_qc_cache_full() {
        use human_money_core::humoco_proto::{
            derive_bucket,
            types::{LockReceipt, LockReceiptKind, QuorumCertificate},
        };
        use human_money_core::services::bundle_processor::MAX_QUORUM_CERTIFICATES_PER_VOUCHER;

        let path = temp_guard();
        let password = "catchup-wake-pw";
        let (state, local_id) = unlocked_fixture(&path.0, password);

        let sk1 = SigningKey::from_bytes(&[81u8; 32]);
        let lp1 = sk1.verifying_key().to_bytes();
        let (anchor_id, manifest, init_t_id, active_intent_slot, session_generation) = {
            let mut service = state.service.lock().unwrap();
            let session_gen = state
                .session_token_for_service(&service)
                .unwrap()
                .generation;
            let wallet = service.get_wallet_mut().unwrap();
            let intent = wallet
                .profile
                .l2_send_intents
                .get(&local_id)
                .unwrap()
                .clone();
            let active_intent_slot = intent.entries[0].slot;
            let init_t_id = wallet
                .voucher_store
                .vouchers
                .values()
                .find(|v| v.voucher.layer2_anchor == Some(intent.anchor_id))
                .and_then(|v| v.voucher.transactions.first())
                .map(|t| t.t_id.clone())
                .unwrap();

            // Pre-fill QC storage to the exact 257 cap: 1 open intent frontier slot + 256 old archived slots.
            let mut full_qcs = Vec::with_capacity(MAX_QUORUM_CERTIFICATES_PER_VOUCHER);
            for i in 0u16..(MAX_QUORUM_CERTIFICATES_PER_VOUCHER as u16) {
                let slot = if i == 0 {
                    active_intent_slot
                } else {
                    let mut s = [0u8; 32];
                    s[0..2].copy_from_slice(&i.to_le_bytes());
                    s[2] = 0x55;
                    s
                };
                let mut r = LockReceipt {
                    kind: LockReceiptKind::FirstWrite,
                    lock_pub: lp1,
                    bucket: derive_bucket(&intent.anchor_id, &lp1),
                    slot,
                    child_lock: [0x10; 32],
                    entry_hash: [0x20; 32],
                    retain_until_quarter: intent.manifest.retain_until_quarter,
                    manifest_revision: 1,
                    write_seq: u64::from(i) + 1,
                    bucket_head: [0x30; 32],
                    recipient_nonce: [0x40; 32],
                    sig: [0; 64],
                };
                r.sig = sk1.sign(&r.digest()).to_bytes();
                full_qcs.push(QuorumCertificate {
                    slot,
                    child_lock: [0x10; 32],
                    receipts: vec![r],
                });
            }
            wallet
                .profile
                .l2_quorum_certificates
                .insert(init_t_id.clone(), full_qcs);
            (
                intent.anchor_id,
                intent.manifest,
                init_t_id,
                active_intent_slot,
                session_gen,
            )
        };

        let new_slot = [0xCD; 32];
        let new_child = [0xAB; 32];
        let mut late_receipt = LockReceipt {
            kind: LockReceiptKind::FirstWrite,
            lock_pub: lp1,
            bucket: derive_bucket(&anchor_id, &lp1),
            slot: new_slot,
            child_lock: new_child,
            entry_hash: [0x42; 32],
            retain_until_quarter: manifest.retain_until_quarter,
            manifest_revision: 1,
            write_seq: 999,
            bucket_head: [0x33; 32],
            recipient_nonce: [0x11; 32],
            sig: [0; 64],
        };
        late_receipt.sig = sk1.sign(&late_receipt.digest()).to_bytes();

        state.pending_checkout_catchups.lock().unwrap().push(
            crate::state::PendingCheckoutCatchup {
                session_generation,
                anchor_id,
                manifest,
                init_t_id: Some(init_t_id.clone()),
                probe_cache: std::collections::BTreeMap::new(),
                dispatch: crate::gateway_resolver::CommitteeDispatchResult {
                    receipts: vec![late_receipt],
                    ..Default::default()
                },
            },
        );
        state.intent_reconciliation_wake.notify_one();

        let in_flight = Arc::new(Mutex::new(HashSet::new()));
        let mut long_interval = tokio::time::interval(std::time::Duration::from_secs(60));
        long_interval.tick().await;
        let processed = tokio::time::timeout(
            std::time::Duration::from_millis(500),
            run_reconciliation_tick_or_wake(
                &state,
                &in_flight,
                &mut long_interval,
                &state.intent_reconciliation_wake,
            ),
        )
        .await
        .expect("catchup wake must run immediately instead of waiting for 60s interval");
        assert_eq!(processed, 1);
        assert!(state.pending_checkout_catchups.lock().unwrap().is_empty());

        let stored = state
            .lock_service()
            .unwrap()
            .with_wallet(|w| w.profile.l2_quorum_certificates.get(&init_t_id).cloned())
            .unwrap()
            .unwrap_or_default();
        assert_eq!(stored.len(), MAX_QUORUM_CERTIFICATES_PER_VOUCHER);
        assert!(
            stored.iter().any(|qc| qc.slot == active_intent_slot),
            "open intent frontier QC must survive catchup pruning"
        );
        assert!(
            stored
                .iter()
                .any(|qc| qc.slot == new_slot && qc.child_lock == new_child),
            "late catchup receipt must merge via core pruning even when QC cache was full"
        );
        let (_, pending_wake) = state.take_sync_coordinator_snapshot();
        assert!(
            pending_wake.seal,
            "catchup wallet persistence must wake sync coordinator seal/backup check"
        );
    }
}
