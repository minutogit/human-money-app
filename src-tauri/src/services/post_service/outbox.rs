use chrono::Utc;
use human_money_core::models::secure_container::{EncryptionType, PayloadType, SecureContainer};
use human_money_core::ValidatedUserId;
use humoco_market::{
    merge_and_pack_post_slot, pack_post_slot, validate_message_thread_reply,
    validate_message_thread_start, validate_wot_handshake_assertion, DropDescriptor,
    MessageThreadReply, MessageThreadStart, PostBoxEntry, WotHandshakeAssertion,
    DROP_POST_MAX_BYTES, MAX_MESSAGES_PER_THREAD, MAX_STORED_THREADS,
    PAYLOAD_MESSAGE_THREAD_REPLY_V1, PAYLOAD_MESSAGE_THREAD_START_V1,
};
use log::{info, warn};

use crate::models::{
    FrontendContact, FrontendError, FrontendMessageThread, FrontendPostDepositResult,
    FrontendSyncDescriptor, FrontendThreadContext, FrontendThreadMessage, FrontendUserProfile,
};
use crate::services::common::{
    are_dids_equal, normalize_sync_url, DropChannelSigner, SyncIdentityContext,
};
use crate::session::SessionToken;
use crate::state::{AppState, StoredPostState};
use crate::sync_client::{self as sync_client, PutSlotOutcome};

use super::{
    enqueue_post_envelope, load_post_signing_context_for_service,
    load_post_signing_context_for_session, load_post_state_for_session,
    load_post_state_with_service, lookup_counterparty_syncs, merge_and_save_post_state,
    merge_post_state_with_service, resolve_counterparty_info_for_session, scoped_processed_msg_key,
    seal_post_container_bytes, thread_dedup_key,
};
use crate::services::sync_endpoints::{
    canonical_drop_pub_hex, is_endpoint_revoked, sanitize_untrusted_frontend_sync_descriptors,
    sanitize_untrusted_sync_descriptors,
};

struct FlushContext {
    id_ctx: SyncIdentityContext,
    upload_targets: Vec<DropDescriptor>,
    own_write_urls: std::collections::HashSet<String>,
    recipient_write_urls: std::collections::HashSet<String>,
    recipient_dids_by_write_url:
        std::collections::HashMap<String, std::collections::HashSet<String>>,
    slot_etags_by_write_url: std::collections::BTreeMap<String, String>,
    sync_state: crate::state::StoredSyncState,
    value_outflow_blocked: bool,
    blocked_offender_dids: std::collections::HashSet<String>,
    now_secs: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FlushTargetScope {
    All,
    RecipientOnly,
    OwnExcludingRecipient,
}

#[derive(Debug, Default)]
pub(crate) struct FlushPostSlotsOutcome {
    pub deposited_to: usize,
    pub recipient_deposited_to: usize,
    pub recipient_uploaded_tags: std::collections::HashSet<[u8; 16]>,
    pub uploaded_counts_by_tag: std::collections::HashMap<[u8; 16], usize>,
    pub recipient_uploaded_counts_by_tag: std::collections::HashMap<[u8; 16], usize>,
    pub deferred_tags: std::collections::HashSet<[u8; 16]>,
    pub deferred_count: usize,
    pub errors: Vec<String>,
    pub max_retry_after_secs: Option<u64>,
}

fn verify_outgoing_post_container(
    container_bytes: &[u8],
    expected_payload: PayloadType,
    expected_sender_did: &str,
    label: &str,
) -> Result<(), FrontendError> {
    let container: SecureContainer =
        SecureContainer::from_json_bytes(container_bytes).map_err(|e| match e {
            human_money_core::Error::UnsupportedFutureFormat { .. } => FrontendError::from(e),
            other => FrontendError::from(format!("Invalid {} container JSON: {}", label, other)),
        })?;
    if container.et != EncryptionType::Asymmetric || container.c != expected_payload {
        return Err(FrontendError::from(format!(
            "{} must be an asymmetrically encrypted {:?} container",
            label, expected_payload
        )));
    }
    container.verify_integrity().map_err(FrontendError::from)?;
    container
        .verify_container_signature(expected_sender_did)
        .map_err(FrontendError::from)
}

fn record_recipient_target(
    recipient_write_urls: &mut std::collections::HashSet<String>,
    recipient_dids_by_write_url: &mut std::collections::HashMap<
        String,
        std::collections::HashSet<String>,
    >,
    targets: &mut Vec<DropDescriptor>,
    canonical_did: &str,
    descriptor: DropDescriptor,
) {
    if sync_client::validate_sync_url(&descriptor.write_url).is_err()
        || sync_client::validate_sync_read_url(&descriptor.read_url).is_err()
        || canonical_drop_pub_hex(&descriptor.drop_pub).is_err()
    {
        return;
    }
    let norm = normalize_sync_url(&descriptor.write_url);
    if !norm.is_empty() {
        recipient_write_urls.insert(norm.clone());
        recipient_dids_by_write_url
            .entry(norm)
            .or_default()
            .insert(canonical_did.to_string());
        targets.push(descriptor);
    }
}

pub(crate) fn map_seal_lock_error(
    reason: human_money_core::models::seal::SealLockReason,
) -> FrontendError {
    match reason {
        human_money_core::models::seal::SealLockReason::SupersededByHandover {
            target_epoch,
            is_seed_recovery,
            ..
        } => {
            let mut err = FrontendError::with_code(
                "error.security.supersededByHandover",
                format!(
                    "Wallet profile was handed over to another device (epoch #{}).",
                    target_epoch
                ),
            );
            err.details
                .insert("targetEpoch".to_string(), target_epoch.to_string());
            err.details
                .insert("isSeedRecovery".to_string(), is_seed_recovery.to_string());
            err
        }
        human_money_core::models::seal::SealLockReason::ConcurrentCloneDetected { .. } => {
            FrontendError::with_code(
                "error.security.concurrentCloneDetected",
                "Security Lockdown: Concurrent clone detected.",
            )
        }
        human_money_core::models::seal::SealLockReason::ForkDetected => FrontendError::with_code(
            "error.security.walletLockedDueToFork",
            "Security Lockdown: Wallet is locked due to a detected fork in the transaction history. Recovery required.",
        ),
    }
}

fn refresh_outbox_security_guards_with_service(
    state: &AppState,
    service: &mut human_money_core::app_service::AppService,
    post_state: &StoredPostState,
    password: Option<&str>,
) -> (bool, std::collections::HashSet<String>) {
    let mut value_outflow_blocked =
        crate::services::common::ensure_restore_l2_reconciled(state, service, password).is_err()
            || service
                .get_seal_lock_reason(password)
                .map_or(true, |reason| reason.is_some());

    let mut blocked_offender_dids = std::collections::HashSet::new();
    let guarded_recipients: Vec<String> = post_state
        .outbox_entries
        .iter()
        .filter(|e| e.message_class.requires_outflow_guard())
        .map(|e| e.recipient_did.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    if !value_outflow_blocked && !guarded_recipients.is_empty() {
        let check_res = service.with_wallet(|wallet| {
            if wallet
                .assert_not_known_offender(wallet.get_user_id())
                .is_err()
            {
                value_outflow_blocked = true;
            }
            for rcpt in &guarded_recipients {
                if wallet.assert_not_known_offender(rcpt).is_err() {
                    blocked_offender_dids.insert(rcpt.clone());
                }
            }
        });
        if check_res.is_err() {
            value_outflow_blocked = true;
        }
    }
    (value_outflow_blocked, blocked_offender_dids)
}

fn refresh_outbox_security_guards(
    state: &AppState,
    session: &SessionToken,
    post_state: &StoredPostState,
    password: Option<&str>,
) -> Result<(bool, std::collections::HashSet<String>), String> {
    state
        .with_session_required(
            session,
            "Active wallet session changed before outbox security check",
            |service| {
                Ok(refresh_outbox_security_guards_with_service(
                    state, service, post_state, password,
                ))
            },
        )
        .map_err(|e| e.message)
}

#[cfg(test)]
pub(crate) fn collect_flush_security_for_test(
    state: &AppState,
    session: &SessionToken,
    post_state: &StoredPostState,
    password: Option<&str>,
) -> (bool, std::collections::HashSet<String>) {
    refresh_outbox_security_guards(state, session, post_state, password)
        .unwrap_or((true, Default::default()))
}

fn collect_flush_context(
    state: &AppState,
    session: &SessionToken,
    post_state: &StoredPostState,
    extra_recipient_did: Option<&str>,
    extra_recipient_syncs: &[FrontendSyncDescriptor],
    password: Option<&str>,
) -> Result<FlushContext, String> {
    state
        .with_session_required(
            session,
            "Active wallet session changed before outbox flush could be prepared",
            |service| {
                let id_ctx = SyncIdentityContext::from_service(service, password).map_err(|e| {
                    FrontendError::from(format!(
                        "Failed to access wallet signing key: {}",
                        e.message
                    ))
                })?;
                let security_policy = state
                    .get_or_load_security_policy(service, password)
                    .map_err(|e| {
                        FrontendError::from(format!("Failed to load security policy: {}", e))
                    })?;
                let own_sync_fe = state
                    .get_or_load_own_sync_descriptor(service, password)
                    .ok()
                    .flatten()
                    .map(|d| {
                        let mut fe: FrontendSyncDescriptor = d.into();
                        if fe.status.trim().is_empty() {
                            fe.status = "active".to_string();
                        }
                        fe
                    });
                let own_targets = super::collect_post_upload_targets_with_own(
                    &security_policy,
                    own_sync_fe.as_ref(),
                );
                let own_target_by_norm: std::collections::HashMap<String, DropDescriptor> =
                    own_targets
                        .iter()
                        .filter_map(|d| {
                            let norm = normalize_sync_url(&d.write_url);
                            (!norm.is_empty()).then_some((norm, d.clone()))
                        })
                        .collect();
                let own_write_urls: std::collections::HashSet<String> =
                    own_target_by_norm.keys().cloned().collect();
                let mut targets: Vec<DropDescriptor> = Vec::new();
                let mut recipient_write_urls = std::collections::HashSet::new();
                let mut recipient_dids_by_write_url: std::collections::HashMap<
                    String,
                    std::collections::HashSet<String>,
                > = std::collections::HashMap::new();
                let now_instant = std::time::Instant::now();
                let mut recipient_health_by_write_url: std::collections::HashMap<
                    String,
                    (u8, u32),
                > = std::collections::HashMap::new();
                let mut note_descriptor_health = |d: &FrontendSyncDescriptor| {
                    let norm = normalize_sync_url(&d.write_url);
                    if norm.is_empty() {
                        return;
                    }
                    let tier: u8 = if state.is_origin_cooling_down(&d.write_url, now_instant) {
                        2
                    } else if d.status == "active" && d.fail_count == 0 {
                        0
                    } else if d.status == "active"
                        || d.status == "deprecating"
                        || d.status == "unverified"
                        || d.status.is_empty()
                    {
                        1
                    } else {
                        2
                    };
                    let cand = (tier, d.fail_count);
                    recipient_health_by_write_url
                        .entry(norm)
                        .and_modify(|prev| {
                            if cand < *prev {
                                *prev = cand;
                            }
                        })
                        .or_insert(cand);
                };
                for d in extra_recipient_syncs {
                    note_descriptor_health(d);
                }
                for req in &post_state.pending_sign_requests {
                    for d in &req.reply_syncs {
                        note_descriptor_health(d);
                    }
                }
                for thread in &post_state.message_threads {
                    for d in &thread.reply_syncs {
                        note_descriptor_health(d);
                    }
                }

                let extra_trimmed = extra_recipient_did.map(str::trim).filter(|s| !s.is_empty());
                let mut exact_matched_recipients = std::collections::HashSet::new();

                if !extra_recipient_syncs.is_empty() {
                    for d in extra_recipient_syncs {
                        if is_endpoint_revoked(&d.status) {
                            continue;
                        }
                        if let Some(rcpt) = extra_trimmed {
                            exact_matched_recipients.insert(rcpt.to_string());
                            record_recipient_target(
                                &mut recipient_write_urls,
                                &mut recipient_dids_by_write_url,
                                &mut targets,
                                rcpt,
                                d.clone().into(),
                            );
                        } else if sync_client::validate_sync_url(&d.write_url).is_ok()
                            && sync_client::validate_sync_read_url(&d.read_url).is_ok()
                            && canonical_drop_pub_hex(&d.drop_pub).is_ok()
                        {
                            let norm = normalize_sync_url(&d.write_url);
                            if !norm.is_empty() {
                                recipient_write_urls.insert(norm);
                                targets.push(d.clone().into());
                            }
                        }
                    }
                }

                let queued_recipients: std::collections::HashSet<String> = post_state
                    .outbox_entries
                    .iter()
                    .map(|e| e.recipient_did.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect();

                let contacts = state.load_contacts(service, password)?;
                for c in &contacts {
                    for d in &c.syncs {
                        note_descriptor_health(d);
                    }
                }
                let card_store = crate::state::load_store_opt(
                    service,
                    crate::state::STORE_MARKET_CARDS,
                    password,
                )
                .map_err(|e| {
                    FrontendError::from(format!(
                        "Failed to load CardStore in collect_flush_context: {}",
                        e
                    ))
                })?;
                let poll_cache = super::load_post_poll_cache_with_service(service, password)?;

                for rcpt in &queued_recipients {
                    let mut found_exact = false;
                    for c in &contacts {
                        if c.did.trim() == rcpt {
                            for d in &c.syncs {
                                if is_endpoint_revoked(&d.status) {
                                    continue;
                                }
                                found_exact = true;
                                record_recipient_target(
                                    &mut recipient_write_urls,
                                    &mut recipient_dids_by_write_url,
                                    &mut targets,
                                    rcpt,
                                    d.clone().into(),
                                );
                            }
                        }
                    }
                    for thread in &post_state.message_threads {
                        if thread.counterparty_did.trim() == rcpt {
                            for d in &thread.reply_syncs {
                                if is_endpoint_revoked(&d.status) {
                                    continue;
                                }
                                found_exact = true;
                                record_recipient_target(
                                    &mut recipient_write_urls,
                                    &mut recipient_dids_by_write_url,
                                    &mut targets,
                                    rcpt,
                                    d.clone().into(),
                                );
                            }
                        }
                    }
                    for req in &post_state.pending_sign_requests {
                        if req.sender_did.trim() == rcpt {
                            for d in &req.reply_syncs {
                                if is_endpoint_revoked(&d.status) {
                                    continue;
                                }
                                found_exact = true;
                                record_recipient_target(
                                    &mut recipient_write_urls,
                                    &mut recipient_dids_by_write_url,
                                    &mut targets,
                                    rcpt,
                                    d.clone().into(),
                                );
                            }
                        }
                    }
                    if let Some(ref store) = card_store {
                        if let Some(sc) = store.cards.get(rcpt.as_str()) {
                            for d in sanitize_untrusted_sync_descriptors(
                                &sc.card.payload.drops,
                                humoco_market::MAX_CARD_DROPS,
                            ) {
                                found_exact = true;
                                record_recipient_target(
                                    &mut recipient_write_urls,
                                    &mut recipient_dids_by_write_url,
                                    &mut targets,
                                    rcpt,
                                    d.into(),
                                );
                            }
                        }
                    }
                    if found_exact {
                        exact_matched_recipients.insert(rcpt.clone());
                    }
                }

                for rcpt in &queued_recipients {
                    if exact_matched_recipients.contains(rcpt) {
                        continue;
                    }
                    let can_rcpt =
                        crate::state::canonicalize_did(rcpt).unwrap_or_else(|_| rcpt.clone());
                    for c in &contacts {
                        let can_c = crate::state::canonicalize_did(&c.did)
                            .unwrap_or_else(|_| c.did.clone());
                        if can_c == can_rcpt {
                            for d in &c.syncs {
                                if is_endpoint_revoked(&d.status) {
                                    continue;
                                }
                                record_recipient_target(
                                    &mut recipient_write_urls,
                                    &mut recipient_dids_by_write_url,
                                    &mut targets,
                                    rcpt,
                                    d.clone().into(),
                                );
                            }
                        }
                    }
                    for thread in &post_state.message_threads {
                        let can_thread = crate::state::canonicalize_did(&thread.counterparty_did)
                            .unwrap_or_else(|_| thread.counterparty_did.clone());
                        if can_thread == can_rcpt {
                            for d in &thread.reply_syncs {
                                if is_endpoint_revoked(&d.status) {
                                    continue;
                                }
                                record_recipient_target(
                                    &mut recipient_write_urls,
                                    &mut recipient_dids_by_write_url,
                                    &mut targets,
                                    rcpt,
                                    d.clone().into(),
                                );
                            }
                        }
                    }
                    for req in &post_state.pending_sign_requests {
                        let can_req = crate::state::canonicalize_did(&req.sender_did)
                            .unwrap_or_else(|_| req.sender_did.clone());
                        if can_req == can_rcpt {
                            for d in &req.reply_syncs {
                                if is_endpoint_revoked(&d.status) {
                                    continue;
                                }
                                record_recipient_target(
                                    &mut recipient_write_urls,
                                    &mut recipient_dids_by_write_url,
                                    &mut targets,
                                    rcpt,
                                    d.clone().into(),
                                );
                            }
                        }
                    }
                    if let Some(ref store) = card_store {
                        for sc in store.cards.values() {
                            let can_card = crate::state::canonicalize_did(&sc.card.payload.did)
                                .unwrap_or_else(|_| sc.card.payload.did.clone());
                            if can_card == can_rcpt {
                                for d in sanitize_untrusted_sync_descriptors(
                                    &sc.card.payload.drops,
                                    humoco_market::MAX_CARD_DROPS,
                                ) {
                                    record_recipient_target(
                                        &mut recipient_write_urls,
                                        &mut recipient_dids_by_write_url,
                                        &mut targets,
                                        rcpt,
                                        d.into(),
                                    );
                                }
                            }
                        }
                    }
                }

                let (value_outflow_blocked, blocked_offender_dids) =
                    refresh_outbox_security_guards_with_service(
                        state, service, post_state, password,
                    );

                let mut recipient_targets = Vec::new();
                let mut seen_urls = std::collections::HashSet::new();
                for t in targets {
                    let norm = normalize_sync_url(&t.write_url);
                    if !norm.is_empty() && seen_urls.insert(norm.clone()) {
                        // Preserve recipient list position [S1, S2, S3]; for shared public syncs,
                        // substitute our own DropDescriptor so signing uses our own slot_id.
                        let effective = own_target_by_norm.get(&norm).cloned().unwrap_or(t);
                        recipient_targets.push(effective);
                    }
                }
                recipient_targets.sort_by_key(|t| {
                    let norm = normalize_sync_url(&t.write_url);
                    let cooling = if state.is_origin_cooling_down(&t.write_url, now_instant) {
                        1u8
                    } else {
                        0u8
                    };
                    let (tier, fails) = recipient_health_by_write_url
                        .get(&norm)
                        .copied()
                        .unwrap_or((1, 0));
                    (cooling, tier, fails)
                });
                for own_t in own_targets {
                    let norm = normalize_sync_url(&own_t.write_url);
                    if !norm.is_empty() && seen_urls.insert(norm) {
                        recipient_targets.push(own_t);
                    }
                }
                let deduped_targets = recipient_targets;

                let sync_state = state
                    .load_sync_state_or_cached(service, password)
                    .unwrap_or_default();

                Ok(FlushContext {
                    id_ctx,
                    upload_targets: deduped_targets,
                    own_write_urls,
                    recipient_write_urls,
                    recipient_dids_by_write_url,
                    slot_etags_by_write_url: poll_cache.slot_etags_by_write_url,
                    sync_state,
                    value_outflow_blocked,
                    blocked_offender_dids,
                    now_secs: sync_client::current_unix_timestamp(),
                })
            },
        )
        .map_err(|e| e.message)
}

fn select_prioritized_entries_for_target(
    post_state: &StoredPostState,
    flush_ctx: &FlushContext,
    is_own_target: bool,
    target_recipient_dids: Option<&std::collections::HashSet<String>>,
    recipient_uploaded_counts_by_tag: &std::collections::HashMap<[u8; 16], usize>,
) -> Vec<PostBoxEntry> {
    let mut small: Vec<&crate::state::PostOutboxEntry> = Vec::new();
    let mut large: Vec<&crate::state::PostOutboxEntry> = Vec::new();
    for entry in &post_state.outbox_entries {
        if entry.message_class.requires_outflow_guard()
            && (flush_ctx.value_outflow_blocked
                || flush_ctx
                    .blocked_offender_dids
                    .contains(entry.recipient_did.trim()))
        {
            continue;
        }
        let recipient_delivered = recipient_uploaded_counts_by_tag
            .get(&entry.entry.tag16)
            .copied()
            .unwrap_or(0);
        if !is_own_target {
            if let Some(recipients) = target_recipient_dids {
                if !recipients.contains(entry.recipient_did.trim()) {
                    continue;
                }
            }
            if recipient_delivered >= 2 {
                continue;
            }
        }
        if entry.entry.ciphertext.len() >= 131_072 {
            large.push(entry);
        } else {
            small.push(entry);
        }
    }
    small.sort_by(|a, b| (a.created_at, a.msg_id.as_str()).cmp(&(b.created_at, b.msg_id.as_str())));
    large.sort_by(|a, b| (a.created_at, a.msg_id.as_str()).cmp(&(b.created_at, b.msg_id.as_str())));
    if large.len() > 1 {
        let shift = (post_state.outbox_rotation_tick as usize) % large.len();
        large.rotate_left(shift);
    }
    let mut ordered = Vec::with_capacity(large.len() + small.len());
    ordered.extend(large.into_iter().map(|e| e.entry.clone()));
    ordered.extend(small.into_iter().map(|e| e.entry.clone()));
    ordered
}

fn collect_remove_tags_for_flush(
    post_state: &StoredPostState,
    flush_ctx: &FlushContext,
) -> Vec<[u8; 16]> {
    let mut tags: Vec<[u8; 16]> = Vec::new();
    let mut seen: std::collections::HashSet<[u8; 16]> = std::collections::HashSet::new();
    for hex_str in &post_state.pruned_outbox_tag16s {
        if let Ok(tag) = human_money_core::humoco_proto::decode_hex_fixed::<16>(hex_str) {
            if seen.insert(tag) {
                tags.push(tag);
            }
        }
    }
    for entry in &post_state.outbox_entries {
        if entry.message_class.requires_outflow_guard()
            && (flush_ctx.value_outflow_blocked
                || flush_ctx
                    .blocked_offender_dids
                    .contains(entry.recipient_did.trim()))
            && seen.insert(entry.entry.tag16)
        {
            tags.push(entry.entry.tag16);
        }
    }
    tags
}

type UploadSlotResult = (Option<String>, Vec<[u8; 16]>, Vec<[u8; 16]>, Vec<[u8; 16]>);

#[allow(clippy::too_many_arguments)]
struct PostUploadTargetError {
    message: String,
    sync_error: Option<sync_client::SyncClientError>,
}

impl From<FrontendError> for PostUploadTargetError {
    fn from(err: FrontendError) -> Self {
        Self {
            message: err.message,
            sync_error: None,
        }
    }
}

impl From<String> for PostUploadTargetError {
    fn from(message: String) -> Self {
        Self {
            message,
            sync_error: None,
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn upload_single_post_target(
    client: &reqwest::Client,
    id_ctx: &SyncIdentityContext,
    sync_desc: &DropDescriptor,
    local_entries: &[PostBoxEntry],
    remove_tags: &[[u8; 16]],
    packed: humoco_market::PackedPostSlot,
    if_match: Option<&str>,
    max_slot_bytes: usize,
    now_secs: u64,
) -> Result<UploadSlotResult, PostUploadTargetError> {
    let signer = DropChannelSigner::from_identity(id_ctx, sync_desc);
    let id = signer.derive_slot_pubkey()?;
    let nonce = sync_client::generate_sync_nonce();
    let signed = signer.sign_request("PUT", "post", now_secs, &nonce, &packed.blob)?;

    match sync_client::put_slot(
        client,
        &sync_desc.write_url,
        &signed,
        "post",
        &packed.blob,
        if_match,
    )
    .await
    {
        Ok(PutSlotOutcome::Saved { .. }) => Ok((
            Some(sync_client::slot_content_etag(&packed.blob)),
            packed.included_tags,
            packed.deferred_tags,
            packed.oversized_tags,
        )),
        Ok(PutSlotOutcome::PreconditionFailed { .. }) => {
            // Multi-device conflict: fetch remote slot, priority-merge local additions, and retry once.
            let (remote_bytes, retry_if_match_val) = match sync_client::get_slot(
                client,
                &sync_desc.read_url,
                &id,
                "post",
                None,
            )
            .await
            {
                Ok(sync_client::SlotFetchResult::Modified { bytes, .. }) => {
                    let content_etag = sync_client::slot_content_etag(&bytes);
                    (Some(bytes), content_etag)
                }
                Ok(sync_client::SlotFetchResult::NotFound) => (None, "none".to_string()),
                Ok(sync_client::SlotFetchResult::NotModified) => {
                    return Err(PostUploadTargetError::from(format!(
                            "Unexpected 304 Not Modified fetching remote post slot for 412 merge from {}",
                            sync_desc.read_url
                        )));
                }
                Err(e) => {
                    return Err(PostUploadTargetError {
                        message: format!(
                            "Failed to fetch remote slot for 412 merge from {}: {}",
                            sync_desc.read_url, e
                        ),
                        sync_error: Some(e),
                    });
                }
            };

            let merged = merge_and_pack_post_slot(
                &id_ctx.master_seed,
                remote_bytes.as_deref(),
                local_entries,
                remove_tags,
                max_slot_bytes,
            )
            .map_err(|e| {
                PostUploadTargetError::from(format!("Failed to merge post slot on 412: {}", e))
            })?;

            let retry_nonce = sync_client::generate_sync_nonce();
            let retry_signed =
                signer.sign_request("PUT", "post", now_secs, &retry_nonce, &merged.blob)?;

            match sync_client::put_slot(
                client,
                &sync_desc.write_url,
                &retry_signed,
                "post",
                &merged.blob,
                Some(retry_if_match_val.as_str()),
            )
            .await
            {
                Ok(PutSlotOutcome::Saved { .. }) => Ok((
                    Some(sync_client::slot_content_etag(&merged.blob)),
                    merged.included_tags,
                    merged.deferred_tags,
                    merged.oversized_tags,
                )),
                Ok(PutSlotOutcome::PreconditionFailed { .. }) => Err(PostUploadTargetError::from(
                    "error.sync.conflict".to_string(),
                )),
                Err(e) => Err(PostUploadTargetError {
                    message: sync_error_to_deposit_code(&e).to_string(),
                    sync_error: Some(e),
                }),
            }
        }
        Err(e) => Err(PostUploadTargetError {
            message: sync_error_to_deposit_code(&e).to_string(),
            sync_error: Some(e),
        }),
    }
}

fn sync_error_to_deposit_code(err: &crate::sync_client::SyncClientError) -> &'static str {
    use crate::sync_client::SyncClientError;
    match err {
        SyncClientError::Transport(_) => "error.sync.unreachable",
        SyncClientError::RateLimited { .. } => "error.sync.rateLimitedDeposit",
        SyncClientError::HttpStatus { status, .. } => match *status {
            401 | 403 => "error.sync.unauthorized",
            409 | 412 => "error.sync.conflict",
            413 => "error.sync.payloadTooLarge",
            429 => "error.sync.rateLimitedDeposit",
            s if s >= 500 => "error.sync.unreachable",
            _ => "error.sync.uploadFailed",
        },
        SyncClientError::LocalValidation(_) => "error.sync.localValidation",
        SyncClientError::InvalidPayload(_) | SyncClientError::UnsupportedFutureFormat { .. } => {
            "error.sync.invalidPayload"
        }
        SyncClientError::ResponseTooLarge { .. } => "error.sync.uploadFailed",
    }
}

/// Encodes local outbox entries using priority-windowed packing up to `DROP_POST_MAX_BYTES`
/// and uploads them across own and recipient Post slots, performing an automatic 412 read-merge-retry
/// on multi-device ETag conflicts.
pub(crate) async fn flush_post_slots_impl(
    state: &AppState,
    session: &SessionToken,
    post_state: &mut StoredPostState,
    extra_recipient_did: Option<&str>,
    extra_recipient_syncs: &[FrontendSyncDescriptor],
    password: Option<&str>,
) -> FlushPostSlotsOutcome {
    flush_post_slots_with_scope(
        state,
        session,
        post_state,
        extra_recipient_did,
        extra_recipient_syncs,
        password,
        FlushTargetScope::All,
    )
    .await
}

async fn flush_post_slots_with_scope(
    state: &AppState,
    session: &SessionToken,
    post_state: &mut StoredPostState,
    extra_recipient_did: Option<&str>,
    extra_recipient_syncs: &[FrontendSyncDescriptor],
    password: Option<&str>,
    scope: FlushTargetScope,
) -> FlushPostSlotsOutcome {
    let mut flush_ctx = match collect_flush_context(
        state,
        session,
        post_state,
        extra_recipient_did,
        extra_recipient_syncs,
        password,
    ) {
        Ok(ctx) => ctx,
        Err(err) => {
            return FlushPostSlotsOutcome {
                errors: vec![err],
                ..Default::default()
            };
        }
    };

    if flush_ctx.upload_targets.is_empty() {
        return FlushPostSlotsOutcome::default();
    }

    let own_targets_total = flush_ctx
        .upload_targets
        .iter()
        .filter(|d| {
            let norm_url = normalize_sync_url(&d.write_url);
            let is_own = flush_ctx.own_write_urls.contains(&norm_url);
            let is_rcpt = flush_ctx.recipient_write_urls.contains(&norm_url);
            let matches_scope = match scope {
                FlushTargetScope::All => true,
                FlushTargetScope::RecipientOnly => is_rcpt,
                FlushTargetScope::OwnExcludingRecipient => is_own && !is_rcpt,
            };
            is_own && matches_scope
        })
        .count();

    let client = sync_client::create_sync_http_client();
    let mut deposited_to = 0;
    let mut recipient_deposited_to = 0;
    let mut own_targets_succeeded = 0usize;
    let mut errors = Vec::new();
    let mut max_retry_after_secs: Option<u64> = None;
    let mut health_updates: Vec<(String, bool)> = Vec::new();
    let mut recipient_uploaded_tags = std::collections::HashSet::new();
    let mut uploaded_counts_by_tag = std::collections::HashMap::new();
    let mut recipient_uploaded_counts_by_tag = std::collections::HashMap::new();
    let mut all_deferred_tags = std::collections::HashSet::new();
    let mut reported_oversize_tags = std::collections::HashSet::new();
    let mut updated_slot_etags: Vec<(String, String, String)> = Vec::new();
    let baseline_channel_max_bytes = flush_ctx.sync_state.channel_max_bytes_by_write_url.clone();

    let tag_to_recipient: std::collections::HashMap<[u8; 16], &str> = post_state
        .outbox_entries
        .iter()
        .map(|e| (e.entry.tag16, e.recipient_did.trim()))
        .collect();

    for sync_desc in &flush_ctx.upload_targets {
        if !state.is_generation_current(session.generation) {
            break;
        }
        let norm_url = normalize_sync_url(&sync_desc.write_url);
        let is_own_target = flush_ctx.own_write_urls.contains(&norm_url);
        let is_recipient_target = flush_ctx.recipient_write_urls.contains(&norm_url);
        match scope {
            FlushTargetScope::All => {}
            FlushTargetScope::RecipientOnly if !is_recipient_target => continue,
            FlushTargetScope::OwnExcludingRecipient if !is_own_target || is_recipient_target => {
                continue
            }
            _ => {}
        }
        if post_state
            .outbox_entries
            .iter()
            .any(|e| e.message_class.requires_outflow_guard())
        {
            match refresh_outbox_security_guards(state, session, post_state, password) {
                Ok((blocked, offenders)) => {
                    flush_ctx.value_outflow_blocked = blocked;
                    flush_ctx.blocked_offender_dids = offenders;
                }
                Err(err) => {
                    errors.push(err);
                    break;
                }
            }
        }
        let if_match = flush_ctx
            .slot_etags_by_write_url
            .get(&norm_url)
            .or_else(|| flush_ctx.slot_etags_by_write_url.get(&sync_desc.write_url))
            .cloned();
        let remove_tags = collect_remove_tags_for_flush(post_state, &flush_ctx);
        let target_entries = select_prioritized_entries_for_target(
            post_state,
            &flush_ctx,
            is_own_target,
            flush_ctx.recipient_dids_by_write_url.get(&norm_url),
            &recipient_uploaded_counts_by_tag,
        );
        if target_entries.is_empty()
            && (!is_own_target || (is_recipient_target && remove_tags.is_empty()))
        {
            continue;
        }

        if state.is_origin_cooling_down(&sync_desc.write_url, std::time::Instant::now()) {
            errors.push("error.sync.rateLimitedDeposit".to_string());
            continue;
        }
        if state.is_origin_channel_write_unauthorized(
            &sync_desc.write_url,
            "post",
            std::time::Instant::now(),
        ) {
            log::debug!(
                "PoST deposit upload to {} skipped: post channel recently returned HTTP 403",
                sync_desc.write_url
            );
            errors.push("error.sync.unauthorized".to_string());
            continue;
        }

        let mut effective_post_max_bytes =
            crate::services::sync_engine::channel_reader::ensure_cached_channel_max_bytes(
                &client,
                &mut flush_ctx.sync_state,
                &flush_ctx.id_ctx,
                sync_desc,
                "post",
                DROP_POST_MAX_BYTES,
            )
            .await;

        for attempt in 0..=1 {
            let packed = match pack_post_slot(
                &flush_ctx.id_ctx.master_seed,
                &target_entries,
                effective_post_max_bytes,
            ) {
                Ok(p) => p,
                Err(e) => {
                    errors.push(format!("Failed to encode post slot: {}", e));
                    break;
                }
            };

            if packed.included_tags.is_empty()
                && !packed.oversized_tags.is_empty()
                && remove_tags.is_empty()
            {
                for t in &packed.oversized_tags {
                    if reported_oversize_tags.insert(*t) {
                        warn!(
                            "Post outbox entry {} exceeds {} byte slot limit at {} and cannot be deposited",
                            hex::encode(t),
                            effective_post_max_bytes,
                            sync_desc.write_url
                        );
                    }
                }
                break;
            }

            if !packed.deferred_tags.is_empty() {
                warn!(
                    "Post slot headroom reached for {}: packed={}, deferred={}, max_bytes={}",
                    sync_desc.write_url,
                    packed.included_tags.len(),
                    packed.deferred_tags.len(),
                    effective_post_max_bytes
                );
            }

            let pack_oversized = packed.oversized_tags.clone();
            let attempted_tags = packed.included_tags.clone();
            match upload_single_post_target(
                &client,
                &flush_ctx.id_ctx,
                sync_desc,
                &target_entries,
                &remove_tags,
                packed,
                if_match.as_deref(),
                effective_post_max_bytes,
                flush_ctx.now_secs,
            )
            .await
            {
                Ok((etag, included_tags, deferred_tags, merge_oversized)) => {
                    for t in pack_oversized.iter().chain(merge_oversized.iter()) {
                        if reported_oversize_tags.insert(*t) {
                            warn!(
                                "Post outbox entry {} exceeds {} byte slot limit at {}",
                                hex::encode(t),
                                effective_post_max_bytes,
                                sync_desc.write_url
                            );
                        }
                    }
                    deposited_to += 1;
                    if is_own_target {
                        own_targets_succeeded += 1;
                    }
                    if is_recipient_target {
                        recipient_deposited_to += 1;
                    }
                    for t in &included_tags {
                        *uploaded_counts_by_tag.entry(*t).or_insert(0) += 1;
                        if is_recipient_target {
                            let target_dids = flush_ctx.recipient_dids_by_write_url.get(&norm_url);
                            let matches_recipient = target_dids.is_none_or(|dids| {
                                tag_to_recipient
                                    .get(t)
                                    .is_some_and(|rcpt| dids.contains(*rcpt))
                            });
                            if matches_recipient {
                                recipient_uploaded_tags.insert(*t);
                                *recipient_uploaded_counts_by_tag.entry(*t).or_insert(0) += 1;
                            }
                        }
                    }
                    for t in deferred_tags {
                        all_deferred_tags.insert(t);
                    }
                    health_updates.push((sync_desc.write_url.clone(), true));
                    state.clear_write_unauthorized_channel(&sync_desc.write_url, "post");
                    state.update_sync_quota_exceeded(&sync_desc.write_url, "post", false);
                    if let Some(et) = etag {
                        flush_ctx
                            .slot_etags_by_write_url
                            .remove(&sync_desc.write_url);
                        flush_ctx
                            .slot_etags_by_write_url
                            .insert(norm_url.clone(), et.clone());
                        updated_slot_etags.push((
                            sync_desc.write_url.clone(),
                            norm_url.clone(),
                            et,
                        ));
                    }
                    break;
                }
                Err(err) => {
                    let is_413 = err
                        .sync_error
                        .as_ref()
                        .and_then(|sync_err| sync_err.http_status())
                        == Some(413);
                    if let Some(ref sync_err) = err.sync_error {
                        state.record_origin_cooldown_for_channel_error(
                            &sync_desc.write_url,
                            "post",
                            sync_err,
                        );
                        if let Some(secs) = sync_err.retry_after_secs() {
                            max_retry_after_secs =
                                Some(max_retry_after_secs.map_or(secs, |prev| prev.max(secs)));
                        }
                    }
                    if is_413 {
                        let key =
                            crate::services::sync_engine::channel_reader::channel_max_bytes_key(
                                &sync_desc.write_url,
                                "post",
                            );
                        flush_ctx
                            .sync_state
                            .channel_max_bytes_by_write_url
                            .remove(&key);
                        if attempt == 0
                            && !state.is_origin_cooling_down(
                                &sync_desc.write_url,
                                std::time::Instant::now(),
                            )
                        {
                            let prev_effective = effective_post_max_bytes;
                            let reprobed =
                                crate::services::sync_engine::channel_reader::ensure_cached_channel_max_bytes(
                                    &client,
                                    &mut flush_ctx.sync_state,
                                    &flush_ctx.id_ctx,
                                    sync_desc,
                                    "post",
                                    DROP_POST_MAX_BYTES,
                                )
                                .await;
                            effective_post_max_bytes = if reprobed < prev_effective {
                                reprobed
                            } else {
                                (prev_effective / 2).max(1024)
                            };
                            continue;
                        }
                    }
                    let is_local_validation = err
                        .sync_error
                        .as_ref()
                        .is_some_and(|sync_err| sync_err.is_local_validation());
                    let is_auth_rejection = err
                        .sync_error
                        .as_ref()
                        .and_then(|sync_err| sync_err.http_status())
                        .is_some_and(|s| s == 401 || s == 403);
                    if !is_local_validation && !is_auth_rejection {
                        health_updates.push((sync_desc.write_url.clone(), false));
                    }
                    if is_413 && !attempted_tags.is_empty() {
                        for t in &attempted_tags {
                            reported_oversize_tags.insert(*t);
                        }
                        warn!(
                            "PoST deposit upload to {} hit HTTP 413 ({}); deferring error unless all targets reject",
                            sync_desc.write_url, err.message
                        );
                    } else {
                        warn!(
                            "PoST deposit upload to {} failed ({}): {:?}",
                            sync_desc.write_url, err.message, err.sync_error
                        );
                        errors.push(err.message);
                    }
                    break;
                }
            }
        }
    }

    if scope == FlushTargetScope::All
        && own_targets_total > 0
        && own_targets_succeeded == own_targets_total
    {
        post_state.pruned_outbox_tag16s.clear();
    }

    if !health_updates.is_empty() {
        let _ = state.with_session(session, |service| {
            state.record_contact_sync_health_batch(
                service,
                &health_updates,
                flush_ctx.now_secs,
                password,
            );
            Ok(())
        });
    }

    if !updated_slot_etags.is_empty() {
        let _ = state.with_session(session, |service| {
            let mut poll_cache = super::load_post_poll_cache_with_service(service, password)?;
            for (raw_url, norm_url, et) in &updated_slot_etags {
                poll_cache.slot_etags_by_write_url.remove(raw_url);
                poll_cache
                    .slot_etags_by_write_url
                    .insert(norm_url.clone(), et.clone());
            }
            super::save_post_poll_cache_with_service(state, service, &poll_cache, password)?;
            Ok(())
        });
    }

    crate::services::sync_engine::channel_reader::persist_channel_max_bytes_diff(
        state,
        session,
        password,
        &baseline_channel_max_bytes,
        &flush_ctx.sync_state.channel_max_bytes_by_write_url,
    );

    for tag in &reported_oversize_tags {
        let count = uploaded_counts_by_tag.get(tag).copied().unwrap_or(0);
        if count == 0 {
            errors.push("error.sync.payloadTooLarge".to_string());
        } else {
            info!(
                "Outbox entry {} exceeded one sync service's slot limit but was deposited to {} sync service(s); suppressing degraded warning",
                hex::encode(tag),
                count
            );
        }
    }

    let deferred_tags: std::collections::HashSet<[u8; 16]> = all_deferred_tags
        .into_iter()
        .filter(|t| !uploaded_counts_by_tag.contains_key(t))
        .collect();
    for entry in &mut post_state.outbox_entries {
        if let Some(&cnt) = uploaded_counts_by_tag.get(&entry.entry.tag16) {
            entry.deposited_server_count = entry.deposited_server_count.max(cnt as u32);
        }
    }
    let deferred_count = deferred_tags.len();
    if deferred_count > 0 {
        post_state.outbox_rotation_tick = post_state.outbox_rotation_tick.wrapping_add(1);
    }

    FlushPostSlotsOutcome {
        deposited_to,
        recipient_deposited_to,
        recipient_uploaded_tags,
        uploaded_counts_by_tag,
        recipient_uploaded_counts_by_tag,
        deferred_tags,
        deferred_count,
        errors,
        max_retry_after_secs,
    }
}

async fn persist_and_flush_post_box(
    state: &AppState,
    session: &SessionToken,
    baseline: &StoredPostState,
    post_state: &mut StoredPostState,
    msg_id: String,
    password: Option<&str>,
) -> Result<FrontendPostDepositResult, FrontendError> {
    let target_tag16 = post_state
        .outbox_entries
        .iter()
        .find(|e| e.msg_id == msg_id)
        .map(|e| e.entry.tag16);

    // Persist the sealed outbox entry BEFORE network flush so slow or unreachable
    // sync servers never lose an outgoing transfer box if the app closes.
    merge_and_save_post_state(state, session, baseline, post_state, password)?;
    let mid_baseline = post_state.clone();

    let outcome = flush_post_slots_impl(state, session, post_state, None, &[], password).await;
    if !outcome.errors.is_empty() || outcome.deferred_count > 0 {
        warn!(
            "Post deposit status: deposited={}, recipient_deposited={}, deferred={}, failed={}",
            outcome.deposited_to,
            outcome.recipient_deposited_to,
            outcome.deferred_count,
            outcome.errors.len()
        );
    }
    merge_and_save_post_state(state, session, &mid_baseline, post_state, password)?;

    let target_deposited_to = target_tag16
        .and_then(|t| outcome.uploaded_counts_by_tag.get(&t).copied())
        .unwrap_or(0);
    let target_recipient_deposited_to = target_tag16
        .and_then(|t| outcome.recipient_uploaded_counts_by_tag.get(&t).copied())
        .unwrap_or(0);
    let queued_for_next_flush = target_deposited_to == 0
        && target_tag16.is_some_and(|t| outcome.deferred_tags.contains(&t));
    let mut errors = outcome.errors;
    let (deposited_to, recipient_deposited_to) =
        if outcome.deposited_to > 0 && target_deposited_to == 0 && !queued_for_next_flush {
            warn!(
                "Message {} was excluded or omitted during PoST flush and not deposited",
                msg_id
            );
            errors.push("error.sync.uploadFailed".to_string());
            (0, 0)
        } else {
            (target_deposited_to, target_recipient_deposited_to)
        };

    Ok(FrontendPostDepositResult {
        deposited_to,
        recipient_deposited_to,
        msg_id,
        deferred_count: outcome.deferred_count,
        queued_for_next_flush,
        errors,
    })
}

/// Deposits a previously created outgoing transfer bundle (verbatim bytes) into Post slots
/// using an already-authorized session without re-consuming a one-shot PIN grant.
pub(crate) async fn deposit_transfer_to_post_with_session(
    session: &SessionToken,
    bundle_id: String,
    password: Option<&str>,
    state: &AppState,
) -> Result<FrontendPostDepositResult, FrontendError> {
    let (record, bundle_bytes) = state.with_session_required(
        session,
        "Active wallet session changed before PoST deposit",
        |service| {
            let history = state
                .load_history_from_disk(service, password)
                .map_err(FrontendError::from)?;
            let record = history
                .into_iter()
                .find(|r| r.bundle_id == bundle_id || r.id == bundle_id)
                .ok_or_else(|| {
                    FrontendError::from(format!(
                        "Transaction record with bundle_id {} not found",
                        bundle_id
                    ))
                })?;
            let recipient_refs = [record.recipient_id.as_str()];
            let preflight = crate::services::preflight::ValueOutflowPreflight {
                require_restore_reconciled: true,
                check_known_offender_dids: &recipient_refs,
                check_blocking_intent_local_ids: &[],
                check_anchor_id_quorum_health: None,
                preverified_anchor_manifest: None,
            };
            crate::services::preflight::run_value_outflow_preflight(
                state, service, password, &preflight,
            )?;
            let bundle_bytes =
                crate::state::get_outgoing_bundle_bytes(service, &record.bundle_id, password)?
                    .filter(|b| !b.is_empty())
                    .ok_or_else(|| {
                        FrontendError::from(
                            "Outgoing bundle bytes not found (expired or not retained)".to_string(),
                        )
                    })?;
            Ok((record, bundle_bytes))
        },
    )?;

    let _post_guard = state.post_op_lock.lock().await;
    let mut post_state = load_post_state_for_session(state, session, password)?;
    let baseline = post_state.clone();

    let msg_id = if let Some(existing) = post_state.outbox_entries.iter().find(|e| {
        e.bundle_id.as_deref() == Some(&bundle_id)
            || e.bundle_id.as_deref() == Some(&record.bundle_id)
    }) {
        existing.msg_id.clone()
    } else {
        let validated_recipient =
            ValidatedUserId::parse(&record.recipient_id).map_err(FrontendError::from)?;
        let recipient_ed_pk = validated_recipient.public_key();
        let signing_ctx = load_post_signing_context_for_session(state, session, password)?;
        let now_secs = sync_client::current_unix_timestamp();
        let fresh_msg_id = uuid::Uuid::new_v4().to_string();

        enqueue_post_envelope(
            &mut post_state,
            &signing_ctx.identity.user_id,
            &signing_ctx.sync_ctx.my_ed_sk,
            validated_recipient.as_str(),
            recipient_ed_pk,
            fresh_msg_id.clone(),
            Some(record.bundle_id),
            crate::state::OutboxMessageClass::ValueTransfer,
            &signing_ctx.own_reply_syncs,
            bundle_bytes, // EXACT bytes! Never call create_transfer_bundle!
            now_secs,
        )?;
        fresh_msg_id
    };

    persist_and_flush_post_box(state, session, &baseline, &mut post_state, msg_id, password).await
}

/// Deposits a previously created outgoing transfer bundle (verbatim bytes) into Post slots.
pub async fn deposit_transfer_to_post_impl(
    bundle_id: String,
    password: Option<String>,
    state: &AppState,
) -> Result<FrontendPostDepositResult, FrontendError> {
    let (session, resolved_pw) = state.authorize_and_begin_session_secret(
        crate::state::RequiredAccess::DailyPay,
        password.as_deref(),
    )?;
    let pw = resolved_pw.as_deref().map(String::as_str);
    deposit_transfer_to_post_with_session(&session, bundle_id, pw, state).await
}

/// Sends a voucher co-signing request container to a guarantor via Post.
///
/// The `container_bytes` payload is already a signed, AEAD-encrypted Core `SecureContainer`
/// (`SigningRequestBundle`) carrying the voucher together with its anchor manifest and
/// delegations inside the ciphertext.
pub async fn send_signing_request_via_post_impl(
    recipient_did: String,
    container_bytes: Vec<u8>,
    password: Option<String>,
    state: &AppState,
) -> Result<FrontendPostDepositResult, FrontendError> {
    let (session, resolved_pw) = state.authorize_and_begin_session_secret(
        crate::state::RequiredAccess::DailyPay,
        password.as_deref(),
    )?;
    let pw = resolved_pw.as_deref().map(String::as_str);
    let validated_recipient =
        ValidatedUserId::parse(&recipient_did).map_err(FrontendError::from)?;
    let recipient_did = validated_recipient.as_str().to_string();
    let recipient_ed_pk = validated_recipient.public_key();
    let signing_ctx = load_post_signing_context_for_session(state, &session, pw)?;
    verify_outgoing_post_container(
        &container_bytes,
        PayloadType::VoucherForSigning,
        &signing_ctx.identity.user_id,
        "Signing request",
    )?;
    let now_secs = sync_client::current_unix_timestamp();

    let _post_guard = state.post_op_lock.lock().await;
    let msg_id = uuid::Uuid::new_v4().to_string();
    let mut post_state = load_post_state_for_session(state, &session, pw)?;
    let baseline = post_state.clone();
    enqueue_post_envelope(
        &mut post_state,
        &signing_ctx.identity.user_id,
        &signing_ctx.sync_ctx.my_ed_sk,
        &recipient_did,
        recipient_ed_pk,
        msg_id.clone(),
        None,
        crate::state::OutboxMessageClass::Control,
        &signing_ctx.own_reply_syncs,
        container_bytes,
        now_secs,
    )?;

    persist_and_flush_post_box(state, &session, &baseline, &mut post_state, msg_id, pw).await
}

/// Replies with a detached voucher signature container via Post and clears any matching request.
pub async fn reply_detached_signature_via_post_impl(
    request_msg_id: Option<String>,
    recipient_did: String,
    container_bytes: Vec<u8>,
    password: Option<String>,
    state: &AppState,
) -> Result<FrontendPostDepositResult, FrontendError> {
    let (session, resolved_pw) = state.authorize_and_begin_session_secret(
        crate::state::RequiredAccess::Full,
        password.as_deref(),
    )?;
    let pw = resolved_pw.as_deref().map(String::as_str);
    let validated_recipient =
        ValidatedUserId::parse(&recipient_did).map_err(FrontendError::from)?;
    let recipient_did = validated_recipient.as_str().to_string();
    let recipient_ed_pk = validated_recipient.public_key();
    let signing_ctx = state.with_session_required(
        &session,
        "Active wallet session changed before detached signature reply could be prepared",
        |service| {
            if let Some(reason) = service
                .get_seal_lock_reason(pw)
                .map_err(FrontendError::from)?
            {
                return Err(map_seal_lock_error(reason));
            }
            let signing_ctx = load_post_signing_context_for_service(state, service, pw)?;
            let offender_dids = [
                recipient_did.as_str(),
                signing_ctx.identity.user_id.as_str(),
            ];
            let preflight = crate::services::preflight::ValueOutflowPreflight {
                require_restore_reconciled: true,
                check_known_offender_dids: &offender_dids,
                check_blocking_intent_local_ids: &[],
                check_anchor_id_quorum_health: None,
                preverified_anchor_manifest: None,
            };
            crate::services::preflight::run_value_outflow_preflight(
                state, service, pw, &preflight,
            )?;
            Ok(signing_ctx)
        },
    )?;
    verify_outgoing_post_container(
        &container_bytes,
        PayloadType::DetachedSignature,
        &signing_ctx.identity.user_id,
        "Detached signature reply",
    )?;
    let now_secs = sync_client::current_unix_timestamp();

    let _post_guard = state.post_op_lock.lock().await;
    let msg_id = uuid::Uuid::new_v4().to_string();
    let mut post_state = load_post_state_for_session(state, &session, pw)?;
    if let Some(ref req_id) = request_msg_id {
        let scoped_req_id = scoped_processed_msg_key(&recipient_did, req_id);
        if post_state.replied_sign_request_ids.contains(&scoped_req_id)
            || post_state.replied_sign_request_ids.contains(req_id)
        {
            return Err(FrontendError::with_code(
                "error.post.duplicateReply",
                "This signature request has already been answered.".to_string(),
            ));
        }
    }
    let baseline = post_state.clone();
    enqueue_post_envelope(
        &mut post_state,
        &signing_ctx.identity.user_id,
        &signing_ctx.sync_ctx.my_ed_sk,
        &recipient_did,
        recipient_ed_pk,
        msg_id.clone(),
        None,
        crate::state::OutboxMessageClass::ClaimBearing,
        &signing_ctx.own_reply_syncs,
        container_bytes,
        now_secs,
    )?;
    let target_tag16 = post_state
        .outbox_entries
        .iter()
        .find(|e| e.msg_id == msg_id)
        .map(|e| e.entry.tag16);

    merge_and_save_post_state(state, &session, &baseline, &mut post_state, pw)?;
    let mid_baseline = post_state.clone();

    let outcome = flush_post_slots_impl(state, &session, &mut post_state, None, &[], pw).await;
    let target_deposited_to = target_tag16
        .and_then(|t| outcome.uploaded_counts_by_tag.get(&t).copied())
        .unwrap_or(0);
    let target_recipient_deposited_to = target_tag16
        .and_then(|t| outcome.recipient_uploaded_counts_by_tag.get(&t).copied())
        .unwrap_or(0);
    let queued_for_next_flush = target_deposited_to == 0
        && target_tag16.is_some_and(|t| outcome.deferred_tags.contains(&t));
    let mut errors = outcome.errors;
    if outcome.deposited_to > 0 && target_deposited_to == 0 && !queued_for_next_flush {
        errors.push(format!(
            "Detached signature box {} was excluded or omitted during PoST flush and not deposited",
            msg_id
        ));
    }
    let delivered_any = target_deposited_to > 0;

    if delivered_any {
        if let Some(ref req_id) = request_msg_id {
            let scoped_req_id = scoped_processed_msg_key(&recipient_did, req_id);
            if post_state.replied_sign_request_ids.len() >= 512 {
                if let Some(first) = post_state.replied_sign_request_ids.iter().next().cloned() {
                    post_state.replied_sign_request_ids.remove(&first);
                }
            }
            post_state.replied_sign_request_ids.insert(scoped_req_id);
            if let Some(idx) = post_state
                .pending_sign_requests
                .iter()
                .position(|r| &r.msg_id == req_id && are_dids_equal(&r.sender_did, &recipient_did))
                .or_else(|| {
                    post_state
                        .pending_sign_requests
                        .iter()
                        .position(|r| &r.msg_id == req_id)
                })
            {
                let req = post_state.pending_sign_requests.remove(idx);
                let sanitized_replies = sanitize_untrusted_frontend_sync_descriptors(
                    &req.reply_syncs,
                    humoco_market::MAX_CARD_DROPS,
                );
                if !sanitized_replies.is_empty() {
                    state.with_session_required(
                        &session,
                        "Active wallet session changed before reply syncs could be updated",
                        |service| {
                            if let Err(e) = state.update_contact_from_card(
                                service,
                                &recipient_did,
                                &sanitized_replies,
                                None,
                                pw,
                            ) {
                                warn!(
                                    "Failed to update contact from signing request reply syncs: {}",
                                    e.message
                                );
                            }
                            Ok(())
                        },
                    )?;
                }
            }
        }
    }

    merge_and_save_post_state(state, &session, &mid_baseline, &mut post_state, pw)?;
    let _ = state.with_session(&session, |service| {
        if let Err(e) = state.reconcile_app_notices_with_post_state(service, &post_state, pw) {
            warn!(
                "Failed to reconcile app notices after signature reply: {}",
                e.message
            );
        }
        Ok(())
    });

    Ok(FrontendPostDepositResult {
        deposited_to: target_deposited_to,
        recipient_deposited_to: target_recipient_deposited_to,
        msg_id,
        deferred_count: outcome.deferred_count,
        queued_for_next_flush,
        errors,
    })
}

/// Sends a WoT trust handshake assertion with an embedded `WotSyncPackage` via Post.
#[cfg(test)]
pub async fn send_wot_handshake_via_post_impl(
    recipient_did: String,
    proposed_level: u8,
    reply_requested: bool,
    password: Option<String>,
    state: &AppState,
) -> Result<FrontendPostDepositResult, FrontendError> {
    let (session, resolved_pw) = state.authorize_and_begin_session_secret(
        crate::state::RequiredAccess::DailyPay,
        password.as_deref(),
    )?;
    let pw = resolved_pw.as_deref().map(String::as_str);
    send_wot_handshake_via_post_with_session(
        &session,
        recipient_did,
        proposed_level,
        reply_requested,
        pw,
        state,
    )
    .await
}

pub(crate) async fn send_wot_handshake_via_post_with_session(
    session: &SessionToken,
    recipient_did: String,
    proposed_level: u8,
    reply_requested: bool,
    pw: Option<&str>,
    state: &AppState,
) -> Result<FrontendPostDepositResult, FrontendError> {
    if proposed_level > 1 {
        return Err(FrontendError::from(format!(
            "proposed_level must be 0 or 1, got {}",
            proposed_level
        )));
    }

    let validated_recipient =
        ValidatedUserId::parse(&recipient_did).map_err(FrontendError::from)?;
    let recipient_did = validated_recipient.as_str().to_string();
    let recipient_ed_pk = validated_recipient.public_key();

    let (my_identity, my_ed_sk, own_reply_syncs, assertion, now_secs) = state
        .with_session_required(
            session,
            "Wallet session changed before preparing WoT handshake",
            |service| {
                let my_identity = service
                    .with_wallet_and_identity(|_w, id| id.clone())
                    .map_err(FrontendError::from)?;
                let my_ed_sk = my_identity.signing_key.clone();
                let my_did = my_identity.user_id.clone();
                let my_name = service
                    .with_wallet(|w| w.profile.first_name.clone())
                    .ok()
                    .flatten();

                let mut reg = state
                    .get_or_load_wot_register(service, pw)
                    .map_err(FrontendError::from)?;

                if reg.own_list_dirty {
                    state
                        .ensure_wot_list_signed(service, &mut reg)
                        .map_err(FrontendError::from)?;
                    state
                        .save_wot_register(service, &reg, pw)
                        .map_err(FrontendError::from)?;
                }

                let can_recipient = crate::state::canonicalize_did(&recipient_did)
                    .unwrap_or_else(|_| recipient_did.clone());

                let (pkg, _receipt) = reg
                    .prepare_sync_package(
                        Some(&can_recipient),
                        None,
                        true,
                        humoco_wot::SyncScope::WithThirdParty,
                    )
                    .map_err(FrontendError::from)?;
                let wot_sync_json = serde_json::to_string(&pkg).map_err(|e| {
                    FrontendError::from(format!("Failed to serialize sync package: {}", e))
                })?;

                let security_policy = state
                    .get_or_load_security_policy(service, pw)
                    .map_err(FrontendError::from)?;
                let own_sync_fe = state
                    .get_or_load_own_sync_descriptor(service, pw)
                    .ok()
                    .flatten()
                    .map(|d| {
                        let mut fe: FrontendSyncDescriptor = d.into();
                        if fe.status.trim().is_empty() {
                            fe.status = "active".to_string();
                        }
                        fe
                    });
                let reply_syncs =
                    super::collect_own_reply_syncs_with_own(&security_policy, own_sync_fe.as_ref());
                let now_secs = sync_client::current_unix_timestamp();

                let assertion = WotHandshakeAssertion {
                    sender_did: my_did,
                    sender_name: my_name,
                    proposed_level,
                    wot_sync_json,
                    reply_requested,
                    created_at: now_secs,
                };
                validate_wot_handshake_assertion(&assertion).map_err(FrontendError::from)?;

                Ok((my_identity, my_ed_sk, reply_syncs, assertion, now_secs))
            },
        )?;

    let container_bytes = seal_post_container_bytes(
        &my_identity,
        &recipient_did,
        PayloadType::TrustAssertion,
        &assertion,
        "assertion",
    )?;

    let _post_guard = state.post_op_lock.lock().await;
    let msg_id = uuid::Uuid::new_v4().to_string();
    let mut post_state = load_post_state_for_session(state, session, pw)?;
    let baseline = post_state.clone();
    enqueue_post_envelope(
        &mut post_state,
        &my_identity.user_id,
        &my_ed_sk,
        &recipient_did,
        recipient_ed_pk,
        msg_id.clone(),
        None,
        crate::state::OutboxMessageClass::Control,
        &own_reply_syncs,
        container_bytes,
        now_secs,
    )?;

    persist_and_flush_post_box(state, session, &baseline, &mut post_state, msg_id, pw).await
}

/// Accepts a pending incoming WoT handshake, updates contact trust, imports the peer's
/// WoT package, and optionally sends a mutual return handshake.
pub async fn accept_wot_handshake_impl(
    msg_id: String,
    trust_level: u8,
    send_return_handshake: bool,
    password: Option<String>,
    state: &AppState,
) -> Result<FrontendPostDepositResult, FrontendError> {
    let (session, resolved_pw) = state.authorize_and_begin_session_secret(
        crate::state::RequiredAccess::DailyPay,
        password.as_deref(),
    )?;
    let pw = resolved_pw.as_deref().map(String::as_str);
    if trust_level > 3 {
        return Err(FrontendError::from(format!(
            "trust_level must be 0..=3, got {}",
            trust_level
        )));
    }

    let sender_did = {
        let _post_guard = state.post_op_lock.lock().await;
        let now_secs = sync_client::current_unix_timestamp();

        state.with_session_required(
            &session,
            "Active wallet session changed before WoT handshake could be saved",
            |service| {
                let mut post_state = load_post_state_with_service(service, pw)?;
                let baseline = post_state.clone();
                let idx = post_state
                    .pending_wot_handshakes
                    .iter()
                    .position(|h| {
                        h.msg_id == msg_id
                            || scoped_processed_msg_key(&h.sender_did, &h.msg_id) == msg_id
                    })
                    .ok_or_else(|| {
                        FrontendError::from(format!(
                            "Pending WoT handshake msg_id {} not found",
                            msg_id
                        ))
                    })?;
                let handshake = post_state.pending_wot_handshakes.remove(idx);
                let sender_did = handshake.sender_did.clone();
                let raw_msg_id = handshake.msg_id;
                let scoped_pkg_key = scoped_processed_msg_key(&sender_did, &raw_msg_id);
                let pkg_opt = post_state
                    .pending_wot_packages_by_msg_id
                    .remove(&scoped_pkg_key)
                    .or_else(|| post_state.pending_wot_packages_by_msg_id.remove(&raw_msg_id))
                    .and_then(|json_str| {
                        serde_json::from_str::<humoco_wot::WotSyncPackage>(&json_str).ok()
                    });

                let contacts = state.load_contacts(service, pw).map_err(FrontendError::from)?;
                let mut contact = contacts
                    .iter()
                    .find(|c| c.did.trim() == sender_did.trim())
                    .or_else(|| contacts.iter().find(|c| are_dids_equal(&c.did, &sender_did)))
                    .cloned()
                    .unwrap_or_else(|| FrontendContact {
                        did: sender_did.clone(),
                        profile: FrontendUserProfile {
                            first_name: handshake.sender_name.clone(),
                            ..Default::default()
                        },
                        tags: vec![],
                        added_at: Utc::now().to_rfc3339(),
                        notes: None,
                        trust_level: Some(trust_level),
                        desired_hops: Some(3),
                        has_peer_list: false,
                        peer_list_updated_at: None,
                        syncs: vec![],
                        cosigner_veto_pub: None,
                    });
                contact.trust_level = Some(trust_level);

                state
                    .save_contact_with_companions(
                        service,
                        contact,
                        pw,
                        false,
                        |svc, updated_wot_reg, batch| {
                            if let Some(ref pkg) = pkg_opt {
                                let reg = match updated_wot_reg {
                                    Some(r) => r,
                                    None => {
                                        let loaded = state.get_or_load_wot_register(svc, pw)?;
                                        *updated_wot_reg = Some(loaded);
                                        updated_wot_reg.as_mut().unwrap()
                                    }
                                };
                                let can_sender_did = crate::state::canonicalize_did(&sender_did)
                                    .unwrap_or_else(|_| sender_did.clone());
                                if let Err(e) =
                                    reg.import_sync_package(pkg, Some(&can_sender_did), now_secs)
                                {
                                    warn!(
                                        "Rejected invalid WoT sync package while accepting handshake from {}: {}",
                                        sender_did, e
                                    );
                                }
                            }
                            merge_post_state_with_service(svc, &baseline, &mut post_state, pw)
                                .map_err(|e| {
                                    human_money_core::app_service::AppFacadeError::App(
                                        human_money_core::error::AppError::StateConflict {
                                            message: e.message,
                                        },
                                    )
                                })?;
                            batch.post_state(post_state);
                            Ok(())
                        },
                    )
                    .map_err(FrontendError::from)?;

                if let Ok(latest_post) = load_post_state_with_service(service, pw) {
                    let _ = state.reconcile_app_notices_with_post_state(service, &latest_post, pw);
                }
                Ok(sender_did)
            },
        )?
    };

    if send_return_handshake {
        send_wot_handshake_via_post_with_session(
            &session,
            sender_did,
            trust_level.min(1),
            false,
            pw,
            state,
        )
        .await
    } else {
        Ok(FrontendPostDepositResult {
            deposited_to: 0,
            recipient_deposited_to: 0,
            msg_id,
            deferred_count: 0,
            queued_for_next_flush: false,
            errors: Vec::new(),
        })
    }
}

/// Starts a new asynchronous message thread (`Direct`, `Ad`, or `Skill`) via Post,
/// automatically appending as a reply if an identical `(counterparty, Direct | Ad)` thread exists.
pub async fn start_message_thread_via_post_impl(
    recipient_did: String,
    context: FrontendThreadContext,
    text: String,
    recipient_syncs: Vec<FrontendSyncDescriptor>,
    password: Option<String>,
    state: &AppState,
) -> Result<FrontendMessageThread, FrontendError> {
    let (session, resolved_pw) = state.authorize_and_begin_session_secret(
        crate::state::RequiredAccess::DailyPay,
        password.as_deref(),
    )?;
    let pw = resolved_pw.as_deref().map(String::as_str);
    let validated_recipient =
        ValidatedUserId::parse(&recipient_did).map_err(FrontendError::from)?;
    let recipient_did = validated_recipient.as_str().to_string();
    let recipient_ed_pk = validated_recipient.public_key();
    let now_secs = sync_client::current_unix_timestamp();
    let clean_text = text.trim().to_string();
    let recipient_syncs = sanitize_untrusted_frontend_sync_descriptors(
        &recipient_syncs,
        humoco_market::MAX_CARD_DROPS,
    );

    let thread_id = uuid::Uuid::new_v4().to_string();
    let start = MessageThreadStart {
        thread_id: thread_id.clone(),
        context: context.clone().into(),
        text: clean_text.clone(),
        created_at: now_secs,
    };
    validate_message_thread_start(&start).map_err(FrontendError::from)?;

    let _post_guard = state.post_op_lock.lock().await;
    let dedup_key = thread_dedup_key(&context);
    let existing_thread_id = {
        let mut post_state = load_post_state_for_session(state, &session, pw)?;
        let baseline = post_state.clone();
        let matched = dedup_key.as_ref().and_then(|key| {
            post_state.message_threads.iter_mut().find(|t| {
                are_dids_equal(&t.counterparty_did, &recipient_did)
                    && thread_dedup_key(&t.context).as_deref() == Some(key.as_str())
            })
        });
        if let Some(existing) = matched {
            let tid = existing.thread_id.clone();
            if existing.reply_syncs.is_empty() && !recipient_syncs.is_empty() {
                existing.reply_syncs = recipient_syncs.clone();
                merge_and_save_post_state(state, &session, &baseline, &mut post_state, pw)?;
            }
            Some(tid)
        } else {
            None
        }
    };

    if let Some(existing_id) = existing_thread_id {
        return send_thread_reply_locked(state, &session, pw, existing_id, clean_text).await;
    }

    let msg_id = uuid::Uuid::new_v4().to_string();
    let mut post_state = load_post_state_for_session(state, &session, pw)?;
    if post_state.message_threads.len() >= MAX_STORED_THREADS {
        return Err(FrontendError::from(format!(
            "Maximum stored message threads ({}) reached",
            MAX_STORED_THREADS
        )));
    }
    let baseline = post_state.clone();
    let signing_ctx = load_post_signing_context_for_session(state, &session, pw)?;

    let container_bytes = seal_post_container_bytes(
        &signing_ctx.identity,
        &recipient_did,
        PayloadType::Generic(PAYLOAD_MESSAGE_THREAD_START_V1.to_string()),
        &start,
        "message thread start",
    )?;

    enqueue_post_envelope(
        &mut post_state,
        &signing_ctx.identity.user_id,
        &signing_ctx.sync_ctx.my_ed_sk,
        &recipient_did,
        recipient_ed_pk,
        msg_id.clone(),
        None,
        crate::state::OutboxMessageClass::Control,
        &signing_ctx.own_reply_syncs,
        container_bytes,
        now_secs,
    )?;
    let target_tag16 = post_state
        .outbox_entries
        .iter()
        .find(|e| e.msg_id == msg_id)
        .map(|e| e.entry.tag16);

    let flush_outcome = flush_post_slots_with_scope(
        state,
        &session,
        &mut post_state,
        Some(&recipient_did),
        &recipient_syncs,
        pw,
        FlushTargetScope::RecipientOnly,
    )
    .await;
    if !target_tag16.is_some_and(|t| flush_outcome.recipient_uploaded_tags.contains(&t)) {
        return Err(FrontendError::with_code(
            "error.post.recipientUnreachable",
            format!(
                "Recipient sync inbox unreachable for message thread. Errors: {:?}",
                flush_outcome.errors
            ),
        ));
    }

    if !recipient_syncs.is_empty() {
        state.with_session_required(
            &session,
            "Wallet session changed before saving thread recipient syncs",
            |service| {
                if let Err(e) = state.update_contact_from_card(
                    service,
                    &recipient_did,
                    &recipient_syncs,
                    None,
                    pw,
                ) {
                    warn!(
                        "Failed to save message thread recipient syncs on contact: {}",
                        e.message
                    );
                }
                Ok(())
            },
        )?;
    }

    let (counterparty_name, counterparty_picture_url, is_contact) =
        resolve_counterparty_info_for_session(state, &session, &recipient_did, pw);

    let thread = FrontendMessageThread {
        thread_id,
        context,
        counterparty_did: recipient_did.clone(),
        counterparty_name,
        counterparty_picture_url,
        is_contact,
        created_at: now_secs,
        updated_at: now_secs,
        unread: false,
        reply_syncs: recipient_syncs.clone(),
        messages: vec![FrontendThreadMessage {
            msg_id,
            sender: "me".to_string(),
            text: clean_text,
            created_at: now_secs,
        }],
    };
    post_state.message_threads.push(thread.clone());
    merge_and_save_post_state(state, &session, &baseline, &mut post_state, pw)?;

    let own_baseline = post_state.clone();
    let _own_outcome = flush_post_slots_with_scope(
        state,
        &session,
        &mut post_state,
        Some(&recipient_did),
        &recipient_syncs,
        pw,
        FlushTargetScope::OwnExcludingRecipient,
    )
    .await;
    if post_state.outbox_rotation_tick != own_baseline.outbox_rotation_tick {
        let _ = merge_and_save_post_state(state, &session, &own_baseline, &mut post_state, pw);
    }

    Ok(thread)
}

/// Appends a reply message to an existing asynchronous message thread.
pub async fn send_thread_reply_via_post_impl(
    thread_id: String,
    text: String,
    password: Option<String>,
    state: &AppState,
) -> Result<FrontendMessageThread, FrontendError> {
    let (session, resolved_pw) = state.authorize_and_begin_session_secret(
        crate::state::RequiredAccess::DailyPay,
        password.as_deref(),
    )?;
    let pw = resolved_pw.as_deref().map(String::as_str);
    let _post_guard = state.post_op_lock.lock().await;
    send_thread_reply_locked(state, &session, pw, thread_id, text).await
}

async fn send_thread_reply_locked(
    state: &AppState,
    session: &SessionToken,
    pw: Option<&str>,
    thread_id: String,
    text: String,
) -> Result<FrontendMessageThread, FrontendError> {
    let clean_text = text.trim().to_string();
    let now_secs = sync_client::current_unix_timestamp();
    let mut post_state = load_post_state_for_session(state, session, pw)?;
    let baseline = post_state.clone();

    let (thread_idx, counterparty_did, has_reply_syncs) = {
        let (idx, thread) = post_state
            .message_threads
            .iter()
            .enumerate()
            .find(|(_, t)| t.thread_id == thread_id)
            .ok_or_else(|| {
                FrontendError::from(format!("Message thread {} not found", thread_id))
            })?;

        if thread.messages.len() >= MAX_MESSAGES_PER_THREAD {
            return Err(FrontendError::from(format!(
                "Message thread reached maximum message limit ({})",
                MAX_MESSAGES_PER_THREAD
            )));
        }
        (
            idx,
            thread.counterparty_did.clone(),
            !thread.reply_syncs.is_empty(),
        )
    };

    if !has_reply_syncs {
        let discovered_syncs = lookup_counterparty_syncs(state, session, &counterparty_did, pw);
        if discovered_syncs.is_empty() {
            return Err(FrontendError::from(
                "Counterparty has no sync service configured for replies".to_string(),
            ));
        }
        post_state.message_threads[thread_idx].reply_syncs = discovered_syncs;
    }

    let msg_id = uuid::Uuid::new_v4().to_string();
    let reply_payload = MessageThreadReply {
        thread_id: thread_id.clone(),
        msg_id: msg_id.clone(),
        text: clean_text.clone(),
        created_at: now_secs,
    };
    validate_message_thread_reply(&reply_payload).map_err(FrontendError::from)?;

    let validated_counterparty =
        ValidatedUserId::parse(&counterparty_did).map_err(FrontendError::from)?;
    let counterparty_did = validated_counterparty.as_str().to_string();
    let recipient_ed_pk = validated_counterparty.public_key();

    let signing_ctx = load_post_signing_context_for_session(state, session, pw)?;

    let container_bytes = seal_post_container_bytes(
        &signing_ctx.identity,
        &counterparty_did,
        PayloadType::Generic(PAYLOAD_MESSAGE_THREAD_REPLY_V1.to_string()),
        &reply_payload,
        "message thread reply",
    )?;

    enqueue_post_envelope(
        &mut post_state,
        &signing_ctx.identity.user_id,
        &signing_ctx.sync_ctx.my_ed_sk,
        &counterparty_did,
        recipient_ed_pk,
        msg_id.clone(),
        None,
        crate::state::OutboxMessageClass::Control,
        &signing_ctx.own_reply_syncs,
        container_bytes,
        now_secs,
    )?;
    let target_tag16 = post_state
        .outbox_entries
        .iter()
        .find(|e| e.msg_id == msg_id)
        .map(|e| e.entry.tag16);

    let flush_outcome = flush_post_slots_with_scope(
        state,
        session,
        &mut post_state,
        None,
        &[],
        pw,
        FlushTargetScope::RecipientOnly,
    )
    .await;
    if !target_tag16.is_some_and(|t| flush_outcome.recipient_uploaded_tags.contains(&t)) {
        return Err(FrontendError::with_code(
            "error.post.recipientUnreachable",
            format!(
                "Recipient sync inbox unreachable for thread reply. Errors: {:?}",
                flush_outcome.errors
            ),
        ));
    }

    let thread = &mut post_state.message_threads[thread_idx];
    thread.messages.push(FrontendThreadMessage {
        msg_id,
        sender: "me".to_string(),
        text: clean_text,
        created_at: now_secs,
    });
    thread.updated_at = now_secs;
    thread.unread = false;

    let mut updated_thread = thread.clone();
    merge_and_save_post_state(state, session, &baseline, &mut post_state, pw)?;
    let _ = state.with_session(session, |service| {
        let _ = state.reconcile_app_notices_with_post_state(service, &post_state, pw);
        Ok(())
    });

    let own_baseline = post_state.clone();
    let _own_outcome = flush_post_slots_with_scope(
        state,
        session,
        &mut post_state,
        None,
        &[],
        pw,
        FlushTargetScope::OwnExcludingRecipient,
    )
    .await;
    if post_state.outbox_rotation_tick != own_baseline.outbox_rotation_tick {
        let _ = merge_and_save_post_state(state, session, &own_baseline, &mut post_state, pw);
    }

    let (name, pic, is_contact) =
        resolve_counterparty_info_for_session(state, session, &updated_thread.counterparty_did, pw);
    updated_thread.counterparty_name = name;
    updated_thread.counterparty_picture_url = pic;
    updated_thread.is_contact = is_contact;

    Ok(updated_thread)
}

/// Sends a 1:1 PoST payment request (`PAYLOAD_PAYMENT_REQUEST_V1`) carrying optional ManualGeo
/// regions (`[]` when `include_geo == false` or own `geo` is empty) and an optional ephemeral
/// `SyncScope::OwnListOnly` WoT list (strictly 0 third-party lists).
#[allow(clippy::too_many_arguments)]
pub async fn send_payment_request_via_post_impl(
    recipient_did: String,
    standard_uuid: Option<String>,
    standard_name: Option<String>,
    unit: Option<String>,
    amount: Option<String>,
    note: Option<String>,
    is_test: Option<bool>,
    include_geo: bool,
    include_own_wot_list: bool,
    recipient_syncs: Vec<FrontendSyncDescriptor>,
    password: Option<String>,
    state: &AppState,
) -> Result<FrontendPostDepositResult, FrontendError> {
    let (session, resolved_pw) = state.authorize_and_begin_session_secret(
        crate::state::RequiredAccess::DailyPay,
        password.as_deref(),
    )?;
    let pw = resolved_pw.as_deref().map(String::as_str);
    let validated_recipient =
        ValidatedUserId::parse(&recipient_did).map_err(FrontendError::from)?;
    let recipient_did = validated_recipient.as_str().to_string();
    let recipient_ed_pk = validated_recipient.public_key();
    let now_secs = sync_client::current_unix_timestamp();

    let mut clean_syncs = sanitize_untrusted_frontend_sync_descriptors(
        &recipient_syncs,
        humoco_market::MAX_CARD_DROPS,
    );
    if clean_syncs.is_empty() {
        clean_syncs = lookup_counterparty_syncs(state, &session, &recipient_did, pw);
    }

    let _post_guard = state.post_op_lock.lock().await;
    let mut post_state = load_post_state_for_session(state, &session, pw)?;
    let baseline = post_state.clone();
    let signing_ctx = load_post_signing_context_for_session(state, &session, pw)?;

    let (sender_name, sender_geo, own_wot_list_sd_jwt) = state.with_session_required(
        &session,
        "Wallet session changed while preparing payment request",
        |service| {
            let (name_opt, wallet_geo) = service
                .with_wallet(|w| {
                    let first = w.profile.first_name.as_deref().unwrap_or("").trim();
                    let last = w.profile.last_name.as_deref().unwrap_or("").trim();
                    let full = format!("{} {}", first, last).trim().to_string();
                    let resolved_name = if !full.is_empty() {
                        Some(full)
                    } else {
                        w.profile
                            .organization
                            .as_deref()
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(str::to_string)
                    };
                    (resolved_name, w.profile.geo.clone())
                })
                .map_err(FrontendError::from)?;

            let geo_to_send = if include_geo {
                let mut valid = Vec::new();
                for raw in wallet_geo {
                    let g = raw.trim().to_string();
                    if human_money_core::services::geo::is_valid_geo_entry(&g)
                        && !valid.contains(&g)
                        && valid.len() < human_money_core::services::geo::MAX_GEO_ENTRIES
                    {
                        valid.push(g);
                    }
                }
                valid
            } else {
                Vec::new()
            };

            let wot_jwt = if include_own_wot_list {
                let mut reg = state
                    .get_or_load_wot_register(service, pw)
                    .map_err(FrontendError::from)?;
                if reg.own_list_dirty || reg.own_signed_list.is_none() {
                    state
                        .ensure_wot_list_signed(service, &mut reg)
                        .map_err(FrontendError::from)?;
                    state
                        .save_wot_register(service, &reg, pw)
                        .map_err(FrontendError::from)?;
                }
                let (pkg, _rcpt) = reg
                    .prepare_sync_package(
                        None,
                        Some(humoco_market::MAX_PAYMENT_REQUEST_WOT_JWT_BYTES),
                        true,
                        humoco_wot::SyncScope::OwnListOnly,
                    )
                    .map_err(FrontendError::from)?;
                debug_assert!(
                    pkg.lists.len() <= 1,
                    "OwnListOnly must never export third-party lists"
                );
                pkg.lists.into_iter().next()
            } else {
                None
            };

            Ok((name_opt, geo_to_send, wot_jwt))
        },
    )?;

    let request_id = uuid::Uuid::new_v4().to_string();
    let msg_id = uuid::Uuid::new_v4().to_string();
    let trim_opt = |o: Option<String>| o.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    let payload = humoco_market::PaymentRequestPostPayload {
        request_id,
        to: signing_ctx.identity.user_id.clone(),
        name: sender_name,
        standard_uuid: trim_opt(standard_uuid),
        standard_name: trim_opt(standard_name),
        unit: trim_opt(unit),
        amount: trim_opt(amount).map(|a| a.replace(',', ".")),
        note: trim_opt(note),
        is_test,
        geo: sender_geo,
        own_wot_list_sd_jwt,
    };
    humoco_market::validate_payment_request_post_payload(&payload).map_err(FrontendError::from)?;

    let container_bytes = seal_post_container_bytes(
        &signing_ctx.identity,
        &recipient_did,
        PayloadType::Generic(humoco_market::PAYLOAD_PAYMENT_REQUEST_V1.to_string()),
        &payload,
        "payment request",
    )?;

    enqueue_post_envelope(
        &mut post_state,
        &signing_ctx.identity.user_id,
        &signing_ctx.sync_ctx.my_ed_sk,
        &recipient_did,
        recipient_ed_pk,
        msg_id.clone(),
        None,
        crate::state::OutboxMessageClass::Control,
        &signing_ctx.own_reply_syncs,
        container_bytes,
        now_secs,
    )?;

    let target_tag16 = post_state
        .outbox_entries
        .iter()
        .find(|e| e.msg_id == msg_id)
        .map(|e| e.entry.tag16);

    merge_and_save_post_state(state, &session, &baseline, &mut post_state, pw)?;

    let post_flush_baseline = post_state.clone();
    let flush_outcome = flush_post_slots_with_scope(
        state,
        &session,
        &mut post_state,
        Some(&recipient_did),
        &clean_syncs,
        pw,
        FlushTargetScope::All,
    )
    .await;

    if post_state != post_flush_baseline {
        let _ =
            merge_and_save_post_state(state, &session, &post_flush_baseline, &mut post_state, pw);
    }

    let recipient_deposited = usize::from(
        target_tag16.is_some_and(|t| flush_outcome.recipient_uploaded_tags.contains(&t)),
    );
    Ok(FrontendPostDepositResult {
        deposited_to: flush_outcome.deposited_to,
        recipient_deposited_to: recipient_deposited,
        msg_id,
        deferred_count: flush_outcome.deferred_count,
        queued_for_next_flush: recipient_deposited == 0,
        errors: flush_outcome.errors,
    })
}

#[cfg(test)]
mod unit_tests {
    use super::verify_outgoing_post_container;
    use human_money_core::models::secure_container::PayloadType;

    #[test]
    fn verify_outgoing_post_container_preserves_unsupported_future_format() {
        let future_json = br#"{"schema_version":2,"protected":"e30","recipients":[],"iv":"AA","ciphertext":"AA","tag":"AA","signature":"AA","et":"asymmetric","i":"id","c":{"Generic":"post"}}"#;
        let err = verify_outgoing_post_container(
            future_json,
            PayloadType::Generic("post".to_string()),
            "did:key:z6MkhaXgBZDvotDkL5257faiztiGiC2QtKLGpbnnEGta2doK",
            "test-post",
        )
        .unwrap_err();
        assert_eq!(err.code, "error.storage.unsupportedFutureFormat");
        assert_eq!(
            err.details.get("component").map(String::as_str),
            Some("secure_container")
        );
        assert_eq!(err.details.get("found").map(String::as_str), Some("2"));
        assert_eq!(
            err.details.get("maxSupported").map(String::as_str),
            Some("1")
        );

        let corrupt_err = verify_outgoing_post_container(
            b"{not-valid-json",
            PayloadType::Generic("post".to_string()),
            "did:key:z6MkhaXgBZDvotDkL5257faiztiGiC2QtKLGpbnnEGta2doK",
            "test-post",
        )
        .unwrap_err();
        assert_ne!(corrupt_err.code, "error.storage.unsupportedFutureFormat");
    }

    #[test]
    fn p1_sync_error_to_deposit_code_maps_all_variants_without_raw_english_text() {
        use super::sync_error_to_deposit_code;
        use crate::sync_client::SyncClientError;

        assert_eq!(
            sync_error_to_deposit_code(&SyncClientError::Transport("dns fail".into())),
            "error.sync.unreachable"
        );
        assert_eq!(
            sync_error_to_deposit_code(&SyncClientError::HttpStatus {
                status: 403,
                retry_after_secs: None,
                context: String::new(),
                snippet: String::new(),
            }),
            "error.sync.unauthorized"
        );
        assert_eq!(
            sync_error_to_deposit_code(&SyncClientError::HttpStatus {
                status: 412,
                retry_after_secs: None,
                context: String::new(),
                snippet: String::new(),
            }),
            "error.sync.conflict"
        );
        assert_eq!(
            sync_error_to_deposit_code(&SyncClientError::RateLimited {
                status: 429,
                retry_after_secs: 30,
                context: String::new(),
                snippet: String::new(),
            }),
            "error.sync.rateLimitedDeposit"
        );
        assert_eq!(
            sync_error_to_deposit_code(&SyncClientError::HttpStatus {
                status: 503,
                retry_after_secs: None,
                context: String::new(),
                snippet: String::new(),
            }),
            "error.sync.unreachable"
        );
    }
}
