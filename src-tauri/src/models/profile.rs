use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct FrontendAddressData {
    #[serde(default)]
    pub street: String,
    #[serde(default)]
    pub house_number: String,
    #[serde(default)]
    pub zip_code: String,
    #[serde(default)]
    pub city: String,
    #[serde(default)]
    pub country: String,
    #[serde(default)]
    pub full_address: String,
}

impl From<human_money_core::models::voucher::Address> for FrontendAddressData {
    fn from(a: human_money_core::models::voucher::Address) -> Self {
        Self {
            street: a.street,
            house_number: a.house_number,
            zip_code: a.zip_code,
            city: a.city,
            country: a.country,
            full_address: a.full_address,
        }
    }
}

impl From<FrontendAddressData> for human_money_core::models::voucher::Address {
    fn from(a: FrontendAddressData) -> Self {
        Self {
            street: a.street,
            house_number: a.house_number,
            zip_code: a.zip_code,
            city: a.city,
            country: a.country,
            full_address: a.full_address,
        }
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct FrontendUserProfile {
    pub protocol_version: Option<String>,
    pub id: Option<String>,
    pub first_name: Option<String>,
    pub last_name: Option<String>,
    pub organization: Option<String>,
    pub community: Option<String>,
    pub address: Option<FrontendAddressData>,
    pub gender: Option<String>,
    pub email: Option<String>,
    pub phone: Option<String>,
    pub coordinates: Option<String>,
    #[serde(default)]
    pub geo: Vec<String>,
    pub url: Option<String>,
    pub service_offer: Option<String>,
    pub needs: Option<String>,
    pub picture_url: Option<String>,
}

impl FrontendUserProfile {
    /// Builds a `FrontendUserProfile` from the full local `UserProfile`, preserving both
    /// ~1 km comfort `coordinates` and `0..=3` L1 routing `geo` entries.
    pub fn from_user_profile(
        p: &human_money_core::models::profile::UserProfile,
        user_id: Option<&str>,
    ) -> Self {
        let mut fe: Self = p.to_public_profile_with_id(user_id.is_some()).into();
        if let Some(uid) = user_id {
            fe.id = Some(uid.to_string());
        }
        fe.coordinates = p.coordinates.clone();
        fe.geo = p.geo.clone();
        fe
    }
}

impl From<human_money_core::models::profile::PublicProfile> for FrontendUserProfile {
    fn from(p: human_money_core::models::profile::PublicProfile) -> Self {
        Self {
            protocol_version: p.protocol_version,
            id: p.id,
            first_name: p.first_name,
            last_name: p.last_name,
            organization: p.organization,
            community: p.community,
            address: p.address.map(|a| a.into()),
            gender: p.gender,
            email: p.email,
            phone: p.phone,
            coordinates: None,
            geo: p.geo,
            url: p.url,
            service_offer: p.service_offer,
            needs: p.needs,
            picture_url: p.picture_url,
        }
    }
}

impl From<FrontendUserProfile> for human_money_core::models::profile::PublicProfile {
    fn from(p: FrontendUserProfile) -> Self {
        Self {
            protocol_version: p.protocol_version,
            id: p.id,
            first_name: p.first_name,
            last_name: p.last_name,
            organization: p.organization,
            community: p.community,
            address: p.address.map(|a| a.into()),
            gender: p.gender,
            email: p.email,
            phone: p.phone,
            geo: p.geo,
            url: p.url,
            service_offer: p.service_offer,
            needs: p.needs,
            picture_url: p.picture_url,
        }
    }
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct FrontendContact {
    pub did: String,
    pub profile: FrontendUserProfile,
    pub tags: Vec<String>,
    pub added_at: String,
    pub notes: Option<String>,
    #[serde(default)]
    pub trust_level: Option<u8>,
    #[serde(default)]
    pub desired_hops: Option<u8>,
    #[serde(default)]
    pub has_peer_list: bool,
    #[serde(default)]
    pub peer_list_updated_at: Option<u64>,
    #[serde(default)]
    pub syncs: Vec<crate::models::FrontendSyncDescriptor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cosigner_veto_pub: Option<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone, Default)]
#[serde(rename_all = "camelCase")]
pub struct FrontendAddressBook {
    pub contacts: std::collections::HashMap<String, FrontendContact>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct FrontendQuickContact {
    pub did: String,
    pub name: String,
    pub sync_urls: Vec<String>,
    pub uri: String,
    pub qr_svg: Option<String>,
}
