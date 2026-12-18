import { useRef, useState, type ClipboardEvent } from 'react'
import { X, Upload, FileDown } from 'lucide-react'
import {
  parseValueList,
  summarizeValueList,
  type ParsedValueList,
  type ValueListRules,
} from '../../../features/routing/euclid/valueList'

/** Values past this many are hidden behind a toggle, so a 500-value list stays a few lines tall. */
const COLLAPSED_LIMIT = 8

/** A list holds at most 10,000 short values, so a file this large is not one. */
const MAX_FILE_BYTES = 2 * 1024 * 1024

/** Invalid values named individually in the confirmation before the rest are counted. */
const MAX_SHOWN_REJECTIONS = 5

/** What separates values in pasted text, matching the parser's own cells. */
const SEPARATOR = /[\r\n,;\t]/

/** Digits the examples are cut from, long enough for any width a key asks for. */
const EXAMPLE_SEEDS = ['424242424242', '525252525252', '626262626262']

/** Examples of the width the key accepts, so the hint and the sample never show a value it rejects. */
function exampleValues(rules: ValueListRules): string[] {
  const width = rules.exact_length ?? rules.min_length ?? rules.max_length
  if (width == null) return []
  return EXAMPLE_SEEDS.map((seed) => seed.slice(0, width))
}

/**
 * Free-text list of values for a list-type routing key, where the choices are the merchant's own
 * data rather than a fixed vocabulary, so `SearchableSelect` has nothing to offer.
 *
 * A list can be typed, pasted or uploaded as a CSV. An upload is read in the browser and parsed
 * into the values below; the file itself is never sent anywhere or kept.
 */
export function ValueListInput({
  values,
  onChange,
  rules = {},
  placeholder,
  keyName,
  dataCy,
}: {
  values: string[]
  onChange: (values: string[]) => void
  rules?: ValueListRules
  placeholder?: string
  keyName?: string
  dataCy?: string
}) {
  const [draft, setDraft] = useState('')
  const [expanded, setExpanded] = useState(false)
  const [pending, setPending] = useState<ParsedValueList | null>(null)
  const [error, setError] = useState<string | null>(null)
  const fileRef = useRef<HTMLInputElement>(null)
  const inputRef = useRef<HTMLInputElement>(null)
  const examples = exampleValues(rules)
  const header = keyName || 'values'
  // An empty field says nothing about the shape wanted, so show the key's own examples.
  const hint = placeholder ?? (examples.length > 0 ? `e.g. ${examples.slice(0, 2).join(', ')}` : 'Add values…')

  /** Built here rather than shipped as a file, so a sample always matches the key's constraints. */
  function downloadSample() {
    const url = URL.createObjectURL(
      new Blob([[header, ...examples].join('\n') + '\n'], { type: 'text/csv' })
    )
    const link = document.createElement('a')
    link.href = url
    link.download = `${header}-sample.csv`
    link.click()
    URL.revokeObjectURL(url)
  }

  /**
   * Typing is the last way a value can arrive, so it is checked like the others: the API rejects a
   * list the key would not accept, and a chip that looks accepted until the rule is saved is worse
   * than being told here.
   */
  function commit(raw: string) {
    if (!raw.trim()) {
      setDraft('')
      return
    }

    const parsed = parseValueList(raw, rules, values)
    if (parsed.valid.length > 0) onChange([...values, ...parsed.valid])

    // What the key rejects stays in the field with its reason, to be corrected rather than retyped.
    const rejected = parsed.rejected
    setDraft(rejected.map((item) => item.value).join(','))
    if (rejected.length > 0) {
      setError(`${rejected[0].value || '(empty)'} — ${rejected[0].reason}`)
    } else if (parsed.valid.length === 0 && parsed.duplicates > 0) {
      setError('Already in the list.')
    } else {
      setError(null)
    }
  }

  /**
   * A pasted list is already complete, so it takes effect where it lands rather than waiting for
   * the field to lose focus. Anything the key would reject still goes through the confirmation an
   * upload gets, so a bad value is never added quietly.
   */
  function handlePaste(event: ClipboardEvent<HTMLInputElement>) {
    const text = event.clipboardData.getData('text')
    if (!SEPARATOR.test(text)) return

    event.preventDefault()
    const parsed = parseValueList(draft ? `${draft},${text}` : text, rules, values)
    setDraft('')

    if (parsed.rejected.length > 0 || parsed.truncated || parsed.valid.length === 0) {
      setPending(parsed)
      return
    }
    onChange([...values, ...parsed.valid])
  }

  /**
   * Takes a value back into the field to be corrected in place. A complete value already typed is
   * committed in the same update rather than lost; an unfinished one gives way to the click.
   */
  function editValue(value: string) {
    const typed = draft.trim() ? parseValueList(draft, rules, values).valid : []
    onChange([...values.filter((v) => v !== value), ...typed])
    setDraft(value)
    setError(null)
    inputRef.current?.focus()
  }

  /** Nothing is added until the counts have been shown and confirmed. */
  function review(text: string) {
    setError(null)
    const result = parseValueList(text, rules, values)
    if (result.total === 0) {
      setError('No values found in that list.')
      return
    }
    setPending(result)
  }

  async function handleFile(e: React.ChangeEvent<HTMLInputElement>) {
    const file = e.target.files?.[0]
    // Cleared so the same file can be picked again after a cancel.
    e.target.value = ''
    if (!file) return
    if (file.size > MAX_FILE_BYTES) {
      setError('That file is too large to be a value list.')
      return
    }
    try {
      review(await file.text())
    } catch {
      setError('That file could not be read.')
    }
  }

  function applyPending() {
    if (pending) onChange([...values, ...pending.valid])
    dismissPending()
  }

  function dismissPending() {
    setPending(null)
  }

  const shown = expanded ? values : values.slice(0, COLLAPSED_LIMIT)
  const hidden = values.length - shown.length

  return (
    <div data-cy={dataCy} className="flex w-full flex-col gap-1.5">
      <div className="flex min-h-[2.375rem] w-full flex-wrap items-center gap-1.5 rounded-lg border border-slate-200 bg-transparent px-3 py-1.5 dark:border-[#222226]">
        {shown.map((value) => (
          <span
            key={value}
            className="inline-flex items-center gap-1 rounded bg-slate-100 px-1.5 py-0.5 font-mono text-xs dark:bg-[#1c1c24]"
          >
            <button
              type="button"
              onClick={() => editValue(value)}
              aria-label={`Edit ${value}`}
              className="cursor-text transition-colors hover:text-brand-500"
            >
              {value}
            </button>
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
          ref={inputRef}
          onChange={(e) => {
            const next = e.target.value
            setDraft(next)
            setError(null)
            // Typed to the exact width the key wants, the value is complete as it stands.
            if (rules.exact_length != null && next.length === rules.exact_length && !SEPARATOR.test(next)) {
              commit(next)
            }
          }}
          onKeyDown={(e) => {
            if (e.key === 'Enter' || e.key === ',') {
              e.preventDefault()
              commit(draft)
            } else if (e.key === 'Backspace' && !draft && values.length > 0) {
              e.preventDefault()
              const last = values[values.length - 1]
              onChange(values.slice(0, -1))
              setDraft(last.slice(0, -1))
            }
          }}
          onPaste={handlePaste}
          onBlur={() => commit(draft)}
          placeholder={values.length > 0 ? '' : hint}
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

      <div className="flex items-center gap-3 text-xs">
        <button
          type="button"
          onClick={() => fileRef.current?.click()}
          data-cy="value-list-upload"
          className="inline-flex items-center gap-1 text-slate-500 transition-colors hover:text-brand-500 dark:text-slate-400"
        >
          <Upload size={12} /> Upload CSV
        </button>
        {examples.length > 0 && (
          <button
            type="button"
            onClick={downloadSample}
            data-cy="value-list-sample"
            className="inline-flex items-center gap-1 text-slate-500 transition-colors hover:text-brand-500 dark:text-slate-400"
          >
            <FileDown size={12} /> Sample CSV
          </button>
        )}
        {values.length > 0 && (
          <span className="ml-auto text-slate-400">
            {values.length} value{values.length === 1 ? '' : 's'}
          </span>
        )}
        <input
          ref={fileRef}
          type="file"
          accept=".csv,.txt,text/csv,text/plain"
          onChange={handleFile}
          className="hidden"
        />
      </div>

      {error && <p className="text-xs text-red-600">{error}</p>}

      {pending && (
        <div
          data-cy="value-list-confirm"
          className="flex flex-col gap-1.5 rounded-lg border border-slate-200 px-2 py-2 text-xs dark:border-[#222226]"
        >
          <p className="font-medium">{summarizeValueList(pending)}</p>

          {pending.rejected.length > 0 && (
            <ul className="flex flex-col gap-0.5 text-slate-500 dark:text-slate-400">
              {pending.rejected.slice(0, MAX_SHOWN_REJECTIONS).map((item, index) => (
                <li key={`${item.value}-${index}`}>
                  <span className="font-mono">{item.value || '(empty)'}</span> — {item.reason}
                </li>
              ))}
              {pending.rejected.length > MAX_SHOWN_REJECTIONS && (
                <li>and {pending.rejected.length - MAX_SHOWN_REJECTIONS} more</li>
              )}
            </ul>
          )}

          <div className="flex items-center gap-2">
            <button
              type="button"
              onClick={applyPending}
              disabled={pending.valid.length === 0}
              className="rounded-lg border border-slate-200 px-2 py-1 transition-colors hover:border-brand-500 disabled:cursor-not-allowed disabled:opacity-50 dark:border-[#222226]"
            >
              Add {pending.valid.length} value{pending.valid.length === 1 ? '' : 's'}
            </button>
            <button
              type="button"
              onClick={dismissPending}
              className="px-1 text-slate-500 hover:text-slate-700 dark:text-slate-400"
            >
              Cancel
            </button>
          </div>
        </div>
      )}
    </div>
  )
}
