use crate::app::get_tenant_app_state;
use crate::error::ApiError;
use crate::generics::Repository;
use crate::storage::backend::schema::card_info::dsl;
use crate::storage::types::CardInfo as DBCardInfo;
use crate::types::card::card_type::{to_card_type, CardType};
use crate::types::card::isin::{to_isin, Isin};
use diesel::*;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Eq)]
pub struct CardInfo {
    // #[serde(rename = "cardIsin")]
    pub card_isin: Isin,
    // #[serde(rename = "cardSwitchProvider")]
    pub card_switch_provider: String,
    // #[serde(rename = "cardType")]
    pub card_type: Option<CardType>,
    // #[serde(rename = "cardSubType")]
    pub card_sub_type: Option<String>,
    // #[serde(rename = "cardSubTypeCategory")]
    pub card_sub_type_category: Option<String>,
    // #[serde(rename = "cardIssuerCountry")]
    pub card_issuer_country: Option<String>,
    // #[serde(rename = "countryCode")]
    pub country_code: Option<String>,
    // #[serde(rename = "extendedCardType")]
    pub extended_card_type: Option<String>,
}

impl TryFrom<DBCardInfo> for CardInfo {
    type Error = ApiError;

    fn try_from(value: DBCardInfo) -> Result<Self, ApiError> {
        Ok(Self {
            card_isin: to_isin(value.card_isin)?,
            card_switch_provider: value.card_switch_provider,
            card_type: value
                .card_type
                .map(|card_type| to_card_type(card_type.as_str()))
                .transpose()?,
            card_sub_type: value.card_sub_type,
            card_sub_type_category: value.card_sub_type_category,
            card_issuer_country: value.card_issuer_country,
            country_code: value.country_code,
            extended_card_type: value.extended_card_type,
        })
    }
}

// #TOD implement db calls

// implement get_card_info__by_isin

pub async fn getCardInfoByIsin(isin: Isin) -> Option<CardInfo> {
    // Try to find the card info by isin using diesel
    let app_state = get_tenant_app_state().await;
    match DBCardInfo::find_optional(&app_state.db, dsl::card_isin.eq(isin.to_text())).await {
        Ok(Some(db_card_info)) => match CardInfo::try_from(db_card_info) {
            Ok(card_info) => Some(card_info),
            Err(_) => None, // Silently handle any errors by returning None
        },
        Ok(None) => None,
        Err(_) => None, // Silently handle any errors by returning None
    }
}

pub async fn getAllCardInfoByIsins(isin_list: Vec<Isin>) -> Vec<CardInfo> {
    // Try to find the card info by isin using diesel
    let app_state = get_tenant_app_state().await;
    match DBCardInfo::find_all(
        &app_state.db,
        dsl::card_isin.eq_any(
            isin_list
                .iter()
                .map(|isin| isin.to_text())
                .collect::<Vec<String>>(),
        ),
    )
    .await
    {
        Ok(db_card_info_list) => db_card_info_list
            .into_iter()
            .map(CardInfo::try_from)
            .filter_map(Result::ok)
            .collect(),
        Err(_) => Vec::new(), // Silently handle any errors by returning empty vec
    }
}

// --done
