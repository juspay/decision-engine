import { useState } from 'react'
import { RoutingAlgorithm, EuclidAlgorithmData, EuclidCondition, EuclidStatement } from '../../../types/api'
import { toLabel, formatOp } from '../../../features/routing/euclid/state'
import { gatewayLabel, normalizeRuleOutput } from '../../../features/routing/euclid/summarize'

export function RuleBreakdown({ algo }: { algo: RoutingAlgorithm }) {
  const algorithm = algo.algorithm_data || algo.algorithm
  const data = algorithm?.data as EuclidAlgorithmData | undefined
  const defaultSel = data?.default_selection || data?.defaultSelection

  return (
    <div className="space-y-2.5">
      {(data?.rules ?? []).map((rule, i) => {
        const {
          priorityGateways, volumeSplits, volumeSplitPriorityEntries,
          isVolumeSplit, isVolumeSplitPriority,
        } = normalizeRuleOutput(rule)

        return (
          <div key={i} className="overflow-hidden rounded-xl border border-slate-200 dark:border-[#1e2330] bg-white dark:bg-[#0d1018]">
            <div className="flex items-center justify-between gap-2 border-b border-slate-100 dark:border-[#1e2330] bg-slate-50 dark:bg-[#10131c] px-3 py-1.5">
              <span className="text-[11px] font-semibold uppercase tracking-wide text-slate-500 dark:text-[#78849a] leading-4">
                {rule.name || `Rule ${i + 1}`}
              </span>
              {rule.routing_type && (
                <span className={`text-[11px] font-semibold px-1.5 py-0.5 rounded-full ${
                  rule.routing_type === 'volume_split_priority'
                    ? 'bg-purple-100 dark:bg-purple-900/30 text-purple-600 dark:text-purple-400'
                    : rule.routing_type === 'volume_split'
                    ? 'bg-emerald-100 dark:bg-emerald-900/30 text-emerald-700 dark:text-emerald-400'
                    : 'bg-brand-100 dark:bg-brand-900/30 text-brand-600 dark:text-brand-400'
                } leading-4`}>
                  {rule.routing_type === 'volume_split_priority' ? 'Split + Priority'
                    : rule.routing_type === 'volume_split' ? 'Volume Split'
                    : 'Priority'}
                </span>
              )}
            </div>
            <div className="space-y-1.5 px-3 py-2.5">
              {(rule.statements ?? []).map((statement, gi) => (
                <div key={gi}>
                  {gi > 0 && (
                    <div className="flex items-center gap-2 my-1.5">
                      <span className="h-px flex-1 bg-slate-200 dark:bg-[#1e2330]" />
                      <span className="text-[11px] font-bold text-sky-700 leading-4">OR</span>
                      <span className="h-px flex-1 bg-slate-200 dark:bg-[#1e2330]" />
                    </div>
                  )}
                  <StatementView statement={statement} />
                </div>
              ))}
              <div className="flex items-start gap-2 pt-0.5 text-xs">
                <span className="w-7 shrink-0 text-right text-[11px] font-bold text-brand-600 select-none leading-4">→</span>
                <div className="flex flex-wrap gap-1">
                  {isVolumeSplitPriority
                    ? volumeSplitPriorityEntries.map((e, j) => (
                        <span key={j} className="rounded-full bg-purple-50 dark:bg-purple-900/20 px-2 py-0.5 text-[11px] font-medium text-purple-700 dark:text-purple-300 leading-4">
                          {e.split}%: {e.output.map(gatewayLabel).join(', ')}
                        </span>
                      ))
                    : isVolumeSplit
                    ? volumeSplits.map((s, j) => (
                        <span key={j} className="rounded-full bg-emerald-50 dark:bg-emerald-900/20 px-2 py-0.5 text-[11px] font-medium text-emerald-700 dark:text-emerald-300 leading-4">
                          {gatewayLabel(s.output)} {s.split}%
                        </span>
                      ))
                    : priorityGateways.map((g, j) => (
                        <span key={j} className="rounded-full bg-brand-50 dark:bg-brand-900/20 px-2 py-0.5 text-[11px] font-medium text-brand-700 dark:text-brand-300 leading-4">
                          {j + 1}. {gatewayLabel(g)}
                        </span>
                      ))
                  }
                  {!isVolumeSplitPriority && !isVolumeSplit && priorityGateways.length === 0 && (
                    <span className="text-slate-500 italic">No output configured</span>
                  )}
                </div>
              </div>
            </div>
          </div>
        )
      })}

      {(() => {
        const defRaw = defaultSel as Record<string, unknown> | undefined
        const defGateways = (Array.isArray(defRaw?.priority) ? defRaw!.priority : Array.isArray(defRaw?.data) ? defRaw!.data : []) as { gateway_name: string; gateway_id?: string | null }[]
        // An empty default_selection is accepted by the API but leaves unmatched payments with a
        // blank gateway (interpreter.rs evaluates Priority([]) to a default-constructed connector),
        // so call it out rather than rendering nothing.
        return defGateways.length > 0 ? (
          <div className="flex items-center gap-2 px-1 text-xs">
            <span className="text-slate-500 dark:text-[#78849a]">Default:</span>
            <div className="flex flex-wrap gap-1">
              {defGateways.map((g, i) => (
                <span key={i} className="rounded-full bg-slate-100 dark:bg-[#1a1f2a] px-2 py-0.5 text-[11px] font-medium text-slate-600 dark:text-[#8090a8] leading-4">
                  {gatewayLabel(g)}
                </span>
              ))}
            </div>
          </div>
        ) : (
          <div className="flex items-center gap-2 px-1 text-xs">
            <span className="text-slate-500 dark:text-[#78849a]">Default:</span>
            <span className="font-medium text-amber-700 dark:text-amber-400">
              Not set — unmatched payments have no connector
            </span>
          </div>
        )
      })()}

      {(!data?.rules || data.rules.length === 0) && (
        <p className="text-xs text-slate-500 italic">No rules configured.</p>
      )}
    </div>
  )
}

/** Values of a list shown before the rest are counted, so a 500-BIN rule stays a few lines. */
const MAX_CHIP_VALUES = 12

/**
 * A condition's value as text. A list is capped and counted rather than printed whole: String()
 * on a 500-BIN array gives one comma run with nowhere to wrap, which stretches the row sideways.
 */
/** A list condition's values, already labelled; null when the value is not a list. */
function listValues(value: EuclidCondition['value']): string[] | null {
  const raw = value?.value
  if (value?.type === 'metadata_variant') return null
  return Array.isArray(raw) ? (raw as unknown[]).map((v) => toLabel(String(v))) : null
}

function valueText(value: EuclidCondition['value']): string {
  const raw = value?.value
  if (value?.type === 'metadata_variant' && raw && typeof raw === 'object') {
    const meta = raw as { key?: string; value?: string }
    return `{ "${meta.key ?? ''}" : "${meta.value ?? ''}" }`
  }
  const list: unknown[] | null = Array.isArray(raw) ? (raw as unknown[]) : null
  if (list) {
    const shown = list.slice(0, MAX_CHIP_VALUES).map((v) => toLabel(String(v))).join(', ')
    const hidden = list.length - MAX_CHIP_VALUES
    return hidden > 0 ? `${shown} +${hidden} more` : shown
  }
  return toLabel(String(raw ?? ''))
}

/** One condition chip: `Payment Method = Card`, preceded by the operator that joins it. */
function ConditionChip({ cond, op }: { cond: EuclidCondition; op: string }) {
  const [expanded, setExpanded] = useState(false)
  const values = listValues(cond.value)
  const hidden = values ? values.length - MAX_CHIP_VALUES : 0

  return (
    <span className="inline-flex max-w-full items-start gap-1.5 text-xs">
      <span className="mt-1 shrink-0 select-none text-[11px] font-bold text-slate-500 dark:text-[#78849a] leading-4">
        {op}
      </span>
      <span className="min-w-0 rounded-md bg-slate-100 px-2 py-1 break-words whitespace-normal text-slate-700 dark:bg-[#1a1f2a] dark:text-[#c8d0de]">
        {toLabel(String(cond.lhs ?? ''))}{' '}
        <span className="font-mono text-slate-500 dark:text-[#78849a]">{formatOp(String(cond.comparison ?? ''))}</span>{' '}
        <span className="font-medium">
          {values && hidden > 0 ? (
            <>
              {(expanded ? values : values.slice(0, MAX_CHIP_VALUES)).join(', ')}{' '}
              <button
                type="button"
                onClick={() => setExpanded(!expanded)}
                className="font-normal text-brand-500 underline-offset-2 hover:underline"
              >
                {expanded ? 'Show fewer' : `+${hidden} more`}
              </button>
            </>
          ) : (
            valueText(cond.value)
          )}
        </span>
      </span>
    </span>
  )
}

/**
 * A statement, drawn the way the interpreter reads it: the `condition` list is joined with AND,
 * and when `nested` is present at least one nested branch must also match. Flattening the branches
 * into the same list would turn `A and B and ((C and D) or E)` into `A and B and C and D or E`,
 * which is a different rule.
 */
function StatementView({ statement }: { statement: EuclidStatement }) {
  const conditions = statement.condition ?? []
  const nested = statement.nested ?? []

  return (
    <div className="overflow-hidden rounded-lg border border-slate-200 dark:border-[#1e2330]">
      <div className="flex flex-wrap items-center gap-x-2 gap-y-1.5 px-2 py-2">
        {conditions.map((cond, ci) => (
          <ConditionChip key={ci} cond={cond} op={ci === 0 ? 'IF' : 'AND'} />
        ))}
      </div>

      {nested.length > 0 && (
        <div className="border-t border-slate-100 px-2 py-2 dark:border-[#1e2330]">
          <p className="mb-1.5 text-[11px] font-semibold uppercase tracking-widest text-slate-500 dark:text-[#78849a] leading-4">
            {conditions.length > 0 ? 'and any of' : 'any of'}
          </p>
          <div className="space-y-1.5">
            {nested.map((branch, ni) => (
              <div key={ni}>
                {ni > 0 && <p className="mb-1 text-[11px] font-bold text-sky-700 leading-4">OR</p>}
                <div className="border-l-2 border-sky-200 pl-2 dark:border-sky-800">
                  <StatementView statement={branch} />
                </div>
              </div>
            ))}
          </div>
        </div>
      )}
    </div>
  )
}
