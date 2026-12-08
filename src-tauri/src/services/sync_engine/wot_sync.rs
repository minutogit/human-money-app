use std::collections::{BTreeSet, HashSet};

use base64::Engine as _;
use ed25519_dalek::{Signature, Signer, SigningKey};
use human_money_core::models::conflict::TrustStatus;
use sha2::{Digest, Sha256};

use crate::models::{
    FrontendAddressBook, FrontendError, FrontendSyncDescriptor, FrontendTrustChangeImpact,
};
use crate::services::common::{
    are_dids_equal, normalize_sync_url, DropChannelSigner, SyncIdentityContext,
};
use crate::session::SessionToken;
use crate::settings::{SecurityPolicy, UiPreferences, SYNC_WOT_MAX_BYTES};
use crate::state::{
    canonicalize_did, load_store_or_default, AppState, StoredSyncState, STORE_ADDRESS_BOOK,
};
use crate::sync_client::{self, PutSlotOutcome};

use super::channel_reader::{
    channel_max_bytes_key, collect_upload_targets_for_channel, ensure_cached_channel_max_bytes,
    own_wot_etag_key,
};

pub(crate) const WOT_SELF_SYNC_KIND: &str = "hmc_wot_self_sync_v1";
const WOT_SELF_SYNC_KIND_PREFIX: &str = "hmc_wot_self_sync_v";
const WOT_SELF_SYNC_SIG_DOMAIN: &[u8] = b"HUMOCO-WOT-SELF-SYNC-V1\n";
const WOT_SELF_SYNC_MAX_FUTURE_SKEW_SECS: u64 = 300;

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct WotSelfSyncSnapshot {
    #[serde(default)]
    pub own_contacts: std::collections::BTreeMap<String, humoco_wot::OwnTrustEntry>,
    #[serde(default)]
    pub tombstones: std::collections::BTreeMap<String, u64>,
    pub own_list_max_hops: u8,
    #[serde(default)]
    pub max_hops_updated_at: u64,
}

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct SignedWotSelfSyncWire {
    pub kind: String,
    pub signer_did: String,
    pub signed_at: u64,
    pub payload_b64: String,
    pub sig_hex: String,
}

#[derive(Debug, Clone)]
pub(crate) struct VerifiedWotSelfSnapshot {
    snapshot: WotSelfSyncSnapshot,
}

impl VerifiedWotSelfSnapshot {
    pub(crate) fn snapshot(&self) -> &WotSelfSyncSnapshot {
        &self.snapshot
    }
}

pub(crate) enum WotSelfDecodeOutcome {
    Verified(VerifiedWotSelfSnapshot),
    UnsupportedFutureFormat { kind: String },
    CorruptOrLegacy(String),
    NotSelfSnapshot,
}

fn wot_self_sync_signing_bytes(signer_did: &str, signed_at: u64, payload_bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(
        WOT_SELF_SYNC_SIG_DOMAIN.len() + 8 + signer_did.len() + 8 + 8 + payload_bytes.len(),
    );
    out.extend_from_slice(WOT_SELF_SYNC_SIG_DOMAIN);
    out.extend_from_slice(&(signer_did.len() as u64).to_be_bytes());
    out.extend_from_slice(signer_did.as_bytes());
    out.extend_from_slice(&signed_at.to_be_bytes());
    out.extend_from_slice(&(payload_bytes.len() as u64).to_be_bytes());
    out.extend_from_slice(payload_bytes);
    out
}

fn self_snapshot_payload_fingerprint(payload_bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"self_v1:");
    hasher.update(payload_bytes);
    hex::encode(hasher.finalize())
}

pub(crate) fn encode_signed_wot_self_snapshot(
    snapshot: &WotSelfSyncSnapshot,
    signer_did: &str,
    signer_sk: &SigningKey,
    signed_at: u64,
) -> Result<(Vec<u8>, String), String> {
    let canonical_did = canonicalize_did(signer_did).map_err(|e| e.to_string())?;
    let vk = human_money_core::crypto::get_pubkey_from_user_id(&canonical_did)
        .map_err(|e| e.to_string())?;
    if vk != signer_sk.verifying_key() {
        return Err("Signer key does not match canonical self DID".to_string());
    }
    let payload_bytes = serde_json::to_vec(snapshot).map_err(|e| e.to_string())?;
    let fp = self_snapshot_payload_fingerprint(&payload_bytes);
    let msg = wot_self_sync_signing_bytes(&canonical_did, signed_at, &payload_bytes);
    let sig = signer_sk.sign(&msg);
    let wire = SignedWotSelfSyncWire {
        kind: WOT_SELF_SYNC_KIND.to_string(),
        signer_did: canonical_did,
        signed_at,
        payload_b64: base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(&payload_bytes),
        sig_hex: hex::encode(sig.to_bytes()),
    };
    let wire_bytes = serde_json::to_vec(&wire).map_err(|e| e.to_string())?;
    Ok((wire_bytes, fp))
}

pub(crate) fn try_decode_verified_wot_self_snapshot(
    bytes: &[u8],
    expected_self_did: &str,
    now_secs: u64,
) -> WotSelfDecodeOutcome {
    let Ok(expected_canonical) = canonicalize_did(expected_self_did) else {
        return WotSelfDecodeOutcome::CorruptOrLegacy("Invalid expected self DID".to_string());
    };
    let Ok(val) = serde_json::from_slice::<serde_json::Value>(bytes) else {
        return WotSelfDecodeOutcome::CorruptOrLegacy("Non-JSON own wot slot payload".to_string());
    };
    let Some(obj) = val.as_object() else {
        return WotSelfDecodeOutcome::CorruptOrLegacy(
            "Non-object own wot slot payload".to_string(),
        );
    };
    let Some(kind) = obj.get("kind").and_then(|v| v.as_str()) else {
        if serde_json::from_slice::<humoco_wot::WotSyncPackage>(bytes).is_ok() {
            return WotSelfDecodeOutcome::NotSelfSnapshot;
        }
        return WotSelfDecodeOutcome::CorruptOrLegacy(
            "Unknown JSON payload in own wot slot without kind".to_string(),
        );
    };
    if let Some(ver_str) = kind.strip_prefix(WOT_SELF_SYNC_KIND_PREFIX) {
        if let Ok(ver) = ver_str.parse::<u32>() {
            if ver > 1 {
                return WotSelfDecodeOutcome::UnsupportedFutureFormat {
                    kind: kind.to_string(),
                };
            }
        }
    }
    if kind != WOT_SELF_SYNC_KIND {
        return WotSelfDecodeOutcome::CorruptOrLegacy(format!(
            "Unsupported wot self-sync kind '{}'",
            kind
        ));
    }
    let Ok(wire) = serde_json::from_slice::<SignedWotSelfSyncWire>(bytes) else {
        return WotSelfDecodeOutcome::CorruptOrLegacy(
            "Legacy unsigned or malformed v1 wot self-sync snapshot".to_string(),
        );
    };
    if wire.kind != WOT_SELF_SYNC_KIND {
        return WotSelfDecodeOutcome::CorruptOrLegacy("Mismatched wot self-sync kind".to_string());
    }
    let Ok(wire_canonical) = canonicalize_did(&wire.signer_did) else {
        return WotSelfDecodeOutcome::CorruptOrLegacy(
            "Invalid signer DID in wot self-sync".to_string(),
        );
    };
    if wire.signer_did != wire_canonical || !are_dids_equal(&wire_canonical, &expected_canonical) {
        return WotSelfDecodeOutcome::CorruptOrLegacy(
            "Signer DID does not match local self DID".to_string(),
        );
    }
    if wire.signed_at == 0
        || wire.signed_at > now_secs.saturating_add(WOT_SELF_SYNC_MAX_FUTURE_SKEW_SECS)
    {
        return WotSelfDecodeOutcome::CorruptOrLegacy(format!(
            "Wot self-sync timestamp {} out of range (now={})",
            wire.signed_at, now_secs
        ));
    }
    if wire.sig_hex.len() != 128
        || !wire
            .sig_hex
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    {
        return WotSelfDecodeOutcome::CorruptOrLegacy(
            "Malformed hex signature in wot self-sync".to_string(),
        );
    }
    let mut sig_bytes = [0u8; 64];
    if hex::decode_to_slice(&wire.sig_hex, &mut sig_bytes).is_err() {
        return WotSelfDecodeOutcome::CorruptOrLegacy(
            "Invalid hex signature in wot self-sync".to_string(),
        );
    }
    let Ok(vk) = human_money_core::crypto::get_pubkey_from_user_id(&expected_canonical) else {
        return WotSelfDecodeOutcome::CorruptOrLegacy(
            "Failed to extract self verifying key".to_string(),
        );
    };
    if vk.is_weak() {
        return WotSelfDecodeOutcome::CorruptOrLegacy("Weak self verifying key".to_string());
    }
    let Ok(payload_bytes) =
        base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(&wire.payload_b64)
    else {
        return WotSelfDecodeOutcome::CorruptOrLegacy(
            "Invalid base64 payload in wot self-sync".to_string(),
        );
    };
    let msg = wot_self_sync_signing_bytes(&wire.signer_did, wire.signed_at, &payload_bytes);
    let sig = Signature::from_bytes(&sig_bytes);
    if vk.verify_strict(&msg, &sig).is_err() {
        return WotSelfDecodeOutcome::CorruptOrLegacy(
            "Invalid Ed25519 signature in wot self-sync".to_string(),
        );
    }
    let Ok(snapshot) = serde_json::from_slice::<WotSelfSyncSnapshot>(&payload_bytes) else {
        return WotSelfDecodeOutcome::CorruptOrLegacy(
            "Malformed inner snapshot JSON in wot self-sync".to_string(),
        );
    };
    WotSelfDecodeOutcome::Verified(VerifiedWotSelfSnapshot { snapshot })
}

pub(crate) fn merge_remote_wot_self_snapshot(
    reg: &mut humoco_wot::TrustRegister,
    sync_state: &mut StoredSyncState,
    verified: &VerifiedWotSelfSnapshot,
) -> bool {
    let snapshot = verified.snapshot();
    let mut changed = false;

    let local_max_hops_ts = reg.own_signed_list.as_ref().map(|l| l.iat).unwrap_or(0);
    if (1..=3).contains(&snapshot.own_list_max_hops)
        && snapshot.max_hops_updated_at > local_max_hops_ts
        && snapshot.own_list_max_hops != reg.policy.own_list_max_hops
    {
        reg.policy.own_list_max_hops = snapshot.own_list_max_hops;
        reg.own_list_dirty = true;
        changed = true;
    }

    let mut target_dids: BTreeSet<String> = BTreeSet::new();
    for raw in snapshot
        .own_contacts
        .keys()
        .chain(snapshot.tombstones.keys())
    {
        if let Ok(can) = canonicalize_did(raw) {
            if can != reg.self_did {
                target_dids.insert(can);
            }
        }
    }

    for can_did in target_dids {
        let mut remote_entry: Option<(u64, u8, u8)> = None;
        for (raw, entry) in &snapshot.own_contacts {
            if canonicalize_did(raw).ok().as_deref() == Some(can_did.as_str()) && entry.level <= 3 {
                let clean_hops = if entry.level == 0 {
                    0
                } else {
                    entry.desired_hops.clamp(1, 3)
                };
                let take = match remote_entry {
                    None => true,
                    Some((pts, plvl, phops)) => {
                        entry.updated_at > pts
                            || (entry.updated_at == pts
                                && (entry.level, clean_hops) > (plvl, phops))
                    }
                };
                if take {
                    remote_entry = Some((entry.updated_at, entry.level, clean_hops));
                }
            }
        }
        let mut remote_tomb_ts: Option<u64> = None;
        for (raw, &ts) in &snapshot.tombstones {
            if canonicalize_did(raw).ok().as_deref() == Some(can_did.as_str()) {
                remote_tomb_ts = Some(remote_tomb_ts.map_or(ts, |prev| prev.max(ts)));
            }
        }

        // Resolve remote state (tombstone wins equal-timestamp tie against active entry)
        let remote_is_tomb = match (remote_tomb_ts, remote_entry) {
            (Some(tts), Some((ets, _, _))) => tts >= ets,
            (Some(_), None) => true,
            _ => false,
        };
        let remote_ts = if remote_is_tomb {
            remote_tomb_ts.unwrap_or(0)
        } else {
            remote_entry.map(|(ets, _, _)| ets).unwrap_or(0)
        };

        let local_entry = reg.own_contacts.get(&can_did).cloned();
        let local_tomb_ts = sync_state.wot_self_tombstones.get(&can_did).copied();
        let local_is_tomb = match (local_tomb_ts, &local_entry) {
            (Some(tts), Some(le)) => tts >= le.updated_at,
            (Some(_), None) => true,
            _ => false,
        };
        let local_ts = if local_is_tomb {
            local_tomb_ts.unwrap_or(0)
        } else {
            local_entry.as_ref().map(|e| e.updated_at).unwrap_or(0)
        };

        let remote_wins = if remote_ts != local_ts {
            remote_ts > local_ts
        } else if remote_is_tomb != local_is_tomb {
            remote_is_tomb
        } else if !remote_is_tomb {
            match (remote_entry, &local_entry) {
                (Some((_, rl, rh)), Some(le)) => (rl, rh) > (le.level, le.desired_hops),
                (Some(_), None) => true,
                _ => false,
            }
        } else {
            false
        };

        if !remote_wins {
            continue;
        }

        if remote_is_tomb {
            if reg.own_contacts.remove(&can_did).is_some() {
                reg.own_list_dirty = true;
                reg.invalidate_graph_cache();
                reg.prune_unreachable_lists();
                changed = true;
            }
            let prev = sync_state.wot_self_tombstones.get(&can_did).copied();
            if prev.is_none_or(|p| remote_ts > p) {
                sync_state.record_wot_self_tombstone(can_did, remote_ts);
            }
        } else if let Some((ets, lvl, hops)) = remote_entry {
            let needs_update = local_entry.as_ref().is_none_or(|le| {
                le.level != lvl || le.desired_hops != hops || le.updated_at != ets
            });
            if needs_update && reg.set_contact_trust(&can_did, lvl, hops, ets).is_ok() {
                changed = true;
            }
            sync_state.clear_wot_self_tombstone(&can_did);
        }
    }

    changed
}

#[derive(Default)]
pub(crate) struct WotSyncUploadOutcome {
    pub committed_receipts: Vec<humoco_wot::DropSyncReceipt>,
    pub cleared_drop_urls: Vec<String>,
    pub merged_self_snapshots: Vec<VerifiedWotSelfSnapshot>,
}

struct WotUploadContext {
    reg_opt: Option<humoco_wot::TrustRegister>,
    zero_book_dids: Vec<String>,
    offenders: HashSet<String>,
}

struct WotTombstoneBundle {
    pkg_bytes: Option<Vec<u8>>,
    fingerprint: Option<String>,
    reader_vks: Vec<ed25519_dalek::VerifyingKey>,
}

pub(crate) fn import_decrypted_wot_package(
    pkg: &humoco_wot::WotSyncPackage,
    read_url: &str,
    now_secs: u64,
    reg: &mut humoco_wot::TrustRegister,
    errors: &mut Vec<String>,
) -> usize {
    match reg.import_sync_package(pkg, None, now_secs) {
        Ok(stats) => stats.accepted_total() + stats.merged,
        Err(e) => {
            errors.push(format!(
                "Failed to import wot package from {}: {}",
                read_url, e
            ));
            0
        }
    }
}

fn load_wot_upload_context(
    state: &AppState,
    session: &SessionToken,
    ui_prefs: &UiPreferences,
    wot_upload_targets: &[humoco_market::DropDescriptor],
    password: Option<&str>,
) -> Result<WotUploadContext, FrontendError> {
    if !ui_prefs.wot_share_via_sync && wot_upload_targets.is_empty() {
        return Ok(WotUploadContext {
            reg_opt: None,
            zero_book_dids: Vec::new(),
            offenders: HashSet::new(),
        });
    }

    state.with_session_required(
        session,
        "Wallet session changed during WoT upload preparation",
        |service| {
            let reg_opt = Some(
                state
                    .get_or_load_wot_register(service, password)
                    .map_err(FrontendError::from)?,
            );
            let address_book: FrontendAddressBook =
                load_store_or_default(service, STORE_ADDRESS_BOOK, password)
                    .map_err(FrontendError::from)?;

            let zero_book_dids: Vec<String> = address_book
                .contacts
                .values()
                .filter(|c| c.trust_level.unwrap_or(0) == 0)
                .filter_map(|c| canonicalize_did(&c.did).ok())
                .collect();

            let offenders: HashSet<String> = if ui_prefs.wot_share_via_sync {
                if let Some(ref r) = reg_opt {
                    let mut candidate_dids: HashSet<String> =
                        r.own_contacts.keys().cloned().collect();
                    for d in &zero_book_dids {
                        candidate_dids.insert(d.clone());
                    }
                    for did in r.get_or_build_graph_cache().did_to_id.keys() {
                        candidate_dids.insert(did.clone());
                    }
                    candidate_dids
                        .into_iter()
                        .filter(|did| {
                            service
                                .with_wallet(|w| {
                                    matches!(w.check_reputation(did), TrustStatus::KnownOffender(_))
                                })
                                .unwrap_or(false)
                        })
                        .collect()
                } else {
                    HashSet::new()
                }
            } else {
                HashSet::new()
            };

            Ok(WotUploadContext {
                reg_opt,
                zero_book_dids,
                offenders,
            })
        },
    )
}

fn build_wot_tombstone_bundle(
    reg: &mut humoco_wot::TrustRegister,
    zero_book_dids: &[String],
    filtered_dids: &HashSet<&str>,
    is_offender_set: &HashSet<String>,
    now_secs: u64,
) -> WotTombstoneBundle {
    let mut direct_tomb_dids: BTreeSet<String> = BTreeSet::new();
    for (did, entry) in &reg.own_contacts {
        if entry.level == 0
            && !filtered_dids.contains(did.as_str())
            && !is_offender_set.contains(did)
        {
            direct_tomb_dids.insert(did.clone());
        }
    }
    for did in zero_book_dids {
        if did != &reg.self_did
            && !filtered_dids.contains(did.as_str())
            && !is_offender_set.contains(did)
        {
            direct_tomb_dids.insert(did.clone());
        }
    }

    let mut graph_tomb_dids: BTreeSet<String> = BTreeSet::new();
    if reg.own_signed_list.is_some() {
        let own_list = reg.own_signed_list.clone().unwrap();
        let eff_shrink = if reg.shrink_until > now_secs {
            reg.shrink_hops.min(3)
        } else {
            0
        };
        let tomb_max_hops = eff_shrink.max(own_list.max_hops.min(3));
        if tomb_max_hops >= 1 {
            let self_did = reg.self_did.clone();
            let graph = reg.get_or_build_graph_cache();
            let distances = graph.shortest_distances_from_self();
            for (did, &id) in &graph.did_to_id {
                if did == &self_did
                    || filtered_dids.contains(did.as_str())
                    || is_offender_set.contains(did)
                    || direct_tomb_dids.contains(did)
                {
                    continue;
                }
                if distances
                    .get(&id)
                    .is_some_and(|&dist| (1..=tomb_max_hops).contains(&dist))
                {
                    graph_tomb_dids.insert(did.clone());
                }
            }
        }
    }

    let mut tombstone_dids: Vec<String> = direct_tomb_dids.into_iter().collect();
    tombstone_dids.extend(graph_tomb_dids);
    tombstone_dids.truncate(humoco_market::MAX_SLOT_RECIPIENTS);

    let mut reader_vks: Vec<ed25519_dalek::VerifyingKey> = Vec::with_capacity(tombstone_dids.len());
    for did in &tombstone_dids {
        if let Ok(vk) = human_money_core::crypto::get_pubkey_from_user_id(did) {
            reader_vks.push(vk);
        }
    }

    let (pkg_bytes, fingerprint) = if !reader_vks.is_empty() {
        if let Some(ref own_list) = reg.own_signed_list {
            let pkg = humoco_wot::WotSyncPackage {
                format_version: 1,
                lists: vec![format!("{}~", own_list.jws_compact)],
            };
            match serde_json::to_vec(&pkg) {
                Ok(bytes) => {
                    let mut hasher = Sha256::new();
                    hasher.update(own_list.jws_compact.as_bytes());
                    for d in &tombstone_dids {
                        hasher.update(b"\0");
                        hasher.update(d.as_bytes());
                    }
                    (Some(bytes), Some(hex::encode(hasher.finalize())))
                }
                Err(_) => (None, None),
            }
        } else {
            (None, None)
        }
    } else {
        (None, None)
    };

    WotTombstoneBundle {
        pkg_bytes,
        fingerprint,
        reader_vks,
    }
}

fn self_snapshot_fp_key(norm_write_url: &str) -> String {
    format!("self::{}", norm_write_url)
}

fn build_wot_self_snapshot_bytes(
    reg: &humoco_wot::TrustRegister,
    sync_state: &StoredSyncState,
    id_ctx: &SyncIdentityContext,
    now_secs: u64,
) -> Option<(VerifiedWotSelfSnapshot, Vec<u8>, String)> {
    let snapshot = WotSelfSyncSnapshot {
        own_contacts: reg.own_contacts.clone(),
        tombstones: sync_state.wot_self_tombstones.clone(),
        own_list_max_hops: reg.policy.own_list_max_hops,
        max_hops_updated_at: reg.own_signed_list.as_ref().map(|l| l.iat).unwrap_or(0),
    };
    let (bytes, fp) =
        encode_signed_wot_self_snapshot(&snapshot, &id_ctx.my_did, &id_ctx.my_ed_sk, now_secs)
            .ok()?;
    Some((VerifiedWotSelfSnapshot { snapshot }, bytes, fp))
}

async fn pull_and_merge_wot_self_on_412(
    ctx: &mut WotUploadState<'_>,
    reg: &mut humoco_wot::TrustRegister,
    drop_desc: &humoco_market::DropDescriptor,
    norm_write_url: &str,
) -> bool {
    let Ok(slot_pk) = DropChannelSigner::from_identity(ctx.id_ctx, drop_desc).derive_slot_pubkey()
    else {
        return false;
    };
    let own_wot_key = own_wot_etag_key(&drop_desc.read_url, &slot_pk);
    match sync_client::get_slot(ctx.client, &drop_desc.read_url, &slot_pk, "wot", None).await {
        Ok(sync_client::SlotFetchResult::Modified { bytes, etag }) => {
            let content_etag = sync_client::slot_content_etag(&bytes);
            let my_x_sk = human_money_core::crypto::ed25519_sk_to_x25519_sk(&ctx.id_ctx.my_ed_sk);
            let payloads = match humoco_market::open_all_multi_class_slot_blobs(&bytes, &my_x_sk) {
                Ok(p) => p,
                Err(humoco_market::MarketError::UnsupportedFutureFormat {
                    component,
                    found,
                    max_supported,
                }) => {
                    ctx.errors.push(format!(
                        "Own wot slot on {} uses unsupported future format {} v{} (max supported v{})",
                        drop_desc.write_url, component, found, max_supported
                    ));
                    ctx.future_format_blocked_urls
                        .insert(norm_write_url.to_string());
                    return false;
                }
                Err(e) => {
                    log::warn!(
                        "Overwriting unreadable own wot slot on {} with CAS retry: {}",
                        drop_desc.write_url,
                        e
                    );
                    ctx.sync_state
                        .wot_slot_etags_by_write_url
                        .insert(norm_write_url.to_string(), content_etag);
                    if let Some(et) = etag {
                        ctx.sync_state.slot_etags.insert(own_wot_key, et);
                    } else {
                        ctx.sync_state.slot_etags.remove(&own_wot_key);
                    }
                    return true;
                }
            };
            let mut merged_any = false;
            for payload in payloads {
                match try_decode_verified_wot_self_snapshot(
                    &payload,
                    &ctx.id_ctx.my_did,
                    ctx.now_secs,
                ) {
                    WotSelfDecodeOutcome::Verified(snap) => {
                        if merge_remote_wot_self_snapshot(reg, ctx.sync_state, &snap) {
                            merged_any = true;
                        }
                        ctx.merged_self_snapshots.push(snap);
                    }
                    WotSelfDecodeOutcome::UnsupportedFutureFormat { kind } => {
                        ctx.errors.push(format!(
                            "Own wot slot on {} uses unsupported future self-sync format '{}'",
                            drop_desc.write_url, kind
                        ));
                        ctx.future_format_blocked_urls
                            .insert(norm_write_url.to_string());
                        return false;
                    }
                    WotSelfDecodeOutcome::CorruptOrLegacy(reason) => {
                        log::warn!(
                            "Ignoring own wot self-sync payload on {} (will overwrite with CAS): {}",
                            drop_desc.write_url,
                            reason
                        );
                    }
                    WotSelfDecodeOutcome::NotSelfSnapshot => {}
                }
            }
            ctx.sync_state
                .wot_slot_etags_by_write_url
                .insert(norm_write_url.to_string(), content_etag);
            if let Some(et) = etag {
                ctx.sync_state.slot_etags.insert(own_wot_key, et);
            } else {
                ctx.sync_state.slot_etags.remove(&own_wot_key);
            }
            if merged_any && reg.own_list_dirty {
                let _ = ctx.state.with_session(ctx.session, |service| {
                    ctx.state
                        .ensure_wot_list_signed(service, reg)
                        .map_err(FrontendError::from)
                });
            }
            true
        }
        Ok(sync_client::SlotFetchResult::NotFound) => {
            ctx.sync_state
                .wot_slot_etags_by_write_url
                .remove(norm_write_url);
            ctx.sync_state.slot_etags.remove(&own_wot_key);
            true
        }
        Ok(sync_client::SlotFetchResult::NotModified) => false,
        Err(_) => false,
    }
}

struct WotUploadState<'a> {
    client: &'a reqwest::Client,
    state: &'a AppState,
    session: &'a SessionToken,
    id_ctx: &'a SyncIdentityContext,
    now_secs: u64,
    force_upload: bool,
    sync_state: &'a mut StoredSyncState,
    uploaded_to: &'a mut usize,
    errors: &'a mut super::SyncErrorTracker,
    committed_receipts: Vec<humoco_wot::DropSyncReceipt>,
    cleared_drop_urls: Vec<String>,
    merged_self_snapshots: Vec<VerifiedWotSelfSnapshot>,
    future_format_blocked_urls: HashSet<String>,
}

#[allow(clippy::too_many_arguments)]
async fn upload_wot_subpackages_to_target(
    ctx: &mut WotUploadState<'_>,
    reg: &mut humoco_wot::TrustRegister,
    drop_desc: &humoco_market::DropDescriptor,
    readers_refs: &[(&str, u8)],
    tombstone: &WotTombstoneBundle,
    total_overhead: usize,
    tomb_overhead: usize,
    active_classes: usize,
) -> bool {
    if ctx
        .state
        .is_origin_cooling_down(&drop_desc.write_url, std::time::Instant::now())
    {
        ctx.errors.push(format!(
            "WoT upload to {} deferred: server origin cooling down after HTTP 429",
            drop_desc.write_url
        ));
        return false;
    }
    if ctx.state.is_origin_channel_write_unauthorized(
        &drop_desc.write_url,
        "wot",
        std::time::Instant::now(),
    ) {
        log::debug!(
            "WoT upload to {} skipped: wot channel recently returned HTTP 403",
            drop_desc.write_url
        );
        return false;
    }
    let mut effective_wot_max_bytes = ensure_cached_channel_max_bytes(
        ctx.client,
        ctx.sync_state,
        ctx.id_ctx,
        drop_desc,
        "wot",
        SYNC_WOT_MAX_BYTES,
    )
    .await;
    if !ctx.state.is_generation_current(ctx.session.generation) {
        ctx.errors
            .push("Active wallet session changed before WoT upload completed".to_string());
        return false;
    }

    let norm_write_url = normalize_sync_url(&drop_desc.write_url);
    if ctx.future_format_blocked_urls.contains(&norm_write_url) {
        return false;
    }
    let my_vk = ctx.id_ctx.my_ed_sk.verifying_key();
    let self_key = self_snapshot_fp_key(&norm_write_url);
    let initial_self = build_wot_self_snapshot_bytes(reg, ctx.sync_state, ctx.id_ctx, ctx.now_secs);
    let self_changed = initial_self.as_ref().is_some_and(|(_, _, fp)| {
        ctx.sync_state.wot_tombstone_fp_by_write_url.get(&self_key) != Some(fp)
    });
    let tomb_changed = ctx
        .sync_state
        .wot_tombstone_fp_by_write_url
        .get(&norm_write_url)
        != tombstone.fingerprint.as_ref();
    let force_wot = ctx.force_upload || tomb_changed || self_changed;

    let mut reg_modified = false;
    let mut attempt = 0usize;
    let mut conflict_retries = 0usize;
    while attempt < 2 {
        if !ctx.state.is_generation_current(ctx.session.generation) {
            ctx.errors
                .push("Active wallet session changed during WoT upload retry".to_string());
            break;
        }
        let self_bundle =
            build_wot_self_snapshot_bytes(reg, ctx.sync_state, ctx.id_ctx, ctx.now_secs);
        let self_overhead = self_bundle
            .as_ref()
            .map(|(_, b, _)| {
                humoco_market::slot_overhead_bytes(1)
                    .unwrap_or(160)
                    .saturating_add(b.len())
                    .saturating_add(32)
            })
            .unwrap_or(0);
        let initial_class_budget = effective_wot_max_bytes
            .saturating_sub(total_overhead)
            .saturating_sub(tomb_overhead)
            .saturating_sub(self_overhead)
            / active_classes;
        let class_budget = if attempt == 0 {
            initial_class_budget
        } else {
            (initial_class_budget / 2)
                .max(1024)
                .min(initial_class_budget)
        };

        match reg.prepare_drop_sync_subpackages(
            &drop_desc.write_url,
            Some(readers_refs),
            Some(class_budget),
            force_wot || conflict_retries > 0,
        ) {
            Ok(Some((subpackages, receipt))) => {
                if subpackages.is_empty() && tombstone.pkg_bytes.is_none() && self_bundle.is_none()
                {
                    break;
                }

                let mut class_payloads = Vec::with_capacity(subpackages.len() + 2);
                for sub in &subpackages {
                    match serde_json::to_vec(&sub.package) {
                        Ok(pkg_bytes) => {
                            let mut reader_vks = Vec::with_capacity(sub.reader_dids.len());
                            for did in &sub.reader_dids {
                                if let Ok(vk) =
                                    human_money_core::crypto::get_pubkey_from_user_id(did)
                                {
                                    reader_vks.push(vk);
                                }
                            }
                            class_payloads.push((pkg_bytes, reader_vks));
                        }
                        Err(e) => {
                            ctx.errors
                                .push(format!("Failed to serialize WoT subpackage: {}", e));
                        }
                    }
                }
                if !tombstone.reader_vks.is_empty() {
                    if let Some(ref tomb_bytes) = tombstone.pkg_bytes {
                        class_payloads.push((tomb_bytes.clone(), tombstone.reader_vks.clone()));
                    }
                }
                if let Some((_, ref self_bytes, _)) = self_bundle {
                    class_payloads.push((self_bytes.clone(), vec![my_vk]));
                }

                let class_slices: Vec<(&[u8], &[ed25519_dalek::VerifyingKey])> = class_payloads
                    .iter()
                    .map(|(b, v)| (b.as_slice(), v.as_slice()))
                    .filter(|(_, v)| !v.is_empty())
                    .collect();

                if class_slices.is_empty() {
                    break;
                }

                match humoco_market::seal_multi_class_slot_blob(
                    &class_slices,
                    effective_wot_max_bytes,
                ) {
                    Ok(blob) => {
                        let signer = DropChannelSigner::from_identity(ctx.id_ctx, drop_desc);
                        let mut retry_after_413 = false;
                        let mut retry_after_412 = false;
                        let expected_etag = ctx
                            .sync_state
                            .wot_slot_etags_by_write_url
                            .get(&norm_write_url)
                            .map(|s| s.as_str());
                        match signer.sign_request(
                            "PUT",
                            "wot",
                            ctx.now_secs,
                            &sync_client::generate_sync_nonce(),
                            &blob,
                        ) {
                            Ok(signed) => {
                                match sync_client::put_slot(
                                    ctx.client,
                                    &drop_desc.write_url,
                                    &signed,
                                    "wot",
                                    &blob,
                                    Some(expected_etag.unwrap_or("none")),
                                )
                                .await
                                {
                                    Ok(PutSlotOutcome::Saved { .. }) => {
                                        ctx.state.update_sync_quota_exceeded(
                                            &drop_desc.write_url,
                                            "wot",
                                            false,
                                        );
                                        ctx.state.clear_write_unauthorized_channel(
                                            &drop_desc.write_url,
                                            "wot",
                                        );
                                        *ctx.uploaded_to += 1;
                                        ctx.sync_state.last_upload_at = Some(ctx.now_secs);
                                        ctx.sync_state.wot_slot_etags_by_write_url.insert(
                                            norm_write_url.clone(),
                                            sync_client::slot_content_etag(&blob),
                                        );
                                        if let Ok(slot_pk) = signer.derive_slot_pubkey() {
                                            ctx.sync_state.slot_etags.remove(&own_wot_etag_key(
                                                &drop_desc.read_url,
                                                &slot_pk,
                                            ));
                                        }
                                        ctx.committed_receipts.push(receipt.clone());
                                        reg.commit_drop_sync_receipt(receipt, ctx.now_secs);
                                        reg_modified = true;
                                        match tombstone.fingerprint {
                                            Some(ref fp) => {
                                                ctx.sync_state
                                                    .wot_tombstone_fp_by_write_url
                                                    .insert(norm_write_url.clone(), fp.clone());
                                            }
                                            None => {
                                                ctx.sync_state
                                                    .wot_tombstone_fp_by_write_url
                                                    .remove(&norm_write_url);
                                            }
                                        }
                                        if let Some((_, _, ref fp)) = self_bundle {
                                            ctx.sync_state
                                                .wot_tombstone_fp_by_write_url
                                                .insert(self_key.clone(), fp.clone());
                                        }
                                    }
                                    Ok(PutSlotOutcome::PreconditionFailed { .. }) => {
                                        if conflict_retries < 2
                                            && pull_and_merge_wot_self_on_412(
                                                ctx,
                                                reg,
                                                drop_desc,
                                                &norm_write_url,
                                            )
                                            .await
                                        {
                                            conflict_retries += 1;
                                            retry_after_412 = true;
                                        } else {
                                            ctx.errors.push(format!(
                                                "Upload wot to {}: Precondition failed (ETag)",
                                                drop_desc.write_url
                                            ));
                                        }
                                    }
                                    Err(e) => {
                                        ctx.state.record_origin_cooldown_for_channel_error(
                                            &drop_desc.write_url,
                                            "wot",
                                            &e,
                                        );
                                        ctx.errors.record_retry_after(e.retry_after_secs());
                                        if e.http_status() == Some(413) {
                                            ctx.sync_state.channel_max_bytes_by_write_url.remove(
                                                &channel_max_bytes_key(&drop_desc.write_url, "wot"),
                                            );
                                            if attempt == 0
                                                && !ctx.state.is_origin_cooling_down(
                                                    &drop_desc.write_url,
                                                    std::time::Instant::now(),
                                                )
                                            {
                                                let prev_effective = effective_wot_max_bytes;
                                                let reprobed = ensure_cached_channel_max_bytes(
                                                    ctx.client,
                                                    ctx.sync_state,
                                                    ctx.id_ctx,
                                                    drop_desc,
                                                    "wot",
                                                    SYNC_WOT_MAX_BYTES,
                                                )
                                                .await;
                                                effective_wot_max_bytes =
                                                    if reprobed < prev_effective {
                                                        reprobed
                                                    } else {
                                                        (prev_effective / 2).max(1024)
                                                    };
                                                retry_after_413 = true;
                                            }
                                        }
                                        if !retry_after_413 {
                                            ctx.errors.push(format!(
                                                "Upload wot to {}: {}",
                                                drop_desc.write_url, e
                                            ));
                                        }
                                    }
                                }
                            }
                            Err(e) => {
                                ctx.errors.push(format!(
                                    "Signing error for wot on {}: {}",
                                    drop_desc.write_url, e
                                ));
                            }
                        }
                        if retry_after_412 {
                            continue;
                        }
                        if retry_after_413 {
                            attempt += 1;
                            continue;
                        }
                        break;
                    }
                    Err(humoco_market::MarketError::PayloadTooLarge(_)) if attempt == 0 => {
                        attempt += 1;
                        continue;
                    }
                    Err(e) => {
                        ctx.errors
                            .push(format!("Failed to seal multi-class wot slot blob: {}", e));
                        break;
                    }
                }
            }
            Ok(None) => {
                // Slot on transport_id is already up-to-date.
                break;
            }
            Err(e) => {
                ctx.errors.push(format!(
                    "Failed to prepare drop sync subpackages for {}: {}",
                    drop_desc.write_url, e
                ));
                break;
            }
        }
    }

    reg_modified
}

async fn upload_wot_self_or_tombstones(
    ctx: &mut WotUploadState<'_>,
    reg: &mut humoco_wot::TrustRegister,
    wot_upload_targets: &[humoco_market::DropDescriptor],
    tomb_bytes_opt: Option<&[u8]>,
    tomb_fp_opt: Option<&str>,
    tombstone_reader_vks: &[ed25519_dalek::VerifyingKey],
    include_self_snapshot: bool,
) -> bool {
    let mut reg_modified = false;
    let my_vk = ctx.id_ctx.my_ed_sk.verifying_key();
    for drop_desc in wot_upload_targets {
        if !ctx.state.is_generation_current(ctx.session.generation) {
            break;
        }
        let norm_write_url = normalize_sync_url(&drop_desc.write_url);
        if norm_write_url.is_empty() {
            continue;
        }
        if ctx
            .state
            .is_origin_cooling_down(&drop_desc.write_url, std::time::Instant::now())
        {
            ctx.errors.push(format!(
                "WoT upload to {} deferred: server origin cooling down after HTTP 429",
                drop_desc.write_url
            ));
            continue;
        }
        if ctx.state.is_origin_channel_write_unauthorized(
            &drop_desc.write_url,
            "wot",
            std::time::Instant::now(),
        ) {
            log::debug!(
                "WoT self/tombstone upload to {} skipped: wot channel recently returned HTTP 403",
                drop_desc.write_url
            );
            continue;
        }

        let self_key = self_snapshot_fp_key(&norm_write_url);
        if ctx.future_format_blocked_urls.contains(&norm_write_url) {
            continue;
        }
        let initial_self = if include_self_snapshot {
            build_wot_self_snapshot_bytes(reg, ctx.sync_state, ctx.id_ctx, ctx.now_secs)
        } else {
            None
        };
        let self_changed = match (
            &initial_self,
            ctx.sync_state.wot_tombstone_fp_by_write_url.get(&self_key),
        ) {
            (Some((_, _, fp)), cached) => cached != Some(fp),
            (None, Some(_)) => true,
            (None, None) => false,
        };
        let tomb_changed = tomb_fp_opt.is_some_and(|fp| {
            ctx.sync_state
                .wot_tombstone_fp_by_write_url
                .get(&norm_write_url)
                .map(|s| s.as_str())
                != Some(fp)
        });
        if !ctx.force_upload
            && !tomb_changed
            && !self_changed
            && !reg.drop_sent_log.contains_key(&drop_desc.write_url)
        {
            continue;
        }

        let effective_wot_max_bytes = ensure_cached_channel_max_bytes(
            ctx.client,
            ctx.sync_state,
            ctx.id_ctx,
            drop_desc,
            "wot",
            SYNC_WOT_MAX_BYTES,
        )
        .await;
        if !ctx.state.is_generation_current(ctx.session.generation) {
            break;
        }

        for conflict_retries in 0..=2usize {
            let mut class_payloads: Vec<(Vec<u8>, Vec<ed25519_dalek::VerifyingKey>)> = Vec::new();
            if let Some(tomb_bytes) = tomb_bytes_opt {
                if !tombstone_reader_vks.is_empty() {
                    class_payloads.push((tomb_bytes.to_vec(), tombstone_reader_vks.to_vec()));
                }
            }
            let current_self = if include_self_snapshot {
                build_wot_self_snapshot_bytes(reg, ctx.sync_state, ctx.id_ctx, ctx.now_secs)
            } else {
                None
            };
            if let Some((_, ref self_bytes, _)) = current_self {
                class_payloads.push((self_bytes.clone(), vec![my_vk]));
            }
            let class_slices: Vec<(&[u8], &[ed25519_dalek::VerifyingKey])> = class_payloads
                .iter()
                .map(|(b, v)| (b.as_slice(), v.as_slice()))
                .filter(|(_, v)| !v.is_empty())
                .collect();
            if class_slices.is_empty() {
                break;
            }

            let blob = match humoco_market::seal_multi_class_slot_blob(
                &class_slices,
                effective_wot_max_bytes,
            ) {
                Ok(b) => b,
                Err(e) => {
                    ctx.errors
                        .push(format!("Failed to seal wot self/tombstone blob: {}", e));
                    break;
                }
            };

            let signer = DropChannelSigner::from_identity(ctx.id_ctx, drop_desc);
            let expected_etag = ctx
                .sync_state
                .wot_slot_etags_by_write_url
                .get(&norm_write_url)
                .map(|s| s.as_str());
            let signed = match signer.sign_request(
                "PUT",
                "wot",
                ctx.now_secs,
                &sync_client::generate_sync_nonce(),
                &blob,
            ) {
                Ok(s) => s,
                Err(e) => {
                    ctx.errors.push(format!(
                        "Signing error for wot self/tombstone on {}: {}",
                        drop_desc.write_url, e
                    ));
                    break;
                }
            };

            match sync_client::put_slot(
                ctx.client,
                &drop_desc.write_url,
                &signed,
                "wot",
                &blob,
                Some(expected_etag.unwrap_or("none")),
            )
            .await
            {
                Ok(PutSlotOutcome::Saved { .. }) => {
                    ctx.state
                        .update_sync_quota_exceeded(&drop_desc.write_url, "wot", false);
                    ctx.state
                        .clear_write_unauthorized_channel(&drop_desc.write_url, "wot");
                    *ctx.uploaded_to += 1;
                    ctx.sync_state.last_upload_at = Some(ctx.now_secs);
                    ctx.sync_state.wot_slot_etags_by_write_url.insert(
                        norm_write_url.clone(),
                        sync_client::slot_content_etag(&blob),
                    );
                    if let Ok(slot_pk) = signer.derive_slot_pubkey() {
                        ctx.sync_state
                            .slot_etags
                            .remove(&own_wot_etag_key(&drop_desc.read_url, &slot_pk));
                    }
                    if reg.drop_sent_log.remove(&drop_desc.write_url).is_some() {
                        ctx.cleared_drop_urls.push(drop_desc.write_url.clone());
                        reg_modified = true;
                    }
                    if let Some(fp) = tomb_fp_opt {
                        ctx.sync_state
                            .wot_tombstone_fp_by_write_url
                            .insert(norm_write_url.clone(), fp.to_string());
                    } else {
                        ctx.sync_state
                            .wot_tombstone_fp_by_write_url
                            .remove(&norm_write_url);
                    }
                    if let Some((_, _, ref sfp)) = current_self {
                        ctx.sync_state
                            .wot_tombstone_fp_by_write_url
                            .insert(self_key.clone(), sfp.clone());
                    } else {
                        ctx.sync_state
                            .wot_tombstone_fp_by_write_url
                            .remove(&self_key);
                    }
                    break;
                }
                Ok(PutSlotOutcome::PreconditionFailed { .. }) => {
                    if conflict_retries < 2
                        && pull_and_merge_wot_self_on_412(ctx, reg, drop_desc, &norm_write_url)
                            .await
                    {
                        continue;
                    }
                    ctx.errors.push(format!(
                        "Upload wot self/tombstone to {}: Precondition failed (ETag)",
                        drop_desc.write_url
                    ));
                    break;
                }
                Err(e) => {
                    if e.http_status() == Some(413) {
                        ctx.sync_state
                            .channel_max_bytes_by_write_url
                            .remove(&channel_max_bytes_key(&drop_desc.write_url, "wot"));
                    }
                    ctx.errors.record_channel_sync_error(
                        ctx.state,
                        &drop_desc.write_url,
                        "wot",
                        &e,
                        format!(
                            "Upload wot self/tombstone to {}: {}",
                            drop_desc.write_url, e
                        ),
                    );
                    break;
                }
            }
        }
    }
    reg_modified
}

async fn delete_unshared_wot_slots(
    ctx: &mut WotUploadState<'_>,
    reg: &mut humoco_wot::TrustRegister,
    wot_upload_targets: &[humoco_market::DropDescriptor],
) -> bool {
    let mut reg_modified = false;
    for drop_desc in wot_upload_targets {
        if !ctx.state.is_generation_current(ctx.session.generation) {
            break;
        }
        let norm_write_url = normalize_sync_url(&drop_desc.write_url);
        if norm_write_url.is_empty() {
            continue;
        }
        if ctx
            .state
            .is_origin_cooling_down(&drop_desc.write_url, std::time::Instant::now())
        {
            ctx.errors.push(format!(
                "WoT slot deletion on {} deferred: server origin cooling down after HTTP 429",
                drop_desc.write_url
            ));
            continue;
        }
        if ctx.state.is_origin_channel_write_unauthorized(
            &drop_desc.write_url,
            "wot",
            std::time::Instant::now(),
        ) {
            log::debug!(
                "WoT slot deletion on {} skipped: wot channel recently returned HTTP 403",
                drop_desc.write_url
            );
            continue;
        }
        if !ctx.force_upload
            && !reg.drop_sent_log.contains_key(&drop_desc.write_url)
            && !ctx
                .sync_state
                .wot_tombstone_fp_by_write_url
                .contains_key(&norm_write_url)
            && !ctx
                .sync_state
                .wot_tombstone_fp_by_write_url
                .contains_key(&self_snapshot_fp_key(&norm_write_url))
        {
            continue;
        }

        let signer = DropChannelSigner::from_identity(ctx.id_ctx, drop_desc);
        match signer.sign_request(
            "DELETE",
            "wot",
            ctx.now_secs,
            &sync_client::generate_sync_nonce(),
            b"",
        ) {
            Ok(signed) => {
                match sync_client::delete_slot(ctx.client, &drop_desc.write_url, &signed, "wot")
                    .await
                {
                    Ok(_) => {
                        ctx.state
                            .clear_write_unauthorized_channel(&drop_desc.write_url, "wot");
                        if reg.drop_sent_log.remove(&drop_desc.write_url).is_some() {
                            ctx.cleared_drop_urls.push(drop_desc.write_url.clone());
                            reg_modified = true;
                        }
                        ctx.sync_state
                            .wot_tombstone_fp_by_write_url
                            .remove(&norm_write_url);
                        ctx.sync_state
                            .wot_tombstone_fp_by_write_url
                            .remove(&self_snapshot_fp_key(&norm_write_url));
                        ctx.sync_state
                            .wot_slot_etags_by_write_url
                            .remove(&norm_write_url);
                        if let Ok(slot_pk) = signer.derive_slot_pubkey() {
                            ctx.sync_state
                                .slot_etags
                                .remove(&own_wot_etag_key(&drop_desc.read_url, &slot_pk));
                        }
                    }
                    Err(e) => {
                        ctx.errors.record_channel_sync_error(
                            ctx.state,
                            &drop_desc.write_url,
                            "wot",
                            &e,
                            format!(
                                "Failed to delete unshared WoT slot on {}: {}",
                                drop_desc.write_url, e
                            ),
                        );
                    }
                }
            }
            Err(e) => {
                ctx.errors.push(format!(
                    "Failed to sign WoT slot DELETE for {}: {}",
                    drop_desc.write_url, e
                ));
            }
        }
    }
    reg_modified
}

/// Uploads encrypted selective-disclosure WoT packages or revokes stale WoT slots across sync targets.
/// Returns pending `TrustRegister` mutations (`committed_receipts`, `cleared_drop_urls`) for atomic persistence.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn sync_wot_upload_channel(
    client: &reqwest::Client,
    state: &AppState,
    session: &SessionToken,
    ui_prefs: &UiPreferences,
    security_policy: &SecurityPolicy,
    own_sync: Option<&FrontendSyncDescriptor>,
    id_ctx: &SyncIdentityContext,
    force_upload: Option<bool>,
    now_secs: u64,
    password: Option<&str>,
    sync_state: &mut StoredSyncState,
    uploaded_to: &mut usize,
    errors: &mut super::SyncErrorTracker,
) -> WotSyncUploadOutcome {
    let wot_upload_targets = collect_upload_targets_for_channel(security_policy, own_sync, "wot");
    let ctx_data =
        match load_wot_upload_context(state, session, ui_prefs, &wot_upload_targets, password) {
            Ok(c) => c,
            Err(e) => {
                errors.push(format!("WoT upload context failed: {}", e.message));
                return WotSyncUploadOutcome::default();
            }
        };

    let Some(mut reg) = ctx_data.reg_opt else {
        return WotSyncUploadOutcome::default();
    };

    let has_self_data = !reg.own_contacts.is_empty() || !sync_state.wot_self_tombstones.is_empty();
    let mut delete_unshared = false;

    let mut upload_state = WotUploadState {
        client,
        state,
        session,
        id_ctx,
        now_secs,
        force_upload: force_upload == Some(true),
        sync_state,
        uploaded_to,
        errors,
        committed_receipts: Vec::new(),
        cleared_drop_urls: Vec::new(),
        merged_self_snapshots: Vec::new(),
        future_format_blocked_urls: HashSet::new(),
    };

    if ui_prefs.wot_share_via_sync {
        let needs_signing =
            reg.own_list_dirty || (reg.own_signed_list.is_none() && !reg.own_contacts.is_empty());
        if needs_signing {
            let signed_res = state.with_session(session, |service| {
                state
                    .ensure_wot_list_signed(service, &mut reg)
                    .map_err(FrontendError::from)?;
                state
                    .save_wot_register(service, &reg, password)
                    .map_err(FrontendError::from)?;
                Ok(())
            });
            match signed_res {
                Ok(Some(())) => {}
                Ok(None) => return WotSyncUploadOutcome::default(),
                Err(e) => {
                    upload_state
                        .errors
                        .push(format!("Failed to sign or save WoT list: {}", e.message));
                    return WotSyncUploadOutcome::default();
                }
            }
        }

        let auth_readers = reg.authorized_drop_readers();
        let mut class_buckets: [Vec<(humoco_wot::Did, u8)>; 3] =
            [Vec::new(), Vec::new(), Vec::new()];
        for (did, cls) in auth_readers {
            if !ctx_data.offenders.contains(&did) && (1..=3).contains(&cls) {
                class_buckets[(cls - 1) as usize].push((did, cls));
            }
        }
        let mut filtered_readers: Vec<(humoco_wot::Did, u8)> = Vec::new();
        for bucket in &mut class_buckets {
            bucket.sort_by(|(did_a, _), (did_b, _)| {
                let a_direct = reg.own_contacts.contains_key(did_a);
                let b_direct = reg.own_contacts.contains_key(did_b);
                b_direct.cmp(&a_direct).then_with(|| did_a.cmp(did_b))
            });
            bucket.truncate(humoco_market::MAX_SLOT_RECIPIENTS);
            filtered_readers.extend(bucket.iter().cloned());
        }
        let filtered_dids: HashSet<&str> = filtered_readers
            .iter()
            .map(|(did, _)| did.as_str())
            .collect();

        let tombstone = build_wot_tombstone_bundle(
            &mut reg,
            &ctx_data.zero_book_dids,
            &filtered_dids,
            &ctx_data.offenders,
            now_secs,
        );

        if !filtered_readers.is_empty() {
            let readers_refs: Vec<(&str, u8)> = filtered_readers
                .iter()
                .map(|(did, class)| (did.as_str(), *class))
                .collect();

            let active_classes = (1u8..=3)
                .filter(|&d| filtered_readers.iter().any(|(_, cls)| *cls == d))
                .count()
                .max(1);
            let mut total_overhead: usize = 32;
            for d in 1u8..=3 {
                let cnt = filtered_readers.iter().filter(|(_, cls)| *cls == d).count();
                if cnt > 0 {
                    total_overhead += humoco_market::slot_overhead_bytes(cnt).unwrap_or(8_250);
                }
            }
            let tomb_overhead = if let Some(ref tb) = tombstone.pkg_bytes {
                humoco_market::slot_overhead_bytes(tombstone.reader_vks.len())
                    .unwrap_or(8_250)
                    .saturating_add(tb.len())
                    .saturating_add(32)
            } else {
                0
            };

            for drop_desc in &wot_upload_targets {
                if !state.is_generation_current(session.generation) {
                    return WotSyncUploadOutcome::default();
                }
                if drop_desc.write_url.is_empty() {
                    continue;
                }
                let _ = upload_wot_subpackages_to_target(
                    &mut upload_state,
                    &mut reg,
                    drop_desc,
                    &readers_refs,
                    &tombstone,
                    total_overhead,
                    tomb_overhead,
                    active_classes,
                )
                .await;
            }
        } else if !tombstone.reader_vks.is_empty() || has_self_data {
            let _ = upload_wot_self_or_tombstones(
                &mut upload_state,
                &mut reg,
                &wot_upload_targets,
                tombstone.pkg_bytes.as_deref(),
                tombstone.fingerprint.as_deref(),
                &tombstone.reader_vks,
                has_self_data,
            )
            .await;
        } else {
            delete_unshared = true;
        }
    } else if has_self_data {
        let _ = upload_wot_self_or_tombstones(
            &mut upload_state,
            &mut reg,
            &wot_upload_targets,
            None,
            None,
            &[],
            true,
        )
        .await;
    } else {
        delete_unshared = true;
    }

    if delete_unshared {
        let _ = delete_unshared_wot_slots(&mut upload_state, &mut reg, &wot_upload_targets).await;
    }

    WotSyncUploadOutcome {
        committed_receipts: upload_state.committed_receipts,
        cleared_drop_urls: upload_state.cleared_drop_urls,
        merged_self_snapshots: upload_state.merged_self_snapshots,
    }
}

pub fn preview_contact_trust_change_impl(
    did: String,
    new_level: u8,
    password: Option<String>,
    state: &AppState,
) -> Result<FrontendTrustChangeImpact, FrontendError> {
    let (mut service, resolved_pw) = state
        .authorize_and_lock_secret(crate::state::RequiredAccess::Unlocked, password.as_deref())?;
    let pw = resolved_pw.as_deref().map(String::as_str);

    let (ui_prefs, reg, admin_opt) = if pw.is_some() || service.is_session_active() {
        let ui_prefs = state
            .get_or_load_ui_preferences(&mut service, pw)
            .map_err(FrontendError::from)?;
        let reg = state.get_or_load_wot_register(&mut service, pw).ok();
        let admin_opt = super::admin::load_stored_sync_admin_opt(&mut service, pw)?;
        (ui_prefs, reg, admin_opt)
    } else {
        // timeout == 0 graceful cache fallback
        let ui_prefs = state
            .read_cache_slot_for_service(&service, |c| &c.ui_preferences)
            .unwrap_or_default();
        let reg = state.read_cache_slot_for_service(&service, |c| &c.wot);
        (ui_prefs, reg, None)
    };

    let can_target = canonicalize_did(&did).unwrap_or_else(|_| did.clone());

    let own_can_did = service
        .with_wallet(|w| canonicalize_did(w.get_user_id()).ok())
        .ok()
        .flatten();
    if own_can_did.as_deref() == Some(can_target.as_str()) {
        return Ok(FrontendTrustChangeImpact {
            can_read_my_market_before: false,
            can_read_my_market_after: false,
            can_read_my_wot_before: false,
            can_read_my_wot_after: false,
            can_write_my_sync_before: true,
            can_write_my_sync_after: true,
            can_send_me_post_before: true,
            can_send_me_post_after: true,
        });
    }

    let current_level = reg
        .as_ref()
        .and_then(|r| r.own_contacts.get(&can_target).map(|e| e.level));

    let is_offender = service
        .with_wallet(|w| {
            matches!(
                w.check_reputation(&can_target),
                TrustStatus::KnownOffender(_)
            )
        })
        .unwrap_or(false);

    let can_read_my_market_before =
        current_level.unwrap_or(0) >= ui_prefs.share_min_level && !is_offender;
    let can_read_my_market_after = new_level >= ui_prefs.share_min_level && !is_offender;

    let can_read_my_wot_before =
        ui_prefs.wot_share_via_sync && current_level.unwrap_or(0) >= 1 && !is_offender;
    let can_read_my_wot_after = ui_prefs.wot_share_via_sync && new_level >= 1 && !is_offender;

    let (can_write_my_sync_before, can_write_my_sync_after) = if is_offender {
        (false, false)
    } else if let Some(admin) = admin_opt {
        if admin
            .allow
            .iter()
            .any(|d| canonicalize_did(d).ok().as_deref() == Some(&can_target))
        {
            (true, true)
        } else {
            let policy = admin.policies.get("card").cloned().unwrap_or_default();
            (
                current_level.is_some_and(|lvl| lvl >= policy.direct_min),
                new_level >= policy.direct_min,
            )
        }
    } else {
        (false, false)
    };

    let can_send_me_post_before =
        ui_prefs.post_accept_from_contacts && current_level.unwrap_or(0) >= 1;
    let can_send_me_post_after = ui_prefs.post_accept_from_contacts && new_level >= 1;

    Ok(FrontendTrustChangeImpact {
        can_read_my_market_before,
        can_read_my_market_after,
        can_read_my_wot_before,
        can_read_my_wot_after,
        can_write_my_sync_before,
        can_write_my_sync_after,
        can_send_me_post_before,
        can_send_me_post_after,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::fs_helpers::TempDirGuard;
    use std::collections::BTreeMap;
    use std::sync::{Arc, Mutex};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    fn make_test_did(seed: u8) -> String {
        let vk = ed25519_dalek::SigningKey::from_bytes(&[seed; 32]).verifying_key();
        human_money_core::crypto::create_user_id(&vk).unwrap()
    }

    fn make_test_reg(self_did: &str) -> humoco_wot::TrustRegister {
        humoco_wot::TrustRegister::new(self_did, humoco_wot::WotPolicy::default()).unwrap()
    }

    #[test]
    fn merge_self_snapshot_lww_and_tiebreakers() {
        let alice = make_test_did(1);
        let bob = make_test_did(2);
        let carol = make_test_did(3);
        let dave = make_test_did(4);
        let erin = make_test_did(5);

        let mut reg = make_test_reg(&alice);
        reg.own_contacts.insert(
            bob.clone(),
            humoco_wot::OwnTrustEntry {
                level: 1,
                desired_hops: 2,
                updated_at: 100,
            },
        );
        reg.own_contacts.insert(
            carol.clone(),
            humoco_wot::OwnTrustEntry {
                level: 3,
                desired_hops: 2,
                updated_at: 300,
            },
        );
        reg.own_contacts.insert(
            dave.clone(),
            humoco_wot::OwnTrustEntry {
                level: 2,
                desired_hops: 2,
                updated_at: 200,
            },
        );
        reg.own_contacts.insert(
            erin.clone(),
            humoco_wot::OwnTrustEntry {
                level: 1,
                desired_hops: 1,
                updated_at: 250,
            },
        );

        let mut sync_state = StoredSyncState::default();
        let snapshot = VerifiedWotSelfSnapshot {
            snapshot: WotSelfSyncSnapshot {
                own_contacts: BTreeMap::from([
                    // Newer remote wins over older local
                    (
                        bob.clone(),
                        humoco_wot::OwnTrustEntry {
                            level: 2,
                            desired_hops: 3,
                            updated_at: 150,
                        },
                    ),
                    // Older remote must NOT overwrite newer local
                    (
                        carol.clone(),
                        humoco_wot::OwnTrustEntry {
                            level: 1,
                            desired_hops: 1,
                            updated_at: 250,
                        },
                    ),
                    // Equal timestamp higher trust level wins
                    (
                        erin.clone(),
                        humoco_wot::OwnTrustEntry {
                            level: 3,
                            desired_hops: 2,
                            updated_at: 250,
                        },
                    ),
                ]),
                // Equal timestamp tombstone removes live contact
                tombstones: BTreeMap::from([(dave.clone(), 200)]),
                own_list_max_hops: 2,
                max_hops_updated_at: 0,
            },
        };

        assert!(merge_remote_wot_self_snapshot(
            &mut reg,
            &mut sync_state,
            &snapshot
        ));
        assert!(reg.own_list_dirty);
        assert_eq!(reg.own_contacts.get(&bob).unwrap().level, 2);
        assert_eq!(reg.own_contacts.get(&carol).unwrap().level, 3);
        assert!(!reg.own_contacts.contains_key(&dave));
        assert_eq!(sync_state.wot_self_tombstones.get(&dave), Some(&200));
        assert_eq!(reg.own_contacts.get(&erin).unwrap().level, 3);
    }

    #[test]
    fn merge_self_snapshot_skips_self_malformed_and_rejects_unverified_wire() {
        let alice = make_test_did(1);
        let bob = make_test_did(2);
        let mut reg = make_test_reg(&alice);
        let mut sync_state = StoredSyncState::default();

        let bad_kind_wire = serde_json::to_vec(&serde_json::json!({
            "kind": "wrong_kind",
            "signerDid": alice,
            "signedAt": 100,
            "payloadB64": "",
            "sigHex": "00".repeat(64)
        }))
        .unwrap();
        assert!(matches!(
            try_decode_verified_wot_self_snapshot(&bad_kind_wire, &alice, 100),
            WotSelfDecodeOutcome::CorruptOrLegacy(_)
        ));
        assert!(!reg.own_contacts.contains_key(&bob));

        let with_bad_entries = VerifiedWotSelfSnapshot {
            snapshot: WotSelfSyncSnapshot {
                own_contacts: BTreeMap::from([
                    (
                        alice.clone(),
                        humoco_wot::OwnTrustEntry {
                            level: 3,
                            desired_hops: 3,
                            updated_at: 500,
                        },
                    ),
                    (
                        "not-a-did".to_string(),
                        humoco_wot::OwnTrustEntry {
                            level: 2,
                            desired_hops: 2,
                            updated_at: 500,
                        },
                    ),
                    (
                        bob.clone(),
                        humoco_wot::OwnTrustEntry {
                            level: 2,
                            desired_hops: 2,
                            updated_at: 500,
                        },
                    ),
                ]),
                tombstones: BTreeMap::from([("bad-did".to_string(), 600), (alice.clone(), 600)]),
                own_list_max_hops: 2,
                max_hops_updated_at: 0,
            },
        };
        assert!(merge_remote_wot_self_snapshot(
            &mut reg,
            &mut sync_state,
            &with_bad_entries
        ));
        assert!(!reg.own_contacts.contains_key(&alice));
        assert!(!reg.own_contacts.contains_key("not-a-did"));
        assert!(!sync_state.wot_self_tombstones.contains_key("bad-did"));
        assert!(!sync_state.wot_self_tombstones.contains_key(&alice));
        assert_eq!(reg.own_contacts.get(&bob).unwrap().level, 2);
    }

    #[test]
    fn merge_self_snapshot_updates_max_hops_only_when_newer_and_valid() {
        let alice = make_test_did(1);
        let mut reg = make_test_reg(&alice);
        reg.policy.own_list_max_hops = 2;
        reg.own_signed_list = Some(humoco_wot::StoredSdJwt {
            jws_compact: "stub".to_string(),
            v: 1,
            iat: 200,
            max_hops: 2,
            disclosures: BTreeMap::new(),
        });
        let mut sync_state = StoredSyncState::default();

        let older = VerifiedWotSelfSnapshot {
            snapshot: WotSelfSyncSnapshot {
                own_contacts: BTreeMap::new(),
                tombstones: BTreeMap::new(),
                own_list_max_hops: 3,
                max_hops_updated_at: 200,
            },
        };
        assert!(!merge_remote_wot_self_snapshot(
            &mut reg,
            &mut sync_state,
            &older
        ));
        assert_eq!(reg.policy.own_list_max_hops, 2);

        let out_of_range = VerifiedWotSelfSnapshot {
            snapshot: WotSelfSyncSnapshot {
                own_contacts: BTreeMap::new(),
                tombstones: BTreeMap::new(),
                own_list_max_hops: 4,
                max_hops_updated_at: 300,
            },
        };
        assert!(!merge_remote_wot_self_snapshot(
            &mut reg,
            &mut sync_state,
            &out_of_range
        ));
        assert_eq!(reg.policy.own_list_max_hops, 2);

        let newer = VerifiedWotSelfSnapshot {
            snapshot: WotSelfSyncSnapshot {
                own_contacts: BTreeMap::new(),
                tombstones: BTreeMap::new(),
                own_list_max_hops: 3,
                max_hops_updated_at: 300,
            },
        };
        assert!(merge_remote_wot_self_snapshot(
            &mut reg,
            &mut sync_state,
            &newer
        ));
        assert_eq!(reg.policy.own_list_max_hops, 3);
        assert!(reg.own_list_dirty);
    }

    #[derive(Default)]
    struct MockWotServerState {
        wot_blob: Option<Vec<u8>>,
        etag: Option<String>,
        put_calls: usize,
        delete_calls: usize,
        force_next_put_412: bool,
        enforce_if_match: bool,
        static_get_opaque_etag: bool,
    }

    async fn read_http_req(stream: &mut tokio::net::TcpStream) -> Option<(String, Vec<u8>)> {
        let mut buf = Vec::new();
        let mut tmp = [0u8; 4096];
        let header_end;
        loop {
            let n = stream.read(&mut tmp).await.ok()?;
            if n == 0 {
                return None;
            }
            buf.extend_from_slice(&tmp[..n]);
            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                header_end = pos + 4;
                break;
            }
        }
        let head = String::from_utf8_lossy(&buf[..header_end]).into_owned();
        let content_len: usize = head
            .lines()
            .find_map(|l| {
                let lower = l.to_ascii_lowercase();
                lower
                    .strip_prefix("content-length:")
                    .and_then(|v| v.trim().parse().ok())
            })
            .unwrap_or(0);
        while buf.len() < header_end + content_len {
            let n = stream.read(&mut tmp).await.ok()?;
            if n == 0 {
                break;
            }
            buf.extend_from_slice(&tmp[..n]);
        }
        let body = buf[header_end..header_end + content_len].to_vec();
        Some((head, body))
    }

    async fn write_http_bytes(
        stream: &mut tokio::net::TcpStream,
        status: &str,
        extra_headers: &str,
        content_type: &str,
        body: &[u8],
    ) {
        let head = format!(
            "HTTP/1.1 {status}\r\n{extra_headers}Content-Type: {content_type}\r\nConnection: close\r\nContent-Length: {}\r\n\r\n",
            body.len()
        );
        stream.write_all(head.as_bytes()).await.unwrap();
        stream.write_all(body).await.unwrap();
    }

    async fn spawn_wot_slot_mock_server(
        server_state: Arc<Mutex<MockWotServerState>>,
        drop_pub: String,
    ) -> (
        String,
        String,
        tokio::sync::oneshot::Sender<()>,
        tokio::task::JoinHandle<()>,
    ) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let write_url = format!("http://127.0.0.1:{}/sync.php", port);
        let read_url = format!("http://127.0.0.1:{}/d", port);
        let write_url_srv = write_url.clone();
        let read_url_srv = read_url.clone();
        let (shutdown_tx, mut shutdown_rx) = tokio::sync::oneshot::channel::<()>();

        let srv = tokio::spawn(async move {
            loop {
                tokio::select! {
                    sig = &mut shutdown_rx => {
                        sig.expect("wot mock shutdown");
                        break;
                    }
                    accepted = listener.accept() => {
                        let (mut stream, peer_addr) = accepted.expect("accept client");
                        assert!(peer_addr.ip().is_loopback());
                        let st = Arc::clone(&server_state);
                        let dp = drop_pub.clone();
                        let wu = write_url_srv.clone();
                        let ru = read_url_srv.clone();
                        tokio::spawn(async move {
                            let Some((head, body)) = read_http_req(&mut stream).await else {
                                return;
                            };
                            let first_line = head.lines().next().unwrap_or("");
                            if first_line.starts_with("GET ") && first_line.contains("?info") {
                                let info = serde_json::json!({
                                    "drop_pub": dp,
                                    "write_url": wu,
                                    "read_url": ru,
                                    "max_user_bytes": 1_048_576,
                                    "slot_caps": { "wot": 262_144 }
                                })
                                .to_string();
                                write_http_bytes(&mut stream, "200 OK", "", "application/json", info.as_bytes()).await;
                                return;
                            }
                            if first_line.starts_with("PUT ") {
                                let if_match_val = head.lines().find_map(|l| {
                                    let (k, v) = l.split_once(':')?;
                                    if k.trim().eq_ignore_ascii_case("if-match") {
                                        Some(v.trim().trim_matches('"').to_string())
                                    } else {
                                        None
                                    }
                                });
                                let (status, extra, resp_body) = {
                                    let mut guard = st.lock().unwrap();
                                    guard.put_calls += 1;
                                    let current_sha = guard
                                        .wot_blob
                                        .as_deref()
                                        .map(sync_client::slot_content_etag);
                                    let cas_failed = if guard.enforce_if_match {
                                        match (if_match_val.as_deref(), current_sha.as_deref()) {
                                            (Some("none") | Some(""), Some(_)) => true,
                                            (Some("none") | Some(""), None) => false,
                                            (Some(im), Some(cur)) => im != cur,
                                            (Some(_), None) => true,
                                            (None, _) => false,
                                        }
                                    } else {
                                        false
                                    };
                                    if guard.force_next_put_412 || cas_failed {
                                        guard.force_next_put_412 = false;
                                        let hdr = current_sha
                                            .as_deref()
                                            .map(|s| format!("ETag: \"{s}\"\r\n"))
                                            .unwrap_or_else(|| "ETag: \"\"\r\n".to_string());
                                        ("412 Precondition Failed", hdr, b"{}".to_vec())
                                    } else {
                                        let next_sha = sync_client::slot_content_etag(&body);
                                        let next_tag = if guard.enforce_if_match {
                                            format!("\"{next_sha}\"")
                                        } else {
                                            format!("\"wot-etag-{}\"", guard.put_calls)
                                        };
                                        guard.wot_blob = Some(body);
                                        guard.etag = Some(next_tag.clone());
                                        let json_body = serde_json::json!({
                                            "status": "ok",
                                            "channel": "wot",
                                            "etag": next_sha,
                                        })
                                        .to_string()
                                        .into_bytes();
                                        ("200 OK", format!("ETag: {next_tag}\r\n"), json_body)
                                    }
                                };
                                write_http_bytes(&mut stream, status, &extra, "application/json", &resp_body).await;
                                return;
                            }
                            if first_line.starts_with("DELETE ") {
                                {
                                    let mut guard = st.lock().unwrap();
                                    guard.delete_calls += 1;
                                    guard.wot_blob = None;
                                    guard.etag = None;
                                }
                                write_http_bytes(&mut stream, "200 OK", "", "application/json", b"{}").await;
                                return;
                            }
                            if first_line.starts_with("GET ") {
                                let (blob_opt, etag_opt, opaque_get) = {
                                    let guard = st.lock().unwrap();
                                    (
                                        guard.wot_blob.clone(),
                                        guard.etag.clone(),
                                        guard.static_get_opaque_etag,
                                    )
                                };
                                if let Some(blob) = blob_opt {
                                    let effective_etag = if opaque_get {
                                        let sha = sync_client::slot_content_etag(&blob);
                                        Some(format!("\"{:x}-apache-{}\"", blob.len(), &sha[..12]))
                                    } else {
                                        etag_opt
                                    };
                                    let extra = effective_etag
                                        .map(|e| format!("ETag: {e}\r\n"))
                                        .unwrap_or_default();
                                    write_http_bytes(&mut stream, "200 OK", &extra, "application/octet-stream", &blob).await;
                                } else {
                                    write_http_bytes(&mut stream, "404 Not Found", "", "text/plain", b"").await;
                                }
                            }
                        });
                    }
                }
            }
        });

        (write_url, read_url, shutdown_tx, srv)
    }

    #[tokio::test]
    async fn unshared_wot_sync_uploads_self_snapshot_and_deletes_only_when_empty() {
        let dir_guard = TempDirGuard(crate::test_support::temp_test_dir("wot_unshared_self"));
        let pw = "StrongPassword123!";
        let svc = crate::test_support::setup_test_app(
            &dir_guard.0,
            "Alice",
            crate::test_support::ALICE_PHRASE,
            pw,
        );
        let state = crate::test_support::create_test_state(svc);
        let auth = state
            .authorize_session(crate::state::RequiredAccess::Unlocked, Some(pw))
            .unwrap();
        let id_ctx = {
            let s = state.lock_service().unwrap();
            SyncIdentityContext::from_service(&s, Some(pw)).unwrap()
        };
        let my_x_sk = human_money_core::crypto::ed25519_sk_to_x25519_sk(&id_ctx.my_ed_sk);
        let bob = make_test_did(2);

        let srv_state = Arc::new(Mutex::new(MockWotServerState::default()));
        let drop_pub = hex::encode([0x22u8; 32]);
        let (write_url, read_url, shutdown_tx, srv_task) =
            spawn_wot_slot_mock_server(Arc::clone(&srv_state), drop_pub.clone()).await;

        let ui_prefs = UiPreferences {
            wot_share_via_sync: false,
            ..Default::default()
        };
        let security_policy = SecurityPolicy {
            market_selected_syncs: vec![FrontendSyncDescriptor {
                write_url: write_url.clone(),
                read_url: read_url.clone(),
                slot_id: None,
                drop_pub,
                status: "active".to_string(),
                ..Default::default()
            }],
            ..Default::default()
        };
        {
            let mut s = state.lock_service().unwrap();
            let mut reg = make_test_reg(&id_ctx.my_did);
            reg.own_contacts.insert(
                bob.clone(),
                humoco_wot::OwnTrustEntry {
                    level: 2,
                    desired_hops: 2,
                    updated_at: 100,
                },
            );
            state.save_wot_register(&mut s, &reg, Some(pw)).unwrap();
        }

        let mut sync_state = StoredSyncState::default();
        let mut uploaded_to: usize = 0;
        let mut err_tracker = super::super::SyncErrorTracker::default();
        let client = sync_client::create_sync_http_client();
        sync_wot_upload_channel(
            &client,
            &state,
            &auth.token,
            &ui_prefs,
            &security_policy,
            None,
            &id_ctx,
            Some(false),
            crate::sync_client::current_unix_timestamp(),
            Some(pw),
            &mut sync_state,
            &mut uploaded_to,
            &mut err_tracker,
        )
        .await;
        assert!(
            err_tracker.errors.is_empty(),
            "unexpected errors: {:?}",
            err_tracker.errors
        );
        {
            let guard = srv_state.lock().unwrap();
            assert_eq!(guard.put_calls, 1);
            assert_eq!(guard.delete_calls, 0);
            let raw = guard.wot_blob.as_ref().expect("uploaded self snapshot");
            let entries = humoco_market::open_all_multi_class_slot_blobs(raw, &my_x_sk).unwrap();
            assert_eq!(entries.len(), 1);
            let WotSelfDecodeOutcome::Verified(verified) = try_decode_verified_wot_self_snapshot(
                &entries[0],
                &id_ctx.my_did,
                crate::sync_client::current_unix_timestamp(),
            ) else {
                panic!("uploaded self snapshot must verify");
            };
            assert_eq!(verified.snapshot().own_contacts.get(&bob).unwrap().level, 2);
        }
        assert!(
            sync_state
                .wot_slot_etags_by_write_url
                .contains_key(&normalize_sync_url(&write_url)),
            "H7: self-sync PUT without tombstones must retain cached slot ETag"
        );
        assert!(
            sync_state
                .wot_tombstone_fp_by_write_url
                .contains_key(&self_snapshot_fp_key(&normalize_sync_url(&write_url))),
            "H7: self-sync PUT without tombstones must retain self fingerprint"
        );

        // Clearing own contacts triggers DELETE wot
        {
            let mut s = state.lock_service().unwrap();
            let reg = make_test_reg(&id_ctx.my_did);
            state.save_wot_register(&mut s, &reg, Some(pw)).unwrap();
        }
        uploaded_to = 0;
        sync_wot_upload_channel(
            &client,
            &state,
            &auth.token,
            &ui_prefs,
            &security_policy,
            None,
            &id_ctx,
            Some(false),
            crate::sync_client::current_unix_timestamp(),
            Some(pw),
            &mut sync_state,
            &mut uploaded_to,
            &mut err_tracker,
        )
        .await;
        assert!(
            err_tracker.errors.is_empty(),
            "unexpected delete errors: {:?}",
            err_tracker.errors
        );
        {
            let guard = srv_state.lock().unwrap();
            assert_eq!(guard.delete_calls, 1);
            assert!(guard.wot_blob.is_none());
        }

        shutdown_tx.send(()).expect("wot mock shutdown signal");
        srv_task.await.expect("wot mock server join");
    }

    #[tokio::test]
    async fn wot_put_412_triggers_pull_merge_retry_preserving_sibling_contact() {
        let dir_guard = TempDirGuard(crate::test_support::temp_test_dir("wot_412_merge"));
        let pw = "StrongPassword123!";
        let svc = crate::test_support::setup_test_app(
            &dir_guard.0,
            "Alice",
            crate::test_support::ALICE_PHRASE,
            pw,
        );
        let state = crate::test_support::create_test_state(svc);
        let auth = state
            .authorize_session(crate::state::RequiredAccess::Unlocked, Some(pw))
            .unwrap();
        let id_ctx = {
            let s = state.lock_service().unwrap();
            SyncIdentityContext::from_service(&s, Some(pw)).unwrap()
        };
        let alice_vk = id_ctx.my_ed_sk.verifying_key();
        let my_x_sk = human_money_core::crypto::ed25519_sk_to_x25519_sk(&id_ctx.my_ed_sk);
        let bob = make_test_did(2);
        let carol = make_test_did(3);

        // Pre-seed remote wot slot with sibling snapshot containing bob
        let sibling_snap = WotSelfSyncSnapshot {
            own_contacts: BTreeMap::from([(
                bob.clone(),
                humoco_wot::OwnTrustEntry {
                    level: 2,
                    desired_hops: 2,
                    updated_at: 200,
                },
            )]),
            tombstones: BTreeMap::new(),
            own_list_max_hops: 2,
            max_hops_updated_at: 0,
        };
        let now_ts = crate::sync_client::current_unix_timestamp();
        let (sibling_bytes, _) = encode_signed_wot_self_snapshot(
            &sibling_snap,
            &id_ctx.my_did,
            &id_ctx.my_ed_sk,
            now_ts,
        )
        .unwrap();
        let remote_blob = humoco_market::seal_multi_class_slot_blob(
            &[(sibling_bytes.as_slice(), &[alice_vk])],
            262_144,
        )
        .unwrap();

        let srv_state = Arc::new(Mutex::new(MockWotServerState {
            wot_blob: Some(remote_blob),
            etag: Some("\"etag-initial\"".to_string()),
            force_next_put_412: true,
            ..Default::default()
        }));
        let drop_pub = hex::encode([0x33u8; 32]);
        let (write_url, read_url, shutdown_tx, srv_task) =
            spawn_wot_slot_mock_server(Arc::clone(&srv_state), drop_pub.clone()).await;

        let ui_prefs = UiPreferences {
            wot_share_via_sync: false,
            ..Default::default()
        };
        let security_policy = SecurityPolicy {
            market_selected_syncs: vec![FrontendSyncDescriptor {
                write_url: write_url.clone(),
                read_url: read_url.clone(),
                slot_id: None,
                drop_pub,
                status: "active".to_string(),
                ..Default::default()
            }],
            ..Default::default()
        };
        {
            let mut s = state.lock_service().unwrap();
            let mut reg = make_test_reg(&id_ctx.my_did);
            reg.own_contacts.insert(
                carol.clone(),
                humoco_wot::OwnTrustEntry {
                    level: 3,
                    desired_hops: 2,
                    updated_at: 300,
                },
            );
            state.save_wot_register(&mut s, &reg, Some(pw)).unwrap();
        }

        let mut sync_state = StoredSyncState::default();
        let mut uploaded_to: usize = 0;
        let mut err_tracker = super::super::SyncErrorTracker::default();
        let client = sync_client::create_sync_http_client();
        let outcome = sync_wot_upload_channel(
            &client,
            &state,
            &auth.token,
            &ui_prefs,
            &security_policy,
            None,
            &id_ctx,
            Some(false),
            crate::sync_client::current_unix_timestamp(),
            Some(pw),
            &mut sync_state,
            &mut uploaded_to,
            &mut err_tracker,
        )
        .await;
        assert!(
            err_tracker.errors.is_empty(),
            "unexpected errors: {:?}",
            err_tracker.errors
        );
        assert_eq!(outcome.merged_self_snapshots.len(), 1);
        assert!(outcome.merged_self_snapshots[0]
            .snapshot()
            .own_contacts
            .contains_key(&bob));
        assert!(!outcome.merged_self_snapshots[0]
            .snapshot()
            .own_contacts
            .contains_key(&carol));

        {
            let guard = srv_state.lock().unwrap();
            assert_eq!(
                guard.put_calls, 2,
                "must pull-merge and retry PUT after 412"
            );
            let raw = guard.wot_blob.as_ref().unwrap();
            let entries = humoco_market::open_all_multi_class_slot_blobs(raw, &my_x_sk).unwrap();
            let WotSelfDecodeOutcome::Verified(uploaded) = try_decode_verified_wot_self_snapshot(
                &entries[0],
                &id_ctx.my_did,
                crate::sync_client::current_unix_timestamp(),
            ) else {
                panic!("uploaded 412-merged snapshot must verify");
            };
            assert_eq!(uploaded.snapshot().own_contacts.get(&bob).unwrap().level, 2);
            assert_eq!(
                uploaded.snapshot().own_contacts.get(&carol).unwrap().level,
                3
            );
        }

        shutdown_tx.send(()).expect("wot 412 mock shutdown signal");
        srv_task.await.expect("wot 412 mock server join");
    }

    #[test]
    fn k1_decode_rejects_wrong_signer_tampered_sig_future_skew_and_accepts_bounded_skew() {
        let alice_sk = SigningKey::from_bytes(&[41u8; 32]);
        let alice = human_money_core::crypto::create_user_id(&alice_sk.verifying_key()).unwrap();
        let mallory_sk = SigningKey::from_bytes(&[42u8; 32]);
        let mallory =
            human_money_core::crypto::create_user_id(&mallory_sk.verifying_key()).unwrap();
        let bob = make_test_did(3);
        let now = 1_795_000_000u64;

        let snap = WotSelfSyncSnapshot {
            own_contacts: BTreeMap::from([(
                bob.clone(),
                humoco_wot::OwnTrustEntry {
                    level: 2,
                    desired_hops: 2,
                    updated_at: 100,
                },
            )]),
            tombstones: BTreeMap::new(),
            own_list_max_hops: 2,
            max_hops_updated_at: 0,
        };
        let (wire_ok, fp_1) =
            encode_signed_wot_self_snapshot(&snap, &alice, &alice_sk, now + 300).unwrap();
        let (_, fp_2) =
            encode_signed_wot_self_snapshot(&snap, &alice, &alice_sk, now + 600).unwrap();
        assert_eq!(
            fp_1, fp_2,
            "K1: fingerprint must exclude signed_at so clock ticks do not trigger churn"
        );
        assert!(matches!(
            try_decode_verified_wot_self_snapshot(&wire_ok, &alice, now),
            WotSelfDecodeOutcome::Verified(_)
        ));
        assert!(matches!(
            try_decode_verified_wot_self_snapshot(&wire_ok, &alice, now - 1),
            WotSelfDecodeOutcome::CorruptOrLegacy(_)
        ));

        let (wrong_signer, _) =
            encode_signed_wot_self_snapshot(&snap, &mallory, &mallory_sk, now).unwrap();
        assert!(matches!(
            try_decode_verified_wot_self_snapshot(&wrong_signer, &alice, now),
            WotSelfDecodeOutcome::CorruptOrLegacy(_)
        ));

        let mut tampered: SignedWotSelfSyncWire = serde_json::from_slice(&wire_ok).unwrap();
        tampered.signed_at += 1;
        let tampered_bytes = serde_json::to_vec(&tampered).unwrap();
        assert!(matches!(
            try_decode_verified_wot_self_snapshot(&tampered_bytes, &alice, now + 500),
            WotSelfDecodeOutcome::CorruptOrLegacy(_)
        ));
    }

    #[tokio::test]
    async fn k1_legacy_unsigned_own_wot_slot_upgrades_cleanly_without_merging_attacker_contacts() {
        let dir_guard = TempDirGuard(crate::test_support::temp_test_dir("wot_legacy_upgrade"));
        let pw = "StrongPassword123!";
        let svc = crate::test_support::setup_test_app(
            &dir_guard.0,
            "Alice",
            crate::test_support::ALICE_PHRASE,
            pw,
        );
        let state = crate::test_support::create_test_state(svc);
        let auth = state
            .authorize_session(crate::state::RequiredAccess::Unlocked, Some(pw))
            .unwrap();
        let id_ctx = {
            let s = state.lock_service().unwrap();
            SyncIdentityContext::from_service(&s, Some(pw)).unwrap()
        };
        let alice_vk = id_ctx.my_ed_sk.verifying_key();
        let my_x_sk = human_money_core::crypto::ed25519_sk_to_x25519_sk(&id_ctx.my_ed_sk);
        let carol = make_test_did(3);
        let attacker = make_test_did(99);

        let legacy_unsigned = serde_json::to_vec(&serde_json::json!({
            "kind": WOT_SELF_SYNC_KIND,
            "ownContacts": {
                attacker.clone(): { "level": 3, "desiredHops": 2, "updatedAt": 9_999 }
            },
            "tombstones": {},
            "ownListMaxHops": 2,
            "maxHopsUpdatedAt": 0
        }))
        .unwrap();
        let legacy_blob = humoco_market::seal_multi_class_slot_blob(
            &[(legacy_unsigned.as_slice(), &[alice_vk])],
            262_144,
        )
        .unwrap();

        let srv_state = Arc::new(Mutex::new(MockWotServerState {
            wot_blob: Some(legacy_blob),
            etag: Some("\"etag-legacy-1\"".to_string()),
            force_next_put_412: true,
            ..Default::default()
        }));
        let drop_pub = hex::encode(
            SigningKey::from_bytes(&[0x34u8; 32])
                .verifying_key()
                .as_bytes(),
        );
        let (write_url, read_url, shutdown_tx, srv_task) =
            spawn_wot_slot_mock_server(Arc::clone(&srv_state), drop_pub.clone()).await;

        let ui_prefs = UiPreferences {
            wot_share_via_sync: false,
            ..Default::default()
        };
        let security_policy = SecurityPolicy {
            market_selected_syncs: vec![FrontendSyncDescriptor {
                write_url,
                read_url,
                slot_id: None,
                drop_pub,
                status: "active".to_string(),
                ..Default::default()
            }],
            ..Default::default()
        };
        {
            let mut s = state.lock_service().unwrap();
            let mut reg = make_test_reg(&id_ctx.my_did);
            reg.own_contacts.insert(
                carol.clone(),
                humoco_wot::OwnTrustEntry {
                    level: 2,
                    desired_hops: 2,
                    updated_at: 300,
                },
            );
            state.save_wot_register(&mut s, &reg, Some(pw)).unwrap();
        }

        let mut sync_state = StoredSyncState::default();
        let mut uploaded_to: usize = 0;
        let mut err_tracker = super::super::SyncErrorTracker::default();
        let client = sync_client::create_sync_http_client();
        let outcome = sync_wot_upload_channel(
            &client,
            &state,
            &auth.token,
            &ui_prefs,
            &security_policy,
            None,
            &id_ctx,
            Some(false),
            crate::sync_client::current_unix_timestamp(),
            Some(pw),
            &mut sync_state,
            &mut uploaded_to,
            &mut err_tracker,
        )
        .await;
        assert!(err_tracker.errors.is_empty(), "{:?}", err_tracker.errors);
        assert!(outcome.merged_self_snapshots.is_empty());

        {
            let guard = srv_state.lock().unwrap();
            assert_eq!(guard.put_calls, 2);
            let raw = guard.wot_blob.as_ref().unwrap();
            let entries = humoco_market::open_all_multi_class_slot_blobs(raw, &my_x_sk).unwrap();
            let WotSelfDecodeOutcome::Verified(upgraded) = try_decode_verified_wot_self_snapshot(
                &entries[0],
                &id_ctx.my_did,
                crate::sync_client::current_unix_timestamp(),
            ) else {
                panic!("upgraded own wot slot must verify");
            };
            assert!(!upgraded.snapshot().own_contacts.contains_key(&attacker));
            assert_eq!(
                upgraded.snapshot().own_contacts.get(&carol).unwrap().level,
                2
            );
        }

        shutdown_tx.send(()).unwrap();
        srv_task.await.unwrap();
    }

    #[tokio::test]
    async fn k1_future_format_v2_self_snapshot_hard_stops_without_overwriting() {
        let dir_guard = TempDirGuard(crate::test_support::temp_test_dir("wot_v2_stop"));
        let pw = "StrongPassword123!";
        let svc = crate::test_support::setup_test_app(
            &dir_guard.0,
            "Alice",
            crate::test_support::ALICE_PHRASE,
            pw,
        );
        let state = crate::test_support::create_test_state(svc);
        let auth = state
            .authorize_session(crate::state::RequiredAccess::Unlocked, Some(pw))
            .unwrap();
        let id_ctx = {
            let s = state.lock_service().unwrap();
            SyncIdentityContext::from_service(&s, Some(pw)).unwrap()
        };
        let alice_vk = id_ctx.my_ed_sk.verifying_key();
        let carol = make_test_did(3);

        let future_v2 = serde_json::to_vec(&serde_json::json!({
            "kind": "hmc_wot_self_sync_v2",
            "futureField": 42
        }))
        .unwrap();
        let future_blob = humoco_market::seal_multi_class_slot_blob(
            &[(future_v2.as_slice(), &[alice_vk])],
            262_144,
        )
        .unwrap();

        let srv_state = Arc::new(Mutex::new(MockWotServerState {
            wot_blob: Some(future_blob.clone()),
            etag: Some("\"etag-v2\"".to_string()),
            force_next_put_412: true,
            ..Default::default()
        }));
        let drop_pub = hex::encode([0x35u8; 32]);
        let (write_url, read_url, shutdown_tx, srv_task) =
            spawn_wot_slot_mock_server(Arc::clone(&srv_state), drop_pub.clone()).await;

        let ui_prefs = UiPreferences {
            wot_share_via_sync: false,
            ..Default::default()
        };
        let security_policy = SecurityPolicy {
            market_selected_syncs: vec![FrontendSyncDescriptor {
                write_url,
                read_url,
                slot_id: None,
                drop_pub,
                status: "active".to_string(),
                ..Default::default()
            }],
            ..Default::default()
        };
        {
            let mut s = state.lock_service().unwrap();
            let mut reg = make_test_reg(&id_ctx.my_did);
            reg.own_contacts.insert(
                carol,
                humoco_wot::OwnTrustEntry {
                    level: 2,
                    desired_hops: 2,
                    updated_at: 300,
                },
            );
            state.save_wot_register(&mut s, &reg, Some(pw)).unwrap();
        }

        let mut sync_state = StoredSyncState::default();
        let mut uploaded_to: usize = 0;
        let mut err_tracker = super::super::SyncErrorTracker::default();
        let client = sync_client::create_sync_http_client();
        sync_wot_upload_channel(
            &client,
            &state,
            &auth.token,
            &ui_prefs,
            &security_policy,
            None,
            &id_ctx,
            Some(false),
            crate::sync_client::current_unix_timestamp(),
            Some(pw),
            &mut sync_state,
            &mut uploaded_to,
            &mut err_tracker,
        )
        .await;

        assert!(err_tracker
            .errors
            .iter()
            .any(|e| e.contains("hmc_wot_self_sync_v2")));
        {
            let guard = srv_state.lock().unwrap();
            assert_eq!(guard.put_calls, 1, "must NOT overwrite after 412 on v2");
            assert_eq!(guard.wot_blob.as_ref(), Some(&future_blob));
        }

        shutdown_tx.send(()).unwrap();
        srv_task.await.unwrap();
    }

    fn setup_wot_test_wallet(
        name: &str,
        dir_prefix: &str,
        pw: &str,
        bob: &str,
    ) -> (TempDirGuard, AppState, SessionToken, SyncIdentityContext) {
        let dir_guard = TempDirGuard(crate::test_support::temp_test_dir(dir_prefix));
        let svc = crate::test_support::setup_test_app(
            &dir_guard.0,
            name,
            crate::test_support::ALICE_PHRASE,
            pw,
        );
        let state = crate::test_support::create_test_state(svc);
        let auth = state
            .authorize_session(crate::state::RequiredAccess::Unlocked, Some(pw))
            .unwrap();
        let id_ctx = {
            let mut s = state.lock_service().unwrap();
            let id_ctx = SyncIdentityContext::from_service(&s, Some(pw)).unwrap();
            let mut reg = make_test_reg(&id_ctx.my_did);
            reg.own_contacts.insert(
                bob.to_string(),
                humoco_wot::OwnTrustEntry {
                    level: 2,
                    desired_hops: 2,
                    updated_at: 100,
                },
            );
            state.save_wot_register(&mut s, &reg, Some(pw)).unwrap();
            id_ctx
        };
        (dir_guard, state, auth.token, id_ctx)
    }

    #[allow(clippy::too_many_arguments)]
    async fn run_wot_upload_for_test(
        client: &reqwest::Client,
        state: &AppState,
        token: &SessionToken,
        security_policy: &SecurityPolicy,
        id_ctx: &SyncIdentityContext,
        force_upload: bool,
        now_ts: u64,
        pw: &str,
        sync_state: &mut StoredSyncState,
    ) -> (usize, Vec<String>) {
        let ui_prefs = UiPreferences {
            wot_share_via_sync: false,
            ..Default::default()
        };
        let mut uploaded_to = 0usize;
        let mut err_tracker = super::super::SyncErrorTracker::default();
        sync_wot_upload_channel(
            client,
            state,
            token,
            &ui_prefs,
            security_policy,
            None,
            id_ctx,
            Some(force_upload),
            now_ts,
            Some(pw),
            sync_state,
            &mut uploaded_to,
            &mut err_tracker,
        )
        .await;
        (uploaded_to, err_tracker.errors)
    }

    #[tokio::test]
    async fn wot_php_shared_hosting_upload_poll_reupload_succeeds_without_412() {
        let pw = "StrongPassword123!";
        let bob = make_test_did(2);
        let (_dir_guard, state, token, id_ctx) =
            setup_wot_test_wallet("Alice", "wot_php_shared_etag", pw, &bob);

        let admin_pub = crate::test_support::test_ed25519_pub_hex(0x44);
        let server =
            crate::test_support::MockSyncServer::start("d-php-wot".to_string(), admin_pub.clone())
                .await;
        server
            .static_get_opaque_etags
            .store(true, std::sync::atomic::Ordering::SeqCst);

        let write_url = format!("{}/sync.php", server.base_url);
        let read_url = format!("{}/{}", server.base_url, server.data_dir);
        let norm_write = normalize_sync_url(&write_url);
        let drop_desc = humoco_market::DropDescriptor {
            write_url: write_url.clone(),
            read_url: read_url.clone(),
            slot_id: None,
            drop_pub: admin_pub.clone(),
        };
        let slot_pk = DropChannelSigner::from_identity(&id_ctx, &drop_desc)
            .derive_slot_pubkey()
            .unwrap();
        server.members.lock().unwrap().push(slot_pk.clone());

        let ui_prefs = UiPreferences {
            wot_share_via_sync: false,
            ..Default::default()
        };
        let security_policy = SecurityPolicy {
            market_selected_syncs: vec![FrontendSyncDescriptor {
                write_url,
                read_url: read_url.clone(),
                slot_id: None,
                drop_pub: admin_pub,
                status: "active".to_string(),
                ..Default::default()
            }],
            ..Default::default()
        };

        let client = sync_client::create_sync_http_client();
        let mut sync_state = StoredSyncState::default();
        let now_ts = sync_client::current_unix_timestamp();

        let (uploaded1, errs1) = run_wot_upload_for_test(
            &client,
            &state,
            &token,
            &security_policy,
            &id_ctx,
            false,
            now_ts,
            pw,
            &mut sync_state,
        )
        .await;
        assert!(errs1.is_empty(), "upload1: {:?}", errs1);
        assert_eq!(uploaded1, 1);

        let slot_bytes = server
            .slots
            .lock()
            .unwrap()
            .get(&format!("{}.wot", slot_pk))
            .cloned()
            .expect("wot slot uploaded");
        let expected_sha = sync_client::slot_content_etag(&slot_bytes);
        assert_eq!(
            sync_state
                .wot_slot_etags_by_write_url
                .get(&norm_write)
                .map(String::as_str),
            Some(expected_sha.as_str())
        );

        let mut poll_errors = super::super::SyncErrorTracker::default();
        let poll1 = super::super::channel_reader::poll_sync_channels(
            &client,
            &state,
            &token,
            &ui_prefs,
            &security_policy,
            None,
            &id_ctx,
            now_ts,
            Some(pw),
            &mut sync_state,
            &mut poll_errors,
        )
        .await;
        assert!(
            poll_errors.errors.is_empty(),
            "poll1: {:?}",
            poll_errors.errors
        );
        assert_eq!(poll1.decoded_wot_self_snapshots.len(), 1);
        assert_eq!(
            sync_state
                .wot_slot_etags_by_write_url
                .get(&norm_write)
                .map(String::as_str),
            Some(expected_sha.as_str())
        );
        let cached_read_etag = sync_state
            .slot_etags
            .get(&own_wot_etag_key(&read_url, &slot_pk))
            .expect("own_wot read ETag must be cached");
        assert!(cached_read_etag.contains("-apache-"));

        let poll2 = super::super::channel_reader::poll_sync_channels(
            &client,
            &state,
            &token,
            &ui_prefs,
            &security_policy,
            None,
            &id_ctx,
            now_ts,
            Some(pw),
            &mut sync_state,
            &mut poll_errors,
        )
        .await;
        assert!(poll2.decoded_wot_self_snapshots.is_empty());

        let reqs_before = *server.request_count.lock().unwrap();
        let (uploaded2, errs2) = run_wot_upload_for_test(
            &client,
            &state,
            &token,
            &security_policy,
            &id_ctx,
            true,
            now_ts + 1,
            pw,
            &mut sync_state,
        )
        .await;
        assert!(errs2.is_empty(), "re-upload: {:?}", errs2);
        assert_eq!(uploaded2, 1);
        assert_eq!(*server.request_count.lock().unwrap() - reqs_before, 1);
    }

    #[tokio::test]
    async fn wot_self_heals_poisoned_apache_etag_via_412_merge_retry() {
        let dir_guard = TempDirGuard(crate::test_support::temp_test_dir("wot_self_heal_412"));
        let pw = "StrongPassword123!";
        let svc = crate::test_support::setup_test_app(
            &dir_guard.0,
            "Alice",
            crate::test_support::ALICE_PHRASE,
            pw,
        );
        let state = crate::test_support::create_test_state(svc);
        let auth = state
            .authorize_session(crate::state::RequiredAccess::Unlocked, Some(pw))
            .unwrap();
        let id_ctx = {
            let s = state.lock_service().unwrap();
            SyncIdentityContext::from_service(&s, Some(pw)).unwrap()
        };
        let alice_vk = id_ctx.my_ed_sk.verifying_key();
        let bob = make_test_did(2);
        let carol = make_test_did(3);

        let sibling_snap = WotSelfSyncSnapshot {
            own_contacts: BTreeMap::from([(
                bob.clone(),
                humoco_wot::OwnTrustEntry {
                    level: 2,
                    desired_hops: 2,
                    updated_at: 200,
                },
            )]),
            tombstones: BTreeMap::new(),
            own_list_max_hops: 2,
            max_hops_updated_at: 0,
        };
        let now_ts = sync_client::current_unix_timestamp();
        let (sibling_bytes, _) = encode_signed_wot_self_snapshot(
            &sibling_snap,
            &id_ctx.my_did,
            &id_ctx.my_ed_sk,
            now_ts,
        )
        .unwrap();
        let remote_blob = humoco_market::seal_multi_class_slot_blob(
            &[(sibling_bytes.as_slice(), &[alice_vk])],
            262_144,
        )
        .unwrap();

        let srv_state = Arc::new(Mutex::new(MockWotServerState {
            wot_blob: Some(remote_blob),
            etag: None,
            put_calls: 0,
            delete_calls: 0,
            force_next_put_412: false,
            enforce_if_match: true,
            static_get_opaque_etag: true,
        }));
        let drop_pub = hex::encode([0x35u8; 32]);
        let (write_url, read_url, shutdown_tx, srv_task) =
            spawn_wot_slot_mock_server(Arc::clone(&srv_state), drop_pub.clone()).await;

        let ui_prefs = UiPreferences {
            wot_share_via_sync: false,
            ..Default::default()
        };
        let security_policy = SecurityPolicy {
            market_selected_syncs: vec![FrontendSyncDescriptor {
                write_url: write_url.clone(),
                read_url: read_url.clone(),
                slot_id: None,
                drop_pub,
                status: "active".to_string(),
                ..Default::default()
            }],
            ..Default::default()
        };
        {
            let mut s = state.lock_service().unwrap();
            let mut reg = make_test_reg(&id_ctx.my_did);
            reg.own_contacts.insert(
                carol.clone(),
                humoco_wot::OwnTrustEntry {
                    level: 3,
                    desired_hops: 2,
                    updated_at: 300,
                },
            );
            state.save_wot_register(&mut s, &reg, Some(pw)).unwrap();
        }

        // Pre-poison cache with an Apache opaque ETag from an older client version
        let mut sync_state = StoredSyncState::default();
        let norm_write = normalize_sync_url(&write_url);
        sync_state
            .wot_slot_etags_by_write_url
            .insert(norm_write.clone(), "8b4-628bc901f234".to_string());

        let mut uploaded_to: usize = 0;
        let mut err_tracker = super::super::SyncErrorTracker::default();
        let client = sync_client::create_sync_http_client();
        sync_wot_upload_channel(
            &client,
            &state,
            &auth.token,
            &ui_prefs,
            &security_policy,
            None,
            &id_ctx,
            Some(false),
            now_ts,
            Some(pw),
            &mut sync_state,
            &mut uploaded_to,
            &mut err_tracker,
        )
        .await;

        assert!(
            err_tracker.errors.is_empty(),
            "self-healing 412 retry must succeed: {:?}",
            err_tracker.errors
        );
        assert_eq!(uploaded_to, 1);

        {
            let guard = srv_state.lock().unwrap();
            assert_eq!(
                guard.put_calls, 2,
                "must fail once with 412 then heal on retry #1"
            );
            let final_sha = sync_client::slot_content_etag(guard.wot_blob.as_ref().unwrap());
            assert_eq!(
                sync_state
                    .wot_slot_etags_by_write_url
                    .get(&norm_write)
                    .map(String::as_str),
                Some(final_sha.as_str())
            );
        }
        shutdown_tx.send(()).unwrap();
        srv_task.await.unwrap();
    }
}
