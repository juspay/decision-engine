// Tells the server's per-interval health verdict in words and groups it into incidents.

import type {
  AnalyticsIncidentExplanation,
  AnalyticsTransactionTimelineResponse,
  ExplanationImpact,
  RoutingReaction,
  TimelineDimension,
  TimelineSeverity,
  TimelineSignal,
  TimelineSignalKind,
} from '../types/api'

/** green / yellow / orange / red. */
export type Severity = TimelineSeverity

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

export type SignalKind = TimelineSignalKind

export type Signal = {
  /** Stable across buckets, so consecutive buckets with the same problem merge into one incident. */
  key: string
  kind: SignalKind
  severity: Severity
  title: string
  detail?: string
  connector?: string
  value?: string
  /** Payments this signal is about: failed, rejected or pending ones. */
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
  /** The bucket is still filling, or cut short by the window. */
  partial: boolean
}

export type SliceStory = {
  buckets: BucketStory[]
  total: number
  success: number
  failure: number
  pending: number
  authRate: number | null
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

function rate(success: number, failure: number): number | null {
  const outcomes = success + failure
  return outcomes > 0 ? (success / outcomes) * 100 : null
}

function pct(value: number) {
  return `${value.toFixed(value >= 99.95 || value < 10 ? 0 : 1).replace(/\.0$/, '')}%`
}

function plural(count: number, one: string, many = `${one}s`) {
  return `${count.toLocaleString()} ${count === 1 ? one : many}`
}

/** "45 s", "3 min", "1.5 h". */
export function formatShortDuration(ms: number) {
  const minutes = ms / 60_000
  if (minutes < 1) return `${Math.max(1, Math.round(ms / 1000))} s`
  if (minutes < 60) return `${Math.round(minutes)} min`
  const hours = minutes / 60
  return `${Number.isInteger(hours) ? hours : hours.toFixed(1)} h`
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
  return filterValue === null || point.value === filterValue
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

/** `map`'s value at `key`, created with `make` the first time. */
function entry<K, V>(map: Map<K, V>, key: K, make: () => V): V {
  let value = map.get(key)
  if (value === undefined) map.set(key, (value = make()))
  return value
}

type Acc = { total: number; success: number; failure: number; pending: number }
const emptyAcc = (): Acc => ({ total: 0, success: 0, failure: 0, pending: 0 })
function add(acc: Acc, point: Acc) {
  acc.total += point.total
  acc.success += point.success
  acc.failure += point.failure
  acc.pending += point.pending
}

/** A server signal as the page tells it: a stable key, a title and a detail line. */
function toSignal(signal: TimelineSignal, dimension: TimelineDimension, bucket: Acc, bucketMs: number): Signal {
  const approval = signal.approval ?? 0
  const usual = signal.usual_approval === null ? '' : `Usually ${pct(signal.usual_approval)}`
  // Part of the interval flagged, judged minute by minute: say how long.
  const span =
    signal.flagged_ms !== null && signal.flagged_ms < bucketMs && !signal.across_incident
      ? `for ${formatShortDuration(signal.flagged_ms)}`
      : null
  const detail = (...parts: (string | null | undefined)[]) => parts.filter(Boolean).join(' · ')
  const base = { kind: signal.kind, severity: signal.severity, payments: signal.payments }
  switch (signal.kind) {
    case 'auth': {
      const counts =
        signal.failed !== null && signal.outcomes !== null
          ? `${signal.failed.toLocaleString()} of ${signal.outcomes.toLocaleString()} failed${signal.across_incident ? ' across the incident' : ''}`
          : null
      return {
        ...base,
        key: 'auth',
        title:
          signal.across_incident && signal.flagged_ms !== null
            ? `Approval rate ${pct(approval)} over ${formatShortDuration(signal.flagged_ms)}`
            : `Approval rate ${pct(approval)}`,
        detail: detail(usual, counts, span),
      }
    }
    case 'connector': {
      const name = signal.connector ?? ''
      return {
        ...base,
        key: `connector:${name}`,
        connector: name,
        title: signal.severity === 'critical' ? `${name} failing · ${pct(approval)} approved` : `${name} down to ${pct(approval)}`,
        detail: detail(usual, signal.reason, span),
      }
    }
    case 'segment': {
      const value = signal.value ?? ''
      return {
        ...base,
        key: `segment:${value}`,
        value,
        title: `${displayDimensionValue(dimension, value)} down to ${pct(approval)}`,
        detail: detail(usual, signal.reason, span),
      }
    }
    case 'api_errors':
      return {
        ...base,
        key: 'api_errors',
        errorCode: signal.error_code ?? undefined,
        title: `${plural(signal.payments, 'request')} rejected`,
        detail: signal.reason ?? signal.error_code ?? 'Unknown error',
      }
    case 'pending':
      return {
        ...base,
        key: 'pending',
        title: `${pct((signal.payments / Math.max(1, bucket.total)) * 100)} missing outcomes`,
        detail: 'No /update-gateway-score received',
      }
  }
}

/** One slice's story (all payments when `filterValue` is null), with the server's verdict per interval. */
export function buildSliceStory(
  data: AnalyticsTransactionTimelineResponse,
  filterValue: string | null,
  nowMs: number,
): SliceStory {
  const starts = bucketStarts(data)
  const points = data.points.filter((point) => matches(point, filterValue))

  const perBucket = new Map<number, Acc>()
  const perBucketConnector = new Map<number, Map<string, Acc>>()
  for (const point of points) {
    add(entry(perBucket, point.bucket_ms, emptyAcc), point)
    add(entry(entry(perBucketConnector, point.bucket_ms, () => new Map<string, Acc>()), point.connector, emptyAcc), point)
  }
  const reasonsByBucket = new Map<number, Map<string, number>>()
  for (const reason of data.failure_reasons) {
    if (!matches(reason, filterValue)) continue
    const counts = entry(reasonsByBucket, reason.bucket_ms, () => new Map<string, number>())
    counts.set(reason.reason, (counts.get(reason.reason) ?? 0) + reason.count)
  }
  const errorsByBucket = new Map<number, number>()
  for (const error of data.api_errors) errorsByBucket.set(error.bucket_ms, (errorsByBucket.get(error.bucket_ms) ?? 0) + error.count)
  const health = new Map(
    (data.health.find((row) => row.value === filterValue)?.buckets ?? []).map((bucket) => [bucket.bucket_ms, bucket] as const),
  )

  const buckets: BucketStory[] = starts.map((bucketMs) => {
    const endMs = bucketMs + data.bucket_ms
    const acc = perBucket.get(bucketMs) ?? emptyAcc()
    const verdict = health.get(bucketMs)
    const connectors: ConnectorStat[] = [...(perBucketConnector.get(bucketMs) ?? [])]
      .map(([name, connector]) => ({ name, ...connector, authRate: rate(connector.success, connector.failure) }))
      .sort((a, b) => b.total - a.total)
    return {
      bucketMs,
      endMs,
      ...acc,
      authRate: rate(acc.success, acc.failure),
      connectors,
      reasons: [...(reasonsByBucket.get(bucketMs)?.entries() ?? [])]
        .map(([reason, count]) => ({ reason, count }))
        .sort((a, b) => b.count - a.count)
        .slice(0, 3),
      apiErrorCount: filterValue === null ? errorsByBucket.get(bucketMs) ?? 0 : 0,
      signals: (verdict?.signals ?? []).map((signal) => toSignal(signal, data.dimension, acc, data.bucket_ms)),
      severity: verdict?.severity ?? 'ok',
      // Still in progress, or cut short by the window's start or end.
      partial: endMs > nowMs || bucketMs < data.start_ms || endMs > data.end_ms,
    }
  })

  const totals = emptyAcc()
  for (const bucket of buckets) add(totals, bucket)
  return { buckets, ...totals, authRate: rate(totals.success, totals.failure) }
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
          current.errorCode = signal.errorCode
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
  auth: 3,
  pending: 4,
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

/** Each split value's share of the headline loss in its largest currency ("+N" for others). */
export function valueLosses(entries: ({ value: string } & ExplanationImpact)[]): Map<string, string> {
  const byValue = new Map<string, ExplanationImpact[]>()
  for (const entry of entries) {
    if (Math.round(entry.excess_failed_amount) <= 0) continue
    byValue.set(entry.value, [...(byValue.get(entry.value) ?? []), entry])
  }
  const losses = new Map<string, string>()
  for (const [value, costs] of byValue) {
    const sorted = [...costs].sort((a, b) => b.excess_failed_amount - a.excess_failed_amount)
    const lead = formatMoneyShort(sorted[0].excess_failed_amount, sorted[0].currency)
    losses.set(value, sorted.length > 1 ? `${lead} +${sorted.length - 1}` : lead)
  }
  return losses
}

/** How routing reacted to a failing connector, as one line. */
export function routingText(routing: RoutingReaction): string {
  const { connector, share_before: before, share_after: after } = routing
  if (routing.reacted_in_ms === null) {
    return `Routing kept sending ${pct(after)} of payments to ${connector} (usually ${pct(before)})`
  }
  const target = routing.moved_to ? `: ${pct(routing.moved_to_share)} went to ${routing.moved_to}` : ''
  return `Routing moved traffic off ${connector} within ${formatShortDuration(routing.reacted_in_ms)}${target} (${connector} had ${pct(before)}, then ${pct(after)})`
}
