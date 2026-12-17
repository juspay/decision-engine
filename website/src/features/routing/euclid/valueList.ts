/**
 * Parsing a pasted or uploaded list of values for a list-type routing key.
 *
 * A merchant's BIN list arrives as a CSV export or a pasted column, so this accepts both and is
 * deliberately forgiving about shape: any mix of newlines, commas, semicolons and tabs separates
 * values, and quotes, stray whitespace and a spreadsheet's byte-order mark are stripped.
 *
 * It is a pure function so the upload UI stays thin and the rules can be checked on their own.
 * Values are matched exactly — a BIN is the literal string the payment carries, not a prefix or a
 * range, so no element is expanded here.
 */

/**
 * The selected key's own constraints, as `RoutingKeyConfig` carries them. An unset constraint
 * arrives from the API as `null` rather than absent, so every check below treats both as no
 * constraint — a `null` read as a number would reject every value.
 */
export interface ValueListRules {
  min_length?: number | null
  max_length?: number | null
  exact_length?: number | null
  regex?: string | null
}

export interface RejectedValue {
  value: string
  reason: string
}

export interface ParsedValueList {
  /** New, valid values, first-seen order kept, ready to append to the condition. */
  valid: string[]
  /** Values dropped for repeating one already in the list or an earlier row. */
  duplicates: number
  /** Values that fail the key's own rules, each with the reason to show. */
  rejected: RejectedValue[]
  /** Values read from the input, before any were dropped. */
  total: number
  /** Whether the list hit `MAX_LIST_VALUES` and the remaining values were dropped. */
  truncated: boolean
}

/** Mirrors MAX_LIST_VALUES in src/euclid/utils.rs; the server rejects a longer list outright. */
export const MAX_LIST_VALUES = 10_000

/** A first cell like `bin` or `Card BIN` is a spreadsheet header rather than a value. */
const HEADER_LIKE = /^[A-Za-z][A-Za-z0-9 _-]*$/

function tokenize(text: string): string[] {
  return text
    .replace(/^﻿/, '')
    .split(/[\r\n,;\t]+/)
    .map((cell) => cell.trim().replace(/^["']|["']$/g, '').trim())
    .filter(Boolean)
}

/** The reason a value fails, phrased for the person who pasted it. */
function rejectionReason(value: string, rules: ValueListRules): string | null {
  const { exact_length: exact, min_length: min, max_length: max, regex } = rules

  if (exact != null && value.length !== exact) {
    return `expected ${exact} characters, got ${value.length}`
  }
  if (min != null && value.length < min) {
    return `expected at least ${min} characters, got ${value.length}`
  }
  if (max != null && value.length > max) {
    return `expected at most ${max} characters, got ${value.length}`
  }
  if (regex) {
    // A malformed pattern is the key's problem, not the pasted value's, so it rejects nothing.
    try {
      if (!new RegExp(regex).test(value)) return 'unexpected format'
    } catch {
      return null
    }
  }
  return null
}

/**
 * Splits `text` into values, checks each against `rules`, and reports what was dropped.
 * `existing` is the condition's current values, so a re-upload does not duplicate them.
 */
export function parseValueList(
  text: string,
  rules: ValueListRules = {},
  existing: string[] = []
): ParsedValueList {
  const cells = tokenize(text)

  // A header only counts as one when it fails the key's rules; a valid first value is never a name.
  if (
    cells.length > 1 &&
    HEADER_LIKE.test(cells[0]) &&
    rejectionReason(cells[0], rules) !== null
  ) {
    cells.shift()
  }

  const seen = new Set(existing)
  const valid: string[] = []
  const rejected: RejectedValue[] = []
  let duplicates = 0
  let truncated = false

  for (const value of cells) {
    if (seen.has(value)) {
      duplicates += 1
      continue
    }
    const reason = rejectionReason(value, rules)
    if (reason !== null) {
      rejected.push({ value, reason })
      continue
    }
    if (existing.length + valid.length >= MAX_LIST_VALUES) {
      truncated = true
      break
    }
    seen.add(value)
    valid.push(value)
  }

  return { valid, duplicates, rejected, total: cells.length, truncated }
}

/** One line summarising a parse, for the confirmation step before the values are added. */
export function summarizeValueList(result: ParsedValueList): string {
  const parts = [`${result.valid.length} value${result.valid.length === 1 ? '' : 's'} to add`]
  if (result.duplicates > 0) parts.push(`${result.duplicates} duplicate`)
  if (result.rejected.length > 0) parts.push(`${result.rejected.length} invalid`)
  if (result.truncated) parts.push(`list capped at ${MAX_LIST_VALUES}`)
  return parts.join(' · ')
}
