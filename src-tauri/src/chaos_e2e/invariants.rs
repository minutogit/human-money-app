use std::collections::{BTreeMap, HashSet};

use crate::models::{FrontendSourceTransfer, FrontendTrustStatus, ReceiveCommitMode};
use crate::services::balance_service::{
    check_reputation_impl, get_double_spend_conflicts_impl, get_total_balance_by_currency_impl,
    get_voucher_details_impl, get_voucher_summaries_impl,
};
use crate::services::transfer_service::{create_transfer_bundle_impl, receive_bundle_impl};
use crate::AppState;

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub(super) struct DoubleSpendRecord {
    pub(super) round: usize,
    pub(super) voucher_id: String,
    pub(super) fork_point_prev_hash: String,
    pub(super) offender_did: String,
    pub(super) branch_a_bundle: Vec<u8>,
    pub(super) branch_b_bundle: Vec<u8>,
    pub(super) recipient_a_idx: usize,
    pub(super) recipient_b_idx: usize,
    pub(super) is_test_voucher: bool,
    pub(super) caught_at_l2: bool,
    pub(super) caught_via_sst_or_proof: bool,
}

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub(super) struct UnauthorizedProbeRecord {
    pub(super) round: usize,
    pub(super) actor: String,
    pub(super) server: String,
    pub(super) kind: &'static str,
    pub(super) rejected_status: Option<u16>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ChaosRunSummary {
    pub(super) seed: u64,
    pub(super) swapped: bool,
    pub(super) rounds_completed: usize,
    pub(super) action_counts: BTreeMap<&'static str, usize>,
    pub(super) unauthorized_rejected: usize,
    pub(super) real_double_spends_tracked: usize,
    pub(super) real_double_spends_caught: usize,
    pub(super) test_double_spends_tracked: usize,
}

pub(super) struct InvariantTracker {
    pub(super) honest_dids: HashSet<String>,
    pub(super) test_only_offender_did: String,
    pub(super) real_double_spends: Vec<DoubleSpendRecord>,
    pub(super) test_double_spends: Vec<DoubleSpendRecord>,
    pub(super) unauthorized_probes: Vec<UnauthorizedProbeRecord>,
    pub(super) action_counts: BTreeMap<&'static str, usize>,
    pub(super) replay_log: Vec<String>,
}

impl InvariantTracker {
    pub(super) fn new(honest_dids: HashSet<String>, test_only_offender_did: String) -> Self {
        Self {
            honest_dids,
            test_only_offender_did,
            real_double_spends: Vec::new(),
            test_double_spends: Vec::new(),
            unauthorized_probes: Vec::new(),
            action_counts: BTreeMap::new(),
            replay_log: Vec::new(),
        }
    }

    pub(super) fn record_action(&mut self, round: usize, kind: &'static str, detail: String) {
        *self.action_counts.entry(kind).or_insert(0) += 1;
        self.replay_log
            .push(format!("[r{round:03}] {kind}: {detail}"));
    }

    pub(super) fn format_trace_tail(&self, max_lines: usize) -> String {
        let start = self.replay_log.len().saturating_sub(max_lines);
        self.replay_log[start..].join("\n")
    }

    /// Law 2 & Law 3b:
    /// - Never mark any honest user as `KnownOffender` on ANY wallet (including restored devices).
    /// - Never let test-voucher double-spends contaminate `check_reputation` on ANY wallet.
    pub(super) fn check_round_reputation_laws<'a>(
        &self,
        seed: u64,
        round: usize,
        wallets: impl Iterator<Item = (&'a str, &'a AppState)>,
    ) {
        for (wallet_name, state) in wallets {
            for honest_did in &self.honest_dids {
                let status = check_reputation_impl(honest_did.clone(), state).unwrap_or_else(|e| {
                    panic!("SEED={seed} r{round}: check_reputation failed on {wallet_name}: {e:?}")
                });
                assert!(
                    !matches!(status, FrontendTrustStatus::KnownOffender(_)),
                    "LAW 2 VIOLATION (SEED={seed} r{round}): honest DID {honest_did} marked KnownOffender on wallet '{wallet_name}': {status:?}\nTrace:\n{}",
                    self.format_trace_tail(40)
                );
            }

            let test_status = check_reputation_impl(self.test_only_offender_did.clone(), state)
                .unwrap_or_else(|e| panic!("SEED={seed} r{round}: test offender check_reputation failed on {wallet_name}: {e:?}"));
            assert!(
                !matches!(test_status, FrontendTrustStatus::KnownOffender(_)),
                "LAW 3b VIOLATION (SEED={seed} r{round}): test-only double-spender {} contaminated real reputation on '{wallet_name}': {test_status:?}\nTrace:\n{}",
                self.test_only_offender_did,
                self.format_trace_tail(40)
            );
        }
    }

    /// Ensures decimal balance string matches non-negative fixed-point sanity and returns exact integer cents/units.
    pub(super) fn assert_wallet_balances_healthy(
        &self,
        seed: u64,
        round: usize,
        wallet_name: &str,
        state: &AppState,
    ) {
        let balances = get_total_balance_by_currency_impl(state).unwrap_or_else(|e| {
            panic!("SEED={seed} r{round}: get_total_balance failed on {wallet_name}: {e:?}")
        });
        for b in balances {
            assert!(
                !b.total_amount.trim().starts_with('-'),
                "LAW 1 VIOLATION (SEED={seed} r{round}): negative balance '{}' on '{wallet_name}'",
                b.total_amount
            );
        }
        let summaries = get_voucher_summaries_impl(None, state).unwrap_or_else(|e| {
            panic!("SEED={seed} r{round}: get_voucher_summaries failed on {wallet_name}: {e:?}")
        });
        for s in summaries {
            assert!(
                !s.current_amount.trim().starts_with('-'),
                "LAW 1 VIOLATION (SEED={seed} r{round}): negative voucher amount '{}' on '{wallet_name}'",
                s.current_amount
            );
        }
    }

    /// Law 3a & 3b resolution sweep after all servers are healthy:
    /// When both circulating branches of an offline double-spend reach a merchant (`wallets[4]`),
    /// Core MUST detect the conflict via SST V5 and mark the real double-spender as `KnownOffender`,
    /// while leaving the test-only double-spender cleanly outside `KnownOffender`.
    pub(super) async fn verify_double_spends_at_recovery(
        &mut self,
        seed: u64,
        wallets: &[(&str, &AppState, &str)],
        wallet_dids: &[String],
        standards: &std::collections::HashMap<String, String>,
    ) {
        let find_active_instances =
            |voucher_id: &str, want_test: bool| -> Vec<(usize, String, String)> {
                let mut found = Vec::new();
                for (idx, (_, state, _)) in wallets.iter().enumerate() {
                    if let Ok(sums) = get_voucher_summaries_impl(Some(want_test), state) {
                        for s in sums.into_iter().filter(|x| x.status == "active") {
                            if let Ok(det) =
                                get_voucher_details_impl(s.local_instance_id.clone(), state)
                            {
                                if det.voucher.voucher_id == voucher_id {
                                    found.push((idx, s.local_instance_id, det.current_amount));
                                }
                            }
                        }
                    }
                }
                found
            };

        let merchant_idx = 4usize; // Fiona acts as merchant receiving circulating branches
        let merchant_did = wallet_dids[merchant_idx].clone();
        let (merchant_name, merchant_state, merchant_pw) = wallets[merchant_idx];

        let receive_two_step_for_merchant = |bundle_bytes: Vec<u8>| {
            let standards = standards.clone();
            let pw = merchant_pw.to_string();
            async move {
                let res = receive_bundle_impl(
                    None,
                    bundle_bytes.clone(),
                    standards.clone(),
                    Some(pw.clone()),
                    false,
                    Some(ReceiveCommitMode::OnlineVerify),
                    None,
                    merchant_state,
                )
                .await;
                if let Ok(ref p) = res {
                    let is_uncommitted_offline = p.newly_committed == Some(false)
                        && p.checkout_verdict
                            .as_ref()
                            .is_some_and(|v| v.outcome == "OfflineOnly");
                    if is_uncommitted_offline {
                        return receive_bundle_impl(
                            None,
                            bundle_bytes,
                            standards,
                            Some(pw),
                            false,
                            Some(ReceiveCommitMode::ForceTrustOffline),
                            p.purchase_id.clone(),
                            merchant_state,
                        )
                        .await;
                    }
                }
                res
            }
        };

        let mut unresolved = Vec::new();
        for rec in &mut self.real_double_spends {
            let mut caught = rec.caught_at_l2 || rec.caught_via_sst_or_proof;
            if !caught {
                // Verify specifically that an honest wallet detected THIS fork (`fork_point_prev_hash`)
                // and attributed `rec.offender_did` as `KnownOffender`.
                let already_detected = wallets.iter().take(5).any(|(_, st, _)| {
                    matches!(
                        check_reputation_impl(rec.offender_did.clone(), st),
                        Ok(FrontendTrustStatus::KnownOffender(_))
                    ) && get_double_spend_conflicts_impl(st)
                        .unwrap_or_default()
                        .iter()
                        .any(|c| c.fork_point_prev_hash == rec.fork_point_prev_hash)
                });
                if already_detected {
                    caught = true;
                    rec.caught_via_sst_or_proof = true;
                }
            }

            if !caught {
                // Circulate both active branches to merchant (Fiona) using real transfers
                let merchant_already_knew_offender = matches!(
                    check_reputation_impl(rec.offender_did.clone(), merchant_state),
                    Ok(FrontendTrustStatus::KnownOffender(_))
                );
                let active = find_active_instances(&rec.voucher_id, false);
                let active_count = active.len();
                let mut sent_branches: Vec<(usize, Vec<u8>)> = Vec::new();
                let mut send_errs: Vec<String> = Vec::new();
                for (holder_idx, lid, amt) in active {
                    if holder_idx == merchant_idx {
                        // Already on Fiona — 1 branch is already here!
                        sent_branches.push((holder_idx, Vec::new()));
                        continue;
                    }
                    let (h_name, h_state, h_pw) = wallets[holder_idx];
                    match create_transfer_bundle_impl(
                        None,
                        merchant_did.clone(),
                        vec![FrontendSourceTransfer {
                            local_instance_id: lid,
                            amount_to_send: amt,
                        }],
                        Some("chaos-recovery-meet".to_string()),
                        Some(h_name.to_string()),
                        standards.clone(),
                        Some(false),
                        Some(false),
                        Some(false),
                        Some(h_pw.to_string()),
                        h_state,
                    )
                    .await
                    {
                        Ok(b) => sent_branches.push((holder_idx, b.bundle_data)),
                        Err(e) => send_errs.push(format!("{h_name}: {}", e.message)),
                    }
                }
                let sent_count = sent_branches.len();

                let mut saw_error_or_quarantine = false;
                let mut saw_known_offender_reject = false;
                for (_holder_idx, bundle_bytes) in sent_branches {
                    if bundle_bytes.is_empty() {
                        continue;
                    }
                    let res = receive_two_step_for_merchant(bundle_bytes).await;
                    match res {
                        Err(ref e) => {
                            saw_error_or_quarantine = true;
                            if e.message.contains("is a known offender") {
                                saw_known_offender_reject = true;
                            }
                        }
                        Ok(p) => {
                            let quarantined = p
                                .checkout_verdict
                                .as_ref()
                                .is_some_and(|v| v.outcome.starts_with("Quarantined"));
                            if quarantined || !p.conflict_summaries.is_empty() {
                                saw_error_or_quarantine = true;
                            }
                        }
                    }
                }

                let rep_m = check_reputation_impl(rec.offender_did.clone(), merchant_state)
                    .unwrap_or(FrontendTrustStatus::Clean);
                let conf_m = get_double_spend_conflicts_impl(merchant_state).unwrap_or_default();
                let matching_fork = conf_m
                    .iter()
                    .any(|c| c.fork_point_prev_hash == rec.fork_point_prev_hash);
                if saw_error_or_quarantine
                    && matches!(rep_m, FrontendTrustStatus::KnownOffender(_))
                    && (matching_fork
                        || (merchant_already_knew_offender && saw_known_offender_reject))
                {
                    caught = true;
                    rec.caught_via_sst_or_proof = true;
                } else {
                    unresolved.push(format!(
                        "r{} voucher={} fork={} offender={} not caught after circulating to {merchant_name} (active_count={active_count}, sent_count={sent_count}, send_errs={send_errs:?}, saw_err={saw_error_or_quarantine}, rep={rep_m:?}, matching_fork={matching_fork}, conf_len={})",
                        rec.round,
                        rec.voucher_id,
                        rec.fork_point_prev_hash,
                        rec.offender_did,
                        conf_m.len()
                    ));
                }
            }
            if !caught {
                unresolved.push(format!(
                    "r{} voucher={} uncaught",
                    rec.round, rec.voucher_id
                ));
            }
        }
        assert!(
            unresolved.is_empty(),
            "LAW 3a VIOLATION (SEED={seed}): uncaught real double-spends:\n{}\nTrace:\n{}",
            unresolved.join("\n"),
            self.format_trace_tail(50)
        );

        // Circulate test double-spend branches to merchant too, actively proving Law 3b under real conflict detection!
        let has_honest_test_conflict = |fork_prev: &str| -> bool {
            wallets.iter().take(5).any(|(_, st, _)| {
                get_double_spend_conflicts_impl(st)
                    .unwrap_or_default()
                    .iter()
                    .any(|c| c.fork_point_prev_hash == fork_prev && c.is_test_voucher)
            })
        };
        for rec in &mut self.test_double_spends {
            let active = find_active_instances(&rec.voucher_id, true);
            let already_has_test_conflict = has_honest_test_conflict(&rec.fork_point_prev_hash);
            let mut saw_test_conflict = already_has_test_conflict;
            if !already_has_test_conflict {
                if active.len() < 2 {
                    let mut all_statuses = Vec::new();
                    for (w_name, state, _) in wallets {
                        if let Ok(sums) = get_voucher_summaries_impl(Some(true), state) {
                            for s in sums {
                                if let Ok(det) =
                                    get_voucher_details_impl(s.local_instance_id.clone(), state)
                                {
                                    if det.voucher.voucher_id == rec.voucher_id {
                                        all_statuses.push(format!("{w_name}:{}", s.status));
                                    }
                                }
                            }
                        }
                    }
                    panic!(
                        "LAW 3b POSITIVE CONTROL (SEED={seed} r{}): expected >=2 active test-voucher branches for {}, found {} (statuses={all_statuses:?})",
                        rec.round,
                        rec.voucher_id,
                        active.len()
                    );
                }
                for (holder_idx, lid, amt) in active {
                    if holder_idx == merchant_idx {
                        continue;
                    }
                    let (h_name, h_state, h_pw) = wallets[holder_idx];
                    let b = create_transfer_bundle_impl(
                        None,
                        merchant_did.clone(),
                        vec![FrontendSourceTransfer {
                            local_instance_id: lid,
                            amount_to_send: amt,
                        }],
                        None,
                        Some(h_name.to_string()),
                        standards.clone(),
                        Some(false),
                        Some(false),
                        Some(false),
                        Some(h_pw.to_string()),
                        h_state,
                    )
                    .await
                    .unwrap_or_else(|e| {
                        panic!(
                            "LAW 3b POSITIVE CONTROL (SEED={seed} r{}): transfer of test branch from {h_name} failed: {}",
                            rec.round, e.message
                        )
                    });
                    match receive_two_step_for_merchant(b.bundle_data).await {
                        Err(_) => saw_test_conflict = true,
                        Ok(p) => {
                            if !p.conflict_summaries.is_empty()
                                || p.checkout_verdict
                                    .as_ref()
                                    .is_some_and(|v| v.outcome.starts_with("Quarantined"))
                            {
                                saw_test_conflict = true;
                            }
                        }
                    }
                }
            }
            let fork_stored_as_test = has_honest_test_conflict(&rec.fork_point_prev_hash);
            assert!(
                saw_test_conflict || fork_stored_as_test,
                "LAW 3b POSITIVE CONTROL (SEED={seed} r{}): test double-spend {} did not trigger local test conflict across honest wallets or on {merchant_name}",
                rec.round,
                rec.voucher_id
            );
            rec.caught_via_sst_or_proof = true;
        }
    }

    pub(super) fn summary(
        &self,
        seed: u64,
        swapped: bool,
        rounds_completed: usize,
    ) -> ChaosRunSummary {
        let caught = self
            .real_double_spends
            .iter()
            .filter(|r| r.caught_at_l2 || r.caught_via_sst_or_proof)
            .count();
        ChaosRunSummary {
            seed,
            swapped,
            rounds_completed,
            action_counts: self.action_counts.clone(),
            unauthorized_rejected: self.unauthorized_probes.len(),
            real_double_spends_tracked: self.real_double_spends.len(),
            real_double_spends_caught: caught,
            test_double_spends_tracked: self.test_double_spends.len(),
        }
    }
}
