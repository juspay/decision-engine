#!/bin/sh
set -eu

CLICKHOUSE_DATABASE="${CLICKHOUSE_DATABASE:-default}"
CLICKHOUSE_USER="${CLICKHOUSE_USER:-default}"
CLICKHOUSE_PASSWORD="${CLICKHOUSE_PASSWORD:-}"
CLICKHOUSE_HOST="${CLICKHOUSE_HOST:-localhost}"
CLICKHOUSE_PORT="${CLICKHOUSE_PORT:-9000}"

auth_args="--host=${CLICKHOUSE_HOST} --port=${CLICKHOUSE_PORT} --database=${CLICKHOUSE_DATABASE} --user=${CLICKHOUSE_USER}"
if [ -n "${CLICKHOUSE_PASSWORD}" ]; then
  auth_args="${auth_args} --password=${CLICKHOUSE_PASSWORD}"
fi

clickhouse-client ${auth_args} --multiquery <<'SQL'
CREATE TABLE IF NOT EXISTS cost_daily_stats (
    connector                  LowCardinality(String),
    account                    String,
    merchant_id                String,
    transaction_date           Date,
    ingestion_id               String,
    card_network               LowCardinality(String),
    variant                    String,
    funding                    LowCardinality(String),
    issuer_country             LowCardinality(String),
    currency                   LowCardinality(String),
    interchange_category       String,
    payment_method             LowCardinality(String),
    payment_method_type        LowCardinality(String),
    bank                       LowCardinality(String),
    payment_method_product     LowCardinality(String),
    channel                    LowCardinality(String),
    amount_band                LowCardinality(String),
    transaction_count          UInt64,
    gross_amount_sum           Float64,
    fee_amount_sum             Float64,
    gross_amount_squared_sum   Float64,
    gross_times_fee_sum        Float64,
    fee_amount_squared_sum     Float64,
    inverse_gross_sum          Float64,
    inverse_gross_squared_sum  Float64,
    fee_rate_sum               Float64,
    fee_over_gross_squared_sum Float64,
    fee_rate_squared_sum       Float64,
    ingested_at                DateTime
) ENGINE = ReplacingMergeTree(ingested_at)
PARTITION BY toYYYYMM(transaction_date)
ORDER BY (connector, account, merchant_id, transaction_date,
          card_network, variant, funding, issuer_country, currency, interchange_category,
          payment_method, payment_method_type, bank, payment_method_product, channel, amount_band)
TTL transaction_date + INTERVAL 400 DAY;

CREATE TABLE IF NOT EXISTS cost_bin_product (
    bin                    String,
    card_network           LowCardinality(String),
    issuer_country         LowCardinality(String),
    funding                LowCardinality(String),
    payment_method_product LowCardinality(String),
    transaction_count      UInt64
) ENGINE = SummingMergeTree(transaction_count)
ORDER BY (bin, card_network, issuer_country, funding, payment_method_product);

CREATE TABLE IF NOT EXISTS cost_model (
    model_type                  LowCardinality(String),
    report_date                 Date,
    connector                   LowCardinality(String),
    account                     String,
    merchant_id                 String,
    card_network                LowCardinality(String),
    variant                     String,
    funding                     LowCardinality(String),
    issuer_country              LowCardinality(String),
    currency                    LowCardinality(String),
    interchange_category        String,
    payment_method              LowCardinality(String),
    payment_method_type         LowCardinality(String),
    bank                        LowCardinality(String),
    payment_method_product      LowCardinality(String),
    segment_index               UInt8,
    amount_lower_bound          Nullable(Float64),
    amount_upper_bound          Nullable(Float64),
    percentage_fee_bps          Nullable(Float64),
    fixed_fee_amount            Nullable(Float64),
    transaction_count           UInt64,
    gross_amount_sum            Float64,
    root_mean_squared_error_bps Nullable(Float64),
    r_squared                   Nullable(Float64),
    verdict                     LowCardinality(String),
    fitted_at                   DateTime
) ENGINE = ReplacingMergeTree(fitted_at)
PARTITION BY toYYYYMM(report_date)
ORDER BY (merchant_id, connector, account, report_date, model_type,
          card_network, variant, funding, issuer_country, currency, interchange_category,
          payment_method, payment_method_type, bank, payment_method_product, segment_index);
SQL
