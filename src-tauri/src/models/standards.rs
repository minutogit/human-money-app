use human_money_core::models::voucher_standard_definition as core;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DynamicRuleDto {
    pub expression: String,
    pub message: String,
}

impl From<core::DynamicRule> for DynamicRuleDto {
    fn from(rule: core::DynamicRule) -> Self {
        Self {
            expression: rule.expression,
            message: rule.message,
        }
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ImmutableIdentityDto {
    pub uuid: String,
    pub name: String,
    pub issuer_id: String,
}

impl From<core::ImmutableIdentity> for ImmutableIdentityDto {
    fn from(identity: core::ImmutableIdentity) -> Self {
        Self {
            uuid: identity.uuid,
            name: identity.name,
            issuer_id: identity.issuer_id,
        }
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum PrivacyModeDto {
    Public,
    Stealth,
    Flexible,
}

impl From<core::PrivacyMode> for PrivacyModeDto {
    fn from(m: core::PrivacyMode) -> Self {
        match m {
            core::PrivacyMode::Public => Self::Public,
            core::PrivacyMode::Stealth => Self::Stealth,
            core::PrivacyMode::Flexible => Self::Flexible,
        }
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ImmutableBlueprintDto {
    pub unit: String,
    pub abbreviation: Option<String>,
    pub collateral_type: Option<String>,
}

impl From<core::ImmutableBlueprint> for ImmutableBlueprintDto {
    fn from(b: core::ImmutableBlueprint) -> Self {
        Self {
            unit: b.unit,
            abbreviation: b.abbreviation,
            collateral_type: b.collateral_type,
        }
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ImmutableFeaturesDto {
    pub allow_partial_transfers: bool,
    pub balances_are_summable: bool,
    pub test_only: bool,
    pub amount_decimal_places: u8,
    pub privacy_mode: PrivacyModeDto,
    pub allowed_t_types: Vec<String>,
}

impl From<core::ImmutableFeatures> for ImmutableFeaturesDto {
    fn from(f: core::ImmutableFeatures) -> Self {
        Self {
            allow_partial_transfers: f.allow_partial_transfers,
            balances_are_summable: f.balances_are_summable,
            test_only: f.test_only,
            amount_decimal_places: f.amount_decimal_places,
            privacy_mode: f.privacy_mode.into(),
            allowed_t_types: f.allowed_t_types,
        }
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ImmutableIssuanceDto {
    pub validity_duration_range: Vec<String>,
    pub issuance_minimum_validity_duration: String,
    pub additional_signatures_range: Vec<u32>,
    pub allowed_signature_roles: Vec<String>,
    pub round_up_validity_to: Option<String>,
}

impl From<core::ImmutableIssuance> for ImmutableIssuanceDto {
    fn from(i: core::ImmutableIssuance) -> Self {
        Self {
            validity_duration_range: i.validity_duration_range,
            issuance_minimum_validity_duration: i.issuance_minimum_validity_duration,
            additional_signatures_range: i.additional_signatures_range,
            allowed_signature_roles: i.allowed_signature_roles,
            round_up_validity_to: i.round_up_validity_to,
        }
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ImmutableZoneDto {
    pub identity: ImmutableIdentityDto,
    pub blueprint: ImmutableBlueprintDto,
    pub features: ImmutableFeaturesDto,
    pub issuance: ImmutableIssuanceDto,
    pub custom_rules: BTreeMap<String, DynamicRuleDto>,
}

impl From<core::ImmutableZone> for ImmutableZoneDto {
    fn from(z: core::ImmutableZone) -> Self {
        Self {
            identity: z.identity.into(),
            blueprint: z.blueprint.into(),
            features: z.features.into(),
            issuance: z.issuance.into(),
            custom_rules: z
                .custom_rules
                .into_iter()
                .map(|(k, v)| (k, v.into()))
                .collect(),
        }
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MutableMetadataDto {
    pub issuer_name: String,
    pub homepage_url: Option<String>,
    pub documentation_url: Option<String>,
    pub keywords: Vec<String>,
}

impl From<core::MutableMetadata> for MutableMetadataDto {
    fn from(m: core::MutableMetadata) -> Self {
        Self {
            issuer_name: m.issuer_name,
            homepage_url: m.homepage_url,
            documentation_url: m.documentation_url,
            keywords: m.keywords,
        }
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MutableAppConfigDto {
    pub default_validity_duration: Option<String>,
}

impl From<core::MutableAppConfig> for MutableAppConfigDto {
    fn from(c: core::MutableAppConfig) -> Self {
        Self {
            default_validity_duration: c.default_validity_duration,
        }
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LocalizedStandardTextDto {
    pub description: String,
    pub footnote: Option<String>,
    pub collateral_description: Option<String>,
    pub unit_singular: Option<String>,
    pub unit_plural: Option<String>,
    pub rule_messages: BTreeMap<String, String>,
}

impl From<core::LocalizedStandardText> for LocalizedStandardTextDto {
    fn from(t: core::LocalizedStandardText) -> Self {
        Self {
            description: t.description,
            footnote: t.footnote,
            collateral_description: t.collateral_description,
            unit_singular: t.unit_singular,
            unit_plural: t.unit_plural,
            rule_messages: t.rule_messages,
        }
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MutableZoneDto {
    pub revision: u64,
    pub metadata: MutableMetadataDto,
    pub app_config: MutableAppConfigDto,
    pub i18n: BTreeMap<String, LocalizedStandardTextDto>,
}

impl From<core::MutableZone> for MutableZoneDto {
    fn from(z: core::MutableZone) -> Self {
        Self {
            revision: z.revision,
            metadata: z.metadata.into(),
            app_config: z.app_config.into(),
            i18n: z.i18n.into_iter().map(|(k, v)| (k, v.into())).collect(),
        }
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SignatureBlockDto {
    pub signature: String,
}

impl From<core::SignatureBlock> for SignatureBlockDto {
    fn from(s: core::SignatureBlock) -> Self {
        Self {
            signature: s.signature,
        }
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct VoucherStandardDefinitionDto {
    pub immutable: ImmutableZoneDto,
    pub mutable: MutableZoneDto,
    pub signature: Option<SignatureBlockDto>,
}

impl From<core::VoucherStandardDefinition> for VoucherStandardDefinitionDto {
    fn from(d: core::VoucherStandardDefinition) -> Self {
        Self {
            immutable: d.immutable.into(),
            mutable: d.mutable.into(),
            signature: d.signature.map(Into::into),
        }
    }
}
