import { test, expect, factory } from '../../fixtures/test'
import type { APIRequestContext } from '@playwright/test'
import type { ApiClient } from '../../fixtures/api-client'
import { decideBody } from '../../helpers/decide'

/**
 * `/decide` enriches a payment that sends a BIN without its card details from Hyperswitch's cards
 * API, which tests/helpers/cards-stub.js stands in for. Each instance keeps the answer per BIN, so
 * the call stays off the routing path after the first payment: one lookup per BIN, not one per
 * payment. A failed lookup is not kept, so the next payment asks again.
 */

const CARDS_STUB_URL = process.env.CARDS_STUB_URL || 'http://localhost:4455'

test.beforeAll(async ({ request }) => {
  const reachable = await request.get(`${CARDS_STUB_URL}/health`).then((r) => r.ok(), () => false)
  // CI always starts the stub; a run against servers started elsewhere skips instead of failing.
  if (!process.env.CI) test.skip(!reachable, `cards API stub not running at ${CARDS_STUB_URL}`)
  expect(reachable, `cards API stub not running at ${CARDS_STUB_URL}`).toBe(true)
})

/** A 6-digit BIN no other test sends, starting with `prefix` (the stub's answer for it). */
const freshBin = (prefix: '99' | '98') =>
  `${prefix}${String(Math.floor(Math.random() * 10_000)).padStart(4, '0')}`

async function lookups(request: APIRequestContext, bin: string): Promise<number> {
  return (await (await request.get(`${CARDS_STUB_URL}/calls/${bin}`)).json()).calls
}

/**
 * Routes a payment that sends `bin` through success-rate routing, which looks the BIN up: the
 * contract leaves `card_subtype` out.
 */
async function decideWithBin(api: ApiClient, bin: string) {
  const body = decideBody(factory.paymentId('bin_lookup'))
  body.card = { ...body.card, card_isin: bin }
  const r = await api.raw('POST', '/decide', { body })
  expect(r.status, JSON.stringify(r.body).slice(0, 500)).toBe(200)
  expect(r.body.success_rate?.status, JSON.stringify(r.body).slice(0, 500)).toBe('applied')
}

test.describe('Decide BIN lookup (API)', () => {
  test.beforeEach(async ({ api, merchant }) => {
    await api.setMerchantFeature(merchant.id, 'sr-routing', true)
  })

  test('looks a BIN up once, not once per payment', async ({ api, merchant, request }) => {
    const bin = freshBin('99')
    for (let i = 0; i < 20; i++) await decideWithBin(api, bin)
    expect(await lookups(request, bin)).toBe(1)
  })

  test('asks again after a failed lookup', async ({ api, merchant, request }) => {
    const bin = freshBin('98')
    await decideWithBin(api, bin)
    await decideWithBin(api, bin)
    expect(await lookups(request, bin)).toBe(2)
  })
})
