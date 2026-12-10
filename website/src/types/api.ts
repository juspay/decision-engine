// All types use snake_case to match Rust backend responses

export interface DecideGatewayResponse {
  decided_gateway: string
  fallback_gateways: string[]
  routing_approach: string
  gateway_priority_map: Record<string, number> | null
  routing_dimension: string | null
  routing_dimension_level: string | null
  filter_wise_gateways: Record<string, string[]> | null
  reset_approach: string
  is_scheduled_outage: boolean
  debit_routing_output?: DebitRoutingOutput | null
  multi_objective_info?: MultiObjectiveInfo | null
  volume_steer_info?: VolumeSteerInfo | null
  latency: number | null
}

export type MultiObjectiveOutcome = 'COST_WON' | 'AUTH_WON'

// Which source priced a PSP's cost: our own ingested data, the config seed table, or live Hypersense.
export type CostSource = 'IN_HOUSE' | 'SEED' | 'HYPERSENSE'

export interface PspSummary {
  psp: string
  authRate: number
  costBps: number | null
  // Where costBps came from; null when the PSP had no cost data.
  costSource: CostSource | null
}

// One EV-ranked candidate: a PspSummary plus its EV and role flags. The SR head and the chosen PSP
// are the rows flagged isSrHead / isChosen (the same row on AUTH_WON).
export interface RankedPsp extends PspSummary {
  ev: number
  isSrHead: boolean
  isChosen: boolean
}

export interface MultiObjectiveInfo {
  outcome: MultiObjectiveOutcome
  reason: string
  costSavedBps: number | null
  /// Number of PSPs ranked on expected value (i.e. those that had cost data).
  qualifiedCount: number
  /// Merchant margin (fraction of ticket) the decider applied. Used to value the
  /// auth-rate a cost override risked and net it against the fee saved.
  margin: number
  /// EV gap between the top-two EV-ranked PSPs (`EV(#1) − EV(#2)`, a fraction of
  /// ticket) — the margin of victory of the winning pick. Null when fewer than two
  /// PSPs had the cost data needed to rank on EV.
  evGapTop2?: number | null
  /// Every candidate ranked on EV (best first), each with auth/cost/EV and role flags. Omitted when
  /// EV ranking wasn't performed (fewer than two PSPs, or the SR head had no finite score / no cost
  /// data). srHead/chosen live here as the flagged isSrHead/isChosen rows.
  ranked?: RankedPsp[]
}

export type RoutingAlgorithmName =
  | 'SR_BASED_ROUTING'
  | 'PL_BASED_ROUTING'
  | 'NTW_BASED_ROUTING'
  | 'NTW_SR_HYBRID_ROUTING'

export interface DebitRoutingNetworkSavingInfo {
  network: string
  saving_percentage: number
}

export interface DebitRoutingOutput {
  co_badged_card_networks_info: DebitRoutingNetworkSavingInfo[]
  issuer_country: string
  is_regulated: boolean
  regulated_name: string | null
  card_type: string
}

export interface GatewayConnector {
  gateway_name: string
  gateway_id: string | null
}

export interface VolumeSplitItem {
  split: number
  output: GatewayConnector
}

export interface SrConfigOverride {
  hedging_percent?: number
  elimination_threshold?: number
  enable_multi_objective?: boolean
  margin?: number
  use_autopilot?: boolean
}

/** Routing API an experiment applies to. Each applies only the arm layers it supports. */
export type ExperimentEndpoint = 'hybrid_routing' | 'decide_gateway' | 'evaluate'

/** One experiment arm as a bundle of layers. An absent layer is not applied by the arm. */
export interface ExperimentArm {
  /** Saved routing config (rule-based / priority / volume split / single) for the rule layer. */
  rule_algorithm_id?: string
  /** SR routing with this arm's overrides (autopilot, cost savings, hedging, elimination). */
  sr?: SrConfigOverride
}

/** One variant of a multi-variant experiment: its arm layers, id and traffic share. */
export interface ExperimentVariant extends ExperimentArm {
  /** Recorded as `variant_arm` in analytics. Unique within the experiment, never `control`. */
  id: string
  name?: string
  split_pct: number
  /** Set when the guardrail stopped this variant while the others kept running. */
  stopped?: boolean
}

export interface ABTestAlgorithmData {
  /** Layered control arm. When present it defines control and the single-strategy control fields are ignored. */
  control?: ExperimentArm
  /** Variants compared with control. When present every single-variant field is ignored. */
  variants?: ExperimentVariant[]
  /** Single-variant format: the one variant, recorded as `variant`. */
  variant?: ExperimentArm
  /** Endpoints the experiment splits traffic on. Absent means every endpoint. */
  endpoints?: ExperimentEndpoint[]
  /** Single-strategy arm format: 'sr_routing' or a saved algorithm id. */
  control_algorithm_id?: string
  variant_algorithm_id?: string
  /** Single-variant format: the variant's traffic share. */
  variant_split_pct?: number
  min_sample_size: number
  guardrail_threshold_pp: number
  variant_sr_config?: SrConfigOverride
  control_sr_config?: SrConfigOverride
}

export type RoutingAlgorithmData =
  | GatewayConnector[]              // priority
  | VolumeSplitItem[]              // volume_split
  | GatewayConnector               // single
  | EuclidAlgorithmData            // advanced
  | ABTestAlgorithmData            // ab_test
  | VolumeContractConfig           // volume_contract

// ── Volume-commitment contracts (algorithm_for: 'volume_commitment') ──────────
// Amounts are sent as integers or decimal strings; the backend canonicalizes to
// integer minor currency units (and tolerance to basis points) on write.
export type VolumeContractAmount = number | string

export interface VolumeContractTier {
  kind: 'retroactive' | 'marginal'
  rate: { rebate_bps: number } | { rate_bps: number }
  threshold: VolumeContractAmount
  targeted?: boolean
  rebate_lag_days?: number
  rebate_settlement?: 'cash' | 'credit_note'
}

export type VolumeContractReward =
  | { kind: 'flat'; value: { flat_amount: VolumeContractAmount } }
  | { kind: 'percentage'; value: { rebate_bps: number } }

export type VolumeContractTerms =
  | { archetype: 'lumpsum'; terms: { target: VolumeContractAmount; reward: VolumeContractReward } }
  | { archetype: 'min_commitment'; terms: { floor: VolumeContractAmount; reward: VolumeContractReward; overage_rate_bps?: number } }
  | { archetype: 'tiered'; terms: { tiers: VolumeContractTier[] } }

export type VolumeContract = {
  id: string
  connector: string
  status?: 'active' | 'inactive'
  billing_cycle: {
    type: 'calendar_month' | 'calendar_quarter' | 'calendar_year' | 'test_minutes'
    anchor: number
    timezone: string
    proration?: 'full_period'
  }
} & VolumeContractTerms

export interface VolumeContractConfig {
  schema_version?: number
  routing_mode: 'pace_guarded' | 'volume_commitment'
  /** Write accepts "5pp" / "550bps" / plain bps; stored documents read back as tolerance_bps. */
  tolerance_bps?: number
  tolerance?: string
  metric?: 'gmv' | 'volume'
  currency: { denomination: string; amount_units?: 'major' | 'minor' }
  expected_daily_traffic: VolumeContractAmount
  forecast_interval_secs?: number
  volume_contracts: VolumeContract[]
}

export interface EuclidRule {
  name: string
  routing_type?: 'priority' | 'volume_split' | 'volume_split_priority'
  output?: EuclidOutput
  statements: EuclidStatement[]
}

export interface EuclidStatement {
  condition: EuclidCondition[]
  nested?: EuclidStatement[]
}

export interface EuclidCondition {
  lhs: string
  comparison: string
  value: { type: string; value: string | number }
  metadata: Record<string, unknown>
}

export interface EuclidOutput {
  type: 'priority' | 'volume_split'
  data: GatewayConnector[] | VolumeSplitItem[]
}

export interface EuclidAlgorithmData {
  globals: Record<string, unknown>
  default_selection?: EuclidOutput
  defaultSelection?: EuclidOutput
  rules: EuclidRule[]
}

export interface RoutingAlgorithm {
  id: string
  rule_id?: string  // create endpoint returns rule_id; list endpoint returns id
  name: string
  description: string
  created_by: string
  algorithm_for: string
  created_at?: string
  modified_at?: string
  // Backend returns algorithm_data, not algorithm
  algorithm_data?: {
    type: 'priority' | 'volume_split' | 'single' | 'advanced' | 'ab_test' | 'volume_contract'
    data: RoutingAlgorithmData
  }
  // For convenience, map algorithm_data to algorithm in the component
  algorithm?: {
    type: 'priority' | 'volume_split' | 'single' | 'advanced' | 'ab_test' | 'volume_contract'
    data: RoutingAlgorithmData
  }
}

export type ExperimentVerdict =
  | 'collecting_data'
  | 'not_significant'
  | 'variant_wins'
  | 'variant_loses'
  | 'guardrail_breached'

export interface ExperimentArmMetrics {
  arm: string
  transaction_count: number
  success_count: number
  failure_count: number
  /** NAR — net auth rate (success on any attempt). */
  auth_rate: number
  /** FAAR — first-attempt auth rate. */
  first_attempt_auth_rate: number
  /** TCS — total fees saved in money; null for arms without cost routing. */
  total_cost_saved: number | null
  avg_latency_ms: number | null
  avg_chosen_cost_bps: number | null
  avg_cost_saved_bps: number | null
  net_ev_bps: number | null
}

/** One variant's results compared with control. */
export interface ExperimentVariantComparison {
  metrics: ExperimentArmMetrics
  delta_pp: number
  p_value: number | null
  confidence_interval: [number, number] | null
  verdict: ExperimentVerdict
  net_delta_bps: number | null
}

export interface ExperimentResultsResponse {
  experiment_id: string
  merchant_id: string
  control: ExperimentArmMetrics
  /** Every variant compared with control, in the experiment's order. */
  variants: ExperimentVariantComparison[]
  /** Per-comparison significance level after the Bonferroni correction (0.05 / variant count). */
  significance_level: number
  /** First variant only; kept for single-variant clients. */
  variant: ExperimentArmMetrics
  delta_pp: number
  p_value: number | null
  confidence_interval: [number, number] | null
  verdict: ExperimentVerdict
  min_sample_size: number
  net_delta_bps: number | null
  evaluation_margin: number
}

export interface ExperimentTransaction {
  payment_id: string
  variant_arm: string
  gateway: string | null
  status: string | null
  created_at_ms: number
}

export interface ExperimentTransactionsResponse {
  experiment_id: string
  total: number
  transactions: ExperimentTransaction[]
}

export interface DecideRequest {
  payment_id: string
  merchant_reference_id?: string | null
  amount: number
  currency: string
  payment_method_type?: string | null
  payment_method_sub_type?: string | null
  authentication_type?: string | null
  capture_method?: string | null
  // The payment_type rule key: non_mandate, setup_mandate, ppt_mandate, …
  payment_type?: string | null
  setup_future_usage?: string | null
  transaction_initiator?: string | null
  surcharge_amount?: number | null
  business_country?: string | null
  billing_country?: string | null
  business_label?: string | null
  card?: DecideCard | null
  customer_device_platform?: string | null
  customer_device_type?: string | null
  customer_device_display_size?: string | null
  pay_later?: string | null
  wallet?: string | null
  upi?: string | null
  voucher?: string | null
  bank_redirect?: string | null
  bank_debit?: string | null
  bank_transfer?: string | null
  real_time_payment?: string | null
  gift_card?: string | null
  card_redirect?: string | null
  open_banking?: string | null
  mobile_payment?: string | null
  crypto?: string | null
  reward?: string | null
  network_token?: string | null
  metadata?: Record<string, string> | null
  customer_id?: string | null
  routing_config: DecideRoutingConfig
}

export interface DecideCard {
  card_isin?: string | null
  card_extended_bin?: string | null
  card_network?: string | null
  card_type?: string | null
  card_issuer?: string | null
  card_issuing_country_code?: string | null
  card_subtype?: string | null
  card_discovery?: string | null
  card_switch_provider?: string | null
}

export type DecisionArm = 'control' | 'variant'

export interface DecideRoutingConfig {
  algorithm_for: string
  // Caller-assigned arm for the request audit; does not override DE experiment assignment.
  decision_arm?: DecisionArm | null
  elimination_enabled?: boolean | null
  enable_multi_objective?: boolean | null
  ranking_algorithm?: 'SR_BASED_ROUTING' | 'PL_BASED_ROUTING' | 'NTW_BASED_ROUTING' | 'NTW_SR_HYBRID_ROUTING' | null
  eligible_connectors: DecideConnector[]
  preferred_connectors?: DecideConnector[] | null
}

export interface DecideConnector {
  connector: string
  // Omitted or null names the connector by its name alone, as a hybrid fallback entry without gateway_id.
  merchant_connector_id?: string | null
}

// The /decide answer. `connectors` is the order to try: the first is the choice, the rest the
// retry order. Each routing layer has a section, null when that layer did not run.
export interface DecideResponse {
  id: string
  payment_id: string
  merchant_reference_id: string | null
  created_at: string
  connectors: DecideConnector[]
  outcome: DecideOutcome
  rule: DecideRuleSection | null
  success_rate: DecideSuccessRateSection | null
  cost: DecideCostSection | null
  volume_steering: DecideVolumeSteeringSection | null
  debit_routing: DebitRoutingOutput | null
  warnings: DecideWarning[]
}

export interface DecideOutcome {
  type: 'routed' | 'fallback' | 'no_connector'
  strategy: 'rule' | 'success_rate' | 'cost' | 'volume_commitment' | 'debit_network' | 'candidate_order' | 'none'
  reason: string
  message: string
}

export interface DecideWarning {
  code: string
  param: string | null
  message: string
}

export interface DecideRuleSection {
  status: 'matched' | 'default_selection' | 'no_active_rule'
  // The advanced-algorithm rule whose conditions matched; null for other algorithm types and no match.
  matched_rule: string | null
  // The algorithm's output by `type`, with connectors in the DecideConnector shape.
  output: unknown
  selected: DecideConnector[]
  eligible: DecideConnector[]
}

export interface DecideConnectorScore extends DecideConnector {
  score: number
}

export interface DecideSuccessRateSection {
  status: 'applied' | 'failed'
  approach: string | null
  scores: DecideConnectorScore[]
  diagnostics: Record<string, unknown> | null
}

export interface DecideRankedConnector extends DecideConnector {
  auth_rate: number
  cost_bps: number | null
  cost_source: Lowercase<CostSource> | null
  cost_model: Record<string, string | number | null> | null
  ev: number
  is_sr_head: boolean
  is_chosen: boolean
}

export interface DecideCostSection {
  status: Lowercase<MultiObjectiveOutcome>
  message: string
  cost_saved_bps: number | null
  qualified_count: number
  margin: number
  ev_gap_top2: number | null
  ranked: DecideRankedConnector[]
}

export interface DecideVolumeSteeringSection {
  status: Lowercase<VolumeSteerInfo['outcome']>
  message: string
  sr_head: DecideConnector | null
  chosen: DecideConnector | null
  sr_gap_conceded: number | null
  steer_rate: number | null
  steering_count: number
  run_id: string | null
  blocked: { connector: DecideConnector; reason: Lowercase<SteerBlock> }[]
}

export interface CreateRoutingRequest {
  name: string
  description: string
  created_by: string
  algorithm_for: string
  algorithm: {
    type: string
    data: RoutingAlgorithmData
  }
}

export interface ActivateRoutingRequest {
  created_by: string
  routing_algorithm_id: string
}

export interface DeactivateRoutingRequest {
  created_by: string
  routing_algorithm_id: string
}

export interface SRConfigData {
  defaultBucketSize: number
  defaultLatencyThreshold: number | null
  defaultHedgingPercent: number | null
  defaultLowerResetFactor: number | null
  defaultUpperResetFactor: number | null
  defaultGatewayExtraScore: number | null
  margin: number | null
  subLevelInputConfig: SubLevelConfig[] | null
}

/** One sub-level SR override: `paymentMethod` is the category (`CARD`),
 *  `paymentMethodType` the specific method within it (`CREDIT`), or null for the whole method. */
export interface SubLevelConfig {
  paymentMethod: string
  paymentMethodType: string | null
  bucketSize: number
  hedgingPercent: number | null
  latencyThreshold: number | null
}

export interface EliminationData {
  threshold: number
  txnLatency: {
    gatewayLatency: number
  }
}

export interface RuleConfig {
  type: 'successRate' | 'elimination' | 'debitRouting'
  data?: SRConfigData | EliminationData | DebitRoutingData
}

export interface FetchedRuleConfig {
  merchant_id: string
  config: RuleConfig | null
}

export interface CreateRuleRequest {
  merchant_id: string
  config: RuleConfig
}

export interface DebitRoutingData {
  merchant_category_code: string
  acquirer_country: string
}

export interface DebitRoutingFlagRequest {
  enabled: boolean
}

export interface DebitRoutingFlagResponse {
  merchant_id: string
  debit_routing_enabled: boolean
}

export interface MerchantFeatureEntry {
  feature: string
  enabled: boolean
}

export interface MerchantFeaturesResponse {
  merchant_id: string
  features: MerchantFeatureEntry[]
}

export interface CreateMerchantRequest {
  merchant_id: string
  gateway_success_rate_based_decider_input: null
}

export interface SRDimensionRequest {
  merchant_id: string
  paymentInfo: {
    fields: string[]
  }
}

export type AnalyticsRange = '15m' | '1h' | '12h' | '1d' | '1w'
export type AnalyticsRangeValue = AnalyticsRange | 'custom'

export interface AnalyticsQuery {
  range?: AnalyticsRange
  start_ms?: number
  end_ms?: number
  page?: number
  page_size?: number
  payment_method_type?: string
  payment_method?: string
  card_network?: string
  card_is_in?: string
  currency?: string
  country?: string
  auth_type?: string
  gateway?: string
}

export interface AnalyticsKpi {
  label: string
  value: string
  subtitle?: string | null
}

export interface GatewayScoreSnapshot {
  merchant_id: string
  payment_method_type: string
  payment_method: string
  gateway: string
  score_value: number
  sigma_factor: number
  average_latency: number
  tp99_latency: number
  transaction_count: number
  last_updated_ms: number
}

export interface GatewayScoreSeriesPoint {
  bucket_ms: number
  merchant_id: string
  payment_method_type: string
  payment_method: string
  gateway: string
  score_value: number
}

export interface SmartRetryTrigger {
  gateway: string
  error_code: string | null
  count: number
}

export interface SmartRetryFallback {
  gateway: string
  retried: number
  recovered: number
}

export interface SmartRetryStats {
  retried_count: number
  recovered_count: number
  by_trigger: SmartRetryTrigger[]
  by_fallback: SmartRetryFallback[]
}

export interface AnalyticsGatewayVolume {
  gateway: string
  count: number
}

export interface AnalyticsOverviewTotals {
  request_count: number
  error_count: number
  auth_rate: AnalyticsAuthRate
  gateway_volumes: AnalyticsGatewayVolume[]
  requests_by_route: AnalyticsRouteHit[]
}

export interface AnalyticsOverviewResponse {
  merchant_id: string
  totals: AnalyticsOverviewTotals
  kpis: AnalyticsKpi[]
  route_hits: AnalyticsRouteHit[]
  top_scores: GatewayScoreSnapshot[]
  top_errors: AnalyticsErrorSummary[]
  top_rules: AnalyticsRuleHit[]
  smart_retry_stats: SmartRetryStats
  auth_rate: AnalyticsAuthRate
  hybrid_split?: AnalyticsHybridSplit
}

/** Reported outcomes for the payments the selected view decided. Statuses that are neither a
 *  success nor a failure state (a payment still pending, say) are in neither count. */
export interface AnalyticsAuthRate {
  success_count: number
  failure_count: number
}

export interface AnalyticsHybridSplit {
  decisions: number
  dynamic_success: number
  dynamic_fallback: number
  dynamic_skipped: number
  static_decided: number
  failed: number
  static_connectors: AnalyticsHybridConnectorPick[]
}

export interface AnalyticsHybridConnectorPick {
  connector: string
  count: number
}

export interface AnalyticsRouteHit {
  route: string
  count: number
}

export interface AnalyticsGatewayScoresResponse {
  merchant_id: string
  range: AnalyticsRangeValue
  snapshots: GatewayScoreSnapshot[]
  series: GatewayScoreSeriesPoint[]
}

export interface AnalyticsDecisionPoint {
  bucket_ms: number
  routing_approach: string
  count: number
}

export interface AnalyticsDecisionResponse {
  merchant_id: string
  range: AnalyticsRangeValue
  tiles: AnalyticsKpi[]
  series: AnalyticsDecisionPoint[]
  approaches: AnalyticsRuleHit[]
}

export interface AnalyticsGatewaySharePoint {
  bucket_ms: number
  gateway: string
  count: number
}

export interface AnalyticsRoutingStatsResponse {
  merchant_id: string
  range: AnalyticsRangeValue
  gateway_share: AnalyticsGatewaySharePoint[]
  top_rules: AnalyticsRuleHit[]
  sr_trend: GatewayScoreSeriesPoint[]
  available_filters: RoutingFilterOptions
}

export interface AnalyticsAvailableCurrency {
  currency: string
  decision_count: number
}

export interface AnalyticsCostSavingsTrendPoint {
  bucket_ms: number
  saved_value: number
}

export interface AnalyticsCostSavingsTotals {
  saved_value: number
  cost_won_count: number
  total_decisions: number
}

export interface AnalyticsCostSavingsResponse {
  merchant_id: string
  range: AnalyticsRangeValue
  currency: string | null
  available_currencies: AnalyticsAvailableCurrency[]
  trend: AnalyticsCostSavingsTrendPoint[]
  totals: AnalyticsCostSavingsTotals
}

export interface RoutingFilterOptions {
  dimensions: RoutingFilterDimension[]
  missing_dimensions: RoutingFilterDimensionHint[]
  gateways: string[]
}

export interface RoutingFilterDimension {
  key: string
  label: string
  values: string[]
}

export interface RoutingFilterDimensionHint {
  key: string
  label: string
}

export interface AnalyticsErrorSummary {
  route: string
  error_code: string
  error_message: string
  count: number
  last_seen_ms: number
}

export interface AnalyticsLogSample {
  route: string
  merchant_id?: string | null
  payment_id?: string | null
  request_id?: string | null
  global_request_id?: string | null
  trace_id?: string | null
  gateway?: string | null
  routing_approach?: string | null
  status?: string | null
  error_code?: string | null
  error_message?: string | null
  flow_type?: string | null
  created_at_ms: number
}

export interface AnalyticsLogSummariesResponse {
  merchant_id: string
  range: AnalyticsRange
  total_errors: number
  errors: AnalyticsErrorSummary[]
  samples: AnalyticsLogSample[]
  page: number
  page_size: number
}

export interface AnalyticsRuleHit {
  rule_name: string
  count: number
}

export interface PaymentAuditSummary {
  lookup_key: string
  payment_id?: string | null
  request_id?: string | null
  merchant_id?: string | null
  first_seen_ms: number
  last_seen_ms: number
  event_count: number
  latest_status?: string | null
  /** The payment's outcome from its reported statuses; `latest_status` is whichever event came last. */
  outcome: 'success' | 'failure' | 'pending'
  latest_gateway?: string | null
  latest_stage?: string | null
  gateways: string[]
  routes: string[]
  /** A/B experiments that routed this payment; empty when it wasn't in one, absent if the lookup failed. */
  experiments?: PaymentAuditExperiment[]
}

export interface PaymentAuditEvent {
  id: string
  flow_type: string
  event_stage?: string | null
  route?: string | null
  merchant_id?: string | null
  payment_id?: string | null
  request_id?: string | null
  global_request_id?: string | null
  trace_id?: string | null
  payment_method_type?: string | null
  payment_method?: string | null
  gateway?: string | null
  routing_approach?: string | null
  rule_name?: string | null
  status?: string | null
  error_code?: string | null
  error_message?: string | null
  score_value?: number | null
  sigma_factor?: number | null
  average_latency?: number | null
  tp99_latency?: number | null
  transaction_count?: number | null
  details?: string | null
  details_json?: Record<string, unknown> | null
  created_at_ms: number
}

export interface GsmInfo {
  decision: string
  stepUpPossible: boolean
  clearPanPossible: boolean
  alternateNetworkPossible: boolean
  // Objects in the `/decide` connector shape; a backend still on the earlier format sends
  // `connector:merchant_connector_id` strings instead.
  retryConnectors: (DecideConnector | string)[] | null
  unifiedCode: string | null
  unifiedMessage: string | null
  errorCategory: string | null
  standardisedCode: string | null
  description: string | null
  userGuidanceMessage: string | null
}

export interface UpdateScoreResponse {
  message: string
  merchant_id: string
  gateway: string
  payment_id: string
  gsm_info: GsmInfo | null
}

export type RoutingEventType =
  | 'leader_changed'
  | 'gateway_entered_auth_band'
  | 'gateway_exited_auth_band'
  | 'calibration_applied'

export interface RoutingEvent {
  id: string
  event_type: RoutingEventType
  merchant_id: string
  payment_method_type: string | null
  payment_method: string | null
  bucket_ms: number
  gateway: string
  previous_gateway: string | null
  score: number | null
  previous_score: number | null
  transaction_count: number | null
  // Present only on `calibration_applied` events: the autopilot's new/previous knobs
  // and the full cluster grain the retune applied to.
  bucket_size?: number | null
  previous_bucket_size?: number | null
  hedging_percent?: number | null
  previous_hedging_percent?: number | null
  card_network?: string | null
  currency?: string | null
  country?: string | null
  auth_type?: string | null
}

export interface RoutingEventsResponse {
  merchant_id: string
  range: AnalyticsRangeValue
  events: RoutingEvent[]
  generated_at_ms: number
}

/** What a merchant's payments in the window carried, for the payment audit's dropdown filters. */
export interface PaymentAuditFilterOptions {
  gateways: string[]
  payment_methods: string[]
  payment_method_types: string[]
  card_networks: string[]
  auth_types: string[]
  currencies: string[]
  error_codes: string[]
}

/** A payment's assignment to an A/B experiment on one routing endpoint. */
export interface PaymentAuditExperiment {
  experiment_id: string
  arm: 'control' | 'variant'
  endpoint: 'hybrid_routing' | 'decide_gateway' | 'evaluate'
  routed_at_ms: number
}

export interface PaymentAuditResponse {
  merchant_id: string
  range: AnalyticsRangeValue | 'all'
  payment_id?: string | null
  request_id?: string | null
  gateway?: string | null
  route?: string | null
  status?: string | null
  flow_type?: string | null
  routing_approach?: string | null
  error_code?: string | null
  scope?: string
  routing_kind?: string | null
  page: number
  page_size: number
  total_results: number
  total_success: number
  total_failure: number
  results: PaymentAuditSummary[]
  timeline: PaymentAuditEvent[]
}

/** One PSP's pacing state against its volume commitment. */
export interface PspPacing {
  connector: string
  goal: number
  achieved: number
  gap: number
  pace: number
  srVolume: number
  floorPerDay: number
  /** Share of eligible payments currently being diverted here, 0..=1. */
  steerRate: number
  steeredToday: number
  reward: number
  steering: boolean
}

/** A commitment the controller stopped chasing, with the reason why. */
export interface EliminatedPspView {
  connector: string
  /** Volume sent so far this cycle — still counted after the drop. */
  achieved: number
  gap: number
  reward: number
  reason: string
}

export interface VolumeCommitmentView {
  merchantId: string
  /** A contract document is live *and* the feature is on — i.e. payments are being paced. */
  active: boolean
  /** A contract document is activated, whether or not the feature is switched on. */
  contractConfigured: boolean
  /** The merchant's volume-contract routing flag. Off means nothing is steered. */
  featureEnabled: boolean
  /** A test-cycle contract the scheduler no longer forecasts: past its 24h lifetime, or test
   *  cycles are off here. Nothing is paced until the contract is activated again. */
  expired: boolean
  computedAtEpochSecs?: number | null
  tolerance?: number | null
  /** Total volume the merchant expects per day, from the contract document — a declaration. */
  expectedDailyTraffic?: number | null
  /** Total volume per day actually flowing across every PSP; what feasibility and steer rates
   *  are judged against. A wide gap from `expectedDailyTraffic` means the declaration is wrong. */
  measuredDailyTraffic?: number | null
  /** How long one contract day lasts in seconds — 86400 for calendar cycles, 60 on a test cycle. */
  daySecs?: number | null
  /** Routing rule holding the active contract, so the dashboard can act on it. */
  ruleId?: string | null
  rewardAtStake: number
  /** RFC 3339 bounds of the billing cycle these commitments race. */
  cycleStart?: string | null
  cycleEnd?: string | null
  /** Contract days in the cycle — minutes on a test cycle. */
  daysTotal?: number | null
  /** ISO-4217 code every amount here is denominated in, for rendering major units. */
  currency?: string | null
  /** False when a measurement query failed: positions are floors, not readings. */
  measurementAvailable: boolean
  psps: PspPacing[]
  eliminated: EliminatedPspView[]
}

/** One PSP-day of delivered volume on the commitment chart. */
/**
 * Why a commitment that wanted a payment did not get it. `UNKNOWN` covers a gate written by a
 * newer backend than this build knows about.
 */
export type SteerBlock =
  | 'ALREADY_CHOSEN'
  | 'NOT_OFFERED'
  | 'CYCLE_CLOSED'
  | 'OUTSIDE_TOLERANCE'
  | 'LOST_ROLL'
  | 'UNKNOWN'

/** One commitment that wanted a payment, and the gate that stopped it. */
export interface BlockedCommitment {
  connector: string
  gate: SteerBlock
}

/** A demo contract template the deployment offers, ready to load into the builder. */
export interface VolumeContractSample {
  id: string
  title: string
  /** One line: the situation the contract puts the engine in. */
  summary: string
  /** What the dashboard should show if the engine is working. */
  expectedOutcome: string
  contract: VolumeContractConfig
}

export interface VolumeContractSamplesResponse {
  merchantId: string
  samples: VolumeContractSample[]
}

export interface CommitmentDayVolume {
  connector: string
  dayIndex: number
  /** Where in the cycle the bucket starts, in fractional contract days. */
  day: number
  total: number
  steered: number
  /** Payments behind `total` / `steered`. */
  payments: number
  steeredPayments: number
}

/** One PSP's chart series: the promise it races and its per-day delivery. */
export interface CommitmentConnectorSeries {
  connector: string
  goal: number
  reward: number
  /** How the reward is earned — "0.25% rebate", "lump sum". */
  rewardNote: string
  cycleStart: string
  /** When the cycle closes — the next one's start. */
  cycleEnd: string
  daysTotal: number
  eliminated: boolean
  points: CommitmentDayVolume[]
}

export interface CommitmentSeriesResponse {
  merchantId: string
  /** ISO-4217 code the amounts are in, when the contract states one. */
  currency?: string | null
  /** Seconds in one contract day — the unit `points[].day` counts in. */
  daySecs?: number | null
  connectors: CommitmentConnectorSeries[]
}

export type CommitmentAuditKind = 'forecast' | 'steered' | 'eliminated'

/** One entry in the volume-commitment audit trail. */
export interface CommitmentAuditEvent {
  atEpochMs: number
  kind: CommitmentAuditKind
  /** The contract execution this entry belongs to. */
  runId?: string
  connector?: string
  message: string
  amount?: number
}

/** One execution of a contract — a single billing cycle, start to close. */
export interface CommitmentRunSummary {
  runId: string
  startedAtEpochMs: number
  lastActivityEpochMs: number
  forecasts: number
  steers: number
  eliminations: number
  isCurrent: boolean
}

export interface CommitmentAuditResponse {
  merchantId: string
  runs: CommitmentRunSummary[]
  events: CommitmentAuditEvent[]
}

/** Payments and volume one PSP received in a window. */
export interface CommitmentImpactSlice {
  payments: number
  volume: number
}

/** One PSP's before-and-after under the contract. */
export interface CommitmentConnectorImpact {
  connector: string
  goal: number
  reward: number
  eliminated: boolean
  steering: boolean
  /** Everything it received in the previous cycle. */
  before: CommitmentImpactSlice
  /** Everything it received in the cycle — `unaided + steered`. */
  withContract: CommitmentImpactSlice
  /** The part normal routing sent by itself. */
  unaided: CommitmentImpactSlice
  /** The part the nudge moved here to meet the commitment. */
  steered: CommitmentImpactSlice
  /** What routing would have sent here but the nudge moved to a PSP behind on its commitment. */
  ceded: CommitmentImpactSlice
}

export interface CommitmentImpactWindow {
  startMs: number
  endMs: number
}

/** The story of a contract: each PSP's traffic in the previous cycle next to this one. */
export interface CommitmentImpactResponse {
  merchantId: string
  contractSinceMs: number
  cycle: CommitmentImpactWindow
  daysTotal: number
  daySecs: number
  baseline: CommitmentImpactWindow
  connectors: CommitmentConnectorImpact[]
  /** Day-by-day delivery per PSP across the previous cycle, days counted from its start. */
  baselineDays: CommitmentDayVolume[]
  /** The same across the cycle, days counted from the cycle's start. */
  cycleDays: CommitmentDayVolume[]
}

/** Why the volume-commitment nudge did or did not move a payment, on the decide response. */
export interface VolumeSteerInfo {
  outcome: 'STEERED' | 'SR_PREVAILED'
  reason: string
  srHead?: string | null
  chosen?: string | null
  srGapConceded?: number | null
  /** Share of eligible payments the chosen PSP was set to take when the roll happened. */
  steerRate?: number | null
  steeringCount: number
  /** The contract execution this steer belongs to. */
  runId?: string | null
  /** Every commitment that wanted this payment and did not get it, with the gate that stopped it.
   *  Absent when nothing was behind, or the first commitment considered took it. */
  blocked?: BlockedCommitment[]
}

/** Pacing, series and audit for one merchant, composed server-side into a single request. */
export interface CommitmentDashboardResponse {
  pacing: VolumeCommitmentView
  series: CommitmentSeriesResponse
  audit: CommitmentAuditResponse
}

// ── Transaction timeline (/analytics/transaction-timeline) ─────────────────────

export type TimelineDimension =
  | 'connector'
  | 'payment_method_type'
  | 'payment_method'
  | 'card_network'
  | 'currency'
  | 'country'
  | 'auth_type'
  | 'sr_dimension'

export interface TimelinePoint {
  bucket_ms: number
  value: string
  connector: string
  total: number
  success: number
  failure: number
  pending: number
}

export interface TimelineFailureReason {
  bucket_ms: number
  value: string
  connector: string
  reason: string
  count: number
}

export interface TimelineApproach {
  bucket_ms: number
  value: string
  routing_approach: string
  count: number
}

export interface TimelineApiError {
  bucket_ms: number
  route: string
  error_code: string
  error_message: string
  count: number
}

export interface AnalyticsTransactionTimelineResponse {
  merchant_id: string
  range: string
  dimension: TimelineDimension
  /** The SR dimension the payments were narrowed to, if any. */
  sr_dimension: string | null
  start_ms: number
  /** The window's end, or where the data stops when `truncated`. */
  end_ms: number
  bucket_ms: number
  /** The range had more rows than one request reads: only complete buckets before `end_ms`. */
  truncated: boolean
  points: TimelinePoint[]
  failure_reasons: TimelineFailureReason[]
  approaches: TimelineApproach[]
  api_errors: TimelineApiError[]
  /** Flagged intervals of every payment (`value` null) and of each value of `dimension`. */
  health: TimelineRowHealth[]
  /** Payments decided up to here had outcomes recorded before outcome tracking, so they're left out. */
  untracked_until_ms: number | null
  /** SR dimensions with payments in the window, busiest first (ignoring the page's filters). */
  dimensions: TimelineDimensionOption[]
  /** Splits worth offering across all dimensions. */
  splits: TimelineDimension[]
}

export type TimelineSeverity = 'ok' | 'notice' | 'warning' | 'critical'
export type TimelineSignalKind = 'auth' | 'connector' | 'segment' | 'api_errors' | 'pending'

/** One problem the server found in one interval. */
export interface TimelineSignal {
  kind: TimelineSignalKind
  severity: TimelineSeverity
  connector: string | null
  value: string | null
  /** Failed payments for approval signals, rejected requests, or pending payments. */
  payments: number
  approval: number | null
  usual_approval: number | null
  failed: number | null
  outcomes: number | null
  /** How much of the interval was flagged, or how long the pooled incident ran. */
  flagged_ms: number | null
  /** Judged over a whole merchant-wide incident because the value is thin per interval. */
  across_incident: boolean
  reason: string | null
  error_code: string | null
}

export interface TimelineRowHealth {
  value: string | null
  buckets: { bucket_ms: number; severity: TimelineSeverity; signals: TimelineSignal[] }[]
}

export type ExplanationKind = 'concentrated' | 'everywhere' | 'no_drop' | 'insufficient_data'

export interface ExplanationCondition {
  attribute: TimelineDimension
  value: string
}

/** How one attribute's values fared in the incident window. */
export interface ExplanationAttribute {
  attribute: TimelineDimension
  degraded: string[]
  healthy: string[]
  /** Every judged value with its numbers, worst approval first. */
  values: { value: string; payments: number; approval: number; usual_approval: number; degraded: boolean }[]
}

/** Why approval dropped in an incident window, against the period just before it. */
export interface AnalyticsIncidentExplanation {
  merchant_id: string
  start_ms: number
  end_ms: number
  baseline_start_ms: number
  baseline_end_ms: number
  kind: ExplanationKind
  /** Smallest set of attribute values that holds the drop (concentrated only). */
  slice: ExplanationCondition[]
  payments: number
  approval: number | null
  usual_approval: number | null
  share_of_drop: number | null
  /** Attributes outside the slice whose values degraded: the drop runs across them. */
  spread: ExplanationAttribute[]
  /** For each attribute in the slice, how its other values did. */
  siblings: ExplanationAttribute[]
  /** Attributes the slice can't be separated from (all its traffic had this value). */
  confounded: ExplanationCondition[]
  top_reason: string | null
  /** How routing moved traffic off the slice's connector, when the slice is on one. */
  routing: RoutingReaction | null
  /** What the slice's failures were worth, per currency, largest excess first. */
  impact: ExplanationImpact[]
  /** The split asked for, and `impact` shared out over its values (adds up to `impact`). */
  split: TimelineDimension | null
  impact_by_value: ({ value: string } & ExplanationImpact)[]
}

export interface RoutingReaction {
  connector: string
  /** The minute the connector started failing. */
  onset_ms: number
  /** Its share of decisions, in percent, before the incident and after routing reacted. */
  share_before: number
  share_after: number
  /** From onset to the end of the minute its share first halved; null if it never did. */
  reacted_in_ms: number | null
  moved_to: string | null
  moved_to_share: number
}

/** An incident's failed payments in one currency, and the part beyond the usual failure rate. */
export interface ExplanationImpact {
  currency: string
  payments: number
  /** Payments whose decision recorded an amount; the amounts cover only these. */
  priced_payments: number
  failed_payments: number
  excess_failed_payments: number
  attempted_amount: number
  failed_amount: number
  /** Failed amount beyond the usual failure rate, after smart retries. */
  excess_failed_amount: number
  /** Payments whose routed attempt failed and whose smart retry succeeded, and their amount. */
  recovered_payments: number
  recovered_amount: number
}

/** One SR dimension (e.g. `ORDER_PAYMENT, CREDIT, CARD, VISA, USD`) that carried payments. */
export interface TimelineDimensionOption {
  value: string
  payments: number
  /** Attributes every payment in it shares, keyed by column (`card_network`, `currency`, …). */
  fixed: Record<string, string>
  /** Splits worth offering inside it. */
  splits: TimelineDimension[]
}

