use super::profile::FrontendAddressData;
use human_money_core::wallet::instance::VoucherStatus;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct NominalValueData {
    pub amount: String,
    pub unit: String,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct FrontendCollateralData {
    pub amount: String,
    pub unit: String,
    #[serde(default)]
    pub abbreviation: String,
}

#[derive(Serialize, Deserialize, Debug, Clone, Default)]
#[serde(rename_all = "camelCase")]
pub struct FrontendCreatorData {
    #[serde(default)]
    pub protocol_version: Option<String>,
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub first_name: Option<String>,
    #[serde(default)]
    pub last_name: Option<String>,
    #[serde(default)]
    pub address: Option<FrontendAddressData>,
    #[serde(default)]
    pub organization: Option<String>,
    #[serde(default)]
    pub community: Option<String>,
    #[serde(default)]
    pub phone: Option<String>,
    #[serde(default)]
    pub email: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub gender: Option<String>,
    #[serde(default)]
    pub service_offer: Option<String>,
    #[serde(default)]
    pub needs: Option<String>,
    #[serde(default)]
    pub geo: Vec<String>,
    #[serde(default)]
    pub picture_url: Option<String>,
}

impl From<human_money_core::models::profile::PublicProfile> for FrontendCreatorData {
    fn from(p: human_money_core::models::profile::PublicProfile) -> Self {
        Self {
            protocol_version: p.protocol_version,
            id: p.id,
            first_name: p.first_name,
            last_name: p.last_name,
            address: p.address.map(|a| a.into()),
            organization: p.organization,
            community: p.community,
            phone: p.phone,
            email: p.email,
            url: p.url,
            gender: p.gender,
            service_offer: p.service_offer,
            needs: p.needs,
            geo: p.geo,
            picture_url: p.picture_url,
        }
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FrontendExpectedL2Committee {
    pub lock_pubs: Vec<String>,
    pub threshold: u8,
    pub source: String, // "live" | "cached" | "none"
}

#[derive(Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct FrontendNewVoucherData {
    pub nominal_value: NominalValueData,
    pub creator: FrontendCreatorData,
    pub validity_duration: Option<String>,
    pub non_redeemable_test_voucher: bool,
    pub collateral: FrontendCollateralData,
    pub layer2_anchor: Option<String>,
    #[serde(default)]
    pub allow_offline_only: bool,
    #[serde(default)]
    pub expected_committee: Option<FrontendExpectedL2Committee>,
    #[serde(default)]
    pub force_reprobe: bool,
    #[serde(default)]
    pub explicit_offline_only: bool,
    #[serde(default)]
    pub required_signatures: std::collections::BTreeMap<String, u32>,
    #[serde(default)]
    pub cosigner_dids: Vec<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct FrontendAssetClassSummary {
    pub standard_uuid: String,
    pub is_test_voucher: bool,
    pub display_standard_name: String,
    pub display_currency: String,
}

impl From<human_money_core::wallet::types::AssetClassSummary> for FrontendAssetClassSummary {
    fn from(s: human_money_core::wallet::types::AssetClassSummary) -> Self {
        Self {
            standard_uuid: s.standard_uuid,
            is_test_voucher: s.is_test_voucher,
            display_standard_name: s.display_standard_name,
            display_currency: s.display_currency,
        }
    }
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct FrontendVoucherSummary {
    pub local_instance_id: String,
    pub status: String,
    pub creator_id: String,
    pub valid_until: String,
    pub description: String,
    pub current_amount: String,
    pub unit: String,
    pub raw_standard_name: String,
    pub voucher_standard_uuid: String,
    pub transaction_count: u32,
    pub signatures_count: u32,
    pub has_collateral: bool,
    pub creator_first_name: String,
    pub creator_last_name: String,
    pub creator_geo: Vec<String>,
    pub is_test_voucher: bool,
    pub display_currency: String,
    pub display_standard_name: String,
    pub allow_partial_transfers: bool,
    #[serde(default)]
    pub has_layer2_anchor: bool,
    #[serde(default)]
    pub trust: super::wot::FrontendVoucherTrustDto,
}

impl From<human_money_core::wallet::types::VoucherSummary> for FrontendVoucherSummary {
    fn from(s: human_money_core::wallet::types::VoucherSummary) -> Self {
        let status_str = match s.status {
            VoucherStatus::Incomplete { .. } => "incomplete",
            VoucherStatus::Active => "active",
            VoucherStatus::Archived => "archived",
            VoucherStatus::Quarantined { .. } => "quarantined",
            VoucherStatus::Endorsed { .. } => "endorsed",
            VoucherStatus::Expired => "expired",
            VoucherStatus::PendingReconciliation { .. } => "pending_reconciliation",
        };

        Self {
            local_instance_id: s.local_instance_id,
            status: status_str.to_string(),
            creator_id: s.creator_id,
            valid_until: s.valid_until,
            description: String::new(),
            current_amount: s.current_amount,
            unit: s.unit,
            raw_standard_name: s.raw_standard_name,
            voucher_standard_uuid: s.voucher_standard_uuid,
            transaction_count: s.transaction_count,
            signatures_count: s.signatures_count,
            has_collateral: s.has_collateral,
            creator_first_name: s.creator_first_name,
            creator_last_name: s.creator_last_name,
            creator_geo: s.creator_geo,
            is_test_voucher: s.is_test_voucher,
            display_currency: s.display_currency,
            display_standard_name: s.display_standard_name,
            // L1 Core VoucherSummary does not carry standard definition features.
            // Full divisibility is resolved from parsed standards in the frontend.
            allow_partial_transfers: true,
            has_layer2_anchor: false,
            trust: super::wot::FrontendVoucherTrustDto::default(),
        }
    }
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct FrontendVoucherDetails {
    pub local_instance_id: String,
    pub status: String,
    pub current_amount: String,
    pub voucher: FrontendVoucher,
    pub display_currency: String,
    pub display_standard_name: String,
    pub is_test_voucher: bool,
    pub trust: super::wot::FrontendVoucherTrustDto,
    pub reduced_guarantor_protection: bool,
    #[serde(default)]
    pub is_expired: bool,
    #[serde(default)]
    pub expired_days: u64,
    #[serde(default)]
    pub past_l2_retention: bool,
    #[serde(default)]
    pub can_courtesy_redeem: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub manifest_revision: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub anchor_manifest_json: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub anchor_delegations_json: Option<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FrontendCreatorCurrencyBalance {
    pub standard_uuid: String,
    pub unit: String,
    pub abbreviation: Option<String>,
    pub is_test_voucher: bool,
    pub active_amount: String,
    pub expired_amount: String,
    pub active_count: usize,
    pub expired_count: usize,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FrontendCreatorBalanceSummary {
    pub creator_did: String,
    pub balances: Vec<FrontendCreatorCurrencyBalance>,
}

impl From<human_money_core::wallet::types::VoucherDetails> for FrontendVoucherDetails {
    fn from(d: human_money_core::wallet::types::VoucherDetails) -> Self {
        let status_str = match d.status {
            VoucherStatus::Incomplete { .. } => "incomplete",
            VoucherStatus::Active => "active",
            VoucherStatus::Archived => "archived",
            VoucherStatus::Quarantined { .. } => "quarantined",
            VoucherStatus::Endorsed { .. } => "endorsed",
            VoucherStatus::Expired => "expired",
            VoucherStatus::PendingReconciliation { .. } => "pending_reconciliation",
        };
        let current_amount = d.voucher.nominal_value.amount.clone();

        Self {
            local_instance_id: d.local_instance_id,
            status: status_str.to_string(),
            current_amount,
            voucher: d.voucher.into(),
            display_currency: d.display_currency,
            display_standard_name: d.display_standard_name,
            is_test_voucher: d.is_test_voucher,
            trust: super::wot::FrontendVoucherTrustDto::default(),
            reduced_guarantor_protection: false,
            is_expired: false,
            expired_days: 0,
            past_l2_retention: false,
            can_courtesy_redeem: false,
            manifest_revision: None,
            anchor_manifest_json: None,
            anchor_delegations_json: None,
        }
    }
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct FrontendVoucher {
    pub voucher_standard: FrontendVoucherStandard,
    pub voucher_id: String,
    pub voucher_nonce: String,
    pub creation_date: String,
    pub valid_until: String,
    pub non_redeemable_test_voucher: bool,
    pub nominal_value: FrontendValueDefinition,
    pub collateral: Option<FrontendCollateral>,
    pub creator: FrontendCreatorData,
    pub layer2_anchor: Option<String>,
    pub transactions: Vec<FrontendTransaction>,
    pub signatures: Vec<FrontendVoucherSignature>,
    #[serde(default)]
    pub required_signatures: std::collections::BTreeMap<String, u32>,
}

impl From<human_money_core::models::voucher::Voucher> for FrontendVoucher {
    fn from(v: human_money_core::models::voucher::Voucher) -> Self {
        Self {
            voucher_standard: v.voucher_standard.into(),
            voucher_id: v.voucher_id,
            voucher_nonce: v.voucher_nonce,
            creation_date: v.creation_date,
            valid_until: v.valid_until,
            non_redeemable_test_voucher: v.non_redeemable_test_voucher,
            nominal_value: v.nominal_value.into(),
            collateral: v.collateral.map(|c| c.into()),
            creator: v.creator_profile.into(),
            layer2_anchor: v.layer2_anchor.map(hex::encode),
            transactions: v.transactions.into_iter().map(|t| t.into()).collect(),
            signatures: v.signatures.into_iter().map(|s| s.into()).collect(),
            required_signatures: v.required_signatures,
        }
    }
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct FrontendVoucherStandard {
    pub name: String,
    pub uuid: String,
    pub standard_definition_hash: String,
}

impl From<human_money_core::models::voucher::VoucherStandard> for FrontendVoucherStandard {
    fn from(s: human_money_core::models::voucher::VoucherStandard) -> Self {
        Self {
            name: s.name,
            uuid: s.uuid,
            standard_definition_hash: s.standard_definition_hash,
        }
    }
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct FrontendValueDefinition {
    pub unit: String,
    pub amount: String,
    pub abbreviation: Option<String>,
    pub description: Option<String>,
}

impl From<human_money_core::models::voucher::ValueDefinition> for FrontendValueDefinition {
    fn from(v: human_money_core::models::voucher::ValueDefinition) -> Self {
        Self {
            unit: v.unit,
            amount: v.amount,
            abbreviation: v.abbreviation,
            description: v.description,
        }
    }
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct FrontendCollateral {
    pub unit: String,
    pub amount: String,
    pub abbreviation: Option<String>,
    pub description: Option<String>,
    pub collateral_type: Option<String>,
    pub redeem_condition: Option<String>,
}

impl From<human_money_core::models::voucher::Collateral> for FrontendCollateral {
    fn from(c: human_money_core::models::voucher::Collateral) -> Self {
        Self {
            unit: c.value.unit,
            amount: c.value.amount,
            abbreviation: c.value.abbreviation,
            description: c.value.description,
            collateral_type: c.collateral_type,
            redeem_condition: c.redeem_condition,
        }
    }
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct FrontendTransaction {
    pub t_id: String,
    pub t_type: String,
    pub t_time: String,
    pub prev_hash: String,
    pub receiver_ephemeral_pub_hash: Option<String>,
    pub receiver_commitment_hash: Option<String>,
    pub sender_id: Option<String>,
    pub sender_identity_signature: Option<String>,
    pub recipient_id: String,
    pub amount: String,
    pub sender_remaining_amount: Option<String>,
    pub sender_ephemeral_pub: Option<String>,
    pub change_ephemeral_pub_hash: Option<String>,
    pub change_commitment_hash: Option<String>,
    pub genesis_blinding_scalar: Option<String>,
    pub sender_blinding_scalar: Option<String>,
    pub privacy_guard: Option<String>,
    pub trap_data: Option<FrontendTrapData>,
    pub layer2_signature: Option<String>,
    pub deletable_at: Option<String>,
}

impl From<human_money_core::models::voucher::Transaction> for FrontendTransaction {
    fn from(t: human_money_core::models::voucher::Transaction) -> Self {
        Self {
            t_id: t.t_id,
            t_type: t.t_type,
            t_time: t.t_time,
            prev_hash: t.prev_hash,
            receiver_ephemeral_pub_hash: t.receiver_ephemeral_pub_hash,
            receiver_commitment_hash: t.receiver_commitment_hash,
            sender_id: t.sender_id,
            sender_identity_signature: t.sender_identity_signature,
            recipient_id: t.recipient_id,
            amount: t.amount,
            sender_remaining_amount: t.sender_remaining_amount,
            sender_ephemeral_pub: t.sender_ephemeral_pub,
            change_ephemeral_pub_hash: t.change_ephemeral_pub_hash,
            change_commitment_hash: t.change_commitment_hash,
            genesis_blinding_scalar: t.genesis_blinding_scalar,
            sender_blinding_scalar: t.sender_blinding_scalar,
            privacy_guard: t.privacy_guard,
            trap_data: t.trap_data.map(|td| td.into()),
            layer2_signature: t.layer2_signature,
            deletable_at: t.deletable_at,
        }
    }
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct FrontendTrapData {
    pub ds_tag: String,
    pub commitment_c: String,
    pub trap_p: String,
    pub sigma_c: String,
    pub sigma_z_x: String,
    pub sigma_z_h: String,
}

impl From<human_money_core::models::voucher::TrapData> for FrontendTrapData {
    fn from(td: human_money_core::models::voucher::TrapData) -> Self {
        Self {
            ds_tag: td.ds_tag,
            commitment_c: td.commitment_c,
            trap_p: td.trap_p,
            sigma_c: td.sigma_c,
            sigma_z_x: td.sigma_z_x,
            sigma_z_h: td.sigma_z_h,
        }
    }
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct FrontendVoucherSignature {
    pub voucher_id: String,
    pub signature_id: String,
    pub signer_id: String,
    pub signature: String,
    pub signature_time: String,
    pub role: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub statement: Option<String>,
    pub details: Option<FrontendCreatorData>,
}

impl From<human_money_core::models::voucher::VoucherSignature> for FrontendVoucherSignature {
    fn from(s: human_money_core::models::voucher::VoucherSignature) -> Self {
        Self {
            voucher_id: s.voucher_id,
            signature_id: s.signature_id,
            signer_id: s.signer_id,
            signature: s.signature,
            signature_time: s.signature_time,
            role: s.role,
            statement: s.statement,
            details: s.details.map(|p| p.into()),
        }
    }
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct FrontendSignatureImpact {
    pub is_allowed_role: bool,
    pub max_signatures_reached: bool,
    pub already_signed: bool,
    pub fatal_conflicts: Vec<String>,
    pub resolved_rules: Vec<String>,
    pub gentle_hints: Vec<String>,
}

impl From<human_money_core::services::voucher_validation::SignatureImpact>
    for FrontendSignatureImpact
{
    fn from(i: human_money_core::services::voucher_validation::SignatureImpact) -> Self {
        Self {
            is_allowed_role: i.is_allowed_role,
            max_signatures_reached: i.max_signatures_reached,
            already_signed: i.already_signed,
            fatal_conflicts: i.fatal_conflicts,
            resolved_rules: i.resolved_rules,
            gentle_hints: i.gentle_hints,
        }
    }
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct VoucherStandardInfo {
    pub id: String,
    pub display_name: String,
    pub content: String,
}

impl From<FrontendVoucherStandard> for human_money_core::models::voucher::VoucherStandard {
    fn from(s: FrontendVoucherStandard) -> Self {
        Self {
            name: s.name,
            uuid: s.uuid,
            standard_definition_hash: s.standard_definition_hash,
        }
    }
}

impl From<FrontendValueDefinition> for human_money_core::models::voucher::ValueDefinition {
    fn from(v: FrontendValueDefinition) -> Self {
        Self {
            unit: v.unit,
            amount: v.amount,
            abbreviation: v.abbreviation,
            description: v.description,
        }
    }
}

impl From<FrontendCollateral> for human_money_core::models::voucher::Collateral {
    fn from(c: FrontendCollateral) -> Self {
        Self {
            value: human_money_core::models::voucher::ValueDefinition {
                unit: c.unit,
                amount: c.amount,
                abbreviation: c.abbreviation,
                description: c.description,
            },
            collateral_type: c.collateral_type,
            redeem_condition: c.redeem_condition,
        }
    }
}

impl From<FrontendCreatorData> for human_money_core::models::profile::PublicProfile {
    fn from(c: FrontendCreatorData) -> Self {
        Self {
            protocol_version: c.protocol_version,
            id: c.id,
            first_name: c.first_name,
            last_name: c.last_name,
            address: c.address.map(|a| a.into()),
            organization: c.organization,
            community: c.community,
            phone: c.phone,
            email: c.email,
            url: c.url,
            gender: c.gender,
            geo: c.geo,
            service_offer: c.service_offer,
            needs: c.needs,
            picture_url: c.picture_url,
        }
    }
}

impl From<FrontendTrapData> for human_money_core::models::voucher::TrapData {
    fn from(td: FrontendTrapData) -> Self {
        Self {
            ds_tag: td.ds_tag,
            commitment_c: td.commitment_c,
            trap_p: td.trap_p,
            sigma_c: td.sigma_c,
            sigma_z_x: td.sigma_z_x,
            sigma_z_h: td.sigma_z_h,
        }
    }
}

impl From<FrontendTransaction> for human_money_core::models::voucher::Transaction {
    fn from(t: FrontendTransaction) -> Self {
        Self {
            t_id: t.t_id,
            t_type: t.t_type,
            t_time: t.t_time,
            prev_hash: t.prev_hash,
            receiver_ephemeral_pub_hash: t.receiver_ephemeral_pub_hash,
            receiver_commitment_hash: t.receiver_commitment_hash,
            sender_id: t.sender_id,
            sender_identity_signature: t.sender_identity_signature,
            recipient_id: t.recipient_id,
            amount: t.amount,
            sender_remaining_amount: t.sender_remaining_amount,
            sender_ephemeral_pub: t.sender_ephemeral_pub,
            change_ephemeral_pub_hash: t.change_ephemeral_pub_hash,
            change_commitment_hash: t.change_commitment_hash,
            genesis_blinding_scalar: t.genesis_blinding_scalar,
            sender_blinding_scalar: t.sender_blinding_scalar,
            privacy_guard: t.privacy_guard,
            trap_data: t.trap_data.map(|td| td.into()),
            layer2_signature: t.layer2_signature,
            deletable_at: t.deletable_at,
        }
    }
}

impl From<FrontendVoucherSignature> for human_money_core::models::voucher::VoucherSignature {
    fn from(s: FrontendVoucherSignature) -> Self {
        Self {
            voucher_id: s.voucher_id,
            signature_id: s.signature_id,
            signer_id: s.signer_id,
            signature: s.signature,
            signature_time: s.signature_time,
            role: s.role,
            statement: s.statement,
            details: s.details.map(|d| d.into()),
        }
    }
}

impl TryFrom<FrontendVoucher> for human_money_core::models::voucher::Voucher {
    type Error = super::FrontendError;

    fn try_from(v: FrontendVoucher) -> Result<Self, Self::Error> {
        let layer2_anchor = match v
            .layer2_anchor
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(h) => Some(
                human_money_core::humoco_proto::decode_hex_fixed::<32>(h).map_err(|e| {
                    super::FrontendError::from(format!("Invalid layer2_anchor hex: {}", e))
                })?,
            ),
            None => None,
        };
        Ok(Self {
            schema_version: human_money_core::models::voucher::CURRENT_VOUCHER_SCHEMA_VERSION,
            voucher_standard: v.voucher_standard.into(),
            voucher_id: v.voucher_id,
            voucher_nonce: v.voucher_nonce,
            creation_date: v.creation_date,
            valid_until: v.valid_until,
            non_redeemable_test_voucher: v.non_redeemable_test_voucher,
            nominal_value: v.nominal_value.into(),
            collateral: v.collateral.map(|c| c.into()),
            creator_profile: v.creator.into(),
            transactions: v.transactions.into_iter().map(|t| t.into()).collect(),
            signatures: v.signatures.into_iter().map(|s| s.into()).collect(),
            layer2_anchor,
            required_signatures: v.required_signatures,
        })
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum FrontendEndorsementStatus {
    Active,
    Draft,
    ExpiredOrSettled,
}

impl From<human_money_core::EndorsementStatus> for FrontendEndorsementStatus {
    fn from(status: human_money_core::EndorsementStatus) -> Self {
        match status {
            human_money_core::EndorsementStatus::Active => Self::Active,
            human_money_core::EndorsementStatus::Draft => Self::Draft,
            human_money_core::EndorsementStatus::ExpiredOrSettled => Self::ExpiredOrSettled,
        }
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum FrontendEndorsementDirection {
    Given,
    Received,
}

impl From<human_money_core::EndorsementDirection> for FrontendEndorsementDirection {
    fn from(dir: human_money_core::EndorsementDirection) -> Self {
        match dir {
            human_money_core::EndorsementDirection::Given => Self::Given,
            human_money_core::EndorsementDirection::Received => Self::Received,
        }
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum FrontendRoleCategory {
    Liability,
    Authorization,
    Verification,
    Custody,
    Custom,
}

impl From<human_money_core::RoleCategory> for FrontendRoleCategory {
    fn from(cat: human_money_core::RoleCategory) -> Self {
        match cat {
            human_money_core::RoleCategory::Liability => Self::Liability,
            human_money_core::RoleCategory::Authorization => Self::Authorization,
            human_money_core::RoleCategory::Verification => Self::Verification,
            human_money_core::RoleCategory::Custody => Self::Custody,
            human_money_core::RoleCategory::Custom => Self::Custom,
        }
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FrontendEndorsementVoucherEntry {
    pub local_instance_id: String,
    pub voucher_id: String,
    pub direction: FrontendEndorsementDirection,
    pub status: FrontendEndorsementStatus,
    pub role: String,
    pub nominal_amount: String,
    pub valid_until: String,
    pub signature_time: Option<String>,
    pub statement: Option<String>,
    pub counterparty_did: String,
    pub counterparty_name: Option<String>,
    pub is_fully_redeemed: bool,
    pub is_quarantined: bool,
}

impl From<human_money_core::EndorsementVoucherEntry> for FrontendEndorsementVoucherEntry {
    fn from(e: human_money_core::EndorsementVoucherEntry) -> Self {
        Self {
            local_instance_id: e.local_instance_id,
            voucher_id: e.voucher_id,
            direction: e.direction.into(),
            status: e.status.into(),
            role: e.role,
            nominal_amount: e.nominal_amount,
            valid_until: e.valid_until,
            signature_time: e.signature_time,
            statement: e.statement,
            counterparty_did: e.counterparty_did,
            counterparty_name: e.counterparty_name,
            is_fully_redeemed: e.is_fully_redeemed,
            is_quarantined: e.is_quarantined,
        }
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FrontendEndorsementCounterpartySummary {
    pub counterparty_key_hex: String,
    pub counterparty_did: String,
    pub counterparty_name: Option<String>,
    pub given_active_amount: String,
    pub given_active_count: u32,
    pub received_active_amount: String,
    pub received_active_count: u32,
    pub net_active_balance: String,
    pub given_all_amount: String,
    pub given_all_count: u32,
    pub received_all_amount: String,
    pub received_all_count: u32,
    pub net_all_balance: String,
    pub draft_count: u32,
    pub earliest_active_valid_until: Option<String>,
    pub latest_active_valid_until: Option<String>,
    pub entries: Vec<FrontendEndorsementVoucherEntry>,
}

impl From<human_money_core::EndorsementCounterpartySummary>
    for FrontendEndorsementCounterpartySummary
{
    fn from(c: human_money_core::EndorsementCounterpartySummary) -> Self {
        Self {
            counterparty_key_hex: c.counterparty_key_hex,
            counterparty_did: c.counterparty_did,
            counterparty_name: c.counterparty_name,
            given_active_amount: c.given_active_amount,
            given_active_count: c.given_active_count,
            received_active_amount: c.received_active_amount,
            received_active_count: c.received_active_count,
            net_active_balance: c.net_active_balance,
            given_all_amount: c.given_all_amount,
            given_all_count: c.given_all_count,
            received_all_amount: c.received_all_amount,
            received_all_count: c.received_all_count,
            net_all_balance: c.net_all_balance,
            draft_count: c.draft_count,
            earliest_active_valid_until: c.earliest_active_valid_until,
            latest_active_valid_until: c.latest_active_valid_until,
            entries: c.entries.into_iter().map(Into::into).collect(),
        }
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FrontendEndorsementGroup {
    pub standard_uuid: String,
    pub display_standard_name: String,
    pub display_currency: String,
    pub is_test_voucher: bool,
    pub role: String,
    pub role_category: FrontendRoleCategory,
    pub carries_liability: bool,
    pub given_active_total: String,
    pub given_active_count: u32,
    pub received_active_total: String,
    pub received_active_count: u32,
    pub given_all_total: String,
    pub given_all_count: u32,
    pub received_all_total: String,
    pub received_all_count: u32,
    pub draft_count: u32,
    pub counterparties: Vec<FrontendEndorsementCounterpartySummary>,
    pub all_entries: Vec<FrontendEndorsementVoucherEntry>,
}

impl From<human_money_core::EndorsementGroup> for FrontendEndorsementGroup {
    fn from(g: human_money_core::EndorsementGroup) -> Self {
        Self {
            standard_uuid: g.standard_uuid,
            display_standard_name: g.display_standard_name,
            display_currency: g.display_currency,
            is_test_voucher: g.is_test_voucher,
            role: g.role,
            role_category: g.role_category.into(),
            carries_liability: g.carries_liability,
            given_active_total: g.given_active_total,
            given_active_count: g.given_active_count,
            received_active_total: g.received_active_total,
            received_active_count: g.received_active_count,
            given_all_total: g.given_all_total,
            given_all_count: g.given_all_count,
            received_all_total: g.received_all_total,
            received_all_count: g.received_all_count,
            draft_count: g.draft_count,
            counterparties: g.counterparties.into_iter().map(Into::into).collect(),
            all_entries: g.all_entries.into_iter().map(Into::into).collect(),
        }
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub struct FrontendEndorsementOverview {
    pub groups: Vec<FrontendEndorsementGroup>,
    pub own_incomplete_drafts_count: u32,
}

impl From<human_money_core::EndorsementOverview> for FrontendEndorsementOverview {
    fn from(o: human_money_core::EndorsementOverview) -> Self {
        Self {
            groups: o.groups.into_iter().map(Into::into).collect(),
            own_incomplete_drafts_count: o.own_incomplete_drafts_count,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn s06_f3_voucher_try_from_rejects_malformed_anchor_and_preserves_creator_fields() {
        let orig_profile = human_money_core::models::profile::PublicProfile {
            id: Some("0:al@did:key:z6Mkexample".into()),
            first_name: Some("Alice".into()),
            last_name: None,
            address: None,
            gender: None,
            geo: vec!["51.11:10.93:5".into()],
            picture_url: Some("https://example.org/avatar.png".into()),
            ..Default::default()
        };
        let fe_creator = FrontendCreatorData::from(orig_profile.clone());
        let roundtripped = human_money_core::models::profile::PublicProfile::from(fe_creator);
        assert_eq!(roundtripped.address, None);
        assert_eq!(roundtripped.gender, None);
        assert_eq!(roundtripped.geo, vec!["51.11:10.93:5".to_string()]);
        assert_eq!(roundtripped.last_name, None);
        assert_eq!(
            roundtripped.picture_url.as_deref(),
            Some("https://example.org/avatar.png")
        );

        let bad_voucher = FrontendVoucher {
            voucher_standard: FrontendVoucherStandard {
                name: "Test".into(),
                uuid: "uuid".into(),
                standard_definition_hash: "hash".into(),
            },
            voucher_id: "vid".into(),
            voucher_nonce: "nonce".into(),
            creation_date: "2026-01-01T00:00:00Z".into(),
            valid_until: "2027-01-01T00:00:00Z".into(),
            non_redeemable_test_voucher: false,
            nominal_value: FrontendValueDefinition {
                unit: "FT".into(),
                amount: "10".into(),
                abbreviation: None,
                description: None,
            },
            collateral: None,
            creator: FrontendCreatorData::from(orig_profile),
            layer2_anchor: Some("not-valid-hex".into()),
            transactions: vec![],
            signatures: vec![],
            required_signatures: std::collections::BTreeMap::new(),
        };
        let err =
            human_money_core::models::voucher::Voucher::try_from(bad_voucher.clone()).unwrap_err();
        assert!(
            err.message.starts_with("Invalid layer2_anchor hex:"),
            "S06-F3: unexpected malformed anchor error: {}",
            err.message
        );
        assert_eq!(err.code, "error.internal.unknown");

        let mut empty_anchor = bad_voucher.clone();
        empty_anchor.layer2_anchor = Some("   ".into());
        let ok = human_money_core::models::voucher::Voucher::try_from(empty_anchor).unwrap();
        assert_eq!(ok.layer2_anchor, None);

        let mut none_anchor = bad_voucher.clone();
        none_anchor.layer2_anchor = None;
        let ok_none = human_money_core::models::voucher::Voucher::try_from(none_anchor).unwrap();
        assert_eq!(ok_none.layer2_anchor, None);

        let valid_hex = "ab".repeat(32);
        let mut valid_anchor = bad_voucher;
        valid_anchor.layer2_anchor = Some(format!("  {}  ", valid_hex));
        let core_with_anchor =
            human_money_core::models::voucher::Voucher::try_from(valid_anchor).unwrap();
        assert_eq!(core_with_anchor.layer2_anchor, Some([0xab; 32]));
        let back_to_fe = FrontendVoucher::from(core_with_anchor);
        assert_eq!(
            back_to_fe.layer2_anchor.as_deref(),
            Some(valid_hex.as_str())
        );
    }

    #[test]
    fn test_voucher_summary_details_and_subdto_conversions() {
        use human_money_core::models::voucher::{
            Collateral, Transaction, TrapData, ValueDefinition, Voucher, VoucherSignature,
            VoucherStandard,
        };
        use human_money_core::services::voucher_validation::SignatureImpact;
        use human_money_core::wallet::instance::VoucherStatus;
        use human_money_core::wallet::types::{AssetClassSummary, VoucherDetails, VoucherSummary};

        let status_cases = [
            (VoucherStatus::Incomplete { reasons: vec![] }, "incomplete"),
            (VoucherStatus::Active, "active"),
            (VoucherStatus::Archived, "archived"),
            (
                VoucherStatus::Quarantined {
                    reason: "fork".into(),
                    conflict_tx_id: None,
                },
                "quarantined",
            ),
            (
                VoucherStatus::Endorsed {
                    role: "guarantor".into(),
                },
                "endorsed",
            ),
            (VoucherStatus::Expired, "expired"),
        ];

        for (status, expected_str) in status_cases {
            let summary = VoucherSummary {
                local_instance_id: "inst-1".into(),
                status: status.clone(),
                creator_id: "did:key:zAlice".into(),
                valid_until: "2027-01-01T00:00:00Z".into(),
                current_amount: "10.00".into(),
                unit: "FT".into(),
                raw_standard_name: "FreeTaler".into(),
                voucher_standard_uuid: "uuid-ft".into(),
                transaction_count: 2,
                signatures_count: 1,
                has_collateral: false,
                creator_first_name: "Alice".into(),
                creator_last_name: "Smith".into(),
                creator_geo: vec!["51.11:10.93:5".into()],
                is_test_voucher: false,
                display_currency: "FT".into(),
                display_standard_name: "FreeTaler".into(),
            };
            let fe_sum = FrontendVoucherSummary::from(summary);
            assert_eq!(fe_sum.status, expected_str);
            assert!(fe_sum.allow_partial_transfers);
            assert!(!fe_sum.has_layer2_anchor);

            let core_voucher = Voucher {
                schema_version: 1,
                voucher_standard: VoucherStandard {
                    name: "FreeTaler".into(),
                    uuid: "uuid-ft".into(),
                    standard_definition_hash: "h".into(),
                },
                voucher_id: "v1".into(),
                voucher_nonce: "n1".into(),
                creation_date: "2026-01-01T00:00:00Z".into(),
                valid_until: "2027-01-01T00:00:00Z".into(),
                non_redeemable_test_voucher: true,
                nominal_value: ValueDefinition {
                    unit: "FT".into(),
                    amount: "25.00".into(),
                    abbreviation: Some("F".into()),
                    description: Some("desc".into()),
                },
                collateral: Some(Collateral {
                    value: ValueDefinition {
                        unit: "EUR".into(),
                        amount: "5".into(),
                        abbreviation: None,
                        description: None,
                    },
                    collateral_type: Some("pledge".into()),
                    redeem_condition: Some("due".into()),
                }),
                creator_profile: Default::default(),
                layer2_anchor: Some([0x11; 32]),
                transactions: vec![Transaction {
                    t_id: "tx-1".into(),
                    t_type: "init".into(),
                    t_time: "2026-01-01T00:00:00Z".into(),
                    prev_hash: "p0".into(),
                    receiver_ephemeral_pub_hash: Some("rh".into()),
                    receiver_commitment_hash: Some("rc".into()),
                    sender_id: Some("did:key:zAlice".into()),
                    sender_identity_signature: Some("sig".into()),
                    recipient_id: "did:key:zBob".into(),
                    amount: "25.00".into(),
                    sender_remaining_amount: None,
                    sender_ephemeral_pub: None,
                    change_ephemeral_pub_hash: None,
                    change_commitment_hash: None,
                    genesis_blinding_scalar: Some("h0".into()),
                    sender_blinding_scalar: None,
                    privacy_guard: Some("pg".into()),
                    trap_data: Some(TrapData {
                        ds_tag: "ds".into(),
                        commitment_c: "c".into(),
                        trap_p: "p".into(),
                        sigma_c: "sc".into(),
                        sigma_z_x: "zx".into(),
                        sigma_z_h: "zh".into(),
                    }),
                    layer2_signature: None,
                    deletable_at: None,
                }],
                signatures: vec![VoucherSignature {
                    voucher_id: "v1".into(),
                    signature_id: "s1".into(),
                    signer_id: "did:key:zGuarantor".into(),
                    signature: "sig-g".into(),
                    signature_time: "2026-01-02T00:00:00Z".into(),
                    role: "guarantor".into(),
                    statement: None,
                    details: Some(Default::default()),
                }],
                required_signatures: std::collections::BTreeMap::from([("guarantor".into(), 2)]),
            };

            let details = VoucherDetails {
                local_instance_id: "inst-1".into(),
                status,
                voucher: core_voucher.clone(),
                display_currency: "TEST-FT".into(),
                display_standard_name: "TEST-FreeTaler".into(),
                is_test_voucher: true,
            };
            let fe_det = FrontendVoucherDetails::from(details);
            assert_eq!(fe_det.status, expected_str);
            assert_eq!(fe_det.current_amount, "25.00");
            assert!(!fe_det.reduced_guarantor_protection);
            let roundtripped = Voucher::try_from(fe_det.voucher).unwrap();
            assert_eq!(roundtripped, core_voucher);
        }

        let asset = FrontendAssetClassSummary::from(AssetClassSummary {
            standard_uuid: "u".into(),
            is_test_voucher: true,
            display_standard_name: "TEST-S".into(),
            display_currency: "TEST-C".into(),
        });
        assert_eq!(asset.standard_uuid, "u");
        assert!(asset.is_test_voucher);

        let impact = FrontendSignatureImpact::from(SignatureImpact {
            is_allowed_role: true,
            max_signatures_reached: false,
            already_signed: true,
            fatal_conflicts: vec!["f1".into()],
            resolved_rules: vec!["r1".into()],
            gentle_hints: vec!["g1".into()],
        });
        assert!(impact.is_allowed_role);
        assert!(!impact.max_signatures_reached);
        assert!(impact.already_signed);
        assert_eq!(impact.fatal_conflicts, vec!["f1"]);
        assert_eq!(impact.resolved_rules, vec!["r1"]);
        assert_eq!(impact.gentle_hints, vec!["g1"]);
    }

    #[test]
    fn test_pending_reconciliation_status_conversion() {
        use human_money_core::wallet::instance::{PendingRestoreStatus, VoucherStatus};
        use human_money_core::wallet::types::VoucherSummary;

        let summary = VoucherSummary {
            local_instance_id: "inst-pending".into(),
            status: VoucherStatus::PendingReconciliation {
                has_l2_anchor: true,
                restore_status: PendingRestoreStatus::Active,
            },
            creator_id: "did:key:zAlice".into(),
            valid_until: "2027-01-01T00:00:00Z".into(),
            current_amount: "10.00".into(),
            unit: "FT".into(),
            raw_standard_name: "FreeTaler".into(),
            voucher_standard_uuid: "uuid-ft".into(),
            transaction_count: 1,
            signatures_count: 1,
            has_collateral: false,
            creator_first_name: "Alice".into(),
            creator_last_name: "Smith".into(),
            creator_geo: vec![],
            is_test_voucher: false,
            display_currency: "FT".into(),
            display_standard_name: "FreeTaler".into(),
        };
        assert_eq!(
            FrontendVoucherSummary::from(summary).status,
            "pending_reconciliation"
        );
    }
}
