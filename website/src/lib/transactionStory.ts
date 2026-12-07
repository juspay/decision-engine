// Turns /analytics/transaction-timeline buckets into a story: per-bucket severity with the reasons
// behind it, and the incidents those buckets add up to. Pure functions only, so the page and any
// future test can share them.

import type {
  AnalyticsIncidentExplanation,
  AnalyticsTimelineImpactResponse,
  AnalyticsTransactionTimelineResponse,
  ExplanationImpact,
  TimelineDimension,
  TimelinePoint,
} from '../types/api'

/** green / yellow / orange / red. */
export type Severity = 'ok' | 'notice' | 'warning' | 'critical'

export const SEVERITY_RANK: Record<Severity, number> = { ok: 0, notice: 1, warning: 2, critical: 3 }

/** Muted tones: the same four signals, calm enough that a mostly-healthy chart doesn't shout. */
export const SEVERITY_COLOR: Record<Severity, string> = {
  ok: '#7fbf9a',
  notice: '#dcbc5e',
  warning: '#e0975f',
  critical: '#d26a63',
}

export const SEVERITY_LABEL: Record<Severity, string> = {
  ok: 'Healthy',
  notice: 'Heads-up',
  warning: 'Degraded',
  critical: 'Critical',
}

export type SignalKind = 'auth' | 'connector' | 'segment' | 'api_errors' | 'fallback' | 'volume' | 'pending'

export type Signal = {
  /** Stable across buckets, so consecutive buckets with the same problem merge into one incident. */
  key: string
  kind: SignalKind
  severity: Severity
  title: string
  detail?: string
  connector?: string
  value?: string
  /** Payments this signal is about (failed ones for approval dips, all of them for traffic). */
  payments: number
  /** For rejected API calls: the most common error code. */
  errorCode?: string
}

export type ConnectorStat = {
  name: string
  total: number
  success: number
  failure: number
  pending: number
  authRate: number | null
}

export type ReasonCount = { reason: string; count: number }

export type BucketStory = {
  bucketMs: number
  endMs: number
  total: number
  success: number
  failure: number
  pending: number
  authRate: number | null
  connectors: ConnectorStat[]
  reasons: ReasonCount[]
  apiErrorCount: number
  signals: Signal[]
  severity: Severity
  /** The bucket is still filling (it ends after now). */
  partial: boolean
}

export type SliceStory = {
  buckets: BucketStory[]
  total: number
  success: number
  failure: number
  pending: number
  authRate: number | null
  baselineAuthRate: number | null
}

export type DimensionValueSummary = {
  value: string
  total: number
  success: number
  failure: number
  authRate: number | null
}

export type Incident = {
  key: string
  kind: SignalKind
  severity: Severity
  startMs: number
  endMs: number
  buckets: number
  title: string
  detail?: string
  connector?: string
  value?: string
  payments: number
  errorCode?: string
}

export const DIMENSION_OPTIONS: { value: TimelineDimension; label: string; noun: string }[] = [
  // As a split, payment clusters read "All": one strip per cluster.
  { value: 'sr_dimension', label: 'All', noun: 'payment cluster' },
  { value: 'connector', label: 'Connector', noun: 'connector' },
  { value: 'payment_method_type', label: 'Payment method type', noun: 'payment method type' },
  { value: 'payment_method', label: 'Payment method', noun: 'payment method' },
  { value: 'card_network', label: 'Card network', noun: 'card network' },
  { value: 'currency', label: 'Currency', noun: 'currency' },
  { value: 'country', label: 'Country', noun: 'country' },
  { value: 'auth_type', label: 'Authentication type', noun: 'authentication type' },
]

const UNKNOWN_VALUE_LABEL = 'Not provided'
export function displayValue(value: string) {
  return value === '' ? UNKNOWN_VALUE_LABEL : value
}

/** A payment cluster as a label: `ORDER_PAYMENT, CREDIT, CARD` → `ORDER_PAYMENT · CREDIT · CARD`. */
export function formatSrDimension(value: string) {
  return value === '' ? 'No cluster recorded' : value.split(', ').join(' · ')
}

/** A value of `dimension` as the page shows it. */
export function displayDimensionValue(dimension: TimelineDimension, value: string) {
  return dimension === 'sr_dimension' ? formatSrDimension(value) : displayValue(value)
}

const LABEL_SEPARATOR = ' · '

/** Labels without the parts they all share (returned as `shared`, to say once above the list). */
export function distinctLabelParts(labels: string[]): { short: string[]; shared: string[] } {
  const parts = labels.map((label) => label.split(LABEL_SEPARATOR))
  const width = parts[0]?.length ?? 0
  if (parts.length < 2 || width < 2 || parts.some((row) => row.length !== width)) {
    return { short: labels, shared: [] }
  }
  const common = Array.from({ length: width }, (_, index) => parts.every((row) => row[index] === parts[0][index]))
  if (common.every(Boolean) || !common.some(Boolean)) return { short: labels, shared: [] }
  return {
    short: parts.map((row) => row.filter((_, index) => !common[index]).join(LABEL_SEPARATOR)),
    shared: parts[0].filter((_, index) => common[index]),
  }
}

// Thresholds, in percentage points below the usual approval rate.
const AUTH_MIN_OUTCOMES = 8
const AUTH_DROP = { critical: 25, warning: 12, notice: 6 }
const CONNECTOR_MIN_OUTCOMES = 5
const CONNECTOR_DROP = { critical: 40, warning: 20, notice: 10 }
const SEGMENT_MIN_OUTCOMES = 5
/** A segment is only called out when its drop is this much worse than the whole bucket's. */
const SEGMENT_EXCESS_PP = 10
const FALLBACK_APPROACH = 'DEFAULT'
/** Outcomes are expected within this long; older buckets with many missing ones are flagged. */
const OUTCOME_SETTLE_MS = 60 * 60 * 1000

function rate(success: number, failure: number): number | null {
  const outcomes = success + failure
  return outcomes > 0 ? (success / outcomes) * 100 : null
}

function median(values: number[]): number | null {
  if (!values.length) return null
  const sorted = [...values].sort((a, b) => a - b)
  const mid = Math.floor(sorted.length / 2)
  return sorted.length % 2 ? sorted[mid] : (sorted[mid - 1] + sorted[mid]) / 2
}

function pct(value: number) {
  return `${value.toFixed(value >= 99.95 || value < 10 ? 0 : 1).replace(/\.0$/, '')}%`
}

function plural(count: number, one: string, many = `${one}s`) {
  return `${count.toLocaleString()} ${count === 1 ? one : many}`
}

/** A dip is only called out when failing this often by chance would be rarer than this. */
const MAX_CHANCE = 0.001
/** A thin bucket is judged together with up to this many buckets ending at it. */
const POOL_BUCKETS = 3

/** P(at least `failures` failures in `n` payments) when each fails with `pFail`. */
function failureTail(failures: number, n: number, pFail: number): number {
  if (failures <= 0) return 1
  if (n > 300) {
    // Normal approximation with continuity correction; the exact sum underflows at this size.
    const mean = n * pFail
    const sd = Math.sqrt(n * pFail * (1 - pFail))
    const z = (failures - 0.5 - mean) / sd
    return 0.5 * erfc(z / Math.SQRT2)
  }
  let term = Math.pow(1 - pFail, n) // P(X = 0)
  let tail = 0
  for (let k = 0; k <= n; k += 1) {
    if (k >= failures) tail += term
    term = (term * (n - k) * pFail) / ((k + 1) * (1 - pFail))
  }
  return tail
}

function erfc(x: number): number {
  // Abramowitz–Stegun 7.1.26, plenty for a significance cut-off.
  const t = 1 / (1 + 0.5 * Math.abs(x))
  const y =
    t *
    Math.exp(
      -x * x -
        1.26551223 +
        t * (1.00002368 + t * (0.37409196 + t * (0.09678418 + t * (-0.18628806 + t * (0.27886807 + t * (-1.13520398 + t * (1.48851973 + t * (-0.82215223 + t * 0.17087277))))))))
    )
  return x >= 0 ? y : 2 - y
}

/**
 * Severity of an approval-rate dip: its size in points picks the colour, and an exact binomial
 * test keeps small samples (3 of 5 failing where 1 in 12 is usual) from being flagged as noise.
 */
function dipSeverity(
  baseline: number,
  sample: { success: number; failure: number },
  thresholds: { critical: number; warning: number; notice: number },
): Severity {
  const outcomes = sample.success + sample.failure
  if (!outcomes) return 'ok'
  const pFail = Math.min(0.99, Math.max(0.01, 1 - baseline / 100))
  if (failureTail(sample.failure, outcomes, pFail) >= MAX_CHANCE) return 'ok'
  return dropSeverity(baseline - (sample.success / outcomes) * 100, thresholds)
}

function dropSeverity(dropPp: number, thresholds: { critical: number; warning: number; notice: number }): Severity {
  if (dropPp >= thresholds.critical) return 'critical'
  if (dropPp >= thresholds.warning) return 'warning'
  if (dropPp >= thresholds.notice) return 'notice'
  return 'ok'
}

/** Re-estimates of the usual rate; each drops the buckets that are significantly bad against the last. */
const BASELINE_PASSES = 4

/**
 * Usual approval rate: the pooled rate over the buckets that weren't themselves significantly bad,
 * so an incident doesn't drag "normal" down and tiny buckets don't push it up to 100%. Repeated
 * until it settles: a deep outage pulls the first estimate down far enough that a milder dip
 * beside it looks normal, and only shows up as bad against the cleaner estimate.
 */
function usualRate(pairs: { success: number; failure: number }[]): number | null {
  const pooled = (list: { success: number; failure: number }[]) =>
    rate(
      list.reduce((sum, pair) => sum + pair.success, 0),
      list.reduce((sum, pair) => sum + pair.failure, 0),
    )
  let usual = pooled(pairs)
  if (usual === null) return null
  for (let pass = 0; pass < BASELINE_PASSES; pass += 1) {
    const pFail = Math.min(0.99, Math.max(0.01, 1 - usual / 100))
    const normal = pairs.filter(
      (pair) => failureTail(pair.failure, pair.success + pair.failure, pFail) >= MAX_CHANCE,
    )
    const next = pooled(normal)
    if (next === null || next === usual) break
    usual = next
  }
  return usual
}

function bucketStarts(data: AnalyticsTransactionTimelineResponse): number[] {
  const size = data.bucket_ms
  const first = Math.floor(data.start_ms / size) * size
  const starts: number[] = []
  // A bucket starting at end_ms has no time in the window (and past a truncation, no data).
  for (let at = first; at < Math.max(data.end_ms, first + 1); at += size) starts.push(at)
  return starts
}

function matches(point: { value: string }, filterValue: string | null) {
  if (filterValue === null) return true
  return point.value === filterValue
}

export function summarizeDimensionValues(data: AnalyticsTransactionTimelineResponse): DimensionValueSummary[] {
  const byValue = new Map<string, DimensionValueSummary>()
  for (const point of data.points) {
    const entry = byValue.get(point.value) ?? { value: point.value, total: 0, success: 0, failure: 0, authRate: null }
    entry.total += point.total
    entry.success += point.success
    entry.failure += point.failure
    byValue.set(point.value, entry)
  }
  return [...byValue.values()]
    .map((entry) => ({ ...entry, authRate: rate(entry.success, entry.failure) }))
    .sort((a, b) => b.total - a.total)
}

type Acc = { total: number; success: number; failure: number; pending: number }
const emptyAcc = (): Acc => ({ total: 0, success: 0, failure: 0, pending: 0 })
function add(acc: Acc, point: TimelinePoint) {
  acc.total += point.total
  acc.success += point.success
  acc.failure += point.failure
  acc.pending += point.pending
}

/**
 * The story of one slice of traffic: every payment (`filterValue` null) or one value of the
 * dimension. `nowMs` decides which buckets are still filling and which have had time to settle.
 */
/** What a single value's story is told against: the merchant-wide picture it is part of. */
export type SliceContext = {
  /** Intervals where all traffic dropped: merchant-wide, so not flagged on a single value. */
  quietBuckets?: Set<number>
  /** Merchant-wide approval incidents, over which a thin value is also judged as a whole. */
  incidentWindows?: { startMs: number; endMs: number }[]
}

/** The context for value slices, taken from the story of every payment. */
export function sliceContext(all: SliceStory): SliceContext {
  const quietBuckets = new Set(
    all.buckets.filter((bucket) => bucket.signals.some((signal) => signal.key === 'volume:drop')).map((bucket) => bucket.bucketMs),
  )
  const approval = buildIncidents(all.buckets).filter((incident) => EXPLAINABLE_KINDS.includes(incident.kind))
  const incidentWindows = groupEpisodes(approval).map((episode) => ({ startMs: episode.startMs, endMs: episode.endMs }))
  return { quietBuckets, incidentWindows }
}

export function buildSliceStory(
  data: AnalyticsTransactionTimelineResponse,
  filterValue: string | null,
  nowMs: number,
  { merchantWide = true, quietBuckets, incidentWindows = [] }: { merchantWide?: boolean } & SliceContext = {},
): SliceStory {
  const dimension = data.dimension
  const starts = bucketStarts(data)
  const points = data.points.filter((point) => matches(point, filterValue))

  const perBucket = new Map<number, Acc>()
  const perBucketConnector = new Map<number, Map<string, Acc>>()
  const perBucketValue = new Map<number, Map<string, Acc>>()
  for (const point of points) {
    const bucket = perBucket.get(point.bucket_ms) ?? emptyAcc()
    add(bucket, point)
    perBucket.set(point.bucket_ms, bucket)

    const connectors = perBucketConnector.get(point.bucket_ms) ?? new Map<string, Acc>()
    const connector = connectors.get(point.connector) ?? emptyAcc()
    add(connector, point)
    connectors.set(point.connector, connector)
    perBucketConnector.set(point.bucket_ms, connectors)

    const values = perBucketValue.get(point.bucket_ms) ?? new Map<string, Acc>()
    const value = values.get(point.value) ?? emptyAcc()
    add(value, point)
    values.set(point.value, value)
    perBucketValue.set(point.bucket_ms, values)
  }

  const reasonsByBucket = new Map<number, Map<string, number>>()
  const reasonsByBucketConnector = new Map<string, Map<string, number>>()
  const reasonsByBucketValue = new Map<string, Map<string, number>>()
  for (const reason of data.failure_reasons) {
    if (!matches(reason, filterValue)) continue
    const bump = (map: Map<string, number>) => map.set(reason.reason, (map.get(reason.reason) ?? 0) + reason.count)
    const bucket = reasonsByBucket.get(reason.bucket_ms) ?? new Map<string, number>()
    bump(bucket)
    reasonsByBucket.set(reason.bucket_ms, bucket)
    const connectorKey = `${reason.bucket_ms}|${reason.connector}`
    const connector = reasonsByBucketConnector.get(connectorKey) ?? new Map<string, number>()
    bump(connector)
    reasonsByBucketConnector.set(connectorKey, connector)
    const valueKey = `${reason.bucket_ms}|${reason.value}`
    const value = reasonsByBucketValue.get(valueKey) ?? new Map<string, number>()
    bump(value)
    reasonsByBucketValue.set(valueKey, value)
  }

  const fallbackByBucket = new Map<number, { fallback: number; total: number }>()
  for (const approach of data.approaches) {
    if (!matches(approach, filterValue)) continue
    const entry = fallbackByBucket.get(approach.bucket_ms) ?? { fallback: 0, total: 0 }
    entry.total += approach.count
    if (approach.routing_approach === FALLBACK_APPROACH) entry.fallback += approach.count
    fallbackByBucket.set(approach.bucket_ms, entry)
  }

  const errorsByBucket = new Map<number, { count: number; top: { message: string; code: string; route: string; count: number }[] }>()
  for (const error of data.api_errors) {
    const entry = errorsByBucket.get(error.bucket_ms) ?? { count: 0, top: [] }
    entry.count += error.count
    entry.top.push({ message: error.error_message, code: error.error_code, route: error.route, count: error.count })
    errorsByBucket.set(error.bucket_ms, entry)
  }

  const topReasons = (map: Map<string, number> | undefined, limit = 3): ReasonCount[] =>
    [...(map?.entries() ?? [])]
      .map(([reason, count]) => ({ reason, count }))
      .sort((a, b) => b.count - a.count)
      .slice(0, limit)

  // Usual rates for the slice, each connector and each dimension value.
  const sliceBaseline = usualRate([...perBucket.values()])
  const connectorSeries = new Map<string, Acc[]>()
  for (const connectors of perBucketConnector.values()) {
    for (const [name, acc] of connectors) connectorSeries.set(name, [...(connectorSeries.get(name) ?? []), acc])
  }
  const connectorBaseline = new Map<string, number | null>()
  for (const [name, series] of connectorSeries) connectorBaseline.set(name, usualRate(series))
  const valueSeries = new Map<string, Acc[]>()
  for (const values of perBucketValue.values()) {
    for (const [name, acc] of values) valueSeries.set(name, [...(valueSeries.get(name) ?? []), acc])
  }
  const valueBaseline = new Map<string, number | null>()
  for (const [name, series] of valueSeries) valueBaseline.set(name, usualRate(series))

  const connectorSignals = !(filterValue !== null && dimension === 'connector')
  const segmentSignals = filterValue === null && dimension !== 'connector'

  /**
   * The outcomes to judge bucket `index` on: its own, or pooled with the buckets just before it
   * while it is too thin to judge alone. A bucket that itself looks fine is never flagged by the
   * buckets before it.
   */
  const sampleAt = (
    index: number,
    lookup: (bucketMs: number) => Acc | undefined,
    minOutcomes: number,
    baseline: number,
  ): { success: number; failure: number; buckets: number } | null => {
    const own = lookup(starts[index])
    if (!own || own.success + own.failure === 0) return null
    if ((own.failure / (own.success + own.failure)) * 100 <= 100 - baseline) return null
    let success = 0
    let failure = 0
    for (let back = 0; back < POOL_BUCKETS && index - back >= 0; back += 1) {
      const acc = lookup(starts[index - back])
      success += acc?.success ?? 0
      failure += acc?.failure ?? 0
      if (success + failure >= minOutcomes) return { success, failure, buckets: back + 1 }
    }
    return null
  }
  const pooledNote = (buckets: number) =>
    buckets > 1 ? ` · last ${Math.round((buckets * data.bucket_ms) / 60_000)} min` : ''

  const buckets: BucketStory[] = []
  const history: number[] = []
  for (let index = 0; index < starts.length; index += 1) {
    const bucketMs = starts[index]
    const endMs = bucketMs + data.bucket_ms
    const acc = perBucket.get(bucketMs) ?? emptyAcc()
    const authRate = rate(acc.success, acc.failure)
    // Still in progress, or cut short by the window's start or end.
    const partial = endMs > nowMs || bucketMs < data.start_ms || endMs > data.end_ms
    const signals: Signal[] = []

    // 1. The slice's approval rate.
    let bucketDrop = 0
    const sliceSample = sliceBaseline === null ? null : sampleAt(index, (at) => perBucket.get(at), AUTH_MIN_OUTCOMES, sliceBaseline)
    if (sliceSample && sliceBaseline !== null) {
      const sampleRate = (sliceSample.success / (sliceSample.success + sliceSample.failure)) * 100
      bucketDrop = sliceBaseline - sampleRate
      // A single value is a smaller, noisier slice, so it takes the per-segment thresholds.
      const thresholds = filterValue === null ? AUTH_DROP : CONNECTOR_DROP
      const severity = dipSeverity(sliceBaseline, sliceSample, thresholds)
      if (severity !== 'ok') {
        signals.push({
          key: 'auth',
          kind: 'auth',
          severity,
          payments: acc.failure,
          title: `Approval rate ${pct(sampleRate)}`,
          detail: `Usually ${pct(sliceBaseline)} · ${sliceSample.failure.toLocaleString()} of ${(sliceSample.success + sliceSample.failure).toLocaleString()} failed${pooledNote(sliceSample.buckets)}`,
        })
      }
    }

    // 2. A connector doing much worse than it usually does.
    const connectorStats: ConnectorStat[] = []
    for (const [name, connector] of perBucketConnector.get(bucketMs) ?? []) {
      const connectorRate = rate(connector.success, connector.failure)
      connectorStats.push({ name, ...connector, authRate: connectorRate })
      const baseline = connectorBaseline.get(name) ?? null
      if (!connectorSignals || baseline === null) continue
      const sample = sampleAt(index, (at) => perBucketConnector.get(at)?.get(name), CONNECTOR_MIN_OUTCOMES, baseline)
      if (!sample) continue
      const severity = dipSeverity(baseline, sample, CONNECTOR_DROP)
      if (severity === 'ok') continue
      const outcomes = sample.success + sample.failure
      const sampleRate = (sample.success / outcomes) * 100
      const reason = topReasons(reasonsByBucketConnector.get(`${bucketMs}|${name}`), 1)[0]
      signals.push({
        key: `connector:${name}`,
        kind: 'connector',
        severity,
        connector: name,
        payments: connector.failure,
        title:
          severity === 'critical'
            ? `${name} failing · ${pct(sampleRate)} approved`
            : `${name} down to ${pct(sampleRate)}`,
        detail: `Usually ${pct(baseline)}${reason ? ` · ${reason.reason}` : ''}${pooledNote(sample.buckets)}`,
      })
    }
    connectorStats.sort((a, b) => b.total - a.total)

    // 3. One value of the dimension doing worse than the rest of the bucket.
    if (segmentSignals) {
      for (const value of perBucketValue.get(bucketMs)?.keys() ?? []) {
        const baseline = valueBaseline.get(value) ?? null
        if (baseline === null) continue
        const segment = sampleAt(index, (at) => perBucketValue.get(at)?.get(value), SEGMENT_MIN_OUTCOMES, baseline)
        if (!segment) continue
        const segmentRate = (segment.success / (segment.success + segment.failure)) * 100
        if (baseline - segmentRate - Math.max(bucketDrop, 0) < SEGMENT_EXCESS_PP) continue
        const severity = dipSeverity(baseline, segment, CONNECTOR_DROP)
        if (severity === 'ok') continue
        const reason = topReasons(reasonsByBucketValue.get(`${bucketMs}|${value}`), 1)[0]
        signals.push({
          key: `segment:${value}`,
          kind: 'segment',
          severity,
          value,
          payments: perBucketValue.get(bucketMs)?.get(value)?.failure ?? 0,
          title: `${displayDimensionValue(dimension, value)} down to ${pct(segmentRate)}`,
          detail: `Usually ${pct(baseline)}${reason ? ` · ${reason.reason}` : ''}${pooledNote(segment.buckets)}`,
        })
      }
    }

    // 4. Requests the routing API rejected. They carry no payment attributes, so they're merchant-wide.
    const errors = errorsByBucket.get(bucketMs)
    if (merchantWide && errors && errors.count >= 3) {
      const share = errors.count / (errors.count + acc.total)
      const severity: Severity = share >= 0.2 ? 'critical' : share >= 0.05 ? 'warning' : 'notice'
      const top = [...errors.top].sort((a, b) => b.count - a.count)[0]
      signals.push({
        key: 'api_errors',
        kind: 'api_errors',
        severity,
        payments: errors.count,
        errorCode: top.code || undefined,
        title: `${plural(errors.count, 'request')} rejected`,
        detail: top.message || top.code || 'Unknown error',
      })
    }

    // 5. Routing fell back to the default order instead of steering by success rate.
    const fallback = fallbackByBucket.get(bucketMs)
    if (fallback && fallback.total >= 10) {
      const share = fallback.fallback / fallback.total
      if (share >= 0.2) {
        signals.push({
          key: 'fallback',
          kind: 'fallback',
          severity: share >= 0.5 ? 'warning' : 'notice',
          payments: fallback.fallback,
          title: `${pct(share * 100)} on fallback routing`,
          detail: 'Success-rate scores unavailable',
        })
      }
    }

    // 6. Traffic far off its recent level.
    const recent = median(history.slice(-4))
    if (!partial && recent !== null && recent >= 20) {
      if (acc.total < recent * 0.35 && quietBuckets?.has(bucketMs)) {
        // Every payment went quiet here too: that is the merchant-wide story, not this value's.
      } else if (acc.total < recent * 0.35) {
        const dropShare = 1 - acc.total / recent
        signals.push({
          key: 'volume:drop',
          kind: 'volume',
          severity: dropShare >= 0.85 ? 'warning' : 'notice',
          payments: acc.total,
          title: acc.total === 0 ? 'No traffic' : `Traffic down ${pct(dropShare * 100)}`,
          detail: `${acc.total.toLocaleString()} vs ~${Math.round(recent).toLocaleString()} usual`,
        })
      } else if (acc.total > recent * 3 && acc.total >= 40) {
        signals.push({
          key: 'volume:spike',
          kind: 'volume',
          severity: 'notice',
          payments: acc.total,
          title: `Traffic up ${(acc.total / recent).toFixed(1)}×`,
          detail: `${acc.total.toLocaleString()} vs ~${Math.round(recent).toLocaleString()} usual`,
        })
      }
    }
    if (!partial && acc.total > 0) history.push(acc.total)

    // 7. Outcomes that never came back.
    if (endMs <= nowMs - OUTCOME_SETTLE_MS && acc.total >= 10 && acc.pending / acc.total >= 0.3) {
      signals.push({
        key: 'pending',
        kind: 'pending',
        severity: 'notice',
        payments: acc.pending,
        title: `${pct((acc.pending / acc.total) * 100)} missing outcomes`,
        detail: 'No /update-gateway-score received',
      })
    }

    signals.sort((a, b) => SEVERITY_RANK[b.severity] - SEVERITY_RANK[a.severity])
    buckets.push({
      bucketMs,
      endMs,
      ...acc,
      authRate,
      connectors: connectorStats,
      reasons: topReasons(reasonsByBucket.get(bucketMs)),
      apiErrorCount: errors?.count ?? 0,
      signals,
      severity: signals[0]?.severity ?? 'ok',
      partial,
    })
  }

  // 8. Approval across a whole merchant-wide incident, for values too thin to judge per interval.
  for (const window of incidentWindows) {
    const inside = buckets.filter((bucket) => bucket.bucketMs >= window.startMs && bucket.bucketMs < window.endMs)
    if (inside.some((bucket) => bucket.signals.some((signal) => signal.kind === 'auth' || signal.kind === 'connector'))) continue
    const success = inside.reduce((sum, bucket) => sum + bucket.success, 0)
    const failure = inside.reduce((sum, bucket) => sum + bucket.failure, 0)
    if (success + failure < CONNECTOR_MIN_OUTCOMES) continue
    const outside = buckets.filter((bucket) => bucket.bucketMs < window.startMs || bucket.bucketMs >= window.endMs)
    const baseline = usualRate(outside) ?? sliceBaseline
    if (baseline === null) continue
    const severity = dipSeverity(baseline, { success, failure }, filterValue === null ? AUTH_DROP : CONNECTOR_DROP)
    if (severity === 'ok') continue
    const windowRate = (success / (success + failure)) * 100
    const minutes = Math.round((window.endMs - window.startMs) / 60_000)
    for (const bucket of inside) {
      if (bucket.success + bucket.failure === 0) continue
      bucket.signals.push({
        key: 'auth',
        kind: 'auth',
        severity,
        payments: bucket.failure,
        title: `Approval rate ${pct(windowRate)} over ${minutes} min`,
        detail: `Usually ${pct(baseline)} · ${failure.toLocaleString()} of ${(success + failure).toLocaleString()} failed across the incident`,
      })
      bucket.signals.sort((a, b) => SEVERITY_RANK[b.severity] - SEVERITY_RANK[a.severity])
      bucket.severity = bucket.signals[0].severity
    }
  }

  const totals = buckets.reduce((sum, bucket) => {
    sum.total += bucket.total
    sum.success += bucket.success
    sum.failure += bucket.failure
    sum.pending += bucket.pending
    return sum
  }, emptyAcc())

  return {
    buckets,
    ...totals,
    authRate: rate(totals.success, totals.failure),
    baselineAuthRate: sliceBaseline,
  }
}

/** Consecutive buckets with the same signal, merged into one incident; newest first. */
export function buildIncidents(buckets: BucketStory[]): Incident[] {
  type OpenIncident = Incident & { peakRank: number; lastIndex: number }
  const open = new Map<string, OpenIncident>()
  const closed: OpenIncident[] = []

  buckets.forEach((bucket, index) => {
    for (const signal of bucket.signals) {
      const current = open.get(signal.key)
      if (current && current.lastIndex === index - 1) {
        current.endMs = bucket.endMs
        current.buckets += 1
        current.lastIndex = index
        current.payments += signal.payments
        if (SEVERITY_RANK[signal.severity] > current.peakRank) {
          current.severity = signal.severity
          current.peakRank = SEVERITY_RANK[signal.severity]
          current.title = signal.title
          current.detail = signal.detail
        }
        continue
      }
      if (current) closed.push(current)
      open.set(signal.key, {
        key: signal.key,
        kind: signal.kind,
        severity: signal.severity,
        startMs: bucket.bucketMs,
        endMs: bucket.endMs,
        buckets: 1,
        title: signal.title,
        detail: signal.detail,
        connector: signal.connector,
        value: signal.value,
        payments: signal.payments,
        errorCode: signal.errorCode,
        peakRank: SEVERITY_RANK[signal.severity],
        lastIndex: index,
      })
    }
  })
  closed.push(...open.values())

  return closed
    .map(({ peakRank: _peak, lastIndex: _last, ...incident }) => incident)
    .sort((a, b) => b.startMs - a.startMs || SEVERITY_RANK[b.severity] - SEVERITY_RANK[a.severity])
}

/** Worst severity across a set of buckets. */
export function worstSeverity(buckets: { severity: Severity }[]): Severity {
  return buckets.reduce<Severity>(
    (worst, bucket) => (SEVERITY_RANK[bucket.severity] > SEVERITY_RANK[worst] ? bucket.severity : worst),
    'ok',
  )
}

export function formatRate(value: number | null) {
  return value === null ? '—' : pct(value)
}

/** Incidents that overlap in time, told as one episode with its most likely cause first. */
export type Episode = {
  startMs: number
  endMs: number
  severity: Severity
  primary: Incident
  related: Incident[]
}

/** Specific causes lead an episode; the approval-rate drop they produce is usually the symptom. */
const CAUSE_PRIORITY: Record<SignalKind, number> = {
  connector: 0,
  segment: 1,
  api_errors: 2,
  fallback: 3,
  volume: 4,
  auth: 5,
  pending: 6,
}

export function groupEpisodes(incidents: Incident[]): Episode[] {
  const groups: { startMs: number; endMs: number; items: Incident[] }[] = []
  for (const incident of [...incidents].sort((a, b) => a.startMs - b.startMs)) {
    const last = groups[groups.length - 1]
    if (last && incident.startMs < last.endMs) {
      last.items.push(incident)
      last.endMs = Math.max(last.endMs, incident.endMs)
    } else {
      groups.push({ startMs: incident.startMs, endMs: incident.endMs, items: [incident] })
    }
  }

  return groups
    .map((group) => {
      const severity = worstSeverity(group.items)
      // A cause within one level of the worst signal outranks the symptom it explains.
      const ranked = [...group.items].sort((a, b) => {
        const aLead = SEVERITY_RANK[a.severity] >= SEVERITY_RANK[severity] - 1 ? 0 : 1
        const bLead = SEVERITY_RANK[b.severity] >= SEVERITY_RANK[severity] - 1 ? 0 : 1
        return (
          aLead - bLead ||
          CAUSE_PRIORITY[a.kind] - CAUSE_PRIORITY[b.kind] ||
          SEVERITY_RANK[b.severity] - SEVERITY_RANK[a.severity]
        )
      })
      return { startMs: group.startMs, endMs: group.endMs, severity, primary: ranked[0], related: ranked.slice(1) }
    })
    .sort((a, b) => b.startMs - a.startMs)
}

/** The incident the headline leads with: the most severe, then the longest. */
export function headlineEpisode(episodes: Episode[]): Episode | undefined {
  return [...episodes].sort(
    (a, b) => SEVERITY_RANK[b.severity] - SEVERITY_RANK[a.severity] || b.endMs - b.startMs - (a.endMs - a.startMs),
  )[0]
}

/** Incidents about approval dropping, which the explanation endpoint can attribute to a slice. */
export const EXPLAINABLE_KINDS: SignalKind[] = ['auth', 'connector', 'segment']

function nounOf(dimension: TimelineDimension) {
  return DIMENSION_OPTIONS.find((option) => option.value === dimension)?.noun ?? dimension
}

/** "a", "a and b", "a, b and c", "a, b, c and 2 more". */
function naturalList(values: string[], limit = 3) {
  if (values.length <= 1) return values.join('')
  if (values.length > limit) return `${values.slice(0, limit).join(', ')} and ${values.length - limit} more`
  return `${values.slice(0, -1).join(', ')} and ${values[values.length - 1]}`
}

/** What is failing, said for the kind of thing it is: a connector fails, a card network declines. */
function failingPhrase(attribute: TimelineDimension, value: string) {
  switch (attribute) {
    case 'connector':
      return `${value} is failing`
    case 'card_network':
      return `${value} cards are being declined`
    case 'country':
      return `Payments from ${value} are failing`
    default:
      return `${value} payments are failing`
  }
}

export interface ExplanationText {
  /** What holds the drop and how bad it is, e.g. "VISA failing · 30% approved (usually 93%)". */
  title: string
  /** What is failing and how, e.g. 'VISA cards are being declined with "Do not honor"'. */
  cause: string
  /** What shows it: where else it happens, what held up, what it can't be told apart from. */
  evidence: string
  /** `cause` and `evidence` as one line. */
  detail: string
}

/** The explanation as a headline and a "why"; null when there is nothing to say. */
export function explanationText(explanation: AnalyticsIncidentExplanation): ExplanationText | null {
  const rate =
    explanation.approval !== null && explanation.usual_approval !== null
      ? `${pct(explanation.approval)} approved (usually ${pct(explanation.usual_approval)})`
      : null
  const reason = explanation.top_reason
  const withReason = (phrase: string) => (reason ? `${phrase} with “${reason}”` : phrase)
  const fullySpread = explanation.spread
    .filter((attribute) => attribute.healthy.length === 0 && attribute.degraded.length > 1)
    .map((attribute) => nounOf(attribute.attribute))
  const join = (parts: (string | null | undefined)[]) => parts.filter(Boolean).join(' · ')
  const text = (title: string, cause: string, evidence: (string | null | undefined)[]): ExplanationText => {
    const said = evidence.filter(Boolean).join(', ')
    return { title, cause, evidence: said, detail: said ? `${cause} — ${said}` : cause }
  }

  switch (explanation.kind) {
    case 'concentrated': {
      const conditions = explanation.slice
      const values = conditions.map((condition) => displayDimensionValue(condition.attribute, condition.value))
      const subject = values.join(' on ')
      const healthySiblings = explanation.siblings.flatMap((attribute) =>
        attribute.healthy.map((value) => displayDimensionValue(attribute.attribute, value)),
      )
      const failing =
        conditions.length === 1 ? failingPhrase(conditions[0].attribute, values[0]) : `${subject} payments are failing`
      return text(join([`${subject} failing`, rate]), withReason(failing), [
        fullySpread.length ? `on every ${fullySpread.slice(0, 2).join(' and ')}` : null,
        healthySiblings.length
          ? `while ${naturalList(healthySiblings)} ${healthySiblings.length === 1 ? 'is' : 'are'} normal`
          : null,
        ...explanation.confounded.map((condition) => {
          const value = displayDimensionValue(condition.attribute, condition.value)
          return `all of it went through ${value}, so ${value} can't be ruled out`
        }),
      ])
    }
    case 'everywhere': {
      // No attribute narrows it down; name the one whose values differ most, worst first.
      const gap = (attribute: (typeof explanation.spread)[number]) =>
        attribute.values.length > 1 ? attribute.values[attribute.values.length - 1].approval - attribute.values[0].approval : 0
      const lead = [...explanation.spread].sort((a, b) => gap(b) - gap(a))[0]
      return text(
        join([lead ? `Degraded on every ${nounOf(lead.attribute)}` : 'Every payment slice degraded', rate]),
        withReason('Payments are failing everywhere'),
        [
          lead
            ? `every ${nounOf(lead.attribute)} dropped (${lead.values
                .slice(0, 3)
                .map((value) => `${displayDimensionValue(lead.attribute, value.value)} ${pct(value.approval)}`)
                .join(', ')}), so no single one is to blame`
            : 'no connector, card or segment stands out',
        ],
      )
    }
    case 'mix_shift': {
      const mix = explanation.mix
      if (!mix) return text('Approval dipped from traffic mix', 'The traffic mix changed', ['nothing is failing'])
      const value = displayDimensionValue(mix.attribute, mix.value)
      return text(
        `More traffic to ${value}`,
        `More payments went to ${value}, which usually approves ${pct(mix.usual_approval)}`,
        [`${pct(mix.share_now)} of payments, was ${pct(mix.share_before)}`, 'nothing is failing'],
      )
    }
    default:
      return null
  }
}

/** An amount in its currency, whole units; a code Intl doesn't know is shown after the number. */
export function formatMoney(amount: number, currency: string): string {
  const rounded = Math.round(amount)
  if (!currency) return rounded.toLocaleString()
  try {
    return new Intl.NumberFormat(undefined, { style: 'currency', currency, maximumFractionDigits: 0 }).format(rounded)
  } catch {
    return `${rounded.toLocaleString()} ${currency}`
  }
}

export interface ImpactSummary {
  /** The lead figure: failed amount beyond the usual rate, in the largest currency. */
  amount: string
  /** The same figure in other currencies, if any. */
  others: string[]
  /** What smart retries won back, e.g. "$4,719 recovered by retry"; null when nothing. */
  recovered: string | null
  /** Scope, extra failures, total failed and amount coverage, for the tooltip. */
  explain: string
}

/** The headline incident's cost after smart retries; null when nothing beyond the usual rate. */
export function impactSummary(explanation: AnalyticsIncidentExplanation, pageScope: string): ImpactSummary | null {
  const impact = explanation.impact ?? []
  const costly = impact.filter((entry) => Math.round(entry.excess_failed_amount) > 0)
  const lead = costly[0]
  if (!lead) return null
  const extra = Math.round(costly.reduce((sum, entry) => sum + entry.excess_failed_payments, 0))
  const payments = impact.reduce((sum, entry) => sum + entry.payments, 0)
  const priced = impact.reduce((sum, entry) => sum + entry.priced_payments, 0)
  const recovered = impact.find((entry) => entry.currency === lead.currency)?.recovered_amount ?? 0
  const scope =
    explanation.kind === 'concentrated' && explanation.slice.length
      ? explanation.slice.map((condition) => displayDimensionValue(condition.attribute, condition.value)).join(' on ')
      : pageScope
  return {
    amount: formatMoney(lead.excess_failed_amount, lead.currency),
    others: costly.slice(1).map((entry) => formatMoney(entry.excess_failed_amount, entry.currency)),
    recovered: Math.round(recovered) > 0 ? `${formatMoney(recovered, lead.currency)} recovered by retry` : null,
    explain: [
      `Lost on ${scope}: what failed beyond the usual failure rate, after smart retries.`,
      `${extra.toLocaleString()} more failed payment${extra === 1 ? '' : 's'} than usual; ${formatMoney(lead.failed_amount, lead.currency)} failed in all.`,
      priced < payments ? `Amount known for ${priced.toLocaleString()} of ${payments.toLocaleString()} payments.` : null,
    ]
      .filter(Boolean)
      .join(' '),
  }
}

/** Short money for a row: $9.1k, €950. */
export function formatMoneyShort(amount: number, currency: string): string {
  const rounded = Math.round(amount)
  if (Math.abs(rounded) < 1000) return formatMoney(rounded, currency)
  try {
    if (!currency) throw new Error('no currency')
    return new Intl.NumberFormat(undefined, { style: 'currency', currency, notation: 'compact', maximumFractionDigits: 1 }).format(rounded)
  } catch {
    return `${new Intl.NumberFormat(undefined, { notation: 'compact', maximumFractionDigits: 1 }).format(rounded)}${currency ? ` ${currency}` : ''}`
  }
}

/** Each split value's loss in its largest currency ("+N" for others), only when beyond chance. */
export function valueLosses(response: AnalyticsTimelineImpactResponse | undefined): Map<string, string> {
  const byValue = new Map<string, ExplanationImpact[]>()
  for (const entry of response?.values ?? []) {
    if (Math.round(entry.excess_failed_amount) <= 0 || !entry.payments) continue
    const usualFail = Math.min(0.99, Math.max(0.01, (entry.failed_payments - entry.excess_failed_payments) / entry.payments))
    if (failureTail(entry.failed_payments, entry.payments, usualFail) >= MAX_CHANCE) continue
    byValue.set(entry.value, [...(byValue.get(entry.value) ?? []), entry])
  }
  const losses = new Map<string, string>()
  for (const [value, entries] of byValue) {
    const sorted = [...entries].sort((a, b) => b.excess_failed_amount - a.excess_failed_amount)
    const lead = formatMoneyShort(sorted[0].excess_failed_amount, sorted[0].currency)
    losses.set(value, sorted.length > 1 ? `${lead} +${sorted.length - 1}` : lead)
  }
  return losses
}
