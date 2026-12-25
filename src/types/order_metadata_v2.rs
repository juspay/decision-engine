use serde::{Deserialize, Serialize};
use serde_with::serde_as;
use time::{OffsetDateTime, PrimitiveDateTime};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OrderMetadataV2PId(i64);

#[serde_as]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrderMetadataV2 {
    pub id: OrderMetadataV2PId,
    #[serde(with = "time::serde::iso8601")]
    pub date_created: OffsetDateTime,
    #[serde(with = "time::serde::iso8601")]
    pub last_updated: OffsetDateTime,
    pub metadata: Option<String>,
    pub order_reference_id: i64,
    pub ip_address: Option<String>,
    #[serde(deserialize_with = "crate::utils::date_time::deserialize_optional_datetime_or_none")]
    pub partition_key: Option<PrimitiveDateTime>,
}

pub fn to_order_metadata_v2_pid(order_metadata_v2_pid: i64) -> OrderMetadataV2PId {
    OrderMetadataV2PId(order_metadata_v2_pid)
}
