use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ReachPresetDto {
    pub own_list_max_hops: u8,
    pub card_max_hops: u8,
    pub share_min_level: u8,
    pub media_auto_load_max_hops: u8,
    pub wot_share_via_sync: bool,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FrontendLockServerItemDto {
    pub write_url: String,
    pub read_url: String,
    pub admin_pub: String,
    pub lock_pub: String,
    pub source: String, // "own" | "circle" | "public" | "cache"
    pub status: String, // "ok" | "unreachable" | "no_lock" | "unverified"
    pub trusted: bool,
    pub allow_pow_tickets: bool,
    pub max_retention_quarter: u16,
    pub probed_at_secs: u64,
    pub error: Option<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FrontendLockProtectionOverviewDto {
    pub status: String, // "ready" | "degraded" | "none" | "syncing"
    pub ready_trusted_count: usize,
    pub servers: Vec<FrontendLockServerItemDto>,
    pub has_offline_cached_anchor: bool,
    pub unresolved_intents_count: usize,
    pub pending_restore_reconciliation: bool,
    pub expected_lock_pubs: Vec<String>,
    pub expected_threshold: u8,
    pub expected_source: String, // "live" | "cached" | "none"
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FrontendStorageUsageDto {
    pub sealed_bytes: u64,
    pub sealed_file_count: usize,
    pub device_state_bytes: u64,
    pub cache_bytes: u64,
    pub cache_file_count: usize,
}

impl From<human_money_core::StorageUsageSummary> for FrontendStorageUsageDto {
    fn from(s: human_money_core::StorageUsageSummary) -> Self {
        Self {
            sealed_bytes: s.sealed_bytes,
            sealed_file_count: s.sealed_file_count,
            device_state_bytes: s.device_state_bytes,
            cache_bytes: s.cache_bytes,
            cache_file_count: s.cache_file_count,
        }
    }
}
