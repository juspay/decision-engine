import { test, expect } from '@playwright/test'
import {
  parseValueList,
  summarizeValueList,
  MAX_LIST_VALUES,
} from '../../website/src/features/routing/euclid/valueList'

/**
 * The parser behind the dashboard's CSV upload for list-type routing keys. Pure logic, so it runs
 * without a server or a browser; the upload that uses it is covered in tests/e2e.
 */

/**
 * The constraints config/development.toml declares for card_bins, in the shape the API sends them:
 * constraints the key does not set come back as null, not absent.
 */
const BIN = {
  exact_length: 6,
  regex: '^[0-9]{6}$',
  min_length: null,
  max_length: null,
}

test.describe('value list parsing', () => {
  test('reads a plain column', () => {
    expect(parseValueList('424242\n555555\n401288', BIN).valid).toEqual([
      '424242',
      '555555',
      '401288',
    ])
  })

  test('survives what a spreadsheet exports', () => {
    // A BOM, CRLF line endings and quoted cells all come out of real CSV exports.
    expect(parseValueList('﻿"424242"\r\n\'555555\'\r\n', BIN).valid).toEqual([
      '424242',
      '555555',
    ])
  })

  test('accepts any separator a CSV might use', () => {
    expect(parseValueList('424242,555555;401288\t411111', BIN).valid).toEqual([
      '424242',
      '555555',
      '401288',
      '411111',
    ])
  })

  test('drops a header cell', () => {
    expect(parseValueList('bin\n424242\n555555', BIN).valid).toEqual(['424242', '555555'])
    expect(parseValueList('Card BIN\n424242', BIN).valid).toEqual(['424242'])
  })

  test('keeps a valid first value', () => {
    expect(parseValueList('424242\n555555', BIN).valid).toEqual(['424242', '555555'])
  })

  test('reports an invalid first value rather than eating it as a header', () => {
    const result = parseValueList('4242\n555555', BIN)
    expect(result.valid).toEqual(['555555'])
    expect(result.rejected).toHaveLength(1)
  })

  test('preserves leading zeros', () => {
    // The reason a BIN list holds strings: 001234 is six digits, not one thousand two hundred.
    expect(parseValueList('001234\n000001', BIN).valid).toEqual(['001234', '000001'])
  })

  test('counts duplicates within the file', () => {
    const result = parseValueList('424242\n424242\n555555', BIN)
    expect(result.valid).toEqual(['424242', '555555'])
    expect(result.duplicates).toBe(1)
  })

  test('counts duplicates of values already in the condition', () => {
    const result = parseValueList('424242\n555555', BIN, ['424242'])
    expect(result.valid).toEqual(['555555'])
    expect(result.duplicates).toBe(1)
  })

  test('rejects values that fail the key rules, with a reason', () => {
    const result = parseValueList('4242\n424242\nabcdef', BIN)
    expect(result.valid).toEqual(['424242'])
    expect(result.rejected).toEqual([
      { value: '4242', reason: 'expected 6 characters, got 4' },
      { value: 'abcdef', reason: 'unexpected format' },
    ])
  })

  test('treats a null constraint as no constraint', () => {
    // An unset length arrived as null and was read as a zero bound, rejecting every valid BIN.
    expect(parseValueList('424242', { max_length: null }).valid).toEqual(['424242'])
    expect(parseValueList('424242', { min_length: null }).valid).toEqual(['424242'])
    expect(parseValueList('424242', { exact_length: null, regex: null }).valid).toEqual(['424242'])
  })

  test('accepts anything when the key declares no rules', () => {
    expect(parseValueList('abc\n123', {}).valid).toEqual(['abc', '123'])
  })

  test('a malformed regex in the key config rejects nothing', () => {
    expect(parseValueList('abc', { regex: '([' }).valid).toEqual(['abc'])
  })

  test('finds nothing in blank input', () => {
    const result = parseValueList('   \n\n , ', BIN)
    expect(result.valid).toEqual([])
    expect(result.total).toBe(0)
  })

  test('caps the list, counting values already in the condition', () => {
    const many = Array.from({ length: MAX_LIST_VALUES + 50 }, (_, i) =>
      String(i).padStart(6, '0'),
    ).join('\n')
    const capped = parseValueList(many, BIN)
    expect(capped.valid).toHaveLength(MAX_LIST_VALUES)
    expect(capped.truncated).toBe(true)

    const full = Array.from({ length: MAX_LIST_VALUES }, (_, i) => `x${i}`)
    const atCap = parseValueList('424242', BIN, full)
    expect(atCap.valid).toEqual([])
    expect(atCap.truncated).toBe(true)
  })

  test('summarises a parse for the confirmation step', () => {
    expect(summarizeValueList(parseValueList('424242\n4242\nabcdef', BIN))).toBe(
      '1 value to add · 2 invalid',
    )
    expect(summarizeValueList(parseValueList('424242\n555555', BIN))).toBe('2 values to add')
  })
})
