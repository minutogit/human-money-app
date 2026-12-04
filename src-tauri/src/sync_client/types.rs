use super::http::normalize_etag_token;
use super::revocation::has_outer_ws_or_control;
use super::*;
use ed25519_dalek::SigningKey;
use human_money_core::humoco_proto::{
    crypto::verify_ed25519_strict, decode_hex_fixed, AnchorManifest, GenesisTicket,
    MigrationProposal, NominatedBy, ServerEntry, SnapshotExport,
};
use human_money_core::models::layer2_api::SyncLockBatchResponse;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SyncClientError {
    LocalValidation(String),
    Transport(String),
    RateLimited {
        status: u16,
        retry_after_secs: u64,
        context: String,
        snippet: String,
    },
    HttpStatus {
        status: u16,
        retry_after_secs: Option<u64>,
        context: String,
        snippet: String,
    },
    ResponseTooLarge {
        max_bytes: usize,
        context: String,
    },
    InvalidPayload(String),
    UnsupportedFutureFormat {
        component: String,
        found: u32,
        max_supported: u32,
    },
}

/// Validates an optional server-reported `protocol_version` against [`SUPPORTED_SYNC_PROTOCOL_VERSION`].
pub fn validate_sync_protocol_version(
    protocol_version: Option<u32>,
) -> Result<(), SyncClientError> {
    match protocol_version {
        None | Some(1..=SUPPORTED_SYNC_PROTOCOL_VERSION) => Ok(()),
        Some(0) => Err(SyncClientError::InvalidPayload(
            "Invalid sync server protocol_version: 0".to_string(),
        )),
        Some(v) => Err(SyncClientError::UnsupportedFutureFormat {
            component: "SyncProtocol".to_string(),
            found: v,
            max_supported: SUPPORTED_SYNC_PROTOCOL_VERSION,
        }),
    }
}

impl SyncClientError {
    pub fn retry_after_secs(&self) -> Option<u64> {
        match self {
            Self::RateLimited {
                retry_after_secs, ..
            } => Some((*retry_after_secs).clamp(MIN_RETRY_AFTER_SECS, MAX_RETRY_AFTER_SECS)),
            Self::HttpStatus {
                status,
                retry_after_secs,
                ..
            } => retry_after_secs
                .or((*status == 429).then_some(60))
                .map(|s| s.clamp(MIN_RETRY_AFTER_SECS, MAX_RETRY_AFTER_SECS)),
            _ => None,
        }
    }

    pub fn http_status(&self) -> Option<u16> {
        match self {
            Self::RateLimited { status, .. } | Self::HttpStatus { status, .. } => Some(*status),
            _ => None,
        }
    }

    pub fn is_local_validation(&self) -> bool {
        matches!(self, Self::LocalValidation(_))
    }

    pub fn is_rate_limited(&self) -> bool {
        matches!(self, Self::RateLimited { .. })
            || matches!(self, Self::HttpStatus { status: 429, .. })
    }
}

impl std::fmt::Display for SyncClientError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::LocalValidation(msg) | Self::Transport(msg) | Self::InvalidPayload(msg) => {
                f.write_str(msg)
            }
            Self::RateLimited {
                status,
                retry_after_secs,
                context,
                snippet,
            } => {
                let clamped = (*retry_after_secs).clamp(MIN_RETRY_AFTER_SECS, MAX_RETRY_AFTER_SECS);
                if context.is_empty() {
                    if *status == 429 {
                        write!(f, "Rate limited (HTTP 429). Retry-After: {}s", clamped)?;
                    } else {
                        write!(
                            f,
                            "Rate limited (HTTP {}, HTTP 429). Retry-After: {}s",
                            status, clamped
                        )?;
                    }
                } else if *status == 429 {
                    write!(
                        f,
                        "Rate limited {} (HTTP 429). Retry-After: {}s",
                        context, clamped
                    )?;
                } else {
                    write!(
                        f,
                        "Rate limited {} (HTTP {}, HTTP 429). Retry-After: {}s",
                        context, status, clamped
                    )?;
                }
                if !snippet.is_empty() {
                    write!(f, ": {}", snippet)?;
                }
                Ok(())
            }
            Self::HttpStatus {
                status,
                context,
                snippet,
                ..
            } => {
                if *status == 413 && context.starts_with("Payload too large:") {
                    write!(f, "{} (HTTP 413)", context)?;
                } else if *status == 507 && context.starts_with("Insufficient storage:") {
                    write!(f, "{} (HTTP 507)", context)?;
                } else if context.is_empty() {
                    write!(f, "Server returned HTTP {}", status)?;
                } else {
                    write!(f, "Server returned HTTP {} {}", status, context)?;
                }
                if !snippet.is_empty() {
                    write!(f, ": {}", snippet)?;
                }
                Ok(())
            }
            Self::ResponseTooLarge { max_bytes, context } => {
                if context.is_empty() {
                    write!(
                        f,
                        "Response body exceeds maximum allowed size ({} bytes)",
                        max_bytes
                    )
                } else {
                    write!(
                        f,
                        "Response body {} exceeds maximum allowed size ({} bytes)",
                        context, max_bytes
                    )
                }
            }
            Self::UnsupportedFutureFormat {
                component,
                found,
                max_supported,
            } => write!(
                f,
                "Unsupported future {} format version {} (max supported: {}). Please update the app.",
                component, found, max_supported
            ),
        }
    }
}

impl std::error::Error for SyncClientError {}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct SyncIndexEntry {
    pub id: String, // 64-hex pubkey
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prefix: Option<String>,
    pub channel: String,
    pub mtime: u64,
    pub size: usize,
    #[serde(default)]
    pub etag: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IndexFetchResult {
    NotModified,
    Modified {
        entries: Vec<SyncIndexEntry>,
        etag: Option<String>,
        last_modified: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SlotFetchResult {
    NotModified,
    NotFound,
    Modified {
        bytes: Vec<u8>,
        etag: Option<String>,
    },
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct SyncReplacementTarget {
    pub write_url: String,
    pub read_url: String,
    pub drop_pub: String,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct SyncRevocationNotice {
    pub drop_pub: String,
    pub write_url: String,
    pub issued_at: u64,
    pub effective_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replacement: Option<SyncReplacementTarget>,
    pub signature: String,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct SyncLockDelegationDto {
    pub admin_pub: String,
    pub lock_pub: String,
    pub write_url: String,
    pub read_url: String,
    pub issued_at: u64,
    pub sig: String,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct SyncLockSelftestChecksDto {
    pub ext_sodium: String,
    pub sha3_256: String,
    pub atomic_link_eexist: String,
    pub fsync: String,
    pub ignore_user_abort: String,
    pub storage_writable: String,
    pub inode_budget: String,
    pub fastcgi_finish_request: String,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct SyncLockSelftestReportDto {
    pub runtime: String,
    pub checked_at: u64,
    pub lock_pub: String,
    pub php_version: Option<String>,
    pub checks: SyncLockSelftestChecksDto,
    pub free_inodes: u64,
    pub all_passed: bool,
    pub sig: String,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct SyncLockInfoDto {
    pub lock_pub: String,
    #[serde(default)]
    pub delegation: Option<SyncLockDelegationDto>,
    pub max_retention_quarter: u16,
    #[serde(default)]
    pub max_inodes: u64,
    #[serde(default)]
    pub used_inodes: u64,
    #[serde(default)]
    pub inode_warning: bool,
    pub pow_base_bits: u32,
    #[serde(default)]
    pub allow_pow_tickets: bool,
    pub ticket_pow_bits: u32,
    #[serde(default)]
    pub max_entries_per_bucket: Option<u32>,
    #[serde(default)]
    pub max_entries_per_bound_bucket: Option<u32>,
    #[serde(default)]
    pub selftest: Option<SyncLockSelftestReportDto>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct SyncServerRegistrationInfo {
    #[serde(default)]
    pub gates: Vec<String>,
    #[serde(default)]
    pub pow_difficulty_bits: Option<u8>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct PowChallengeResponse {
    pub challenge: String,
    pub difficulty_bits: u8,
    pub expires_at: u64,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct PowSubmitResponse {
    pub registered: bool,
    #[serde(default)]
    pub profile: Option<String>,
    #[serde(default)]
    pub channels: Vec<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct SyncServerInfo {
    #[serde(default)]
    pub protocol_version: Option<u32>,
    pub drop_pub: String,
    pub read_url: String,
    #[serde(default)]
    pub register_url: Option<String>,
    #[serde(default)]
    pub channels: Vec<String>,
    #[serde(default)]
    pub revocation: Option<SyncRevocationNotice>,
    #[serde(default)]
    pub lock: Option<SyncLockInfoDto>,
    #[serde(default)]
    pub registration: Option<SyncServerRegistrationInfo>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FrontendLockServerProbeResult {
    pub write_url: String,
    pub read_url: String,
    pub drop_pub: String,
    pub admin_pub: String,
    pub lock_pub: String,
    pub delegation_valid: bool,
    pub waf_probe_passed: bool,
    pub selftest_passed: bool,
    pub key_leak_safe: bool,
    pub passed: bool,
    pub latency_ms: u64,
    pub max_retention_quarter: u16,
    pub pow_base_bits: u32,
    pub allow_pow_tickets: bool,
    pub ticket_pow_bits: u32,
    pub inode_warning: bool,
    pub used_inodes: u64,
    pub max_inodes: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_entries_per_bucket: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_entries_per_bound_bucket: Option<u32>,
    pub probed_at_secs: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delegation: Option<SyncLockDelegationDto>,
    pub error: Option<String>,
}

impl FrontendLockServerProbeResult {
    pub fn to_server_entry(&self, nominated_by: NominatedBy) -> Option<ServerEntry> {
        if !self.delegation_valid {
            return None;
        }
        let del = self.delegation.as_ref()?;
        let write_url = del.write_url.trim().to_string();
        let read_url = del.read_url.trim().to_string();
        if !del.admin_pub.eq_ignore_ascii_case(&self.admin_pub)
            || !del.lock_pub.eq_ignore_ascii_case(&self.lock_pub)
            || crate::services::common::normalize_sync_url(&write_url)
                != crate::services::common::normalize_sync_url(&self.write_url)
            || crate::services::common::normalize_sync_url(&read_url)
                != crate::services::common::normalize_sync_url(&self.read_url)
        {
            return None;
        }
        let admin_pub = decode_hex_fixed::<32>(del.admin_pub.trim()).ok()?;
        let lock_pub = decode_hex_fixed::<32>(del.lock_pub.trim()).ok()?;
        let locator_sig = decode_hex_fixed::<64>(del.sig.trim()).ok()?;
        let entry = ServerEntry {
            write_url,
            read_url,
            admin_pub,
            lock_pub,
            locator_issued_at: del.issued_at,
            locator_sig,
            nominated_by,
        };
        let min_guarantor_count = match nominated_by {
            NominatedBy::Creator => 0,
            NominatedBy::Cosigner(idx) => usize::from(idx) + 1,
        };
        entry.validate(min_guarantor_count).ok()?;
        Some(entry)
    }
}

#[cfg(test)]
pub fn signed_lock_delegation_dto_for_test(
    admin_sk: &SigningKey,
    lock_pub: [u8; 32],
    write_url: impl Into<String>,
    read_url: impl Into<String>,
    issued_at: u64,
) -> SyncLockDelegationDto {
    let write_url = write_url.into();
    let read_url = read_url.into();
    let admin_hex = hex::encode(admin_sk.verifying_key().as_bytes());
    let lock_hex = hex::encode(lock_pub);
    let msg = human_money_core::humoco_proto::format_lock_delegate_hex_message(
        &admin_hex, &lock_hex, &write_url, &read_url, issued_at,
    );
    let sig = hex::encode(ed25519_dalek::Signer::sign(admin_sk, msg.as_bytes()).to_bytes());
    SyncLockDelegationDto {
        admin_pub: admin_hex,
        lock_pub: lock_hex,
        write_url,
        read_url,
        issued_at,
        sig,
    }
}

#[cfg(test)]
pub fn signed_server_entry_for_test(
    write_url: impl Into<String>,
    read_url: impl Into<String>,
    admin_sk: &SigningKey,
    lock_pub: [u8; 32],
    nominated_by: NominatedBy,
) -> ServerEntry {
    let write_url = write_url.into();
    let read_url = read_url.into();
    let admin_pub = admin_sk.verifying_key().to_bytes();
    let locator_issued_at = 1_760_000_000u64;
    let msg = human_money_core::humoco_proto::format_lock_delegate_message(
        &admin_pub,
        &lock_pub,
        &write_url,
        &read_url,
        locator_issued_at,
    );
    let locator_sig = ed25519_dalek::Signer::sign(admin_sk, msg.as_bytes()).to_bytes();
    ServerEntry {
        write_url,
        read_url,
        admin_pub,
        lock_pub,
        locator_issued_at,
        locator_sig,
        nominated_by,
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SyncCapabilityResult {
    pub authorized: bool,
    pub max_bytes: Option<usize>,
    pub ttl_days: Option<u32>,
    pub slot_etag: Option<String>,
    pub media_max_count: Option<usize>,
    pub media_max_user_bytes: Option<usize>,
    pub media_used_count: Option<usize>,
    pub media_used_bytes: Option<usize>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct SlotAckReceipt {
    pub lock_pub: String,
    pub pubkey: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prefix: Option<String>,
    pub channel: String,
    pub etag: String,
    pub timestamp: u64,
    pub sig: String,
}

impl SlotAckReceipt {
    pub fn verify(
        &self,
        expected_lock_pub: &str,
        expected_pubkey: &str,
        expected_prefix: Option<&str>,
        expected_channel: &str,
        expected_etag: &str,
    ) -> bool {
        if self.timestamp == 0 || has_outer_ws_or_control(&self.lock_pub) {
            return false;
        }
        let norm_expected_pfx = expected_prefix.filter(|s| !s.is_empty());
        let norm_self_pfx = self.prefix.as_deref().filter(|s| !s.is_empty());
        let Some(clean_expected_etag) = normalize_etag_token(expected_etag) else {
            return false;
        };
        let Some(clean_self_etag) = normalize_etag_token(&self.etag) else {
            return false;
        };
        if !self.lock_pub.eq_ignore_ascii_case(expected_lock_pub.trim())
            || self.pubkey != expected_pubkey
            || norm_self_pfx != norm_expected_pfx
            || self.channel != expected_channel
            || clean_self_etag != clean_expected_etag
        {
            return false;
        }
        let Ok(pk_bytes) = decode_hex_fixed::<32>(&self.lock_pub) else {
            return false;
        };
        let Ok(sig_bytes) = decode_hex_fixed::<64>(&self.sig) else {
            return false;
        };
        let msg = format!(
            "HUMOCO-SLOT-ACK-V1\n{}\n{}\n{}\n{}\n{}\n{}",
            self.lock_pub,
            self.pubkey,
            norm_self_pfx.unwrap_or(""),
            self.channel,
            self.etag,
            self.timestamp
        );
        verify_ed25519_strict(&pk_bytes, msg.as_bytes(), &sig_bytes)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PutSlotOutcome {
    Saved {
        etag: Option<String>,
        slot_ack: Option<SlotAckReceipt>,
    },
    PreconditionFailed {
        current_etag: Option<String>,
    },
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct SyncServerAdminStatus {
    pub used_bytes: u64,
    pub max_bytes: u64,
    pub soft_limit_bytes: u64,
    pub soft_warning: bool,
    pub slot_count: usize,
    #[serde(default)]
    pub channel_counts: std::collections::BTreeMap<String, usize>,
    pub admin_pubkey: String,
    pub max_members: usize,
    pub max_user_bytes: u64,
    #[serde(default)]
    pub protocol_version: Option<u32>,
    #[serde(default)]
    pub server_version: Option<String>,
    #[serde(default)]
    pub runtime: Option<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct SyncLockProbeResponseDto {
    pub probe_ok: bool,
    pub lock_pub: String,
    pub client_nonce: String,
    pub server_time: u64,
    pub sig: String,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct GenesisTicketResponse {
    pub ticket: GenesisTicket,
}

#[derive(Debug, Clone)]
pub enum SyncLockBatchOutcome {
    Response {
        status_code: u16,
        body: Box<SyncLockBatchResponse>,
    },
    EpochFrozen {
        status_code: u16,
        error: String,
        latest_manifest: Option<Box<AnchorManifest>>,
    },
    Revoked {
        status_code: u16,
        notice: Option<Box<SyncRevocationNotice>>,
    },
    RetentionExpired {
        status_code: u16,
        error: String,
    },
    Rejected {
        status_code: u16,
        error: String,
    },
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct LockFreezeStatusDto {
    pub anchor_id: String,
    pub bucket: String,
    pub active_manifest: Option<AnchorManifest>,
    pub last_creator_activity_secs: Option<u64>,
    pub bucket_freeze_state: serde_json::Value,
    pub voted_proposal: Option<MigrationProposal>,
    pub snapshot_export: Option<SnapshotExport>,
}

#[derive(Clone, Debug)]
pub enum LockTicketAuth {
    Direct(SigningKey),
    Stealth {
        wallet_ed_sk: SigningKey,
        drop_pub_hex: String,
    },
    Pow {
        pow_bits: u32,
    },
}

#[cfg(test)]
mod to_server_entry_tests {
    use super::*;

    #[test]
    fn to_server_entry_rejects_missing_tampered_or_cleartext_delegation() {
        let admin_sk = SigningKey::from_bytes(&[0x41u8; 32]);
        let lock_sk = SigningKey::from_bytes(&[0x42u8; 32]);
        let lock_pub = lock_sk.verifying_key().to_bytes();
        let wu = "https://sync.example/sync.php".to_string();
        let ru = "https://sync.example/d".to_string();
        let del = signed_lock_delegation_dto_for_test(&admin_sk, lock_pub, &wu, &ru, 1_760_000_000);
        let base_probe = FrontendLockServerProbeResult {
            write_url: wu.clone(),
            read_url: ru.clone(),
            drop_pub: del.admin_pub.clone(),
            admin_pub: del.admin_pub.clone(),
            lock_pub: del.lock_pub.clone(),
            delegation_valid: true,
            waf_probe_passed: true,
            selftest_passed: true,
            key_leak_safe: true,
            passed: true,
            latency_ms: 5,
            max_retention_quarter: 8159,
            pow_base_bits: 8,
            allow_pow_tickets: true,
            ticket_pow_bits: 16,
            inode_warning: false,
            used_inodes: 0,
            max_inodes: 50_000,
            probed_at_secs: 1_760_000_000,
            delegation: Some(del.clone()),
            error: None,
            max_entries_per_bucket: None,
            max_entries_per_bound_bucket: None,
        };

        // Positive baseline
        let ok = base_probe
            .to_server_entry(NominatedBy::Creator)
            .expect("valid signed probe must build ServerEntry");
        assert_eq!(ok.write_url, wu);
        assert_eq!(ok.read_url, ru);
        assert!(ok.validate(0).is_ok());

        // 1. delegation: None -> None
        let no_del = FrontendLockServerProbeResult {
            delegation: None,
            ..base_probe.clone()
        };
        assert!(no_del.to_server_entry(NominatedBy::Creator).is_none());

        // 2. Mismatched write_url vs delegation.write_url -> None
        let mut mismatch = base_probe.clone();
        mismatch.write_url = "https://other.example/sync.php".into();
        assert!(mismatch.to_server_entry(NominatedBy::Creator).is_none());

        // 3. Forged delegation.sig -> None
        let mut forged = base_probe.clone();
        forged.delegation.as_mut().unwrap().sig = "00".repeat(64);
        assert!(forged.to_server_entry(NominatedBy::Creator).is_none());

        // 4. Non-loopback http:// URL even if signed -> None
        let http_del = signed_lock_delegation_dto_for_test(
            &admin_sk,
            lock_pub,
            "http://evil.example/sync.php",
            "https://evil.example/d",
            1_760_000_001,
        );
        let http_probe = FrontendLockServerProbeResult {
            write_url: "http://evil.example/sync.php".into(),
            read_url: "https://evil.example/d".into(),
            delegation: Some(http_del),
            ..base_probe
        };
        assert!(http_probe.to_server_entry(NominatedBy::Creator).is_none());
    }
}
