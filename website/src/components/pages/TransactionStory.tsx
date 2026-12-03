import { useMemo, useState, type ReactNode } from 'react'
import { Link } from 'react-router-dom'
import useSWR from 'swr'
import { Bar, BarChart, CartesianGrid, Cell, ResponsiveContainer, Tooltip, XAxis, YAxis } from 'recharts'
import { ArrowUpRight, CheckCircle2 } from 'lucide-react'
import { fetcher } from '../../lib/api'
import { formatWindowLabel, type TimeWindow } from '../../lib/timeRange'
import {
  buildIncidents,
  buildSliceStory,
  DIMENSION_OPTIONS,
  groupEpisodes,
  displayValue,
  formatRate,
  SEVERITY_COLOR,
  SEVERITY_LABEL,
  SEVERITY_RANK,
  summarizeDimensionValues,
  worstSeverity,
  type BucketStory,
  type Episode,
  type Incident,
  type Severity,
  type SliceStory,
} from '../../lib/transactionStory'
import type { AnalyticsRangeValue, AnalyticsTransactionTimelineResponse, TimelineDimension } from '../../types/api'
import { Card, CardBody, CardHeader } from '../ui/Card'
import { SelectMenu } from '../ui/SelectMenu'
import { ErrorMessage } from '../ui/ErrorMessage'
import { Spinner } from '../ui/Spinner'

const MAX_STRIPS = 8
const MUTED = 'text-slate-500 dark:text-[#8a8a93]'
const STRONG = 'text-slate-950 dark:text-white'

/** Payment audit query params, for the dimensions the audit page can filter on. */
const AUDIT_PARAM: Partial<Record<TimelineDimension, string>> = {
  connector: 'gateway',
  payment_method_type: 'payment_method_type',
  payment_method: 'payment_method',
  card_network: 'card_network',
  currency: 'currency',
  auth_type: 'auth_type',
}

function timelineUrl(range: AnalyticsRangeValue, window: TimeWindow | undefined, dimension: TimelineDimension) {
  const params = new URLSearchParams({ range: range === 'custom' ? '1h' : range, dimension })
  if (window) {
    params.set('start_ms', String(window.start_ms))
    params.set('end_ms', String(window.end_ms))
  }
  return `/analytics/transaction-timeline?${params.toString()}`
}

function formatTick(ms: number, bucketMs: number, spanMs: number) {
  const date = new Date(ms)
  if (bucketMs >= 24 * 3600_000) return date.toLocaleDateString(undefined, { month: 'short', day: 'numeric' })
  if (spanMs > 26 * 3600_000) {
    return date.toLocaleString(undefined, { month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit', hour12: false })
  }
  return date.toLocaleTimeString(undefined, { hour: '2-digit', minute: '2-digit', hour12: false })
}

function formatSpan(startMs: number, endMs: number) {
  const start = new Date(startMs)
  const end = new Date(endMs)
  const sameDay = start.toDateString() === end.toDateString()
  const day = start.toLocaleDateString(undefined, { month: 'short', day: 'numeric' })
  const time = (date: Date) => date.toLocaleTimeString(undefined, { hour: '2-digit', minute: '2-digit', hour12: false })
  return sameDay ? `${day}, ${time(start)}–${time(end)}` : `${day}, ${time(start)} – ${end.toLocaleDateString(undefined, { month: 'short', day: 'numeric' })}, ${time(end)}`
}

function formatDuration(ms: number) {
  const minutes = Math.round(ms / 60_000)
  if (minutes < 60) return `${minutes} min`
  const hours = minutes / 60
  if (hours < 48) return `${Number.isInteger(hours) ? hours : hours.toFixed(1)} h`
  return `${Math.round(hours / 24)} days`
}

function SeverityDot({ severity, className = '' }: { severity: Severity; className?: string }) {
  return (
    <span
      aria-hidden
      className={`inline-block h-2.5 w-2.5 shrink-0 rounded-full ${className}`}
      style={{ backgroundColor: SEVERITY_COLOR[severity] }}
    />
  )
}

function SeverityPill({ severity }: { severity: Severity }) {
  return (
    <span
      className="inline-flex items-center gap-1.5 rounded-full px-2 py-0.5 text-[11px] font-semibold"
      style={{ backgroundColor: `${SEVERITY_COLOR[severity]}1f`, color: SEVERITY_COLOR[severity] }}
    >
      <SeverityDot severity={severity} className="!h-1.5 !w-1.5" />
      {SEVERITY_LABEL[severity]}
    </span>
  )
}

/** What happened in one bucket: shown on hover, only for buckets that aren't healthy. */
function BucketReason({ bucket }: { bucket: BucketStory }) {
  const [headline, ...others] = bucket.signals
  return (
    <div
      className="w-[320px] max-w-[85vw] rounded-2xl border border-slate-200 bg-white p-3.5 text-left shadow-[0_18px_50px_-20px_rgba(15,23,42,0.35)] dark:border-[#2a303a] dark:bg-[#161b24]"
      data-testid="story-tooltip"
    >
      <div className="flex items-center justify-between gap-2">
        <p className={`text-[11px] font-medium ${MUTED}`}>{formatSpan(bucket.bucketMs, bucket.endMs)}</p>
        <SeverityPill severity={bucket.severity} />
      </div>
      {headline ? (
        <>
          <p className={`mt-2 text-[14px] font-semibold leading-5 ${STRONG}`}>{headline.title}</p>
          {headline.detail ? <p className={`mt-1 text-[12px] leading-[17px] ${MUTED}`}>{headline.detail}</p> : null}
        </>
      ) : null}
      {others.length ? (
        <ul className="mt-2.5 space-y-1.5 border-t border-slate-100 pt-2.5 dark:border-[#232a35]">
          {others.slice(0, 3).map((signal) => (
            <li key={signal.key} className="flex gap-2 text-[12px] leading-[17px]">
              <SeverityDot severity={signal.severity} className="mt-[4px] !h-2 !w-2" />
              <span>
                <span className={`font-medium ${STRONG}`}>{signal.title}</span>
              </span>
            </li>
          ))}
        </ul>
      ) : null}
      <div className="mt-2.5 grid grid-cols-3 gap-2 rounded-xl bg-slate-50 px-2.5 py-2 dark:bg-[#11151d]">
        <Stat label="Payments" value={bucket.total.toLocaleString()} />
        <Stat label="Approved" value={formatRate(bucket.authRate)} />
        <Stat label="Failed" value={bucket.failure.toLocaleString()} />
      </div>
      {bucket.reasons.length ? (
        <div className="mt-2.5">
          <p className={`text-[11px] font-medium ${MUTED}`}>Top decline reasons</p>
          <ul className="mt-1 space-y-0.5">
            {bucket.reasons.map((reason) => (
              <li key={reason.reason} className="flex justify-between gap-3 text-[12px]">
                <span className={`truncate ${STRONG}`}>{reason.reason}</span>
                <span className={`tabular-nums ${MUTED}`}>{reason.count}</span>
              </li>
            ))}
          </ul>
        </div>
      ) : null}
      {bucket.connectors.length > 1 ? (
        <div className="mt-2.5">
          <p className={`text-[11px] font-medium ${MUTED}`}>By connector</p>
          <ul className="mt-1 space-y-0.5">
            {bucket.connectors.slice(0, 4).map((connector) => (
              <li key={connector.name} className="flex justify-between gap-3 text-[12px]">
                <span className={`truncate ${STRONG}`}>{connector.name}</span>
                <span className={`tabular-nums ${MUTED}`}>
                  {connector.total} · {formatRate(connector.authRate)}
                </span>
              </li>
            ))}
          </ul>
        </div>
      ) : null}
    </div>
  )
}

function Stat({ label, value }: { label: string; value: string }) {
  return (
    <div className="min-w-0">
      <p className={`truncate text-[10.5px] ${MUTED}`}>{label}</p>
      <p className={`text-[13px] font-semibold tabular-nums ${STRONG}`}>{value}</p>
    </div>
  )
}

function SeverityLegend() {
  const items: { severity: Severity; text: string }[] = [
    { severity: 'ok', text: 'Normal' },
    { severity: 'notice', text: 'Heads-up' },
    { severity: 'warning', text: 'Degraded' },
    { severity: 'critical', text: 'Critical' },
  ]
  return (
    <div className="flex flex-wrap items-center gap-x-4 gap-y-1">
      {items.map((item) => (
        <span key={item.severity} className={`inline-flex items-center gap-1.5 text-[12px] ${MUTED}`}>
          <span className="h-2.5 w-2.5 rounded-[3px]" style={{ backgroundColor: SEVERITY_COLOR[item.severity] }} />
          {item.text}
        </span>
      ))}
      <span className={`text-[12px] ${MUTED}`}>· Hover a coloured bar for details</span>
    </div>
  )
}

function VolumeChart({
  story,
  bucketMs,
  spanMs,
}: {
  story: SliceStory
  bucketMs: number
  spanMs: number
}) {
  const data = story.buckets.map((bucket) => ({ ...bucket, value: bucket.total }))
  return (
    <div className="h-[280px] w-full" data-testid="story-chart">
      <ResponsiveContainer width="100%" height="100%">
        <BarChart data={data} margin={{ top: 8, right: 8, bottom: 0, left: 8 }} barCategoryGap="22%">
          <CartesianGrid vertical={false} stroke="rgba(148, 163, 184, 0.22)" strokeDasharray="3 3" />
          <XAxis
            dataKey="bucketMs"
            tickFormatter={(value: number) => formatTick(value, bucketMs, spanMs)}
            tick={{ fontSize: 11, fill: '#94a3b8' }}
            tickLine={false}
            axisLine={false}
            minTickGap={28}
          />
          <YAxis
            allowDecimals={false}
            tick={{ fontSize: 11, fill: '#94a3b8' }}
            tickLine={false}
            axisLine={false}
            width={44}
            label={{ value: 'Payments', angle: -90, position: 'insideLeft', offset: -2, dy: 28, style: { fontSize: 11, fill: '#94a3b8' } }}
          />
          <Tooltip
            cursor={{ fill: 'rgba(148, 163, 184, 0.12)' }}
            wrapperStyle={{ outline: 'none', zIndex: 20 }}
            isAnimationActive={false}
            content={({ active, payload }) => {
              const bucket = payload?.[0]?.payload as BucketStory | undefined
              if (!active || !bucket || bucket.severity === 'ok') return null
              return <BucketReason bucket={bucket} />
            }}
          />
          <Bar dataKey="value" radius={[3, 3, 0, 0]} maxBarSize={22} isAnimationActive={false} minPointSize={3}>
            {data.map((bucket) => (
              <Cell
                key={bucket.bucketMs}
                fill={SEVERITY_COLOR[bucket.severity]}
                // An empty interval stays invisible unless it was flagged; minPointSize then draws a stub.
                fillOpacity={bucket.total === 0 && bucket.severity === 'ok' ? 0 : bucket.partial ? 0.55 : 1}
                data-severity={bucket.severity}
              />
            ))}
          </Bar>
        </BarChart>
      </ResponsiveContainer>
    </div>
  )
}

/** One row per dimension value: a status-page style strip of its buckets. */
function DimensionStrip({
  label,
  story,
  selected,
  onSelect,
}: {
  label: string
  story: SliceStory
  selected: boolean
  onSelect: () => void
}) {
  const [hovered, setHovered] = useState<number | null>(null)
  const peak = Math.max(1, ...story.buckets.map((bucket) => bucket.total))
  const severity = worstSeverity(story.buckets)
  const hoveredBucket = hovered === null ? null : story.buckets[hovered]
  const flagged = story.buckets.filter((bucket) => bucket.severity !== 'ok').length

  return (
    <div
      className={`rounded-2xl border px-4 py-3 transition ${selected ? 'border-[#3b82f6]/50 bg-[#3b82f6]/[0.04]' : 'border-transparent hover:bg-slate-50 dark:hover:bg-white/[0.02]'}`}
      data-testid="story-strip"
    >
      <div className="flex flex-wrap items-center justify-between gap-2">
        <button type="button" onClick={onSelect} className="flex min-w-0 items-center gap-2 text-left" title="Focus the chart on this value">
          <SeverityDot severity={severity} />
          <span className={`truncate text-[14px] font-semibold ${STRONG}`}>{label}</span>
          <span className={`text-[12px] ${MUTED}`}>{story.total.toLocaleString()} payments</span>
        </button>
        <div className="flex items-center gap-3 text-[12px]">
          {flagged ? (
            <span className={MUTED}>
              {flagged} flagged interval{flagged === 1 ? '' : 's'}
            </span>
          ) : null}
          <span className={`font-semibold tabular-nums ${STRONG}`}>{formatRate(story.authRate)} approved</span>
        </div>
      </div>
      <div className="relative mt-2" onMouseLeave={() => setHovered(null)}>
        <div className="flex h-9 items-end gap-[2px]">
          {story.buckets.map((bucket, index) => (
            <div
              key={bucket.bucketMs}
              onMouseEnter={() => setHovered(index)}
              className="flex h-full min-w-0 flex-1 items-end justify-center"
              data-severity={bucket.severity}
            >
              <div
                className={`w-full max-w-[22px] rounded-[3px] transition-opacity ${hovered !== null && hovered !== index ? 'opacity-60' : ''}`}
                style={{
                  height: bucket.total === 0 ? '3px' : `${Math.max(18, (bucket.total / peak) * 100)}%`,
                  backgroundColor: bucket.total === 0 && bucket.severity === 'ok' ? 'rgba(148,163,184,0.25)' : SEVERITY_COLOR[bucket.severity],
                  opacity: bucket.partial ? 0.55 : undefined,
                }}
              />
            </div>
          ))}
        </div>
        {hoveredBucket && hoveredBucket.severity !== 'ok' ? (
          <div
            className="pointer-events-none absolute bottom-full z-30 mb-2"
            style={{
              left: `${((hovered as number) + 0.5) / story.buckets.length * 100}%`,
              transform: `translateX(${(hovered as number) / story.buckets.length > 0.6 ? '-90%' : (hovered as number) / story.buckets.length < 0.25 ? '-10%' : '-50%'})`,
            }}
          >
            <BucketReason bucket={hoveredBucket} />
          </div>
        ) : null}
      </div>
    </div>
  )
}

/**
 * Where "View payments" goes for an incident, or null when the window holds nothing to show.
 * A traffic dip opens the interval before it too, so there is a normal stretch to compare against
 * (the dip itself may hold no payments at all).
 */
function auditLink(
  incident: Incident,
  dimension: TimelineDimension,
  focus: string | null,
  bucketMs: number,
): { href: string; label: string } | null {
  const isDip = incident.key === 'volume:drop'
  if (!isDip && incident.payments === 0) return null
  const params = new URLSearchParams({
    start_ms: String(isDip ? incident.startMs - bucketMs : incident.startMs),
    end_ms: String(incident.endMs),
  })
  let label = isDip ? 'View payments around the dip' : `View ${incident.payments.toLocaleString()} payments`
  if (incident.kind === 'auth' || incident.kind === 'connector' || incident.kind === 'segment') {
    params.set('outcome', 'failure')
    label = `View ${incident.payments.toLocaleString()} failed payment${incident.payments === 1 ? '' : 's'}`
  }
  if (incident.kind === 'api_errors') {
    if (incident.errorCode) params.set('error_code', incident.errorCode)
    label = `View ${incident.payments.toLocaleString()} rejected request${incident.payments === 1 ? '' : 's'}`
  }
  if (incident.connector) params.set('gateway', incident.connector)
  const param = AUDIT_PARAM[dimension]
  const value = incident.value ?? focus
  if (param && value !== null && value !== undefined && value !== '' && !(param === 'gateway' && incident.connector)) {
    params.set(param, value)
  }
  return { href: `/audit?${params.toString()}`, label }
}

function IncidentLinks({
  incident,
  dimension,
  focus,
  bucketMs,
  onHighlight,
}: {
  incident: Incident
  dimension: TimelineDimension
  focus: string | null
  bucketMs: number
  onHighlight: (value: string | null) => void
}) {
  const link = auditLink(incident, dimension, focus, bucketMs)
  return (
    <div className="mt-1 flex flex-wrap gap-3 text-[12px] font-medium">
      {link ? (
        <Link to={link.href} className="inline-flex items-center gap-0.5 text-[#2563eb] hover:underline dark:text-[#60a5fa]">
          {link.label} <ArrowUpRight className="h-3.5 w-3.5" />
        </Link>
      ) : null}
      {incident.value !== undefined && incident.value !== focus ? (
        <button type="button" onClick={() => onHighlight(incident.value ?? null)} className="text-[#2563eb] hover:underline dark:text-[#60a5fa]">
          Focus on {displayValue(incident.value)}
        </button>
      ) : null}
      {incident.connector !== undefined && dimension === 'connector' && incident.connector !== focus ? (
        <button type="button" onClick={() => onHighlight(incident.connector ?? null)} className="text-[#2563eb] hover:underline dark:text-[#60a5fa]">
          Focus on {incident.connector}
        </button>
      ) : null}
    </div>
  )
}

function IncidentFeed({
  episodes,
  dimension,
  focus,
  bucketMs,
  onHighlight,
}: {
  episodes: Episode[]
  dimension: TimelineDimension
  focus: string | null
  bucketMs: number
  onHighlight: (value: string | null) => void
}) {
  if (!episodes.length) {
    return (
      <div className="flex items-center gap-3 rounded-2xl border border-emerald-500/20 bg-emerald-500/[0.06] px-4 py-4">
        <CheckCircle2 className="h-5 w-5 text-emerald-500" />
        <div>
          <p className={`text-[14px] font-semibold ${STRONG}`}>Nothing unusual</p>
        </div>
      </div>
    )
  }
  return (
    <ol className="relative space-y-1 before:absolute before:bottom-3 before:left-[9px] before:top-3 before:w-px before:bg-slate-200 dark:before:bg-[#2a303a]">
      {episodes.map((episode) => (
        <li key={`${episode.primary.key}-${episode.startMs}`} className="relative flex gap-3 rounded-xl py-2 pl-0 pr-2" data-testid="story-incident">
          <span className="relative z-10 mt-1 flex h-[19px] w-[19px] shrink-0 items-center justify-center rounded-full bg-white dark:bg-[#11151d]">
            <SeverityDot severity={episode.severity} />
          </span>
          <div className="min-w-0 flex-1">
            <div className="flex flex-wrap items-center gap-x-2 gap-y-1">
              <span className={`text-[12px] font-medium tabular-nums ${MUTED}`}>{formatSpan(episode.primary.startMs, episode.primary.endMs)}</span>
              <span className={`text-[12px] ${MUTED}`}>· {formatDuration(episode.primary.endMs - episode.primary.startMs)}</span>
              <SeverityPill severity={episode.severity} />
            </div>
            <p className={`mt-0.5 text-[14px] font-semibold leading-5 ${STRONG}`}>{episode.primary.title}</p>
            {episode.primary.detail ? <p className={`text-[12.5px] leading-[18px] ${MUTED}`}>{episode.primary.detail}</p> : null}
            {episode.related.length ? (
              <ul className="mt-1.5 space-y-1">
                {episode.related.map((incident) => (
                  <li key={`${incident.key}-${incident.startMs}`} className="flex gap-2 text-[12.5px] leading-[18px]">
                    <SeverityDot severity={incident.severity} className="mt-[5px] !h-1.5 !w-1.5" />
                    <span>
                      <span className={`font-medium ${STRONG}`}>{incident.title}</span>
                      <span className={MUTED}> · {formatSpan(incident.startMs, incident.endMs).split(', ').pop()}</span>
                    </span>
                  </li>
                ))}
              </ul>
            ) : null}
            <IncidentLinks incident={episode.primary} dimension={dimension} focus={focus} bucketMs={bucketMs} onHighlight={onHighlight} />
          </div>
        </li>
      ))}
    </ol>
  )
}

function Headline({
  slice,
  episodes,
  windowLabel,
  subject,
}: {
  slice: SliceStory
  episodes: Episode[]
  windowLabel: string
  subject: string
}) {
  const counts = episodes.reduce<Record<Severity, number>>(
    (acc, episode) => ({ ...acc, [episode.severity]: acc[episode.severity] + 1 }),
    { ok: 0, notice: 0, warning: 0, critical: 0 },
  )
  const worst = [...episodes].sort(
    (a, b) => SEVERITY_RANK[b.severity] - SEVERITY_RANK[a.severity] || b.endMs - b.startMs - (a.endMs - a.startMs),
  )[0]
  const overall: Severity = worst?.severity ?? 'ok'

  const others = episodes.length - 1

  return (
    <div className="grid gap-4 lg:grid-cols-[minmax(0,1fr)_auto] lg:items-center">
      <div className="flex items-start gap-3">
        <span
          className="mt-0.5 flex h-9 w-9 shrink-0 items-center justify-center rounded-full"
          style={{ backgroundColor: `${SEVERITY_COLOR[overall]}22` }}
        >
          <SeverityDot severity={overall} className="!h-3.5 !w-3.5" />
        </span>
        <div className="min-w-0" data-testid="story-headline">
          <p className={`text-[12px] font-medium ${MUTED}`}>
            {subject} · {windowLabel}
          </p>
          {worst ? (
            <>
              <p className={`mt-0.5 text-[18px] font-semibold leading-6 ${STRONG}`}>{worst.primary.title}</p>
              <div className={`mt-1 flex flex-wrap items-center gap-2 text-[12.5px] ${MUTED}`}>
                <SeverityPill severity={worst.severity} />
                <span className="tabular-nums">{formatSpan(worst.primary.startMs, worst.primary.endMs)}</span>
                {others > 0 ? <span>· +{others} more below</span> : null}
              </div>
            </>
          ) : (
            <p className={`mt-0.5 text-[18px] font-semibold leading-6 ${STRONG}`}>
              {slice.total === 0 ? 'No payments yet' : 'All clear'}
            </p>
          )}
        </div>
      </div>
      <div className="grid grid-cols-4 gap-2 sm:gap-3">
        <HeadlineStat label="Payments" value={slice.total.toLocaleString()} />
        <HeadlineStat label="Approved" value={formatRate(slice.authRate)} />
        <HeadlineStat label="Failed" value={slice.failure.toLocaleString()} />
        <div className="min-w-[88px] rounded-2xl border border-slate-200 px-3 py-2 dark:border-[#2a303a]">
          <p className={`text-[11px] ${MUTED}`}>Incidents</p>
          <div className="mt-0.5 flex items-center gap-2 text-[15px] font-semibold tabular-nums">
            {(['critical', 'warning', 'notice'] as const).map((severity) => (
              <span key={severity} className="inline-flex items-center gap-1" title={SEVERITY_LABEL[severity]}>
                <SeverityDot severity={severity} className="!h-2 !w-2" />
                <span className={counts[severity] ? STRONG : MUTED}>{counts[severity]}</span>
              </span>
            ))}
          </div>
        </div>
      </div>
    </div>
  )
}

function HeadlineStat({ label, value }: { label: string; value: string }) {
  return (
    <div className="min-w-[80px] rounded-2xl border border-slate-200 px-3 py-2 dark:border-[#2a303a]">
      <p className={`text-[11px] ${MUTED}`}>{label}</p>
      <p className={`mt-0.5 text-[17px] font-semibold tabular-nums ${STRONG}`}>{value}</p>
    </div>
  )
}

export function TransactionStory({
  range,
  window,
  refreshToken,
}: {
  range: AnalyticsRangeValue
  window: TimeWindow | undefined
  refreshToken: number
}) {
  const [dimension, setDimension] = useState<TimelineDimension>('connector')
  const [focus, setFocus] = useState<string | null>(null)
  const key = window ? [timelineUrl(range, window, dimension), refreshToken] as const : null
  const timeline = useSWR<AnalyticsTransactionTimelineResponse>(key, ([url]: readonly [string, number]) => fetcher<AnalyticsTransactionTimelineResponse>(url), {
    keepPreviousData: true,
    revalidateOnFocus: false,
  })
  const data = timeline.data?.dimension === dimension ? timeline.data : undefined
  const dimensionMeta = DIMENSION_OPTIONS.find((option) => option.value === dimension) ?? DIMENSION_OPTIONS[0]

  const computed = useMemo(() => {
    if (!data) return null
    const now = Date.now()
    const values = summarizeDimensionValues(data)
    const focusValue = focus !== null && values.some((value) => value.value === focus) ? focus : null
    const allSlice = buildSliceStory(data, null, now)
    const slice = focusValue === null ? allSlice : buildSliceStory(data, focusValue, now)
    // Strips leave out merchant-wide signals (rejected API calls) that no single value owns.
    const strips = values
      .slice(0, MAX_STRIPS)
      .map((value) => ({ ...value, story: buildSliceStory(data, value.value, now, { merchantWide: false }) }))
    const episodes = groupEpisodes(buildIncidents(slice.buckets))
    return { values, focusValue, slice, allSeverity: worstSeverity(allSlice.buckets), strips, episodes }
  }, [data, dimension, focus])

  const subject = computed?.focusValue != null ? `${dimensionMeta.label}: ${displayValue(computed.focusValue)}` : 'All payments'
  const windowLabel = formatWindowLabel(range, range === 'custom' ? window : undefined)

  return (
    <div className="space-y-5" data-testid="transaction-story">
      <Card className="!rounded-2xl !overflow-visible">
        <CardHeader className="!py-4">
          <div className="flex flex-wrap items-start justify-between gap-3">
            <div>
              <h2 className={`text-[16px] font-semibold ${STRONG}`}>Transaction story</h2>
              <p className={`mt-0.5 text-[13px] ${MUTED}`}>
                Payments per interval, coloured by health.
              </p>
            </div>
            <div className="flex items-center gap-2">
              {timeline.isValidating && data ? <Spinner size={14} /> : null}
              <SelectMenu
                label="Split by"
                items={DIMENSION_OPTIONS.map((option) => ({ value: option.value, label: option.label }))}
                value={dimension}
                onSelect={(next) => {
                  setDimension(next)
                  setFocus(null)
                }}
              />
            </div>
          </div>
        </CardHeader>
        <CardBody className="space-y-5">
          <ErrorMessage error={timeline.error ? (timeline.error as Error).message || 'Could not load the transaction timeline' : null} />
          {!computed ? (
            <div className={`flex h-[320px] items-center justify-center gap-2 text-[13px] ${MUTED}`}>
              <Spinner size={16} /> Loading the story…
            </div>
          ) : (
            <>
              <Headline slice={computed.slice} episodes={computed.episodes} windowLabel={windowLabel} subject={subject} />

              <div className="flex flex-wrap items-center gap-1.5" role="tablist" aria-label={`Focus on a ${dimensionMeta.noun}`}>
                <FocusChip active={computed.focusValue === null} onClick={() => setFocus(null)} severity={computed.allSeverity}>
                  All payments
                </FocusChip>
                {computed.strips.map((strip) => (
                  <FocusChip
                    key={strip.value}
                    active={computed.focusValue === strip.value}
                    onClick={() => setFocus(strip.value)}
                    severity={worstSeverity(strip.story.buckets)}
                  >
                    {displayValue(strip.value)}
                    <span className={`ml-1.5 tabular-nums ${MUTED}`}>{formatRate(strip.authRate)}</span>
                  </FocusChip>
                ))}
              </div>

              {computed.slice.total === 0 ? (
                <div className={`flex h-[240px] items-center justify-center rounded-2xl border border-dashed border-slate-200 text-[13px] dark:border-[#2a303a] ${MUTED}`}>
                  No payments in this window yet.
                </div>
              ) : (
                <VolumeChart
                  story={computed.slice}
                  bucketMs={data!.bucket_ms}
                  spanMs={data!.end_ms - data!.start_ms}
                />
              )}
              <SeverityLegend />
            </>
          )}
        </CardBody>
      </Card>

      {computed && computed.slice.total > 0 ? (
        <div className="grid gap-5 xl:grid-cols-[minmax(0,1.35fr)_minmax(0,1fr)]">
          <Card className="!rounded-2xl !overflow-visible">
            <CardHeader className="!py-4">
              <h3 className={`text-[15px] font-semibold ${STRONG}`}>By {dimensionMeta.noun}</h3>
              <p className={`mt-0.5 text-[13px] ${MUTED}`}>
                Click a name to focus the chart.
              </p>
            </CardHeader>
            <CardBody className="!px-3 space-y-1">
              {computed.strips.map((strip) => (
                <DimensionStrip
                  key={strip.value}
                  label={displayValue(strip.value)}
                  story={strip.story}
                  selected={computed.focusValue === strip.value}
                  onSelect={() => setFocus(computed.focusValue === strip.value ? null : strip.value)}
                />
              ))}
              {computed.values.length > MAX_STRIPS ? (
                <p className={`px-4 pt-1 text-[12px] ${MUTED}`}>
                  Showing the {MAX_STRIPS} busiest of {computed.values.length} values.
                </p>
              ) : null}
            </CardBody>
          </Card>

          <Card className="!rounded-2xl">
            <CardHeader className="!py-4">
              <h3 className={`text-[15px] font-semibold ${STRONG}`}>What happened</h3>
              <p className={`mt-0.5 text-[13px] ${MUTED}`}>
                Newest first.
              </p>
            </CardHeader>
            <CardBody className="max-h-[560px] overflow-y-auto">
              <IncidentFeed
                episodes={computed.episodes}
                dimension={dimension}
                bucketMs={data!.bucket_ms}
                focus={computed.focusValue}
                onHighlight={(value) => setFocus(value)}
              />
            </CardBody>
          </Card>
        </div>
      ) : null}
    </div>
  )
}

function FocusChip({
  active,
  onClick,
  severity,
  children,
}: {
  active: boolean
  onClick: () => void
  severity: Severity
  children: ReactNode
}) {
  return (
    <button
      type="button"
      role="tab"
      aria-selected={active}
      onClick={onClick}
      className={`inline-flex items-center gap-1.5 rounded-full border px-3 py-1 text-[12.5px] font-medium transition ${
        active
          ? 'border-slate-900 bg-slate-900 text-white dark:border-[#3b82f6]/60 dark:bg-[#3b82f6]/20 dark:text-white'
          : 'border-slate-200 bg-white text-slate-700 hover:border-slate-300 dark:border-[#2a303a] dark:bg-transparent dark:text-slate-200'
      }`}
    >
      <SeverityDot severity={severity} className="!h-2 !w-2" />
      {children}
    </button>
  )
}
