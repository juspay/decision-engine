use crate::decider::gatewaydecider::types::{DomainDeciderRequestForApiCallV2, RankingAlgorithm};
use crate::euclid::ast::{ConnectorInfo, MetadataValue, ValueType};
use crate::euclid::types::{AlgorithmType, KeyDataType, RoutingRequest, TomlConfig};
use crate::types::hybrid_routing::HybridRoutingRequest;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub mod response;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DecideRequest {
    pub payment_id: String,
    /// Set from [`crate::custom_extractors::ConnectedMerchant`], never the body.
    #[serde(skip)]
    pub merchant_id: String,
    /// Echoed in the response.
    pub merchant_reference_id: Option<String>,
    pub amount: u64,
    pub currency: String,
    pub payment_method_type: Option<String>,
    pub payment_method_sub_type: Option<String>,
    pub authentication_type: Option<String>,
    pub capture_method: Option<String>,
    /// The rule key of the same name: `non_mandate`, `setup_mandate`, `ppt_mandate`, … Rules route
    /// mandate payments by it, such as a processor-token charge to the processor holding the token.
    pub payment_type: Option<String>,
    pub setup_future_usage: Option<String>,
    pub transaction_initiator: Option<String>,
    pub surcharge_amount: Option<u64>,
    pub business_country: Option<String>,
    pub billing_country: Option<String>,
    pub business_label: Option<String>,
    pub card: Option<DecideCard>,
    pub customer_device_platform: Option<String>,
    pub customer_device_type: Option<String>,
    pub customer_device_display_size: Option<String>,
    pub pay_later: Option<String>,
    pub wallet: Option<String>,
    pub upi: Option<String>,
    pub voucher: Option<String>,
    pub bank_redirect: Option<String>,
    pub bank_debit: Option<String>,
    pub bank_transfer: Option<String>,
    pub real_time_payment: Option<String>,
    pub gift_card: Option<String>,
    pub card_redirect: Option<String>,
    pub open_banking: Option<String>,
    pub mobile_payment: Option<String>,
    pub crypto: Option<String>,
    pub reward: Option<String>,
    pub network_token: Option<String>,
    pub metadata: Option<BTreeMap<String, String>>,
    pub customer_id: Option<String>,
    pub routing_config: DecideRoutingConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DecideCard {
    #[serde(alias = "bin")]
    pub card_isin: Option<String>,
    #[serde(alias = "extended_bin")]
    pub card_extended_bin: Option<String>,
    #[serde(alias = "network")]
    pub card_network: Option<String>,
    #[serde(alias = "type")]
    pub card_type: Option<String>,
    #[serde(alias = "issuer")]
    pub card_issuer: Option<String>,
    #[serde(alias = "issuing_country")]
    pub card_issuing_country_code: Option<String>,
    #[serde(alias = "subtype")]
    pub card_subtype: Option<String>,
    #[serde(alias = "discovery")]
    pub card_discovery: Option<String>,
    #[serde(alias = "switch_provider")]
    pub card_switch_provider: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DecideRoutingConfig {
    pub algorithm_for: String,
    /// Caller-assigned arm, retained in the request audit; does not override DE experiments.
    /// Omitted or null means unspecified.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub decision_arm: Option<DecisionArm>,
    pub elimination_enabled: Option<bool>,
    pub enable_multi_objective: Option<bool>,
    /// In any case: `sr_based_routing` and `SR_BASED_ROUTING` are the same.
    #[serde(default, deserialize_with = "ranking_algorithm_any_case")]
    pub ranking_algorithm: Option<RankingAlgorithm>,
    pub eligible_connectors: Vec<DecideConnector>,
    pub preferred_connectors: Option<Vec<DecideConnector>>,
}

fn ranking_algorithm_any_case<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<RankingAlgorithm>, D::Error> {
    Option::<String>::deserialize(deserializer)?
        .map(|name| {
            RankingAlgorithm::deserialize(serde::de::value::StringDeserializer::<D::Error>::new(
                name.to_ascii_uppercase(),
            ))
        })
        .transpose()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DecisionArm {
    Control,
    Variant,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DecideConnector {
    /// The connector's name, e.g. `stripe`.
    pub connector: String,
    /// The connector account. A connector named without one is matched and scored by its
    /// name alone, as a hybrid `fallback_output` entry without a `gateway_id` is.
    #[serde(default)]
    pub merchant_connector_id: Option<String>,
}

impl DecideConnector {
    pub fn identifier(&self) -> String {
        self.to_legacy().identifier()
    }

    /// Reads the decider's `"name:id"` identifier, or a bare `"name"`.
    pub fn from_identifier(identifier: &str) -> Self {
        ConnectorInfo::from_identifier(identifier).into()
    }

    fn to_legacy(&self) -> ConnectorInfo {
        ConnectorInfo {
            gateway_name: self.connector.clone(),
            gateway_id: self.merchant_connector_id.clone(),
        }
    }
}

impl From<ConnectorInfo> for DecideConnector {
    fn from(connector: ConnectorInfo) -> Self {
        Self {
            connector: connector.gateway_name,
            merchant_connector_id: connector.gateway_id,
        }
    }
}

fn routing_key(key: &str) -> &str {
    match key {
        "payment_method_type" => "payment_method",
        "payment_method_sub_type" => "payment_method_type",
        "card_isin" => "card_bin",
        "card_extended_bin" => "extended_card_bin",
        "card_issuer" => "issuer_name",
        "card_issuing_country_code" => "issuer_country",
        key => key,
    }
}

fn routing_value(
    key: &str,
    raw: &serde_json::Value,
    config: &TomlConfig,
) -> Result<Option<ValueType>, String> {
    let Some(field) = config.keys.keys.get(key) else {
        return Ok(None);
    };
    if raw.is_null() {
        return Ok(None);
    }
    match field.data_type {
        KeyDataType::Integer => raw.as_u64().map(ValueType::Number),
        KeyDataType::Enum => raw.as_str().map(|text| {
            let values: Vec<&str> = field
                .values
                .as_deref()
                .unwrap_or_default()
                .split(',')
                .map(str::trim)
                .collect();
            let canonical = values
                .iter()
                .find(|value| **value == text)
                .or_else(|| values.iter().find(|value| value.eq_ignore_ascii_case(text)))
                .copied();
            let country_name = matches!(
                key,
                "billing_country" | "business_country" | "issuer_country"
            )
            .then(|| {
                crate::types::country::routing_names::routing_country_name(
                    &text.to_ascii_uppercase(),
                )
            })
            .flatten();
            ValueType::EnumVariant(canonical.or(country_name).unwrap_or(text).to_string())
        }),
        KeyDataType::GlobalRef => raw
            .as_str()
            .map(|value| ValueType::GlobalRef(value.to_string())),
        KeyDataType::StrValue | KeyDataType::Udf => raw
            .as_str()
            .map(|value| ValueType::StrValue(value.to_string())),
    }
    .map(Some)
    .ok_or_else(|| format!("Invalid value for routing field {key}"))
}

/// One rule parameter the request supplies, and the `/decide` field it came from.
struct RuleParameter {
    field: String,
    key: String,
    value: ValueType,
}

/// A request value the routing configuration does not allow, named by its `/decide` field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvalidRuleInput {
    pub field: String,
    pub value: String,
}

impl DecideRequest {
    /// Sets the authorized merchant.
    pub fn for_merchant(self, merchant: &crate::auth::AuthorizedMerchant) -> Self {
        Self {
            merchant_id: merchant.as_str().to_string(),
            ..self
        }
    }

    /// The rule parameters this request supplies, in the order a later one replaces an earlier
    /// one of the same key.
    fn rule_parameters(&self, config: &TomlConfig) -> Result<Vec<RuleParameter>, String> {
        let value = serde_json::to_value(self).map_err(|error| {
            crate::logger::error!(%error, "a /decide request did not serialize");
            "The request could not be processed".to_string()
        })?;
        let Some(fields) = value.as_object() else {
            return Ok(Vec::new());
        };
        let mut parameters = Vec::new();
        let mut push = |field: String, key: &str, raw: &serde_json::Value| {
            // Named by the request's own field: the routing key is an internal name.
            let invalid = format!("Invalid value for field `{field}`");
            routing_value(key, raw, config)
                .map_err(|_| invalid)
                .map(|value| {
                    if let Some(value) = value {
                        parameters.push(RuleParameter {
                            field,
                            key: key.to_string(),
                            value,
                        });
                    }
                })
        };
        for (field, raw) in fields {
            if !matches!(
                field.as_str(),
                "merchant_reference_id" | "routing_config" | "card" | "metadata"
            ) {
                push(field.clone(), routing_key(field), raw)?;
            }
        }
        push("amount".to_string(), "payment_amount", &self.amount.into())?;
        if let Some(card) = fields.get("card").and_then(serde_json::Value::as_object) {
            for (field, raw) in card {
                push(format!("card.{field}"), routing_key(field), raw)?;
            }
        }
        for (key, value) in self.metadata.iter().flatten() {
            if !fields.contains_key(key) && !config.keys.keys.contains_key(key) {
                parameters.push(RuleParameter {
                    field: format!("metadata.{key}"),
                    key: key.clone(),
                    value: ValueType::MetadataVariant(MetadataValue {
                        key: key.clone(),
                        value: value.clone(),
                    }),
                });
            }
        }
        Ok(parameters)
    }

    /// Every enum value the routing configuration does not allow, by its `/decide` field. The rule
    /// layer rejects a payment carrying any of them and the candidates answer instead; this names
    /// them all in the request's own terms.
    pub fn invalid_rule_inputs(&self, config: &TomlConfig) -> Vec<InvalidRuleInput> {
        self.rule_parameters(config)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|parameter| match parameter.value {
                ValueType::EnumVariant(value)
                    if !crate::euclid::utils::is_valid_enum_value(
                        config,
                        &parameter.key,
                        &value,
                    ) =>
                {
                    Some(InvalidRuleInput {
                        field: parameter.field,
                        value,
                    })
                }
                _ => None,
            })
            .collect()
    }

    pub fn to_hybrid_request(&self, config: &TomlConfig) -> Result<HybridRoutingRequest, String> {
        for (name, value) in [
            ("payment_id", self.payment_id.as_str()),
            ("merchant_id", self.merchant_id.as_str()),
            (
                "routing_config.algorithm_for",
                self.routing_config.algorithm_for.as_str(),
            ),
        ] {
            if value.trim().is_empty() {
                return Err(format!("{name} must not be empty"));
            }
        }
        // A misspelt type would find no active algorithm and route by the candidates alone.
        if !matches!(
            self.routing_config.algorithm_for.parse(),
            Ok(AlgorithmType::Payment
                | AlgorithmType::Payout
                | AlgorithmType::ThreeDsAuthentication)
        ) {
            return Err(
                "routing_config.algorithm_for must be one of payment, payout, three_ds_authentication"
                    .to_string(),
            );
        }
        for connector in self
            .routing_config
            .eligible_connectors
            .iter()
            .chain(self.routing_config.preferred_connectors.iter().flatten())
        {
            if connector.connector.trim().is_empty()
                || connector
                    .merchant_connector_id
                    .as_deref()
                    .is_some_and(|id| id.trim().is_empty())
            {
                return Err(
                    "Connector names and merchant_connector_id must not be empty".to_string(),
                );
            }
        }

        let parameters = self
            .rule_parameters(config)?
            .into_iter()
            .map(|parameter| (parameter.key, Some(parameter.value)))
            .collect();
        let static_request = RoutingRequest {
            payment_id: Some(self.payment_id.clone()),
            created_by: self.merchant_id.clone(),
            fallback_output: Some(
                self.routing_config
                    .eligible_connectors
                    .iter()
                    .map(DecideConnector::to_legacy)
                    .collect(),
            ),
            parameters,
            algorithm_for: Some(self.routing_config.algorithm_for.clone()),
        };
        let dynamic = DomainDeciderRequestForApiCallV2::from_decide(self, &static_request)?;
        Ok(HybridRoutingRequest {
            static_routing_request: Some(static_request),
            dynamic_routing_request: Some(dynamic),
        })
    }
}

impl crate::analytics::payload::ApiEventPayload for DecideRequest {
    fn payment_id(&self) -> Option<&str> {
        Some(&self.payment_id)
    }
}

#[cfg(test)]
#[allow(clippy::panic_in_result_fn)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    fn config() -> Result<TomlConfig, Box<dyn std::error::Error>> {
        let document: toml::Value = toml::from_str(include_str!("../../config/development.toml"))?;
        let mut config: TomlConfig = document["routing_config"].clone().try_into()?;
        config.keys = config.keys.with_payment_method_keys();
        Ok(config)
    }

    fn parse(merchant: &str, body: Value) -> Result<DecideRequest, serde_json::Error> {
        serde_json::from_value::<DecideRequest>(body).map(|request| {
            request.for_merchant(&crate::auth::AuthorizedMerchant::internal(merchant))
        })
    }

    fn request() -> Result<DecideRequest, serde_json::Error> {
        parse(
            "pro_demo",
            serde_json::from_str(include_str!(
                "../../tests/fixtures/contracts/decide-request.json"
            ))?,
        )
    }

    #[test]
    fn decide_accepts_and_preserves_decision_arms() -> Result<(), Box<dyn std::error::Error>> {
        let baseline = serde_json::to_value(request()?)?;
        assert_eq!(request()?.routing_config.decision_arm, None);
        assert!(baseline["routing_config"].get("decision_arm").is_none());
        for (value, expected) in [
            (json!("control"), Some(DecisionArm::Control)),
            (json!("variant"), Some(DecisionArm::Variant)),
            (Value::Null, None),
        ] {
            let mut body = baseline.clone();
            body["routing_config"]["decision_arm"] = value.clone();
            let parsed = parse("pro_demo", body)?;
            assert_eq!(parsed.routing_config.decision_arm, expected);
            let recorded = serde_json::to_value(parsed)?;
            assert_eq!(recorded["routing_config"]["decision_arm"], value);
        }
        Ok(())
    }

    #[tokio::test]
    async fn decide_rejects_invalid_decision_arms() -> Result<(), Box<dyn std::error::Error>> {
        use crate::custom_extractors::Json;
        use axum::{body::Body, extract::FromRequest, http::Request};

        let baseline = serde_json::to_value(request()?)?;
        for invalid in [
            json!("CONTROL"),
            json!("Variant"),
            json!("treatment"),
            json!(""),
            json!(1),
            json!(true),
            json!([]),
            json!({}),
        ] {
            let mut body = baseline.clone();
            body["routing_config"]["decision_arm"] = invalid.clone();
            let request = Request::builder()
                .header("content-type", "application/json")
                .body(Body::from(serde_json::to_vec(&body)?))?;
            let response = match Json::<DecideRequest>::from_request(request, &()).await {
                Err(response) => response,
                Ok(_) => return Err("invalid arm must be rejected".into()),
            };
            assert_eq!(response.status(), axum::http::StatusCode::BAD_REQUEST);
            let body: Value = serde_json::from_slice(
                &axum::body::to_bytes(response.into_body(), usize::MAX).await?,
            )?;
            assert_eq!(body["code"], "TE_03");
            if invalid.is_string() {
                assert_eq!(
                    body["message"],
                    "Invalid value for field `routing_config.decision_arm`"
                );
            }
        }
        Ok(())
    }

    #[test]
    fn decide_maps_the_full_contract_to_existing_rule_keys(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let request = request()?;
        let actual = serde_json::to_value(request.to_hybrid_request(&config()?)?)?;
        let static_request = &actual["static_routing_request"];
        assert_eq!(
            static_request,
            &json!({
                "payment_id": "pay_demo",
                "created_by": "pro_demo",
                "algorithm_for": "payment",
                "fallback_output": [
                    {"gateway_name": "worldpay", "gateway_id": "mca_wp"},
                    {"gateway_name": "checkout", "gateway_id": "mca_cko"}
                ],
                "parameters": {
                    "amount": {"type": "number", "value": 1000},
                    "payment_amount": {"type": "number", "value": 1000},
                    "currency": {"type": "enum_variant", "value": "USD"},
                    "payment_method": {"type": "enum_variant", "value": "card"},
                    "payment_method_type": {"type": "enum_variant", "value": "credit"},
                    "billing_country": {"type": "enum_variant", "value": "UnitedStatesOfAmerica"},
                    "card_bin": {"type": "str_value", "value": "001234"},
                    "extended_card_bin": {"type": "str_value", "value": "00123456"},
                    "card_network": {"type": "enum_variant", "value": "Visa"},
                    "card_type": {"type": "enum_variant", "value": "credit"},
                    "issuer_country": {"type": "enum_variant", "value": "UnitedStatesOfAmerica"},
                    "segment": {"type": "metadata_variant", "value": {"key": "segment", "value": "premium"}}
                }
            })
        );
        assert_eq!(
            actual["dynamic_routing_request"]["paymentInfo"]["cardIsin"],
            "001234"
        );
        assert_eq!(
            actual["dynamic_routing_request"]["paymentInfo"]["country"],
            "US"
        );
        assert_eq!(
            actual["dynamic_routing_request"]["eligibleGatewayList"],
            json!(["worldpay:mca_wp", "checkout:mca_cko"])
        );
        Ok(())
    }

    #[test]
    fn decide_preserves_hybrid_defaults_for_an_equivalent_request(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let flat = parse(
            "pro_1",
            json!({
                "payment_id": "pay_1", "amount": 100, "currency": "USD",
                "payment_method_type": "card", "payment_method_sub_type": "credit",
                "routing_config": {"algorithm_for": "payment",
                    "eligible_connectors": [{"connector": "stripe", "merchant_connector_id": "mca_1"}]}
            }),
        )?;
        let legacy: RoutingRequest = serde_json::from_value(json!({
            "payment_id": "pay_1", "created_by": "pro_1", "algorithm_for": "payment",
            "parameters": {
                "amount": {"type": "number", "value": 100},
                "payment_amount": {"type": "number", "value": 100},
                "currency": {"type": "enum_variant", "value": "USD"},
                "payment_method": {"type": "enum_variant", "value": "card"},
                "payment_method_type": {"type": "enum_variant", "value": "credit"}
            },
            "fallback_output": [{"gateway_name": "stripe", "gateway_id": "mca_1"}]
        }))?;
        let mapped = flat.to_hybrid_request(&config()?)?;
        assert_eq!(
            serde_json::to_value(mapped.static_routing_request)?,
            serde_json::to_value(&legacy)?
        );
        assert_eq!(
            serde_json::to_value(mapped.dynamic_routing_request)?,
            serde_json::to_value(DomainDeciderRequestForApiCallV2::from((&legacy, None)))?
        );
        Ok(())
    }

    #[test]
    fn decide_dynamic_fields_do_not_depend_on_the_static_key_catalog(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let request = request()?;
        let actual = serde_json::to_value(
            request
                .to_hybrid_request(&TomlConfig::default())?
                .dynamic_routing_request,
        )?;
        let info = &actual["paymentInfo"];
        assert_eq!(info["amount"], 1000.0);
        assert_eq!(info["currency"], "USD");
        assert_eq!(info["paymentMethod"], "CARD");
        assert_eq!(info["paymentMethodType"], "CREDIT");
        assert_eq!(info["cardIsin"], "001234");
        assert_eq!(info["cardType"], "CREDIT");
        assert!(!info["cardSwitchProvider"].is_null());
        Ok(())
    }

    #[test]
    fn decide_forwards_optional_dynamic_fields_and_distinct_accounts(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let mut value = serde_json::to_value(request()?)?;
        value["customer_id"] = json!("cus_1");
        value["authentication_type"] = json!("no_three_ds");
        value["billing_country"] = json!("IN");
        value["card"]["card_issuer"] = json!("Example Bank");
        value["card"]["card_subtype"] = json!("commercial");
        value["routing_config"]["elimination_enabled"] = json!(false);
        value["routing_config"]["enable_multi_objective"] = json!(true);
        value["routing_config"]["ranking_algorithm"] = json!("NTW_SR_HYBRID_ROUTING");
        value["routing_config"]["eligible_connectors"][1] =
            json!({"connector": "worldpay", "merchant_connector_id": "mca_wp_2"});
        value["routing_config"]["preferred_connectors"] = json!([
            {"connector": "worldpay", "merchant_connector_id": "mca_wp_2"}
        ]);
        let request = parse("pro_demo", value)?;
        let actual = serde_json::to_value(
            request
                .to_hybrid_request(&config()?)?
                .dynamic_routing_request,
        )?;
        let info = &actual["paymentInfo"];
        assert_eq!(info["customerId"], "cus_1");
        assert!(info["udfs"].is_null());
        assert!(info["metadata"].is_null());
        assert!(info["paymentSource"].is_null());
        assert_eq!(info["authType"], "NO_THREE_DS");
        assert_eq!(info["country"], "IN");
        assert!(info["channel"].is_null());
        assert_eq!(info["cardIssuerBankName"], "Example Bank");
        assert_eq!(info["cardProgram"], "commercial");
        assert_eq!(info["preferredConnectors"], json!(["worldpay:mca_wp_2"]));
        assert_eq!(
            actual["eligibleGatewayList"],
            json!(["worldpay:mca_wp", "worldpay:mca_wp_2"])
        );
        assert_eq!(actual["eliminationEnabled"], false);
        assert_eq!(actual["enableMultiObjective"], true);
        assert_eq!(actual["rankingAlgorithm"], "NTW_SR_HYBRID_ROUTING");
        Ok(())
    }

    #[test]
    fn decide_names_every_invalid_rule_input_by_its_own_field(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let config = config()?;
        assert_eq!(request()?.invalid_rule_inputs(&config), Vec::new());

        let mut request = request()?;
        request.payment_method_sub_type = Some("unrecognized_subtype".to_string());
        if let Some(card) = request.card.as_mut() {
            card.card_network = Some("VISAA".to_string());
            // Case does not matter, as in rule matching.
            card.card_type = Some("CREDIT".to_string());
        }
        let mut actual = request.invalid_rule_inputs(&config);
        actual.sort_by(|left, right| left.field.cmp(&right.field));
        assert_eq!(
            actual,
            vec![
                InvalidRuleInput {
                    field: "card.card_network".to_string(),
                    value: "VISAA".to_string(),
                },
                InvalidRuleInput {
                    field: "payment_method_sub_type".to_string(),
                    value: "unrecognized_subtype".to_string(),
                },
            ]
        );
        Ok(())
    }

    #[test]
    fn decide_passes_payment_type_to_the_rule_key_of_the_same_name(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let mut request = request()?;
        request.payment_type = Some("ppt_mandate".to_string());
        let mapped = serde_json::to_value(request.to_hybrid_request(&config()?)?)?;
        assert_eq!(
            mapped["static_routing_request"]["parameters"]["payment_type"],
            json!({"type": "enum_variant", "value": "ppt_mandate"})
        );
        // The decider's transaction type carries it too, so the SR score buckets by it.
        assert_eq!(
            mapped["dynamic_routing_request"]["paymentInfo"]["paymentType"],
            "PPT_MANDATE"
        );
        let without = serde_json::to_value(self::request()?.to_hybrid_request(&config()?)?)?;
        assert_eq!(
            without["dynamic_routing_request"]["paymentInfo"]["paymentType"],
            "UNKNOWN"
        );
        Ok(())
    }

    #[test]
    fn decide_rejects_legacy_fields_and_incorrect_types() -> Result<(), Box<dyn std::error::Error>>
    {
        let baseline = serde_json::to_value(request()?)?;
        for key in [
            "context",
            "is_emi",
            "emi_bank",
            "emi_tenure",
            "transaction_type",
            "internal_metadata",
            "card_bin",
            "created_by",
            "payment_amount",
            "order_amount",
            "udfs",
            "payment_metadata",
            "payment_source",
            "auth_type",
            "channel",
            "profile_id",
            "attempt_id",
            "mandate_type",
            "mandate_acceptance_type",
            "country",
            // Set by header, not body.
            "merchant_id",
            "request_id",
        ] {
            let mut value = baseline.clone();
            value[key] = Value::Null;
            assert!(
                serde_json::from_value::<DecideRequest>(value).is_err(),
                "accepted {key}"
            );
        }
        for value in [json!(-1), json!(1.2), json!("100")] {
            let mut request = baseline.clone();
            request["amount"] = value;
            assert!(serde_json::from_value::<DecideRequest>(request).is_err());
        }
        let mut value = baseline.clone();
        value["routing_config"]["created_by"] = json!("pro_old");
        assert!(serde_json::from_value::<DecideRequest>(value).is_err());
        let mut value = baseline.clone();
        value["routing_config"]["fallback_connectors"] = json!([]);
        assert!(serde_json::from_value::<DecideRequest>(value).is_err());
        let mut value = baseline.clone();
        value["routing_config"]["eligible_connectors"][0]["gateway_id"] = json!("mca_1");
        assert!(serde_json::from_value::<DecideRequest>(value).is_err());
        // A connector is named by `connector`, as everywhere in this contract.
        let mut value = baseline;
        value["routing_config"]["eligible_connectors"][0] = json!({"gateway_name": "stripe"});
        assert!(serde_json::from_value::<DecideRequest>(value).is_err());
        Ok(())
    }

    #[test]
    fn decide_metadata_cannot_override_payment_parameters() -> Result<(), Box<dyn std::error::Error>>
    {
        let mut request = request()?;
        request.metadata = Some(BTreeMap::from([
            ("amount".into(), "9999".into()),
            ("payment_amount".into(), "9999".into()),
            ("segment".into(), "premium".into()),
        ]));
        let actual = serde_json::to_value(request.to_hybrid_request(&config()?)?)?;
        let parameters = &actual["static_routing_request"]["parameters"];
        assert_eq!(parameters["amount"]["value"], 1000);
        assert_eq!(parameters["payment_amount"]["value"], 1000);
        assert_eq!(parameters["segment"]["value"]["value"], "premium");
        Ok(())
    }

    #[test]
    fn decide_accepts_connectors_named_without_an_account_like_hybrid(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let flat = parse(
            "pro_1",
            json!({
                "payment_id": "pay_1", "amount": 100, "currency": "USD",
                "routing_config": {"algorithm_for": "payment",
                    "eligible_connectors": [{"connector": "stripe"}, {"connector": "adyen", "merchant_connector_id": null}],
                    "preferred_connectors": [{"connector": "adyen"}]}
            }),
        )?;
        let mapped = serde_json::to_value(flat.to_hybrid_request(&config()?)?)?;
        assert_eq!(
            mapped["static_routing_request"]["fallback_output"],
            json!([
                {"gateway_name": "stripe", "gateway_id": null},
                {"gateway_name": "adyen", "gateway_id": null}
            ])
        );
        assert_eq!(
            mapped["dynamic_routing_request"]["eligibleGatewayList"],
            json!(["stripe", "adyen"])
        );
        assert_eq!(
            mapped["dynamic_routing_request"]["paymentInfo"]["preferredConnectors"],
            json!(["adyen"])
        );

        let mut blank = flat;
        blank.routing_config.eligible_connectors[0].merchant_connector_id = Some(" ".into());
        assert!(blank.to_hybrid_request(&config()?).is_err());
        Ok(())
    }
    #[test]
    fn decide_reads_short_card_names_as_the_full_ones() -> Result<(), Box<dyn std::error::Error>> {
        let full = serde_json::to_value(request()?.to_hybrid_request(&config()?)?)?;
        let mut body = serde_json::to_value(request()?)?;
        body["card"] = json!({
            "bin": "001234", "extended_bin": "00123456", "network": "Visa",
            "type": "credit", "issuing_country": "US"
        });
        let short = serde_json::to_value(parse("pro_demo", body)?.to_hybrid_request(&config()?)?)?;
        assert_eq!(short, full);
        Ok(())
    }

    #[test]
    fn decide_reads_the_ranking_algorithm_in_any_case() -> Result<(), Box<dyn std::error::Error>> {
        let baseline = serde_json::to_value(request()?)?;
        for name in ["SR_BASED_ROUTING", "sr_based_routing", "Sr_Based_Routing"] {
            let mut body = baseline.clone();
            body["routing_config"]["ranking_algorithm"] = json!(name);
            assert_eq!(
                parse("pro_demo", body)?.routing_config.ranking_algorithm,
                Some(RankingAlgorithm::SrBasedRouting)
            );
        }
        let mut unknown = baseline;
        unknown["routing_config"]["ranking_algorithm"] = json!("fastest");
        assert!(parse("pro_demo", unknown).is_err());
        Ok(())
    }

    #[test]
    fn decide_accepts_only_routable_algorithm_types() -> Result<(), Box<dyn std::error::Error>> {
        for (algorithm_for, accepted) in [
            ("payment", true),
            ("payout", true),
            ("three_ds_authentication", true),
            ("volume_commitment", false),
            ("payments", false),
            ("Payment", false),
        ] {
            let mut request = request()?;
            request.routing_config.algorithm_for = algorithm_for.to_string();
            assert_eq!(
                request.to_hybrid_request(&config()?).is_ok(),
                accepted,
                "{algorithm_for}"
            );
        }
        Ok(())
    }
}
