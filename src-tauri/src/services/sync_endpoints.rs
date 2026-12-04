use crate::models::{FrontendError, FrontendSyncDescriptor, FrontendSyncReplacementTarget};
use crate::sync_client;

/// Canonical URL normalization for sync endpoints and probe cache lookups.
/// Lowercases scheme and host (via `url::Url`) while preserving path case and stripping trailing slashes.
pub(crate) fn normalize_sync_url(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Ok(parsed) = url::Url::parse(trimmed) {
        parsed.as_str().trim_end_matches('/').to_string()
    } else {
        trimmed.trim_end_matches('/').to_string()
    }
}

/// Validates and normalizes an Ed25519 drop public key to lowercase 64-char hex,
/// rejecting malformed, off-curve, and weak small-order points.
pub(crate) fn canonical_drop_pub_hex(raw: &str) -> Result<String, FrontendError> {
    let clean = raw.trim().to_ascii_lowercase();
    humoco_market::parse_ed25519_pubkey_hex64(&clean)
        .map(|_| clean)
        .map_err(|e| FrontendError::from(e.to_string()))
}

/// Returns `true` when an endpoint status indicates permanent/active revocation.
pub(crate) fn is_endpoint_revoked(status: &str) -> bool {
    status.trim().eq_ignore_ascii_case("revoked")
}

/// Returns `true` when two endpoints share a normalized non-empty `read_url` or `write_url`.
pub(crate) fn endpoints_overlap(a_read: &str, a_write: &str, b_read: &str, b_write: &str) -> bool {
    let ar = normalize_sync_url(a_read);
    let aw = normalize_sync_url(a_write);
    let br = normalize_sync_url(b_read);
    let bw = normalize_sync_url(b_write);
    (!ar.is_empty() && (ar == br || ar == bw)) || (!aw.is_empty() && (aw == br || aw == bw))
}

/// Returns `true` when two sync descriptors share a normalized `read_url` or `write_url`.
pub(crate) fn descriptors_overlap(a: &FrontendSyncDescriptor, b: &FrontendSyncDescriptor) -> bool {
    endpoints_overlap(&a.read_url, &a.write_url, &b.read_url, &b.write_url)
}

/// Returns `true` when both `drop_pub` strings are non-empty and match case-insensitively after trimming.
pub(crate) fn drop_pub_matches(a: &str, b: &str) -> bool {
    let a_t = a.trim();
    let b_t = b.trim();
    !a_t.is_empty() && a_t.eq_ignore_ascii_case(b_t)
}

/// Checks whether two overlapping descriptors are compatible under key pinning:
/// either key is unpinned/empty, or both keys match.
pub(crate) fn descriptors_compatible_for_policy(
    sel: &FrontendSyncDescriptor,
    ep: &FrontendSyncDescriptor,
) -> bool {
    if !descriptors_overlap(sel, ep) {
        return false;
    }
    let s_dp = sel.drop_pub.trim();
    let e_dp = ep.drop_pub.trim();
    s_dp.is_empty() || e_dp.is_empty() || s_dp.eq_ignore_ascii_case(e_dp)
}

/// Canonical deduplication key for a sync descriptor (`write_url` preferred, fallback `read_url`).
pub fn sync_endpoint_key(d: &FrontendSyncDescriptor) -> String {
    let w = normalize_sync_url(&d.write_url);
    if !w.is_empty() {
        w
    } else {
        normalize_sync_url(&d.read_url)
    }
}

/// Strict validation for a revocation replacement target (`write_url`, `read_url`, `drop_pub` all required and valid).
pub(crate) fn validate_replacement_target(
    rep: &FrontendSyncReplacementTarget,
) -> Result<(), FrontendError> {
    let write = rep.write_url.trim();
    let read = rep.read_url.trim();
    if write.is_empty() || read.is_empty() || rep.drop_pub.trim().is_empty() {
        return Err(FrontendError::from(
            "Replacement sync target must specify writeUrl, readUrl, and dropPub".to_string(),
        ));
    }
    sync_client::validate_sync_url(write).map_err(FrontendError::from)?;
    sync_client::validate_sync_read_url(read).map_err(FrontendError::from)?;
    canonical_drop_pub_hex(&rep.drop_pub).map_err(|e| {
        FrontendError::from(format!(
            "Invalid replacement dropPub '{}': {}",
            rep.drop_pub, e.message
        ))
    })?;
    Ok(())
}

/// Strict validation for a fully configured upload/selected sync descriptor (`write_url`, `read_url`, `drop_pub` required).
pub(crate) fn validate_upload_sync_descriptor(
    d: &FrontendSyncDescriptor,
) -> Result<(), FrontendError> {
    let write = d.write_url.trim();
    let read = d.read_url.trim();
    if write.is_empty() || read.is_empty() || d.drop_pub.trim().is_empty() {
        return Err(FrontendError::from(
            "Sync descriptor must specify writeUrl, readUrl, and dropPub".to_string(),
        ));
    }
    sync_client::validate_sync_url(write).map_err(FrontendError::from)?;
    sync_client::validate_sync_read_url(read).map_err(FrontendError::from)?;
    canonical_drop_pub_hex(&d.drop_pub).map_err(|e| {
        FrontendError::from(format!("Invalid drop_pub '{}': {}", d.drop_pub, e.message))
    })?;
    if let Some(ref sid) = d.slot_id {
        humoco_market::parse_slot_id(sid.trim())
            .map_err(|e| FrontendError::from(format!("Invalid slot_id '{}': {}", sid, e)))?;
    }
    if let Some(ref rep) = d.replacement {
        validate_replacement_target(rep)?;
    }
    Ok(())
}

/// Strict validation for a contact sync descriptor.
///
/// Rejects malformed URLs, weak/non-64-hex Ed25519 `drop_pub`, invalid `slot_id`,
/// or incomplete/malformed `replacement`, while preserving unprobed `write_url`-only
/// QR imports (`read_url`, `drop_pub`, `slot_id` empty and `replacement` `None`).
pub(crate) fn validate_contact_sync_descriptor(
    d: &FrontendSyncDescriptor,
) -> Result<(), FrontendError> {
    let write = d.write_url.trim();
    let read = d.read_url.trim();
    let drop_pub = d.drop_pub.trim();
    if write.is_empty() && read.is_empty() {
        return Err(FrontendError::from(
            "Sync endpoint must specify writeUrl or readUrl".to_string(),
        ));
    }
    if !write.is_empty() {
        sync_client::validate_sync_url(write).map_err(FrontendError::from)?;
    }
    if !read.is_empty() {
        sync_client::validate_sync_read_url(read).map_err(FrontendError::from)?;
    }
    if !drop_pub.is_empty() {
        canonical_drop_pub_hex(drop_pub).map_err(|e| {
            FrontendError::from(format!(
                "Invalid sync dropPub '{}': {}",
                d.drop_pub, e.message
            ))
        })?;
    }
    if let Some(ref sid) = d.slot_id {
        if !sid.trim().is_empty() {
            humoco_market::parse_slot_id(sid.trim()).map_err(|e| {
                FrontendError::from(format!("Invalid sync slotId '{}': {}", sid, e))
            })?;
        }
    }
    if let Some(ref rep) = d.replacement {
        validate_replacement_target(rep)?;
    }
    Ok(())
}

/// Strict validation over a contact's sync descriptor slice.
pub(crate) fn validate_contact_sync_descriptors(
    syncs: &[FrontendSyncDescriptor],
) -> Result<(), FrontendError> {
    for d in syncs {
        validate_contact_sync_descriptor(d)?;
    }
    Ok(())
}

/// Sanitizes untrusted network `DropDescriptor` slices (e.g. `SdCard.payload.drops`, PoST `reply_drops`):
/// normalizes keys/URLs, validates SSRF & Ed25519 pinning, filters malformed entries, and deduplicates
/// up to `max_len` without aborting on a single bad peer entry.
pub(crate) fn sanitize_untrusted_sync_descriptors(
    raw: &[humoco_market::DropDescriptor],
    max_len: usize,
) -> Vec<FrontendSyncDescriptor> {
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for d in raw {
        if out.len() >= max_len {
            break;
        }
        let write_url = d.write_url.trim().to_string();
        let read_url = d.read_url.trim().to_string();
        if sync_client::validate_sync_url(&write_url).is_err()
            || sync_client::validate_sync_read_url(&read_url).is_err()
        {
            continue;
        }
        let Ok(drop_pub) = canonical_drop_pub_hex(&d.drop_pub) else {
            continue;
        };
        let slot_id = match d
            .slot_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(sid) => {
                if humoco_market::parse_slot_id(sid).is_err() {
                    continue;
                }
                Some(sid.to_string())
            }
            None => None,
        };
        let dedup_key = format!(
            "{}\x00{}",
            normalize_sync_url(&write_url),
            slot_id.as_deref().unwrap_or("")
        );
        if !seen.insert(dedup_key) {
            continue;
        }
        out.push(FrontendSyncDescriptor {
            write_url,
            read_url,
            slot_id,
            drop_pub,
            status: "active".to_string(),
            ..Default::default()
        });
    }
    out
}

/// Sanitizes untrusted `FrontendSyncDescriptor` slices (e.g. IPC `recipient_syncs`, card/reply DTOs):
/// excludes revoked or malformed endpoints, normalizes `drop_pub`/`slot_id`, and drops invalid `replacement` targets.
pub(crate) fn sanitize_untrusted_frontend_sync_descriptors(
    raw: &[FrontendSyncDescriptor],
    max_len: usize,
) -> Vec<FrontendSyncDescriptor> {
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for d in raw {
        if out.len() >= max_len {
            break;
        }
        if is_endpoint_revoked(&d.status) {
            continue;
        }
        let write_url = d.write_url.trim().to_string();
        let read_url = d.read_url.trim().to_string();
        if sync_client::validate_sync_url(&write_url).is_err()
            || sync_client::validate_sync_read_url(&read_url).is_err()
        {
            continue;
        }
        let Ok(drop_pub) = canonical_drop_pub_hex(&d.drop_pub) else {
            continue;
        };
        let slot_id = match d
            .slot_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(sid) => {
                if humoco_market::parse_slot_id(sid).is_err() {
                    continue;
                }
                Some(sid.to_string())
            }
            None => None,
        };
        let dedup_key = format!(
            "{}\x00{}",
            normalize_sync_url(&write_url),
            slot_id.as_deref().unwrap_or("")
        );
        if !seen.insert(dedup_key) {
            continue;
        }
        let mut sanitized = d.clone();
        sanitized.write_url = write_url;
        sanitized.read_url = read_url;
        sanitized.slot_id = slot_id;
        sanitized.drop_pub = drop_pub;
        sanitized.replacement = sanitized
            .replacement
            .as_ref()
            .filter(|rep| validate_replacement_target(rep).is_ok())
            .map(|rep| FrontendSyncReplacementTarget {
                write_url: rep.write_url.trim().to_string(),
                read_url: rep.read_url.trim().to_string(),
                drop_pub: canonical_drop_pub_hex(&rep.drop_pub).unwrap_or_default(),
            });
        out.push(sanitized);
    }
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum SyncEndpointKind {
    Own,
    Contact,
    Public,
}

impl SyncEndpointKind {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Own => "own",
            Self::Contact => "contact",
            Self::Public => "public",
        }
    }

    pub(crate) fn auto_tier(self) -> u8 {
        match self {
            Self::Own => 0,
            Self::Contact => 1,
            Self::Public => 2,
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct ResolvedSyncCandidate {
    pub descriptor: FrontendSyncDescriptor,
    pub kind: SyncEndpointKind,
    pub source_label: String,
    pub trust_level: Option<u8>,
    pub status: String,
    pub is_authorized: bool,
    pub is_paused: bool,
    pub is_selected: bool,
    pub active_rank: Option<u8>,
    pub register_url: Option<String>,
    pub access_pubkey: Option<String>,
    pub authorized_channels: Vec<String>,
    pub norm_key: String,
    pub public_enabled: bool,
    pub is_starter_sync: bool,
    pub registration_mode: Option<String>,
    pub backup_ttl_days: Option<u32>,
    pub source_order: usize,
    pub additional_source_count: usize,
    seen_source_labels: Vec<String>,
}

fn normalized_url_aliases(d: &FrontendSyncDescriptor) -> Vec<String> {
    let mut aliases = Vec::with_capacity(2);
    let w = normalize_sync_url(&d.write_url);
    if !w.is_empty() {
        aliases.push(w);
    }
    let r = normalize_sync_url(&d.read_url);
    if !r.is_empty() && !aliases.contains(&r) {
        aliases.push(r);
    }
    aliases
}

fn find_custom_priority_pos(
    priority_urls: &[String],
    descriptor: &FrontendSyncDescriptor,
) -> Option<usize> {
    if priority_urls.is_empty() {
        return None;
    }
    let aliases = normalized_url_aliases(descriptor);
    priority_urls.iter().position(|raw| {
        let norm = normalize_sync_url(raw);
        !norm.is_empty() && aliases.iter().any(|a| a == &norm)
    })
}

pub(crate) fn is_url_in_disabled_set(
    disabled_set: &std::collections::HashSet<String>,
    descriptor: &FrontendSyncDescriptor,
) -> bool {
    if disabled_set.is_empty() {
        return false;
    }
    normalized_url_aliases(descriptor)
        .iter()
        .any(|a| disabled_set.contains(a))
}

fn is_valid_usable_descriptor(d: &FrontendSyncDescriptor) -> bool {
    let write_trimmed = d.write_url.trim();
    let read_trimmed = d.read_url.trim();
    if sync_client::validate_sync_url(write_trimmed).is_err()
        || sync_client::validate_sync_read_url(read_trimmed).is_err()
    {
        return false;
    }
    if canonical_drop_pub_hex(&d.drop_pub).is_err() {
        return false;
    }
    if let Some(sid) = d
        .slot_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if humoco_market::parse_slot_id(sid).is_err() {
            return false;
        }
    }
    true
}

/// Canonical unified resolver combining `own_sync`, `policy.market_selected_syncs`, optional
/// contact/card descriptors, and `policy.public_syncs`, sorted by `policy.sync_priority_urls`
/// (when present) or Auto-Order (`Own > Contact (WoT 3..1, healthy, recent) > Public`),
/// assigning `active_rank` (`Some(1..=3)`) to the top 3 non-paused, authorized, non-revoked endpoints.
pub(crate) fn resolve_all_sync_candidates(
    policy: &crate::settings::SecurityPolicy,
    own_sync: Option<&FrontendSyncDescriptor>,
    contact_entries: &[(FrontendSyncDescriptor, Option<u8>, String)],
    my_prefix: Option<&str>,
) -> Vec<ResolvedSyncCandidate> {
    let disabled_set: std::collections::HashSet<String> = policy
        .disabled_sync_urls
        .iter()
        .map(|u| normalize_sync_url(u))
        .filter(|u| !u.is_empty())
        .collect();

    let mut ordered_keys: Vec<String> = Vec::new();
    let mut map: std::collections::HashMap<String, ResolvedSyncCandidate> =
        std::collections::HashMap::new();
    let mut next_source_order: usize = 0;

    let find_existing_key = |ordered: &[String],
                             entries: &std::collections::HashMap<String, ResolvedSyncCandidate>,
                             desc: &FrontendSyncDescriptor|
     -> Option<String> {
        let k = sync_endpoint_key(desc);
        if !k.is_empty() && entries.contains_key(&k) {
            return Some(k);
        }
        ordered
            .iter()
            .find(|existing_k| {
                entries
                    .get(*existing_k)
                    .is_some_and(|c| descriptors_overlap(&c.descriptor, desc))
            })
            .cloned()
    };

    let merge_descriptor_status =
        |existing: &mut ResolvedSyncCandidate, incoming: &FrontendSyncDescriptor| {
            if is_endpoint_revoked(&incoming.status)
                || (incoming.status.eq_ignore_ascii_case("deprecating")
                    && !is_endpoint_revoked(&existing.status))
            {
                existing.descriptor.status = incoming.status.clone();
                existing.descriptor.sunset_at = incoming.sunset_at;
                existing.descriptor.revocation_reason = incoming.revocation_reason.clone();
                existing.descriptor.replacement = incoming.replacement.clone();
            } else if incoming.status.eq_ignore_ascii_case("unreachable")
                && !is_endpoint_revoked(&existing.descriptor.status)
                && !existing
                    .descriptor
                    .status
                    .eq_ignore_ascii_case("deprecating")
                && !existing
                    .descriptor
                    .status
                    .eq_ignore_ascii_case("pending_auth")
            {
                existing.descriptor.status = "unreachable".to_string();
                existing.descriptor.fail_count = existing
                    .descriptor
                    .fail_count
                    .max(incoming.fail_count.max(1));
            } else if (existing.descriptor.status.is_empty()
                || existing.descriptor.status == "unverified")
                && !incoming.status.is_empty()
                && incoming.status != "unverified"
            {
                existing.descriptor.status = incoming.status.clone();
            }
            if existing.descriptor.write_url.trim().is_empty()
                && !incoming.write_url.trim().is_empty()
            {
                existing.descriptor.write_url = incoming.write_url.clone();
            }
            if existing.descriptor.read_url.trim().is_empty()
                && !incoming.read_url.trim().is_empty()
            {
                existing.descriptor.read_url = incoming.read_url.clone();
            }
            if existing.descriptor.drop_pub.trim().is_empty()
                && !incoming.drop_pub.trim().is_empty()
            {
                existing.descriptor.drop_pub = incoming.drop_pub.clone();
            }
            existing.descriptor.last_seen_at =
                match (existing.descriptor.last_seen_at, incoming.last_seen_at) {
                    (Some(a), Some(b)) => Some(a.max(b)),
                    (a, b) => a.or(b),
                };
        };

    // 1. Own Sync (highest default tier = 0)
    if let Some(own) = own_sync {
        if !own.write_url.trim().is_empty() && !own.read_url.trim().is_empty() {
            let mut desc = own.clone();
            if desc.status.trim().is_empty() || desc.status.eq_ignore_ascii_case("unverified") {
                desc.status = "active".to_string();
            }
            let norm_key = sync_endpoint_key(&desc);
            if !norm_key.is_empty() {
                let status = desc.status.clone();
                let is_revoked = is_endpoint_revoked(&status);
                let is_paused = !is_revoked && is_url_in_disabled_set(&disabled_set, &desc);
                let is_authorized = status == "active" || status == "deprecating";
                ordered_keys.push(norm_key.clone());
                map.insert(
                    norm_key.clone(),
                    ResolvedSyncCandidate {
                        descriptor: desc,
                        kind: SyncEndpointKind::Own,
                        source_label: "Eigener Sync-Dienst".to_string(),
                        trust_level: None,
                        status,
                        is_authorized,
                        is_paused,
                        is_selected: false,
                        active_rank: None,
                        register_url: None,
                        access_pubkey: None,
                        authorized_channels: vec![
                            "post".to_string(),
                            "card".to_string(),
                            "wot".to_string(),
                            "backup".to_string(),
                            "media".to_string(),
                        ],
                        norm_key,
                        public_enabled: true,
                        is_starter_sync: false,
                        registration_mode: None,
                        backup_ttl_days: None,
                        source_order: {
                            let idx = next_source_order;
                            next_source_order += 1;
                            idx
                        },
                        additional_source_count: 0,
                        seen_source_labels: Vec::new(),
                    },
                );
            }
        }
    }

    let is_generic_sync_label = |s: &str| {
        let t = s.trim();
        t.is_empty() || t == "Visitenkarte" || t == "Ausgewählter Sync-Dienst" || t == "Kontakt"
    };
    let record_source_label = |seen: &mut Vec<String>, label: &str| {
        let t = label.trim();
        if !is_generic_sync_label(t) && !seen.iter().any(|x| x == t) {
            seen.push(t.to_string());
        }
    };

    // 2. Contact / Card / Manually selected descriptors
    for (raw_desc, trust_level, label) in contact_entries {
        let mut desc = raw_desc.clone();
        if desc.status.trim().is_empty() {
            desc.status = "unverified".to_string();
        }
        let norm_key = sync_endpoint_key(&desc);
        if norm_key.is_empty() {
            continue;
        }
        if let Some(existing_key) = find_existing_key(&ordered_keys, &map, &desc) {
            if let Some(existing) = map.get_mut(&existing_key) {
                let prev_trust = existing.trust_level;
                merge_descriptor_status(existing, &desc);
                existing.trust_level = match (prev_trust, *trust_level) {
                    (Some(a), Some(b)) => Some(a.max(b)),
                    (a, b) => a.or(b),
                };
                record_source_label(&mut existing.seen_source_labels, label);
                if existing.kind == SyncEndpointKind::Contact && !label.trim().is_empty() {
                    let higher_trust = match (prev_trust, *trust_level) {
                        (Some(prev), Some(next)) => next > prev,
                        (None, Some(_)) => true,
                        _ => false,
                    };
                    if is_generic_sync_label(&existing.source_label)
                        || (higher_trust && !is_generic_sync_label(label))
                    {
                        existing.source_label = label.trim().to_string();
                    }
                }
            }
        } else {
            let status = desc.status.clone();
            let is_revoked = is_endpoint_revoked(&status);
            let is_paused = !is_revoked && is_url_in_disabled_set(&disabled_set, &desc);
            let is_authorized = (status == "active" || status == "deprecating")
                && is_valid_usable_descriptor(&desc);
            let mut seen_source_labels = Vec::new();
            record_source_label(&mut seen_source_labels, label);
            ordered_keys.push(norm_key.clone());
            map.insert(
                norm_key.clone(),
                ResolvedSyncCandidate {
                    descriptor: desc,
                    kind: SyncEndpointKind::Contact,
                    source_label: if label.trim().is_empty() {
                        "Kontakt".to_string()
                    } else {
                        label.trim().to_string()
                    },
                    trust_level: *trust_level,
                    status,
                    is_authorized,
                    is_paused,
                    is_selected: false,
                    active_rank: None,
                    register_url: None,
                    access_pubkey: None,
                    authorized_channels: Vec::new(),
                    norm_key,
                    public_enabled: true,
                    is_starter_sync: false,
                    registration_mode: None,
                    backup_ttl_days: None,
                    source_order: {
                        let idx = next_source_order;
                        next_source_order += 1;
                        idx
                    },
                    additional_source_count: 0,
                    seen_source_labels,
                },
            );
        }
    }

    // 3. Previously persisted selected syncs
    for sel in &policy.market_selected_syncs {
        let mut desc = sel.clone();
        if desc.status.trim().is_empty() {
            desc.status = "active".to_string();
        }
        let norm_key = sync_endpoint_key(&desc);
        if norm_key.is_empty() {
            continue;
        }
        if let Some(existing_key) = find_existing_key(&ordered_keys, &map, &desc) {
            if let Some(existing) = map.get_mut(&existing_key) {
                merge_descriptor_status(existing, &desc);
                existing.is_selected = true;
            }
        } else {
            let status = desc.status.clone();
            let is_revoked = is_endpoint_revoked(&status);
            let is_paused = !is_revoked && is_url_in_disabled_set(&disabled_set, &desc);
            let is_authorized = (status == "active" || status == "deprecating")
                && is_valid_usable_descriptor(&desc);
            ordered_keys.push(norm_key.clone());
            map.insert(
                norm_key.clone(),
                ResolvedSyncCandidate {
                    descriptor: desc,
                    kind: SyncEndpointKind::Contact,
                    source_label: "Ausgewählter Sync-Dienst".to_string(),
                    trust_level: None,
                    status,
                    is_authorized,
                    is_paused,
                    is_selected: true,
                    active_rank: None,
                    register_url: None,
                    access_pubkey: None,
                    authorized_channels: Vec::new(),
                    norm_key,
                    public_enabled: true,
                    is_starter_sync: false,
                    registration_mode: None,
                    backup_ttl_days: None,
                    source_order: {
                        let idx = next_source_order;
                        next_source_order += 1;
                        idx
                    },
                    additional_source_count: 0,
                    seen_source_labels: Vec::new(),
                },
            );
        }
    }

    // 4. Public syncs
    for pd in &policy.public_syncs {
        let clean_write = pd.write_url.trim().to_string();
        let clean_read = pd.read_url.trim().to_string();
        let clean_drop_pub =
            canonical_drop_pub_hex(&pd.drop_pub).unwrap_or_else(|_| pd.drop_pub.clone());
        let slot_id = canonical_drop_pub_hex(&pd.access_pubkey)
            .ok()
            .and_then(|pk| humoco_market::format_slot_id(&pk, my_prefix).ok());
        let raw_status = if pd.status.trim().is_empty() {
            if pd.enabled && (!pd.authorized_channels.is_empty() || pd.status.is_empty()) {
                "active".to_string()
            } else {
                "pending_auth".to_string()
            }
        } else {
            pd.status.clone()
        };
        let mut desc = FrontendSyncDescriptor {
            write_url: clean_write,
            read_url: clean_read,
            slot_id,
            drop_pub: clean_drop_pub,
            last_seen_at: None,
            last_error_at: None,
            fail_count: if raw_status.eq_ignore_ascii_case("unreachable") {
                1
            } else {
                0
            },
            status: raw_status.clone(),
            last_probed_at: None,
            sunset_at: pd.sunset_at,
            revocation_reason: pd.revocation_reason.clone(),
            replacement: pd.replacement.clone(),
        };
        let norm_key = sync_endpoint_key(&desc);
        if norm_key.is_empty() {
            continue;
        }
        let is_revoked = is_endpoint_revoked(&raw_status);
        let is_unreachable = raw_status.eq_ignore_ascii_case("unreachable");
        let is_pending = raw_status.eq_ignore_ascii_case("pending_auth")
            || (!pd.enabled
                && pd.authorized_channels.is_empty()
                && !is_revoked
                && !is_unreachable
                && !raw_status.eq_ignore_ascii_case("active"));
        let is_paused = !is_revoked
            && !is_pending
            && (is_url_in_disabled_set(&disabled_set, &desc) || !pd.enabled);
        let is_authorized =
            !is_revoked && !is_pending && !is_unreachable && is_valid_usable_descriptor(&desc);
        if is_pending && raw_status != "pending_auth" {
            desc.status = "pending_auth".to_string();
        }
        let host_label = url::Url::parse(&desc.write_url)
            .ok()
            .and_then(|u| match (u.host_str(), u.port()) {
                (Some(host), Some(port)) => Some(format!("{}:{}", host, port)),
                (Some(host), None) => Some(host.to_string()),
                _ => None,
            })
            .unwrap_or_else(|| "Öffentlicher Sync-Dienst".to_string());

        if let Some(existing_key) = find_existing_key(&ordered_keys, &map, &desc) {
            if let Some(existing) = map.get_mut(&existing_key) {
                // Never allow an unconfirmed/pending public_syncs entry to hijack or downgrade
                // an already authorized Own or Contact stealth endpoint at the same URL.
                if is_pending && existing.is_authorized {
                    continue;
                }
                if existing.kind != SyncEndpointKind::Own && !is_pending && desc.slot_id.is_some() {
                    existing.kind = SyncEndpointKind::Public;
                    existing.source_label = host_label;
                }
                if !is_pending && existing.descriptor.slot_id.is_none() {
                    existing.descriptor.slot_id = desc.slot_id.clone();
                }
                merge_descriptor_status(existing, &desc);
                existing.register_url = pd.register_url.clone();
                existing.access_pubkey = Some(pd.access_pubkey.clone());
                existing.authorized_channels = pd.authorized_channels.clone();
                existing.public_enabled = pd.enabled;
                existing.is_starter_sync = pd.is_starter_sync;
                existing.registration_mode = pd.registration_mode.clone();
                existing.backup_ttl_days = pd.backup_ttl_days;
                existing.is_paused = existing.is_paused || is_paused;
                existing.is_authorized = !is_endpoint_revoked(&existing.descriptor.status)
                    && !is_pending
                    && (existing.descriptor.slot_id.is_some()
                        || existing.kind != SyncEndpointKind::Public)
                    && is_valid_usable_descriptor(&existing.descriptor);
            }
        } else {
            let final_status = desc.status.clone();
            ordered_keys.push(norm_key.clone());
            map.insert(
                norm_key.clone(),
                ResolvedSyncCandidate {
                    descriptor: desc,
                    kind: SyncEndpointKind::Public,
                    source_label: host_label,
                    trust_level: None,
                    status: final_status,
                    is_authorized,
                    is_paused,
                    is_selected: false,
                    active_rank: None,
                    register_url: pd.register_url.clone(),
                    access_pubkey: Some(pd.access_pubkey.clone()),
                    authorized_channels: pd.authorized_channels.clone(),
                    norm_key,
                    public_enabled: pd.enabled,
                    is_starter_sync: pd.is_starter_sync,
                    registration_mode: pd.registration_mode.clone(),
                    backup_ttl_days: pd.backup_ttl_days,
                    source_order: {
                        let idx = next_source_order;
                        next_source_order += 1;
                        idx
                    },
                    additional_source_count: 0,
                    seen_source_labels: Vec::new(),
                },
            );
        }
    }

    // Recompute normalized status fields after merges and sort deterministically.
    let mut items: Vec<ResolvedSyncCandidate> = ordered_keys
        .into_iter()
        .filter_map(|k| map.remove(&k))
        .map(|mut c| {
            c.additional_source_count = if c.kind == SyncEndpointKind::Contact {
                c.seen_source_labels
                    .iter()
                    .filter(|l| l.as_str() != c.source_label.trim())
                    .count()
            } else {
                0
            };
            c.status = if c.descriptor.status.is_empty() {
                "unverified".to_string()
            } else {
                c.descriptor.status.clone()
            };
            c.descriptor.status = c.status.clone();
            let is_revoked = is_endpoint_revoked(&c.status);
            c.is_paused = !is_revoked
                && (c.is_paused || is_url_in_disabled_set(&disabled_set, &c.descriptor));
            c.is_authorized = match c.kind {
                SyncEndpointKind::Public => {
                    let is_unreachable = c.status.eq_ignore_ascii_case("unreachable");
                    let is_pending = c.status.eq_ignore_ascii_case("pending_auth")
                        || (!c.public_enabled
                            && c.authorized_channels.is_empty()
                            && !is_revoked
                            && !is_unreachable
                            && !c.status.eq_ignore_ascii_case("active"));
                    !is_revoked
                        && !is_pending
                        && !is_unreachable
                        && c.descriptor.slot_id.is_some()
                        && is_valid_usable_descriptor(&c.descriptor)
                }
                SyncEndpointKind::Own => {
                    !is_revoked
                        && (c.status == "active" || c.status == "deprecating")
                        && is_valid_usable_descriptor(&c.descriptor)
                }
                SyncEndpointKind::Contact => {
                    !is_revoked
                        && (c.status == "active" || c.status == "deprecating")
                        && is_valid_usable_descriptor(&c.descriptor)
                }
            };
            c
        })
        .collect();

    let is_sort_usable = |c: &ResolvedSyncCandidate| -> bool {
        if is_endpoint_revoked(&c.status) || !is_valid_usable_descriptor(&c.descriptor) {
            return false;
        }
        if c.kind == SyncEndpointKind::Public && c.descriptor.slot_id.is_none() {
            return false;
        }
        c.is_authorized
            || (c.kind != SyncEndpointKind::Public
                && c.is_selected
                && !c.status.eq_ignore_ascii_case("pending_auth"))
    };

    items.sort_by(|a, b| {
        let rev_a = is_endpoint_revoked(&a.status);
        let rev_b = is_endpoint_revoked(&b.status);
        if rev_a != rev_b {
            return rev_a.cmp(&rev_b);
        }

        let cust_a = find_custom_priority_pos(&policy.sync_priority_urls, &a.descriptor);
        let cust_b = find_custom_priority_pos(&policy.sync_priority_urls, &b.descriptor);
        match (cust_a, cust_b) {
            (Some(pa), Some(pb)) => return pa.cmp(&pb),
            (Some(_), None) => return std::cmp::Ordering::Less,
            (None, Some(_)) => return std::cmp::Ordering::Greater,
            (None, None) => {}
        }

        let unusable_a = !is_sort_usable(a) && !a.is_paused;
        let unusable_b = !is_sort_usable(b) && !b.is_paused;
        if unusable_a != unusable_b {
            return unusable_a.cmp(&unusable_b);
        }

        a.kind
            .auto_tier()
            .cmp(&b.kind.auto_tier())
            .then_with(|| b.trust_level.unwrap_or(0).cmp(&a.trust_level.unwrap_or(0)))
            .then_with(|| {
                b.descriptor
                    .last_seen_at
                    .unwrap_or(0)
                    .cmp(&a.descriptor.last_seen_at.unwrap_or(0))
            })
            .then_with(|| b.is_selected.cmp(&a.is_selected))
            .then_with(|| a.source_order.cmp(&b.source_order))
            .then_with(|| a.norm_key.cmp(&b.norm_key))
    });

    let mut next_rank: u8 = 1;
    // Pass 1: healthy authorized endpoints
    for item in &mut items {
        if !item.is_paused
            && item.is_authorized
            && !is_endpoint_revoked(&item.status)
            && next_rank <= 3
        {
            item.active_rank = Some(next_rank);
            next_rank += 1;
        }
    }
    // Pass 2 (Anti-Flapping): keep already-selected usable slots in Top-3 if healthy slots < 3
    if next_rank <= 3 {
        for item in &mut items {
            if next_rank > 3 {
                break;
            }
            if item.active_rank.is_none()
                && item.is_selected
                && !item.is_paused
                && !is_endpoint_revoked(&item.status)
                && !item.status.eq_ignore_ascii_case("pending_auth")
                && is_valid_usable_descriptor(&item.descriptor)
            {
                item.active_rank = Some(next_rank);
                next_rank += 1;
            }
        }
    }

    items
}

/// Resolves the canonical active upload/drop/reply sync descriptors in priority order
/// (`Own > Contact > Public`, or `policy.sync_priority_urls` when customized), excluding paused
/// (`disabled_sync_urls`) and revoked entries, optionally filtering public syncs by `channel`,
/// and capping to `max_count`.
pub(crate) fn resolve_active_prioritized_sync_descriptors(
    policy: &crate::settings::SecurityPolicy,
    own_sync: Option<&FrontendSyncDescriptor>,
    contact_entries: &[(FrontendSyncDescriptor, Option<u8>, String)],
    my_prefix: Option<&str>,
    channel_filter: Option<&str>,
    max_count: Option<usize>,
) -> Vec<FrontendSyncDescriptor> {
    let candidates = resolve_all_sync_candidates(policy, own_sync, contact_entries, my_prefix);
    let eligible: Vec<ResolvedSyncCandidate> = candidates
        .into_iter()
        .filter(|c| {
            let usable = (c.is_authorized
                || (c.kind != SyncEndpointKind::Public
                    && c.is_selected
                    && !c.status.eq_ignore_ascii_case("pending_auth")))
                && (c.kind != SyncEndpointKind::Public || c.descriptor.slot_id.is_some())
                && is_valid_usable_descriptor(&c.descriptor);
            if c.is_paused || is_endpoint_revoked(&c.status) || !usable {
                return false;
            }
            if let Some(ch) = channel_filter {
                if c.kind == SyncEndpointKind::Public
                    && !c.authorized_channels.is_empty()
                    && !c.authorized_channels.iter().any(|x| x == ch)
                {
                    return false;
                }
            }
            true
        })
        .collect();

    let cap = max_count.unwrap_or(usize::MAX);
    let mut out = Vec::new();
    let mut picked = vec![false; eligible.len()];

    // Pass 1: healthy authorized endpoints (aligns 1:1 with `active_rank` assignment).
    for (idx, c) in eligible.iter().enumerate() {
        if out.len() >= cap {
            break;
        }
        if c.is_authorized {
            out.push(c.descriptor.clone());
            picked[idx] = true;
        }
    }

    // Pass 2 (Anti-Flapping): fill remaining capacity with already-selected usable slots.
    if out.len() < cap {
        for (idx, c) in eligible.iter().enumerate() {
            if out.len() >= cap {
                break;
            }
            if !picked[idx] && c.is_selected && !c.status.eq_ignore_ascii_case("pending_auth") {
                out.push(c.descriptor.clone());
                picked[idx] = true;
            }
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::test_ed25519_pub_hex;

    #[test]
    fn test_canonical_drop_pub_hex_rejects_weak_and_malformed_keys() {
        let valid_pub = test_ed25519_pub_hex(0x11);
        assert_eq!(
            canonical_drop_pub_hex(&format!("  {}  ", valid_pub.to_ascii_uppercase())).unwrap(),
            valid_pub
        );

        let err_zero = canonical_drop_pub_hex(&"00".repeat(32))
            .expect_err("all-zero Ed25519 key must be rejected");
        assert!(
            err_zero.message.contains("weak small-order point"),
            "unexpected error: {}",
            err_zero.message
        );

        let mut order8 = [0u8; 32];
        order8[0] = 1;
        let err_order8 = canonical_drop_pub_hex(&hex::encode(order8))
            .expect_err("order-8 Ed25519 point must be rejected");
        assert!(
            err_order8.message.contains("weak small-order point"),
            "unexpected error: {}",
            err_order8.message
        );

        let err_non_hex =
            canonical_drop_pub_hex("not-hex").expect_err("non-hex drop_pub must be rejected");
        assert!(
            err_non_hex.message.contains("64-character lowercase hex"),
            "unexpected error: {}",
            err_non_hex.message
        );

        let err_short =
            canonical_drop_pub_hex(&"aa".repeat(31)).expect_err("62-hex drop_pub must be rejected");
        assert!(
            err_short.message.contains("64-character lowercase hex"),
            "unexpected error: {}",
            err_short.message
        );
    }

    #[test]
    fn test_validate_upload_sync_descriptor_strict_gates() {
        let valid_pub = test_ed25519_pub_hex(0x11);
        let valid_pub2 = test_ed25519_pub_hex(0x22);
        let valid_slot = format!("{}_work", valid_pub2);

        let valid_upload = FrontendSyncDescriptor {
            write_url: "https://upload.example.org/sync.php".to_string(),
            read_url: "https://upload.example.org/d".to_string(),
            drop_pub: valid_pub,
            slot_id: Some(valid_slot),
            replacement: Some(FrontendSyncReplacementTarget {
                write_url: "https://next.example.org/sync.php".to_string(),
                read_url: "https://next.example.org/d".to_string(),
                drop_pub: valid_pub2.clone(),
            }),
            ..Default::default()
        };
        validate_upload_sync_descriptor(&valid_upload).expect("full upload descriptor must pass");

        for (label, partial) in [
            (
                "missing write_url",
                FrontendSyncDescriptor {
                    write_url: String::new(),
                    ..valid_upload.clone()
                },
            ),
            (
                "missing read_url",
                FrontendSyncDescriptor {
                    read_url: String::new(),
                    ..valid_upload.clone()
                },
            ),
            (
                "missing drop_pub",
                FrontendSyncDescriptor {
                    drop_pub: String::new(),
                    ..valid_upload.clone()
                },
            ),
        ] {
            let err = validate_upload_sync_descriptor(&partial)
                .expect_err(&format!("upload descriptor {} must fail", label));
            assert!(
                err.message
                    .contains("must specify writeUrl, readUrl, and dropPub"),
                "unexpected error for {}: {}",
                label,
                err.message
            );
        }

        let bad_slot_upload = validate_upload_sync_descriptor(&FrontendSyncDescriptor {
            slot_id: Some("bad slot".to_string()),
            ..valid_upload.clone()
        })
        .expect_err("upload descriptor with invalid slot_id must fail");
        assert!(
            bad_slot_upload.message.contains("Invalid slot_id"),
            "unexpected error: {}",
            bad_slot_upload.message
        );

        let bad_pub_upload = validate_upload_sync_descriptor(&FrontendSyncDescriptor {
            drop_pub: "not-hex".to_string(),
            ..valid_upload.clone()
        })
        .expect_err("upload descriptor with invalid drop_pub must fail");
        assert!(
            bad_pub_upload.message.contains("Invalid drop_pub"),
            "unexpected error: {}",
            bad_pub_upload.message
        );

        let bad_rep_upload = validate_upload_sync_descriptor(&FrontendSyncDescriptor {
            replacement: Some(FrontendSyncReplacementTarget {
                write_url: "https://new.example.org/sync.php".to_string(),
                read_url: String::new(),
                drop_pub: valid_pub2,
            }),
            ..valid_upload
        })
        .expect_err("upload descriptor with incomplete replacement must fail");
        assert!(
            bad_rep_upload
                .message
                .contains("Replacement sync target must specify"),
            "unexpected error: {}",
            bad_rep_upload.message
        );
    }

    #[test]
    fn test_validate_contact_sync_descriptors_strict_gates() {
        let valid_pub = test_ed25519_pub_hex(0x11);
        let valid_pub2 = test_ed25519_pub_hex(0x22);

        let qr_only = FrontendSyncDescriptor {
            write_url: "https://qr.example.org/sync.php".to_string(),
            ..Default::default()
        };
        validate_contact_sync_descriptors(&[qr_only]).expect("unprobed QR import must pass");

        let read_only_contact = FrontendSyncDescriptor {
            read_url: "https://qr.example.org/d".to_string(),
            ..Default::default()
        };
        validate_contact_sync_descriptors(&[read_only_contact])
            .expect("read_url-only contact descriptor must pass");

        let blank_slot_contact = FrontendSyncDescriptor {
            write_url: "https://qr.example.org/sync.php".to_string(),
            read_url: "https://qr.example.org/d".to_string(),
            drop_pub: valid_pub.clone(),
            slot_id: Some("   ".to_string()),
            ..Default::default()
        };
        validate_contact_sync_descriptors(&[blank_slot_contact])
            .expect("contact descriptor with blank slot_id must pass");

        let ssrf_contact = FrontendSyncDescriptor {
            write_url: "https://10.0.0.1/sync.php".to_string(),
            read_url: "https://qr.example.org/d".to_string(),
            drop_pub: valid_pub.clone(),
            ..Default::default()
        };
        let err_ssrf_contact = validate_contact_sync_descriptors(&[ssrf_contact])
            .expect_err("contact descriptor with SSRF write_url must fail");
        assert!(
            err_ssrf_contact
                .message
                .contains("blocked internal/private address"),
            "unexpected error for SSRF write_url: {}",
            err_ssrf_contact.message
        );

        let incomplete_rep = FrontendSyncDescriptor {
            write_url: "https://sync.example.org/sync.php".to_string(),
            read_url: "https://sync.example.org/d".to_string(),
            drop_pub: valid_pub.clone(),
            replacement: Some(FrontendSyncReplacementTarget {
                write_url: "https://new.example.org/sync.php".to_string(),
                read_url: String::new(),
                drop_pub: valid_pub2,
            }),
            ..Default::default()
        };
        let err_incomplete = validate_contact_sync_descriptors(&[incomplete_rep])
            .expect_err("incomplete replacement must fail");
        assert!(
            err_incomplete
                .message
                .contains("Replacement sync target must specify writeUrl, readUrl, and dropPub"),
            "unexpected error: {}",
            err_incomplete.message
        );

        let bad_rep_key = FrontendSyncDescriptor {
            write_url: "https://sync.example.org/sync.php".to_string(),
            read_url: "https://sync.example.org/d".to_string(),
            drop_pub: valid_pub,
            replacement: Some(FrontendSyncReplacementTarget {
                write_url: "https://new.example.org/sync.php".to_string(),
                read_url: "https://new.example.org/d".to_string(),
                drop_pub: "zz".repeat(32),
            }),
            ..Default::default()
        };
        let err_rep_key = validate_contact_sync_descriptors(&[bad_rep_key])
            .expect_err("invalid replacement dropPub must fail");
        assert!(
            err_rep_key.message.contains("Invalid replacement dropPub"),
            "unexpected error: {}",
            err_rep_key.message
        );
    }

    #[test]
    fn test_normalize_overlap_compatibility_and_endpoint_key() {
        let valid_pub = test_ed25519_pub_hex(0x11);
        let other_pub = test_ed25519_pub_hex(0x22);

        assert_eq!(
            normalize_sync_url("  HTTPS://Sync.Example.ORG/PathCase///  "),
            "https://sync.example.org/PathCase"
        );
        assert_eq!(normalize_sync_url("  not-a-url/// "), "not-a-url");

        assert!(is_endpoint_revoked("revoked"));
        assert!(is_endpoint_revoked("  REVOKED  "));
        assert!(!is_endpoint_revoked("active"));
        assert!(!is_endpoint_revoked(""));

        assert!(endpoints_overlap(
            "https://A.example/d/",
            "",
            "HTTPS://a.example/d",
            ""
        ));
        assert!(endpoints_overlap(
            "",
            "https://a.example/sync.php/",
            "https://a.example/sync.php",
            ""
        ));
        assert!(!endpoints_overlap("", "", "", ""));

        let ep_pinned = FrontendSyncDescriptor {
            write_url: "https://Sync.Example.ORG/sync.php/".to_string(),
            read_url: "https://Sync.Example.ORG/d/".to_string(),
            drop_pub: valid_pub.clone(),
            ..Default::default()
        };
        let ep_unpinned = FrontendSyncDescriptor {
            write_url: "https://sync.example.org/sync.php".to_string(),
            ..Default::default()
        };
        let ep_match = FrontendSyncDescriptor {
            read_url: "https://sync.example.org/d".to_string(),
            drop_pub: valid_pub.to_ascii_uppercase(),
            ..Default::default()
        };
        let ep_conflict = FrontendSyncDescriptor {
            write_url: "https://sync.example.org/sync.php".to_string(),
            drop_pub: other_pub,
            ..Default::default()
        };
        let ep_disjoint = FrontendSyncDescriptor {
            write_url: "https://other.example.org/sync.php".to_string(),
            drop_pub: valid_pub,
            ..Default::default()
        };

        assert!(descriptors_overlap(&ep_pinned, &ep_unpinned));
        assert!(descriptors_compatible_for_policy(&ep_pinned, &ep_unpinned));
        assert!(descriptors_compatible_for_policy(&ep_pinned, &ep_match));
        assert!(!descriptors_compatible_for_policy(&ep_pinned, &ep_conflict));
        assert!(!descriptors_compatible_for_policy(&ep_pinned, &ep_disjoint));

        assert!(drop_pub_matches(&ep_pinned.drop_pub, &ep_match.drop_pub));
        assert!(!drop_pub_matches("", &ep_pinned.drop_pub));
        assert!(!drop_pub_matches("", ""));
        assert!(!drop_pub_matches("  ", " "));

        assert_eq!(
            sync_endpoint_key(&ep_pinned),
            "https://sync.example.org/sync.php"
        );
        assert_eq!(sync_endpoint_key(&ep_match), "https://sync.example.org/d");
    }

    #[test]
    fn test_sanitize_untrusted_sync_descriptors_filters_dedups_and_caps() {
        let valid_pub = test_ed25519_pub_hex(0x11);
        let valid_pub2 = test_ed25519_pub_hex(0x22);
        let slot1 = format!("{}_work", valid_pub2);

        let raw_drops = vec![
            humoco_market::DropDescriptor {
                write_url: "https://169.254.169.254/sync.php".to_string(),
                read_url: "https://169.254.169.254/d".to_string(),
                slot_id: None,
                drop_pub: valid_pub.clone(),
            },
            humoco_market::DropDescriptor {
                write_url: "https://query.example.org/sync.php".to_string(),
                read_url: "https://query.example.org/d?leak=1".to_string(),
                slot_id: None,
                drop_pub: valid_pub.clone(),
            },
            humoco_market::DropDescriptor {
                write_url: "https://weak.example.org/sync.php".to_string(),
                read_url: "https://weak.example.org/d".to_string(),
                slot_id: None,
                drop_pub: "00".repeat(32),
            },
            humoco_market::DropDescriptor {
                write_url: "https://badslot.example.org/sync.php".to_string(),
                read_url: "https://badslot.example.org/d".to_string(),
                slot_id: Some("bad slot".to_string()),
                drop_pub: valid_pub.clone(),
            },
            humoco_market::DropDescriptor {
                write_url: "  https://good.example.org/sync.php/ ".to_string(),
                read_url: " https://good.example.org/d/ ".to_string(),
                slot_id: Some(format!(" {} ", slot1)),
                drop_pub: format!(" {} ", valid_pub.to_ascii_uppercase()),
            },
            // Duplicate after host/trailing-slash normalization with same slot_id -> dropped
            humoco_market::DropDescriptor {
                write_url: "HTTPS://Good.Example.ORG/sync.php".to_string(),
                read_url: "https://good.example.org/d".to_string(),
                slot_id: Some(slot1.clone()),
                drop_pub: valid_pub.clone(),
            },
            // Same write_url with None (blank) slot_id -> distinct dedup key -> kept
            humoco_market::DropDescriptor {
                write_url: "https://good.example.org/sync.php".to_string(),
                read_url: "https://good.example.org/d".to_string(),
                slot_id: Some("   ".to_string()),
                drop_pub: valid_pub.clone(),
            },
            // Extra valid item exceeding max_len = 2 -> omitted by cap
            humoco_market::DropDescriptor {
                write_url: "https://third.example.org/sync.php".to_string(),
                read_url: "https://third.example.org/d".to_string(),
                slot_id: None,
                drop_pub: valid_pub2,
            },
        ];

        let sanitized = sanitize_untrusted_sync_descriptors(&raw_drops, 2);
        assert_eq!(sanitized.len(), 2);
        assert_eq!(sanitized[0].write_url, "https://good.example.org/sync.php/");
        assert_eq!(sanitized[0].read_url, "https://good.example.org/d/");
        assert_eq!(sanitized[0].slot_id.as_deref(), Some(slot1.as_str()));
        assert_eq!(sanitized[0].drop_pub, valid_pub);
        assert_eq!(sanitized[0].status, "active");

        assert_eq!(sanitized[1].write_url, "https://good.example.org/sync.php");
        assert_eq!(sanitized[1].slot_id, None);
    }

    #[test]
    fn test_sanitize_untrusted_frontend_sync_descriptors_revoked_dedup_and_replacement() {
        let valid_pub = test_ed25519_pub_hex(0x11);
        let valid_pub2 = test_ed25519_pub_hex(0x22);
        let slot1 = format!("{}_home", valid_pub2);

        let raw_fe = vec![
            FrontendSyncDescriptor {
                write_url: "https://revoked.example.org/sync.php".to_string(),
                read_url: "https://revoked.example.org/d".to_string(),
                drop_pub: valid_pub.clone(),
                status: " REVOKED ".to_string(),
                ..Default::default()
            },
            FrontendSyncDescriptor {
                write_url: "https://weak.example.org/sync.php".to_string(),
                read_url: "https://weak.example.org/d".to_string(),
                drop_pub: "00".repeat(32),
                status: "active".to_string(),
                ..Default::default()
            },
            FrontendSyncDescriptor {
                write_url: "https://169.254.169.254/sync.php".to_string(),
                read_url: "https://ssrf.example.org/d".to_string(),
                drop_pub: valid_pub.clone(),
                status: "active".to_string(),
                ..Default::default()
            },
            FrontendSyncDescriptor {
                write_url: "https://query-read.example.org/sync.php".to_string(),
                read_url: "https://query-read.example.org/d?leak=1".to_string(),
                drop_pub: valid_pub.clone(),
                status: "active".to_string(),
                ..Default::default()
            },
            FrontendSyncDescriptor {
                write_url: " https://ok1.example.org/sync.php ".to_string(),
                read_url: " https://ok1.example.org/d ".to_string(),
                drop_pub: format!(" {} ", valid_pub.to_ascii_uppercase()),
                slot_id: Some(format!(" {} ", slot1)),
                status: "active".to_string(),
                replacement: Some(FrontendSyncReplacementTarget {
                    write_url: " https://rep.example.org/sync.php ".to_string(),
                    read_url: " https://rep.example.org/d ".to_string(),
                    drop_pub: format!(" {} ", valid_pub2.to_ascii_uppercase()),
                }),
                ..Default::default()
            },
            // Duplicate of ok1 after URL normalization -> dropped
            FrontendSyncDescriptor {
                write_url: "HTTPS://OK1.example.org/sync.php/".to_string(),
                read_url: "https://ok1.example.org/d".to_string(),
                drop_pub: valid_pub.clone(),
                slot_id: Some(slot1.clone()),
                status: "active".to_string(),
                ..Default::default()
            },
            // Valid outer descriptor whose invalid replacement must be stripped to None
            FrontendSyncDescriptor {
                write_url: "https://ok2.example.org/sync.php".to_string(),
                read_url: "https://ok2.example.org/d".to_string(),
                drop_pub: valid_pub.clone(),
                status: "active".to_string(),
                replacement: Some(FrontendSyncReplacementTarget {
                    write_url: "https://badrep.example.org/sync.php".to_string(),
                    read_url: "https://badrep.example.org/d?q=1".to_string(),
                    drop_pub: valid_pub2.clone(),
                }),
                ..Default::default()
            },
            // Exceeds max_len = 2 -> omitted
            FrontendSyncDescriptor {
                write_url: "https://ok3.example.org/sync.php".to_string(),
                read_url: "https://ok3.example.org/d".to_string(),
                drop_pub: valid_pub2.clone(),
                status: "active".to_string(),
                ..Default::default()
            },
        ];

        let sanitized = sanitize_untrusted_frontend_sync_descriptors(&raw_fe, 2);
        assert_eq!(sanitized.len(), 2);

        assert_eq!(sanitized[0].write_url, "https://ok1.example.org/sync.php");
        assert_eq!(sanitized[0].read_url, "https://ok1.example.org/d");
        assert_eq!(sanitized[0].drop_pub, valid_pub);
        assert_eq!(sanitized[0].slot_id.as_deref(), Some(slot1.as_str()));
        let rep = sanitized[0]
            .replacement
            .as_ref()
            .expect("valid replacement must be preserved and normalized");
        assert_eq!(rep.write_url, "https://rep.example.org/sync.php");
        assert_eq!(rep.read_url, "https://rep.example.org/d");
        assert_eq!(rep.drop_pub, valid_pub2);

        assert_eq!(sanitized[1].write_url, "https://ok2.example.org/sync.php");
        assert!(
            sanitized[1].replacement.is_none(),
            "invalid replacement must be stripped while retaining outer descriptor"
        );
    }

    #[test]
    fn test_resolve_auto_top3_priority_pause_and_custom_order_invariants() {
        let own_pk = test_ed25519_pub_hex(0x11);
        let alice_pk = test_ed25519_pub_hex(0x22);
        let bob_pk = test_ed25519_pub_hex(0x33);
        let pub_pk = test_ed25519_pub_hex(0x44);
        let access_pk = test_ed25519_pub_hex(0x55);

        let own = FrontendSyncDescriptor {
            write_url: "https://own.example.org/sync.php".to_string(),
            read_url: "https://own.example.org/d".to_string(),
            drop_pub: own_pk,
            status: "active".to_string(),
            ..Default::default()
        };
        let alice_wot3 = FrontendSyncDescriptor {
            write_url: "https://alice.example.org/sync.php".to_string(),
            read_url: "https://alice.example.org/d".to_string(),
            drop_pub: alice_pk,
            status: "active".to_string(),
            last_seen_at: Some(100),
            ..Default::default()
        };
        let bob_wot1 = FrontendSyncDescriptor {
            write_url: "https://bob.example.org/sync.php".to_string(),
            read_url: "https://bob.example.org/d".to_string(),
            drop_pub: bob_pk,
            status: "active".to_string(),
            last_seen_at: Some(500),
            ..Default::default()
        };
        let pub_sync = crate::settings::StoredPublicSync {
            write_url: "https://public.example.org/sync.php".to_string(),
            read_url: "https://public.example.org/d".to_string(),
            drop_pub: pub_pk,
            access_pubkey: access_pk,
            enabled: true,
            authorized_channels: vec!["post".to_string(), "card".to_string(), "backup".to_string()],
            status: "active".to_string(),
            ..Default::default()
        };

        let mut policy = crate::settings::SecurityPolicy {
            public_syncs: vec![pub_sync],
            ..Default::default()
        };
        let contacts = vec![
            (bob_wot1.clone(), Some(1), "Bob".to_string()),
            (alice_wot3.clone(), Some(3), "Alice".to_string()),
        ];

        // 1. Default Auto-Order: Own (#1) > WoT-3 Contact (#2) > WoT-1 Contact (#3 Reserve) > Public (Standby)
        let resolved = resolve_all_sync_candidates(&policy, Some(&own), &contacts, Some("pc"));
        assert_eq!(resolved.len(), 4);
        assert_eq!(resolved[0].norm_key, "https://own.example.org/sync.php");
        assert_eq!(resolved[0].active_rank, Some(1));
        assert_eq!(resolved[1].norm_key, "https://alice.example.org/sync.php");
        assert_eq!(resolved[1].active_rank, Some(2));
        assert_eq!(resolved[2].norm_key, "https://bob.example.org/sync.php");
        assert_eq!(resolved[2].active_rank, Some(3));
        assert_eq!(resolved[3].norm_key, "https://public.example.org/sync.php");
        assert_eq!(resolved[3].active_rank, None);

        // 2. Pausing #1 promotes Public #4 into #3 Reserve while preserving paused #1 order position
        policy
            .disabled_sync_urls
            .insert("https://own.example.org/sync.php".to_string());
        let paused_res = resolve_all_sync_candidates(&policy, Some(&own), &contacts, Some("pc"));
        assert!(paused_res[0].is_paused);
        assert_eq!(paused_res[0].active_rank, None);
        assert_eq!(paused_res[1].active_rank, Some(1));
        assert_eq!(paused_res[2].active_rank, Some(2));
        assert_eq!(
            paused_res[3].norm_key,
            "https://public.example.org/sync.php"
        );
        assert_eq!(paused_res[3].active_rank, Some(3));

        // 3. Unpausing #1 restores Own back to #1 and pushes Public back to Standby
        policy.disabled_sync_urls.clear();
        let resumed_res = resolve_all_sync_candidates(&policy, Some(&own), &contacts, Some("pc"));
        assert_eq!(resumed_res[0].norm_key, "https://own.example.org/sync.php");
        assert_eq!(resumed_res[0].active_rank, Some(1));
        assert_eq!(resumed_res[3].active_rank, None);

        // 4. Custom priority promotes Public to #1 and clearing sync_priority_urls resets Auto-Order
        policy.sync_priority_urls = vec![
            "https://public.example.org/sync.php".to_string(),
            "https://bob.example.org/sync.php".to_string(),
        ];
        let custom_top = resolve_active_prioritized_sync_descriptors(
            &policy,
            Some(&own),
            &contacts,
            Some("pc"),
            Some("post"),
            Some(3),
        );
        assert_eq!(
            custom_top[0].write_url,
            "https://public.example.org/sync.php"
        );
        assert_eq!(custom_top[1].write_url, "https://bob.example.org/sync.php");
        assert_eq!(custom_top[2].write_url, "https://own.example.org/sync.php");

        policy.sync_priority_urls.clear();
        let reset_top = resolve_active_prioritized_sync_descriptors(
            &policy,
            Some(&own),
            &contacts,
            Some("pc"),
            Some("post"),
            Some(3),
        );
        assert_eq!(reset_top[0].write_url, "https://own.example.org/sync.php");
        assert_eq!(reset_top[1].write_url, "https://alice.example.org/sync.php");
        assert_eq!(reset_top[2].write_url, "https://bob.example.org/sync.php");
    }

    #[test]
    fn wave5_active_rank_and_prioritized_descriptors_agree_when_unreachable_sorts_first() {
        let mk = |url: &str, pk_byte: u8, status: &str| FrontendSyncDescriptor {
            write_url: format!("{}/sync.php", url),
            read_url: format!("{}/d", url),
            drop_pub: test_ed25519_pub_hex(pk_byte),
            status: status.to_string(),
            last_seen_at: Some(100),
            ..Default::default()
        };
        let u = mk("https://u.example.org", 0x11, "unreachable");
        let h1 = mk("https://h1.example.org", 0x22, "active");
        let h2 = mk("https://h2.example.org", 0x33, "active");
        let h3 = mk("https://h3.example.org", 0x44, "active");

        let policy = crate::settings::SecurityPolicy {
            market_selected_syncs: vec![u.clone(), h1.clone(), h2.clone()],
            public_syncs: vec![crate::settings::StoredPublicSync {
                write_url: h3.write_url.clone(),
                read_url: h3.read_url.clone(),
                drop_pub: h3.drop_pub.clone(),
                access_pubkey: test_ed25519_pub_hex(0x55),
                enabled: true,
                authorized_channels: vec!["card".to_string()],
                status: "active".to_string(),
                ..Default::default()
            }],
            sync_priority_urls: vec![u.write_url.clone()],
            ..Default::default()
        };

        let all = resolve_all_sync_candidates(&policy, None, &[], Some("pc"));
        let ranked_urls: Vec<&str> = all
            .iter()
            .filter(|c| c.active_rank.is_some())
            .map(|c| c.descriptor.write_url.as_str())
            .collect();
        assert_eq!(
            ranked_urls,
            vec![
                h1.write_url.as_str(),
                h2.write_url.as_str(),
                h3.write_url.as_str()
            ]
        );

        let top3 = resolve_active_prioritized_sync_descriptors(
            &policy,
            None,
            &[],
            Some("pc"),
            Some("card"),
            Some(3),
        );
        let top3_urls: Vec<&str> = top3.iter().map(|d| d.write_url.as_str()).collect();
        assert_eq!(top3_urls, ranked_urls);
    }

    #[test]
    fn p0_pending_public_sync_never_hijacks_authorized_stealth_endpoint() {
        let drop_pub = test_ed25519_pub_hex(0x71);
        let stealth_write = "https://friends.example.org/sync.php".to_string();
        let stealth_read = "https://friends.example.org/d-1122334455667788".to_string();

        let contact_sync = FrontendSyncDescriptor {
            write_url: stealth_write.clone(),
            read_url: stealth_read.clone(),
            slot_id: None,
            drop_pub: drop_pub.clone(),
            status: "active".to_string(),
            last_seen_at: Some(100),
            ..Default::default()
        };

        let policy = crate::settings::SecurityPolicy {
            market_selected_syncs: vec![contact_sync.clone()],
            public_syncs: vec![crate::settings::StoredPublicSync {
                write_url: stealth_write.clone(),
                read_url: stealth_read.clone(),
                drop_pub: drop_pub.clone(),
                register_url: None,
                access_pubkey: test_ed25519_pub_hex(0x88),
                enabled: false,
                authorized_channels: vec![],
                status: "pending_auth".to_string(),
                ..Default::default()
            }],
            ..Default::default()
        };

        let contacts = vec![(contact_sync.clone(), Some(2), "Alice".to_string())];
        let candidates = resolve_all_sync_candidates(&policy, None, &contacts, Some("pc"));
        assert_eq!(candidates.len(), 1);
        let c = &candidates[0];
        assert_eq!(c.kind, SyncEndpointKind::Contact);
        assert_eq!(c.descriptor.slot_id, None);
        assert_eq!(c.status, "active");
        assert!(c.is_authorized);
        assert_eq!(c.active_rank, Some(1));
    }

    #[test]
    fn shared_sync_endpoint_tracks_distinct_ports_and_additional_source_count() {
        let ep1 = FrontendSyncDescriptor {
            write_url: "http://127.0.0.1:18081/sync.php".to_string(),
            read_url: "http://127.0.0.1:18081/d".to_string(),
            drop_pub: test_ed25519_pub_hex(0x11),
            status: "active".to_string(),
            ..Default::default()
        };
        let ep2 = FrontendSyncDescriptor {
            write_url: "http://127.0.0.1:18082/sync.php".to_string(),
            read_url: "http://127.0.0.1:18082/d".to_string(),
            drop_pub: test_ed25519_pub_hex(0x22),
            status: "active".to_string(),
            ..Default::default()
        };

        let policy = crate::settings::SecurityPolicy::default();
        let contacts = vec![
            (ep2.clone(), Some(2), "Bob".to_string()),
            (ep1.clone(), Some(3), "Alice".to_string()),
            (ep2.clone(), Some(3), "Alice".to_string()),
        ];

        let candidates = resolve_all_sync_candidates(&policy, None, &contacts, Some("pc"));
        assert_eq!(
            candidates.len(),
            2,
            "Distinct ports on same host must remain separate candidates"
        );
        let port1 = candidates
            .iter()
            .find(|c| c.descriptor.write_url.contains(":18081"))
            .unwrap();
        assert_eq!(port1.source_label, "Alice");
        assert_eq!(port1.additional_source_count, 0);

        let port2 = candidates
            .iter()
            .find(|c| c.descriptor.write_url.contains(":18082"))
            .unwrap();
        assert_eq!(port2.source_label, "Alice");
        assert_eq!(port2.trust_level, Some(3));
        assert_eq!(port2.additional_source_count, 1);
    }

    #[test]
    fn public_sync_unreachable_status_is_not_authorized_or_ranked() {
        let drop_pub = test_ed25519_pub_hex(0x91);
        let policy = crate::settings::SecurityPolicy {
            public_syncs: vec![crate::settings::StoredPublicSync {
                write_url: "http://127.0.0.1:18082/sync.php".to_string(),
                read_url: "http://127.0.0.1:18082/d".to_string(),
                drop_pub,
                register_url: None,
                access_pubkey: test_ed25519_pub_hex(0x92),
                enabled: true,
                authorized_channels: vec!["card".to_string(), "post".to_string()],
                status: "unreachable".to_string(),
                sunset_at: None,
                revocation_reason: None,
                replacement: None,
                ..Default::default()
            }],
            ..Default::default()
        };

        let candidates = resolve_all_sync_candidates(&policy, None, &[], Some("pc"));
        assert_eq!(candidates.len(), 1);
        let c = &candidates[0];
        assert_eq!(c.kind, SyncEndpointKind::Public);
        assert_eq!(c.source_label, "127.0.0.1:18082");
        assert_eq!(c.status, "unreachable");
        assert_eq!(c.descriptor.status, "unreachable");
        assert!(c.descriptor.fail_count > 0);
        assert!(!c.is_authorized);
        assert_eq!(c.active_rank, None);
    }

    #[test]
    fn public_sync_unreachable_overrides_stale_active_contact_candidate() {
        let drop_pub = test_ed25519_pub_hex(0x93);
        let shared_write = "http://127.0.0.1:18082/sync.php".to_string();
        let shared_read = "http://127.0.0.1:18082/d".to_string();
        let contact_desc = crate::models::FrontendSyncDescriptor {
            write_url: shared_write.clone(),
            read_url: shared_read.clone(),
            drop_pub: drop_pub.clone(),
            status: "active".to_string(),
            fail_count: 0,
            ..Default::default()
        };
        let policy = crate::settings::SecurityPolicy {
            public_syncs: vec![crate::settings::StoredPublicSync {
                write_url: shared_write,
                read_url: shared_read,
                drop_pub,
                register_url: None,
                access_pubkey: test_ed25519_pub_hex(0x94),
                enabled: true,
                authorized_channels: vec!["card".to_string(), "post".to_string()],
                status: "unreachable".to_string(),
                sunset_at: None,
                revocation_reason: None,
                replacement: None,
                ..Default::default()
            }],
            ..Default::default()
        };

        let candidates = resolve_all_sync_candidates(
            &policy,
            None,
            &[(contact_desc, Some(2), "Alice".to_string())],
            Some("pc"),
        );
        assert_eq!(candidates.len(), 1);
        let c = &candidates[0];
        assert_eq!(c.kind, SyncEndpointKind::Public);
        assert_eq!(c.status, "unreachable");
        assert!(!c.is_authorized);
        assert_eq!(c.active_rank, None);
        assert!(c.descriptor.fail_count > 0);
    }
}
