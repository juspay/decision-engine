import { useState } from 'react'
import { X } from 'lucide-react'

/** Values past this many are hidden behind a toggle, so a 500-value list stays a few lines tall. */
const COLLAPSED_LIMIT = 8

/**
 * Free-text list of values for a list-type routing key, where the choices are the merchant's own
 * data rather than a fixed vocabulary, so `SearchableSelect` has nothing to offer.
 */
export function ValueListInput({
  values,
  onChange,
  placeholder = 'Add values…',
  dataCy,
}: {
  values: string[]
  onChange: (values: string[]) => void
  placeholder?: string
  dataCy?: string
}) {
  const [draft, setDraft] = useState('')
  const [expanded, setExpanded] = useState(false)

  function commit(raw: string) {
    // Typing or pasting a comma-separated run adds each value, which is how most lists arrive.
    const added = raw
      .split(',')
      .map((value) => value.trim())
      .filter(Boolean)
      .filter((value) => !values.includes(value))
    if (added.length > 0) onChange([...values, ...added])
    setDraft('')
  }

  const shown = expanded ? values : values.slice(0, COLLAPSED_LIMIT)
  const hidden = values.length - shown.length

  return (
    <div
      data-cy={dataCy}
      className="flex w-full flex-wrap items-center gap-1.5 rounded-lg border border-slate-200 bg-transparent px-2 py-1.5 dark:border-[#222226]"
    >
      {shown.map((value) => (
        <span
          key={value}
          className="inline-flex items-center gap-1 rounded bg-slate-100 px-1.5 py-0.5 font-mono text-xs dark:bg-[#1c1c24]"
        >
          {value}
          <button
            type="button"
            onClick={() => onChange(values.filter((v) => v !== value))}
            aria-label={`Remove ${value}`}
            className="text-slate-400 transition-colors hover:text-red-600"
          >
            <X size={11} />
          </button>
        </span>
      ))}

      {hidden > 0 && (
        <button
          type="button"
          onClick={() => setExpanded(true)}
          className="rounded px-1.5 py-0.5 text-xs text-slate-500 hover:text-brand-500 dark:text-slate-400"
        >
          +{hidden} more
        </button>
      )}
      {expanded && values.length > COLLAPSED_LIMIT && (
        <button
          type="button"
          onClick={() => setExpanded(false)}
          className="rounded px-1.5 py-0.5 text-xs text-slate-500 hover:text-brand-500 dark:text-slate-400"
        >
          Show fewer
        </button>
      )}

      <input
        type="text"
        value={draft}
        onChange={(e) => setDraft(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === 'Enter' || e.key === ',') {
            e.preventDefault()
            commit(draft)
          } else if (e.key === 'Backspace' && !draft && values.length > 0) {
            onChange(values.slice(0, -1))
          }
        }}
        onBlur={() => commit(draft)}
        placeholder={values.length > 0 ? '' : placeholder}
        aria-label="Add a value"
        className="min-w-[6rem] flex-1 bg-transparent px-1 py-0.5 text-sm focus:outline-none"
      />

      {values.length > 0 && (
        <button
          type="button"
          onClick={() => onChange([])}
          className="shrink-0 px-1 text-xs text-slate-500 transition-colors hover:text-red-600 dark:text-slate-400"
        >
          Clear
        </button>
      )}
    </div>
  )
}
