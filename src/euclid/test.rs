#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, HashMap, HashSet};

    use crate::{
        config::{
            ConnectorFilters, CurrencyCountryFlowFilter, NotAvailableFlows, PaymentMethodFilters,
        },
        euclid::{
            ast::{ConnectorInfo, Output, ValueType, VolumeSplit},
            handlers::routing_rules::{
                apply_pm_filter_eligibility, compute_routing_evaluate_eligibility,
                extract_connectors_for_eligibility,
            },
            pm_filter_graph,
            types::{KeyConfig, KeyDataType, KeysConfig, TomlConfig},
        },
    };

    fn enum_value(value: &str) -> Option<ValueType> {
        Some(ValueType::EnumVariant(value.to_string()))
    }

    fn connectors(names: &[&str]) -> Vec<ConnectorInfo> {
        names
            .iter()
            .map(|name| ConnectorInfo {
                gateway_name: (*name).to_string(),
                gateway_id: None,
            })
            .collect()
    }

    fn routing_config_for_tests() -> TomlConfig {
        let mut keys = BTreeMap::new();
        keys.insert(
            "billing_country".to_string(),
            KeyConfig {
                data_type: KeyDataType::Enum,
                values: Some("US,IN".to_string()),
                min_value: None,
                max_value: None,
                min_length: None,
                max_length: None,
                exact_length: None,
                regex: None,
            },
        );
        TomlConfig {
            keys: KeysConfig { keys },
        }
    }

    fn build_bundle_for_tests() -> pm_filter_graph::PmFilterGraphBundle {
        let mut connector_configs = HashMap::new();
        connector_configs.insert(
            "stripe".to_string(),
            PaymentMethodFilters(
                [(
                    "credit".to_string(),
                    CurrencyCountryFlowFilter {
                        country: Some(HashSet::from(["US".to_string()])),
                        currency: None,
                        not_available_flows: None,
                    },
                )]
                .into_iter()
                .collect(),
            ),
        );
        connector_configs.insert(
            "default".to_string(),
            PaymentMethodFilters(
                [(
                    "debit".to_string(),
                    CurrencyCountryFlowFilter {
                        country: None,
                        currency: None,
                        not_available_flows: None,
                    },
                )]
                .into_iter()
                .collect(),
            ),
        );

        pm_filter_graph::build_pm_filter_graph_bundle(
            &ConnectorFilters(connector_configs),
            Some(&routing_config_for_tests()),
        )
        .expect("pm filter bundle should build")
    }

    fn build_priority_matrix_bundle() -> pm_filter_graph::PmFilterGraphBundle {
        let mut connector_configs = HashMap::new();
        connector_configs.insert(
            "razorpay".to_string(),
            PaymentMethodFilters(
                [(
                    "upi_collect".to_string(),
                    CurrencyCountryFlowFilter {
                        country: Some(HashSet::from(["IN".to_string()])),
                        currency: Some(HashSet::from(["INR".to_string()])),
                        not_available_flows: None,
                    },
                )]
                .into_iter()
                .collect(),
            ),
        );
        connector_configs.insert(
            "stripe".to_string(),
            PaymentMethodFilters(
                [(
                    "credit".to_string(),
                    CurrencyCountryFlowFilter {
                        country: Some(HashSet::from(["US".to_string()])),
                        currency: Some(HashSet::from(["USD".to_string()])),
                        not_available_flows: None,
                    },
                )]
                .into_iter()
                .collect(),
            ),
        );
        connector_configs.insert(
            "default".to_string(),
            PaymentMethodFilters(
                [(
                    "google_pay".to_string(),
                    CurrencyCountryFlowFilter {
                        country: Some(HashSet::from(["US".to_string()])),
                        currency: None,
                        not_available_flows: None,
                    },
                )]
                .into_iter()
                .collect(),
            ),
        );

        pm_filter_graph::build_pm_filter_graph_bundle(
            &ConnectorFilters(connector_configs),
            Some(&routing_config_for_tests()),
        )
        .expect("priority matrix bundle should build")
    }

    fn params_for_case(
        payment_method_type: Option<&str>,
        billing_country: Option<&str>,
        currency: Option<&str>,
    ) -> HashMap<String, Option<ValueType>> {
        let mut params = HashMap::new();
        if let Some(payment_method_type) = payment_method_type {
            params.insert(
                "payment_method_type".to_string(),
                enum_value(payment_method_type),
            );
        }
        if let Some(billing_country) = billing_country {
            params.insert("billing_country".to_string(), enum_value(billing_country));
        }
        if let Some(currency) = currency {
            params.insert("currency".to_string(), enum_value(currency));
        }
        params
    }

    fn connector_names(connectors: &[ConnectorInfo]) -> Vec<String> {
        connectors
            .iter()
            .map(|connector| connector.gateway_name.clone())
            .collect()
    }

    fn print_priority_test_setup(bundle: &pm_filter_graph::PmFilterGraphBundle) {
        println!("=== TEST SETUP: ROUTING + PM ELIGIBILITY ===");
        println!("Routing rule under test:");
        println!("  if payment_method == card => priority [razorpay, stripe]");
        println!("  else => default [adyen]");
        println!("Eligibility input:");
        println!("  all connectors from routing output (single/priority/volume variants)");
        println!("pm_filters under test:");
        println!("  razorpay.upi_collect => country=[IN], currency=[INR]");
        println!("  stripe.credit        => country=[US], currency=[USD]");
        println!("  default.google_pay   => country=[US]");
        println!("Resolution order:");
        println!("  explicit connector PMT rule -> default PMT rule -> pass-open");
        println!(
            "Derived billing_country -> ISO2 map: {:?}",
            bundle.billing_country_to_iso2
        );
        println!(
            "explicit connector PMT map: {:?}",
            bundle.explicit_connector_payment_method_types
        );
        println!("default PMT set: {:?}", bundle.default_payment_method_types);
        println!("=== END SETUP ===");
    }

    fn pm_filter_test_connectors(names: &[&str]) -> Vec<ConnectorInfo> {
        names
            .iter()
            .map(|name| ConnectorInfo {
                gateway_name: (*name).to_string(),
                gateway_id: None,
            })
            .collect()
    }

    fn pm_filter_test_routing_config() -> TomlConfig {
        let mut keys = BTreeMap::new();
        keys.insert(
            "billing_country".to_string(),
            KeyConfig {
                data_type: KeyDataType::Enum,
                values: Some("US,DE".to_string()),
                min_value: None,
                max_value: None,
                min_length: None,
                max_length: None,
                exact_length: None,
                regex: None,
            },
        );
        TomlConfig {
            keys: KeysConfig { keys },
        }
    }

    fn pm_filter_make_filter(
        country: Option<&[&str]>,
        currency: Option<&[&str]>,
        capture_method: Option<&str>,
    ) -> CurrencyCountryFlowFilter {
        CurrencyCountryFlowFilter {
            country: country.map(|values| values.iter().map(|v| (*v).to_string()).collect()),
            currency: currency.map(|values| values.iter().map(|v| (*v).to_string()).collect()),
            not_available_flows: capture_method.map(|capture_method| NotAvailableFlows {
                capture_method: Some(capture_method.to_string()),
            }),
        }
    }

    fn pm_filter_build_connector_filters() -> ConnectorFilters {
        let mut connector_filters = HashMap::new();

        connector_filters.insert(
            "stripe".to_string(),
            PaymentMethodFilters(
                [(
                    "credit".to_string(),
                    pm_filter_make_filter(Some(&["US"]), Some(&["USD"]), None),
                )]
                .into_iter()
                .collect(),
            ),
        );

        connector_filters.insert(
            "default".to_string(),
            PaymentMethodFilters(
                [
                    (
                        "credit".to_string(),
                        pm_filter_make_filter(Some(&["US"]), Some(&["USD"]), Some("manual")),
                    ),
                    (
                        "debit".to_string(),
                        pm_filter_make_filter(Some(&["US"]), Some(&["USD"]), None),
                    ),
                ]
                .into_iter()
                .collect(),
            ),
        );

        ConnectorFilters(connector_filters)
    }

    #[test]
    fn routing_evaluate_eligibility_applies_pm_filters_on_routing_output() {
        let bundle = build_bundle_for_tests();
        let params = HashMap::from([
            ("payment_method_type".to_string(), enum_value("credit")),
            ("billing_country".to_string(), enum_value("IN")),
        ]);
        let initial = connectors(&["stripe", "adyen"]);

        let filtered = compute_routing_evaluate_eligibility(Some(&bundle), &params, &initial);
        assert_eq!(filtered, connectors(&["adyen"]));
    }

    #[test]
    fn routing_evaluate_eligibility_skips_pm_filters_when_payment_method_type_missing() {
        let bundle = build_bundle_for_tests();
        let params = HashMap::from([("billing_country".to_string(), enum_value("US"))]);
        let initial = connectors(&["stripe", "adyen"]);

        let filtered = compute_routing_evaluate_eligibility(Some(&bundle), &params, &initial);
        assert_eq!(filtered, initial);
    }

    #[test]
    fn routing_evaluate_eligibility_fails_open_for_pm_filters_after_routing_pass() {
        let params = HashMap::from([("payment_method_type".to_string(), enum_value("credit"))]);
        let initial = connectors(&["stripe", "adyen", "checkout"]);

        let filtered = compute_routing_evaluate_eligibility(None, &params, &initial);
        assert_eq!(filtered, connectors(&["stripe", "adyen", "checkout"]));
    }

    #[test]
    fn apply_pm_filter_eligibility_returns_intersection() {
        let bundle = build_bundle_for_tests();
        let params = HashMap::from([
            ("payment_method_type".to_string(), enum_value("credit")),
            ("billing_country".to_string(), enum_value("IN")),
        ]);
        let initial = connectors(&["stripe", "adyen"]);

        let filtered = apply_pm_filter_eligibility(Some(&bundle), &params, &initial);
        assert_eq!(filtered, connectors(&["adyen"]));
    }

    #[test]
    fn apply_pm_filter_eligibility_skips_when_payment_method_type_missing() {
        let bundle = build_bundle_for_tests();
        let params = HashMap::from([("billing_country".to_string(), enum_value("US"))]);
        let initial = connectors(&["stripe", "adyen"]);

        let filtered = if pm_filter_graph::has_payment_method_type(&params) {
            apply_pm_filter_eligibility(Some(&bundle), &params, &initial)
        } else {
            initial.clone()
        };
        assert_eq!(filtered, initial);
    }

    #[test]
    fn apply_pm_filter_eligibility_fails_open_when_bundle_unavailable() {
        let params = HashMap::from([
            ("payment_method_type".to_string(), enum_value("credit")),
            ("billing_country".to_string(), enum_value("US")),
        ]);
        let initial = connectors(&["stripe", "adyen"]);

        let filtered = apply_pm_filter_eligibility(None, &params, &initial);
        assert_eq!(filtered, initial);
    }

    #[test]
    fn pm_filter_explicit_connector_pass_and_fail_for_country_currency_pmt() {
        let bundle = pm_filter_graph::build_pm_filter_graph_bundle(
            &pm_filter_build_connector_filters(),
            Some(&pm_filter_test_routing_config()),
        )
        .expect("bundle should build");

        let params_pass = HashMap::from([
            ("payment_method_type".to_string(), enum_value("credit")),
            ("billing_country".to_string(), enum_value("US")),
            ("currency".to_string(), enum_value("USD")),
        ]);
        let params_fail_country = HashMap::from([
            ("payment_method_type".to_string(), enum_value("credit")),
            ("billing_country".to_string(), enum_value("DE")),
            ("currency".to_string(), enum_value("USD")),
        ]);

        assert_eq!(
            pm_filter_graph::filter_eligible_connectors(
                &bundle,
                &params_pass,
                &pm_filter_test_connectors(&["stripe"])
            )
            .len(),
            1
        );
        assert!(pm_filter_graph::filter_eligible_connectors(
            &bundle,
            &params_fail_country,
            &pm_filter_test_connectors(&["stripe"])
        )
        .is_empty());
    }

    #[test]
    fn pm_filter_default_rule_applies_for_non_explicit_connector() {
        let bundle = pm_filter_graph::build_pm_filter_graph_bundle(
            &pm_filter_build_connector_filters(),
            Some(&pm_filter_test_routing_config()),
        )
        .expect("bundle should build");

        let params = HashMap::from([
            ("payment_method_type".to_string(), enum_value("credit")),
            ("billing_country".to_string(), enum_value("US")),
            ("currency".to_string(), enum_value("USD")),
            ("capture_method".to_string(), enum_value("automatic")),
        ]);

        assert_eq!(
            pm_filter_graph::filter_eligible_connectors(
                &bundle,
                &params,
                &pm_filter_test_connectors(&["adyen"])
            )
            .len(),
            1
        );
    }

    #[test]
    fn pm_filter_explicit_connector_without_specific_rule_falls_back_to_default() {
        let bundle = pm_filter_graph::build_pm_filter_graph_bundle(
            &pm_filter_build_connector_filters(),
            Some(&pm_filter_test_routing_config()),
        )
        .expect("bundle should build");

        let params = HashMap::from([
            ("payment_method_type".to_string(), enum_value("debit")),
            ("billing_country".to_string(), enum_value("US")),
            ("currency".to_string(), enum_value("USD")),
        ]);

        assert_eq!(
            pm_filter_graph::filter_eligible_connectors(
                &bundle,
                &params,
                &pm_filter_test_connectors(&["stripe"])
            )
            .len(),
            1
        );
    }

    #[test]
    fn pm_filter_connector_passes_when_rule_absent_in_explicit_and_default() {
        let bundle = pm_filter_graph::build_pm_filter_graph_bundle(
            &pm_filter_build_connector_filters(),
            Some(&pm_filter_test_routing_config()),
        )
        .expect("bundle should build");

        let params =
            HashMap::from([("payment_method_type".to_string(), enum_value("upi_collect"))]);

        assert_eq!(
            pm_filter_graph::filter_eligible_connectors(
                &bundle,
                &params,
                &pm_filter_test_connectors(&["stripe"])
            )
            .len(),
            1
        );
    }

    #[test]
    fn pm_filter_capture_method_exclusion_works() {
        let bundle = pm_filter_graph::build_pm_filter_graph_bundle(
            &pm_filter_build_connector_filters(),
            Some(&pm_filter_test_routing_config()),
        )
        .expect("bundle should build");

        let params_manual = HashMap::from([
            ("payment_method_type".to_string(), enum_value("credit")),
            ("billing_country".to_string(), enum_value("US")),
            ("currency".to_string(), enum_value("USD")),
            ("capture_method".to_string(), enum_value("manual")),
        ]);
        let params_auto = HashMap::from([
            ("payment_method_type".to_string(), enum_value("credit")),
            ("billing_country".to_string(), enum_value("US")),
            ("currency".to_string(), enum_value("USD")),
            ("capture_method".to_string(), enum_value("automatic")),
        ]);

        assert!(pm_filter_graph::filter_eligible_connectors(
            &bundle,
            &params_manual,
            &pm_filter_test_connectors(&["adyen"])
        )
        .is_empty());
        assert_eq!(
            pm_filter_graph::filter_eligible_connectors(
                &bundle,
                &params_auto,
                &pm_filter_test_connectors(&["adyen"])
            )
            .len(),
            1
        );
    }

    #[test]
    fn pm_filter_missing_country_or_currency_does_not_fail_when_configured() {
        let bundle = pm_filter_graph::build_pm_filter_graph_bundle(
            &pm_filter_build_connector_filters(),
            Some(&pm_filter_test_routing_config()),
        )
        .expect("bundle should build");

        let params = HashMap::from([("payment_method_type".to_string(), enum_value("credit"))]);
        assert_eq!(
            pm_filter_graph::filter_eligible_connectors(
                &bundle,
                &params,
                &pm_filter_test_connectors(&["adyen"])
            )
            .len(),
            1
        );
    }

    #[test]
    fn pm_filter_billing_country_mapping_is_derived_from_routing_keys() {
        let bundle = pm_filter_graph::build_pm_filter_graph_bundle(
            &pm_filter_build_connector_filters(),
            Some(&pm_filter_test_routing_config()),
        )
        .expect("bundle should build");
        assert_eq!(
            bundle.billing_country_to_iso2.get("US"),
            Some(&"US".to_string())
        );
        assert_eq!(
            bundle.billing_country_to_iso2.get("DE"),
            Some(&"DE".to_string())
        );
    }

    #[test]
    fn pm_filter_unknown_billing_country_is_ignored_and_does_not_false_reject() {
        let bundle = pm_filter_graph::build_pm_filter_graph_bundle(
            &pm_filter_build_connector_filters(),
            Some(&pm_filter_test_routing_config()),
        )
        .expect("bundle should build");

        let params = HashMap::from([
            ("payment_method_type".to_string(), enum_value("credit")),
            ("billing_country".to_string(), enum_value("UnknownLand")),
            ("currency".to_string(), enum_value("USD")),
            ("capture_method".to_string(), enum_value("automatic")),
        ]);

        assert_eq!(
            pm_filter_graph::filter_eligible_connectors(
                &bundle,
                &params,
                &pm_filter_test_connectors(&["adyen"])
            )
            .len(),
            1
        );
    }

    #[test]
    fn extract_connectors_for_priority_output_returns_all_unique_connectors() {
        let output = Output::Priority(vec![
            ConnectorInfo {
                gateway_name: "razorpay".to_string(),
                gateway_id: Some("mca_rzp".to_string()),
            },
            ConnectorInfo {
                gateway_name: "stripe".to_string(),
                gateway_id: Some("mca_strp".to_string()),
            },
            ConnectorInfo {
                gateway_name: "razorpay".to_string(),
                gateway_id: Some("mca_rzp".to_string()),
            },
        ]);

        let connectors = extract_connectors_for_eligibility(&output);
        assert_eq!(
            connectors,
            vec![
                ConnectorInfo {
                    gateway_name: "razorpay".to_string(),
                    gateway_id: Some("mca_rzp".to_string()),
                },
                ConnectorInfo {
                    gateway_name: "stripe".to_string(),
                    gateway_id: Some("mca_strp".to_string()),
                },
            ]
        );
    }

    #[test]
    fn extract_connectors_for_volume_split_output_returns_all_split_connectors() {
        let output = Output::VolumeSplit(vec![
            VolumeSplit {
                split: 70,
                output: ConnectorInfo {
                    gateway_name: "razorpay".to_string(),
                    gateway_id: Some("mca_rzp".to_string()),
                },
            },
            VolumeSplit {
                split: 30,
                output: ConnectorInfo {
                    gateway_name: "stripe".to_string(),
                    gateway_id: Some("mca_strp".to_string()),
                },
            },
        ]);

        let connectors = extract_connectors_for_eligibility(&output);
        assert_eq!(
            connectors,
            vec![
                ConnectorInfo {
                    gateway_name: "razorpay".to_string(),
                    gateway_id: Some("mca_rzp".to_string()),
                },
                ConnectorInfo {
                    gateway_name: "stripe".to_string(),
                    gateway_id: Some("mca_strp".to_string()),
                },
            ]
        );
    }

    #[test]
    fn extract_connectors_for_volume_split_priority_flattens_all_unique_connectors() {
        let output = Output::VolumeSplitPriority(vec![
            VolumeSplit {
                split: 50,
                output: vec![
                    ConnectorInfo {
                        gateway_name: "razorpay".to_string(),
                        gateway_id: Some("mca_rzp".to_string()),
                    },
                    ConnectorInfo {
                        gateway_name: "stripe".to_string(),
                        gateway_id: Some("mca_strp".to_string()),
                    },
                ],
            },
            VolumeSplit {
                split: 50,
                output: vec![
                    ConnectorInfo {
                        gateway_name: "stripe".to_string(),
                        gateway_id: Some("mca_strp".to_string()),
                    },
                    ConnectorInfo {
                        gateway_name: "adyen".to_string(),
                        gateway_id: Some("mca_ady".to_string()),
                    },
                ],
            },
        ]);

        let connectors = extract_connectors_for_eligibility(&output);
        assert_eq!(
            connectors,
            vec![
                ConnectorInfo {
                    gateway_name: "razorpay".to_string(),
                    gateway_id: Some("mca_rzp".to_string()),
                },
                ConnectorInfo {
                    gateway_name: "stripe".to_string(),
                    gateway_id: Some("mca_strp".to_string()),
                },
                ConnectorInfo {
                    gateway_name: "adyen".to_string(),
                    gateway_id: Some("mca_ady".to_string()),
                },
            ]
        );
    }

    #[test]
    fn priority_and_fallback_permutation_matrix_with_logs() {
        let bundle = build_priority_matrix_bundle();
        print_priority_test_setup(&bundle);

        #[derive(Clone)]
        struct Case {
            name: &'static str,
            connectors: Vec<&'static str>,
            payment_method_type: Option<&'static str>,
            billing_country: Option<&'static str>,
            currency: Option<&'static str>,
            expected: Vec<&'static str>,
        }

        let cases = vec![
            Case {
                name: "priority_card_no_pmt_type_pm_skipped",
                connectors: vec!["razorpay", "stripe"],
                payment_method_type: None,
                billing_country: None,
                currency: None,
                expected: vec!["razorpay", "stripe"],
            },
            Case {
                name: "priority_card_upi_in_inr_both_pass",
                connectors: vec!["razorpay", "stripe"],
                payment_method_type: Some("upi_collect"),
                billing_country: Some("IN"),
                currency: Some("INR"),
                expected: vec!["razorpay", "stripe"],
            },
            Case {
                name: "priority_card_upi_us_usd_only_stripe_passes",
                connectors: vec!["razorpay", "stripe"],
                payment_method_type: Some("upi_collect"),
                billing_country: Some("US"),
                currency: Some("USD"),
                expected: vec!["stripe"],
            },
            Case {
                name: "priority_card_credit_us_usd_both_pass",
                connectors: vec!["razorpay", "stripe"],
                payment_method_type: Some("credit"),
                billing_country: Some("US"),
                currency: Some("USD"),
                expected: vec!["razorpay", "stripe"],
            },
            Case {
                name: "priority_card_google_pay_us_both_pass",
                connectors: vec!["razorpay", "stripe"],
                payment_method_type: Some("google_pay"),
                billing_country: Some("US"),
                currency: None,
                expected: vec!["razorpay", "stripe"],
            },
            Case {
                name: "priority_card_google_pay_in_both_fail",
                connectors: vec!["razorpay", "stripe"],
                payment_method_type: Some("google_pay"),
                billing_country: Some("IN"),
                currency: None,
                expected: vec![],
            },
            Case {
                name: "default_output_no_pmt_type_pm_skipped",
                connectors: vec!["adyen"],
                payment_method_type: None,
                billing_country: None,
                currency: None,
                expected: vec!["adyen"],
            },
            Case {
                name: "fallback_razorpay_stripe_no_pmt_type_pm_skipped",
                connectors: vec!["razorpay", "stripe"],
                payment_method_type: None,
                billing_country: None,
                currency: None,
                expected: vec!["razorpay", "stripe"],
            },
            Case {
                name: "fallback_razorpay_stripe_upi_in_inr_both_pass",
                connectors: vec!["razorpay", "stripe"],
                payment_method_type: Some("upi_collect"),
                billing_country: Some("IN"),
                currency: Some("INR"),
                expected: vec!["razorpay", "stripe"],
            },
            Case {
                name: "fallback_razorpay_stripe_upi_us_usd_only_stripe_passes",
                connectors: vec!["razorpay", "stripe"],
                payment_method_type: Some("upi_collect"),
                billing_country: Some("US"),
                currency: Some("USD"),
                expected: vec!["stripe"],
            },
            Case {
                name: "fallback_stripe_razorpay_upi_us_usd_only_stripe_passes",
                connectors: vec!["stripe", "razorpay"],
                payment_method_type: Some("upi_collect"),
                billing_country: Some("US"),
                currency: Some("USD"),
                expected: vec!["stripe"],
            },
            Case {
                name: "fallback_razorpay_stripe_credit_us_usd_both_pass",
                connectors: vec!["razorpay", "stripe"],
                payment_method_type: Some("credit"),
                billing_country: Some("US"),
                currency: Some("USD"),
                expected: vec!["razorpay", "stripe"],
            },
        ];

        for (index, case) in cases.iter().enumerate() {
            let input_connectors = connectors(&case.connectors);
            let params = params_for_case(
                case.payment_method_type,
                case.billing_country,
                case.currency,
            );
            let eligible =
                compute_routing_evaluate_eligibility(Some(&bundle), &params, &input_connectors);
            let expected = connectors(&case.expected);

            println!(
                "CASE {index}: {}\n  input={:?}\n  pmt={:?} country={:?} currency={:?}\n  eligible={:?}\n  expected={:?}",
                case.name,
                connector_names(&input_connectors),
                case.payment_method_type,
                case.billing_country,
                case.currency,
                connector_names(&eligible),
                case.expected
            );

            assert_eq!(eligible, expected, "failed case: {}", case.name);
        }
    }

    #[test]
    fn eligibility_runs_on_all_connectors_for_all_output_forms_with_logs() {
        let bundle = build_priority_matrix_bundle();
        print_priority_test_setup(&bundle);
        println!("Output forms tested: single, priority, volume_split, volume_split_priority");
        let params = params_for_case(Some("upi_collect"), Some("US"), Some("USD"));

        let test_outputs = vec![
            (
                "single",
                Output::Single(ConnectorInfo {
                    gateway_name: "razorpay".to_string(),
                    gateway_id: Some("mca_rzp".to_string()),
                }),
                vec![],
            ),
            (
                "priority",
                Output::Priority(vec![
                    ConnectorInfo {
                        gateway_name: "razorpay".to_string(),
                        gateway_id: Some("mca_rzp".to_string()),
                    },
                    ConnectorInfo {
                        gateway_name: "stripe".to_string(),
                        gateway_id: Some("mca_strp".to_string()),
                    },
                ]),
                vec!["stripe"],
            ),
            (
                "volume_split",
                Output::VolumeSplit(vec![
                    VolumeSplit {
                        split: 60,
                        output: ConnectorInfo {
                            gateway_name: "razorpay".to_string(),
                            gateway_id: Some("mca_rzp".to_string()),
                        },
                    },
                    VolumeSplit {
                        split: 40,
                        output: ConnectorInfo {
                            gateway_name: "stripe".to_string(),
                            gateway_id: Some("mca_strp".to_string()),
                        },
                    },
                ]),
                vec!["stripe"],
            ),
            (
                "volume_split_priority",
                Output::VolumeSplitPriority(vec![
                    VolumeSplit {
                        split: 50,
                        output: vec![
                            ConnectorInfo {
                                gateway_name: "razorpay".to_string(),
                                gateway_id: Some("mca_rzp".to_string()),
                            },
                            ConnectorInfo {
                                gateway_name: "stripe".to_string(),
                                gateway_id: Some("mca_strp".to_string()),
                            },
                        ],
                    },
                    VolumeSplit {
                        split: 50,
                        output: vec![ConnectorInfo {
                            gateway_name: "adyen".to_string(),
                            gateway_id: Some("mca_ady".to_string()),
                        }],
                    },
                ]),
                vec!["stripe", "adyen"],
            ),
        ];

        for (name, output, expected_eligible_names) in test_outputs {
            let connectors_for_eligibility = extract_connectors_for_eligibility(&output);
            let eligible = compute_routing_evaluate_eligibility(
                Some(&bundle),
                &params,
                &connectors_for_eligibility,
            );

            println!(
                "FORM {name}\n  extracted={:?}\n  eligible={:?}\n  expected={:?}",
                connector_names(&connectors_for_eligibility),
                connector_names(&eligible),
                expected_eligible_names
            );

            assert_eq!(
                connector_names(&eligible),
                expected_eligible_names,
                "unexpected eligible connectors for output form {name}"
            );
        }
    }

    mod metadata_conditions {
        use std::collections::HashMap;

        use crate::euclid::{
            ast::{
                Comparison, ComparisonType, ConnectorInfo, MetadataValue, Output, Program,
                RoutingType, Rule, ValueType,
            },
            interpreter::InterpreterBackend,
            types::Context,
        };

        fn metadata_value(key: &str, value: &str) -> ValueType {
            ValueType::MetadataVariant(MetadataValue {
                key: key.to_string(),
                value: value.to_string(),
            })
        }

        fn gateway(name: &str) -> ConnectorInfo {
            ConnectorInfo {
                gateway_name: name.to_string(),
                gateway_id: None,
            }
        }

        fn program_matching(key: &str, value: &str) -> Program {
            Program {
                globals: HashMap::new(),
                default_selection: Output::Priority(vec![gateway("fallback")]),
                rules: vec![Rule {
                    name: "metadata_rule".to_string(),
                    routing_type: RoutingType::Priority,
                    output: Output::Priority(vec![gateway("matched")]),
                    statements: vec![crate::euclid::ast::IfStatement {
                        condition: vec![Comparison {
                            lhs: "metadata".to_string(),
                            comparison: ComparisonType::Equal,
                            value: metadata_value(key, value),
                            metadata: HashMap::new(),
                        }],
                        nested: None,
                    }],
                }],
                metadata: None,
            }
        }

        fn matched_rule(program: &Program, ctx: &Context) -> Option<String> {
            InterpreterBackend::eval_program(program, ctx)
                .expect("program evaluation failed")
                .rule_name
        }

        #[test]
        fn resolves_field_sent_under_its_own_key() {
            let ctx = Context::new(HashMap::from([(
                "customer_id".to_string(),
                Some(metadata_value("customer_id", "16530688")),
            )]));

            assert_eq!(
                matched_rule(&program_matching("customer_id", "16530688"), &ctx),
                Some("metadata_rule".to_string())
            );
        }

        #[test]
        fn resolves_field_sent_under_the_aggregate_key() {
            let ctx = Context::new(HashMap::from([(
                "metadata".to_string(),
                Some(metadata_value("customer_id", "16530688")),
            )]));

            assert_eq!(
                matched_rule(&program_matching("customer_id", "16530688"), &ctx),
                Some("metadata_rule".to_string())
            );
        }

        #[test]
        fn resolves_every_field_when_several_are_sent() {
            let ctx = Context::new(HashMap::from([
                (
                    "metadata".to_string(),
                    Some(metadata_value("order_source", "mobile_app")),
                ),
                (
                    "order_source".to_string(),
                    Some(metadata_value("order_source", "mobile_app")),
                ),
                (
                    "customer_id".to_string(),
                    Some(metadata_value("customer_id", "16530688")),
                ),
            ]));

            assert_eq!(
                matched_rule(&program_matching("order_source", "mobile_app"), &ctx),
                Some("metadata_rule".to_string())
            );
            assert_eq!(
                matched_rule(&program_matching("customer_id", "16530688"), &ctx),
                Some("metadata_rule".to_string())
            );
        }

        #[test]
        fn does_not_match_on_value_mismatch() {
            let ctx = Context::new(HashMap::from([(
                "customer_id".to_string(),
                Some(metadata_value("customer_id", "99999999")),
            )]));

            assert_eq!(
                matched_rule(&program_matching("customer_id", "16530688"), &ctx),
                None
            );
        }

        #[test]
        fn does_not_match_when_field_absent() {
            let ctx = Context::new(HashMap::from([(
                "billing_country".to_string(),
                Some(ValueType::EnumVariant("Canada".to_string())),
            )]));

            assert_eq!(
                matched_rule(&program_matching("customer_id", "16530688"), &ctx),
                None
            );
        }

        #[test]
        fn falls_back_to_the_aggregate_key_when_the_field_is_null() {
            let ctx = Context::new(HashMap::from([
                ("customer_id".to_string(), None),
                (
                    "metadata".to_string(),
                    Some(metadata_value("customer_id", "16530688")),
                ),
            ]));

            assert_eq!(
                matched_rule(&program_matching("customer_id", "16530688"), &ctx),
                Some("metadata_rule".to_string())
            );
        }

        #[test]
        fn falls_back_when_the_field_name_collides_with_a_standard_parameter() {
            let ctx = Context::new(HashMap::from([
                (
                    "currency".to_string(),
                    Some(ValueType::EnumVariant("INR".to_string())),
                ),
                (
                    "metadata".to_string(),
                    Some(metadata_value("currency", "INR")),
                ),
            ]));

            assert_eq!(
                matched_rule(&program_matching("currency", "INR"), &ctx),
                Some("metadata_rule".to_string())
            );
        }

        #[test]
        fn skips_the_rule_when_a_colliding_parameter_has_no_metadata_to_fall_back_to() {
            let ctx = Context::new(HashMap::from([(
                "currency".to_string(),
                Some(ValueType::EnumVariant("INR".to_string())),
            )]));

            assert_eq!(
                matched_rule(&program_matching("currency", "INR"), &ctx),
                None
            );
        }
    }

    /// `/config/routing-keys` serves this map verbatim, and the dashboard takes its first entry as
    /// the default field of a new rule condition. A `HashMap` here iterates in whatever order its
    /// per-process random seed produces, which moved that default — and the order of the field
    /// dropdown — on every restart.
    #[test]
    fn routing_keys_are_served_in_a_stable_order() {
        // Inserted in reverse, and enough of them that an unordered map happening to serialize
        // ascending is vanishingly unlikely — otherwise this passes whether or not the order holds.
        let names = [
            "surcharge_amount",
            "payment_type",
            "payment_method",
            "metadata",
            "currency",
            "card_bin",
            "capture_method",
            "bank_debit",
            "authentication_type",
            "amount",
        ];

        let mut keys = BTreeMap::new();
        for name in names {
            keys.insert(
                name.to_string(),
                KeyConfig {
                    data_type: KeyDataType::Enum,
                    values: None,
                    min_value: None,
                    max_value: None,
                    min_length: None,
                    max_length: None,
                    exact_length: None,
                    regex: None,
                },
            );
        }

        let json = serde_json::to_string(&KeysConfig { keys }).expect("serializes");
        let served: Vec<String> =
            serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(&json)
                .expect("is an object")
                .keys()
                .cloned()
                .collect();

        let mut ascending = served.clone();
        ascending.sort();
        assert_eq!(
            served, ascending,
            "served key order must not depend on hashing"
        );
    }

    // ── Volume-commitment contracts riding the euclid machinery ──────────────

    fn volume_contract_rule_json(algorithm_for: &str) -> serde_json::Value {
        serde_json::json!({
            "name": "q3_volume_contracts",
            "description": "Q3 PSP volume commitments",
            "created_by": "acme_corp",
            "algorithm_for": algorithm_for,
            "algorithm": {
                "type": "volume_contract",
                "data": {
                    "routing_mode": "pace_guarded",
                    "tolerance": "5pp",
                    "currency": { "denomination": "USD" },
                    "expected_daily_traffic": 80000000u64,
                    "volume_contracts": [{
                        "id": "adyen_2026_lumpsum",
                        "connector": "adyen",
                        "billing_cycle": { "type": "calendar_month", "anchor": 1, "timezone": "America/New_York" },
                        "archetype": "lumpsum",
                        "terms": { "target": 600000000u64, "reward": { "kind": "flat", "value": { "flat_amount": 1500000u64 } } }
                    }]
                }
            }
        })
    }

    #[test]
    fn volume_contract_round_trips_through_static_routing_algorithm() {
        use crate::euclid::types::{AlgorithmType, RoutingRule, StaticRoutingAlgorithm};

        let rule: RoutingRule =
            serde_json::from_value(volume_contract_rule_json("volume_commitment"))
                .expect("rule should parse");
        assert!(matches!(
            rule.algorithm_for,
            AlgorithmType::VolumeCommitment
        ));

        // The exact storage round-trip of routing_create: serialize the algorithm to the
        // algorithm_data string, then parse it back.
        let stored = serde_json::to_string(&rule.algorithm).expect("serializes");
        let parsed: StaticRoutingAlgorithm = serde_json::from_str(&stored).expect("parses back");
        let StaticRoutingAlgorithm::VolumeContract(config) = parsed else {
            panic!("expected the volume_contract variant, got: {stored}");
        };
        assert_eq!(config.tolerance_bps.0, 500, "'5pp' normalizes to 500 bps");
        assert_eq!(config.volume_contracts.len(), 1);
    }

    #[test]
    fn volume_contract_and_volume_commitment_slot_imply_each_other() {
        use crate::euclid::types::RoutingRule;
        use crate::euclid::utils::validate_routing_rule;

        let config = Some(routing_config_for_tests());

        // Contract document in the payment slot: rejected — it would reach /routing/evaluate.
        let rule: RoutingRule =
            serde_json::from_value(volume_contract_rule_json("payment")).expect("parses");
        let result = validate_routing_rule(&rule, &config).expect("validation should run");
        assert!(!result.is_valid);

        // Routing algorithm in the volume_commitment slot: rejected — it would be dead weight.
        let mut rule_json = volume_contract_rule_json("volume_commitment");
        rule_json["algorithm"] = serde_json::json!({
            "type": "single",
            "data": { "gateway_name": "stripe", "gateway_id": null }
        });
        let rule: RoutingRule = serde_json::from_value(rule_json).expect("parses");
        let result = validate_routing_rule(&rule, &config).expect("validation should run");
        assert!(!result.is_valid);

        // The matched pair passes.
        let rule: RoutingRule =
            serde_json::from_value(volume_contract_rule_json("volume_commitment")).expect("parses");
        let result = validate_routing_rule(&rule, &config).expect("validation should run");
        assert!(result.is_valid, "errors: {:?}", result.errors);
    }

    #[test]
    fn volume_contract_semantic_errors_surface_through_validate_routing_rule() {
        use crate::euclid::types::RoutingRule;
        use crate::euclid::utils::validate_routing_rule;

        let mut rule_json = volume_contract_rule_json("volume_commitment");
        rule_json["algorithm"]["data"]["volume_contracts"][0]["billing_cycle"]["timezone"] =
            "Mars/Olympus_Mons".into();
        let rule: RoutingRule = serde_json::from_value(rule_json).expect("parses");
        let result = validate_routing_rule(&rule, &Some(routing_config_for_tests())).expect("runs");
        assert!(!result.is_valid);
        assert!(
            result.errors.iter().any(|e| e.field.contains("timezone")),
            "errors: {:?}",
            result.errors
        );
    }
}

#[cfg(test)]
mod bin_list_rule_tests {
    use std::collections::HashMap;

    use crate::euclid::{
        ast::{
            Comparison, ComparisonType, ConnectorInfo, IfStatement, Output, Program, RoutingType,
            Rule, ValueType,
        },
        interpreter::InterpreterBackend,
        types::Context,
    };

    fn connector(name: &str) -> Output {
        Output::Single(ConnectorInfo {
            gateway_name: name.to_string(),
            gateway_id: None,
        })
    }

    /// One rule on `card_bins`, falling back to `fallback` when it does not match.
    fn bin_list_program(bins: &[String], comparison: ComparisonType) -> Program {
        Program {
            globals: HashMap::new(),
            default_selection: connector("fallback"),
            rules: vec![Rule {
                name: "bin list rule".to_string(),
                routing_type: RoutingType::Priority,
                output: connector("chosen"),
                statements: vec![IfStatement {
                    condition: vec![Comparison {
                        lhs: "card_bins".to_string(),
                        comparison,
                        value: ValueType::EnumVariantArray(bins.to_vec()),
                        metadata: HashMap::new(),
                    }],
                    nested: None,
                }],
            }],
            metadata: None,
        }
    }

    fn bins(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_string()).collect()
    }

    /// Evaluates the program for a payment carrying `card_bin`, as a request supplies it.
    fn chosen_connector(program: &Program, card_bin: &str) -> String {
        let ctx = Context::new(HashMap::from([(
            "card_bin".to_string(),
            Some(ValueType::StrValue(card_bin.to_string())),
        )]));
        let output =
            InterpreterBackend::eval_program(program, &ctx).expect("the program should evaluate");
        match output.output {
            Output::Single(connector) => connector.gateway_name,
            other => panic!("expected a single connector, got {other:?}"),
        }
    }

    #[test]
    fn a_bin_in_the_list_matches_the_rule() {
        let program = bin_list_program(
            &bins(&["424242", "555555", "401288"]),
            ComparisonType::Equal,
        );
        assert_eq!(chosen_connector(&program, "555555"), "chosen");
    }

    #[test]
    fn a_bin_outside_the_list_falls_through_to_the_default() {
        let program = bin_list_program(&bins(&["424242", "555555"]), ComparisonType::Equal);
        assert_eq!(chosen_connector(&program, "999999"), "fallback");
    }

    #[test]
    fn not_equal_excludes_only_the_listed_bins() {
        let program = bin_list_program(&bins(&["424242"]), ComparisonType::NotEqual);
        assert_eq!(chosen_connector(&program, "424242"), "fallback");
        assert_eq!(chosen_connector(&program, "555555"), "chosen");
    }

    #[test]
    fn a_leading_zero_bin_is_matched_exactly() {
        // The reason a BIN list holds strings: 001234 and 1234 are different BINs.
        let program = bin_list_program(&bins(&["001234"]), ComparisonType::Equal);
        assert_eq!(chosen_connector(&program, "001234"), "chosen");
        assert_eq!(chosen_connector(&program, "1234"), "fallback");
    }

    #[test]
    fn a_list_the_size_sg_asked_for_matches_one_member() {
        let values: Vec<String> = (0..500).map(|index| format!("{index:06}")).collect();
        let program = bin_list_program(&values, ComparisonType::Equal);
        assert_eq!(chosen_connector(&program, "000499"), "chosen");
        assert_eq!(chosen_connector(&program, "000500"), "fallback");
    }

    #[test]
    fn an_empty_list_matches_nothing() {
        let program = bin_list_program(&[], ComparisonType::Equal);
        assert_eq!(chosen_connector(&program, "424242"), "fallback");
    }
}
