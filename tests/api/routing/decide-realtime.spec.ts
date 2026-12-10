import { test, expect, factory } from '../../fixtures/test'
import type { ApiClient } from '../../fixtures/api-client'
import contract from '../../fixtures/contracts/decide-request.json'
import type { DecideResponse } from '../../../website/src/types/api'

/**
 * `/decide` as a merchant's integration uses it over time: success-rate routing learning from
 * `/update-gateway-score`, a connector's success rate dropping, a connector going down and coming
 * back, and the warnings for options a decision could not use.
 */

const stripe = { connector: 'stripe', merchant_connector_id: 'mca_stripe' }
const adyen = { connector: 'adyen', merchant_connector_id: 'mca_adyen' }
const checkout = { connector: 'checkout', merchant_connector_id: 'mca_checkout' }
type Connector = typeof stripe

function body(paymentId: string, routing: Record<string, unknown> = {}) {
  return {
    ...structuredClone(contract),
    payment_id: paymentId,
    routing_config: {
      ...structuredClone(contract.routing_config),
      eligible_connectors: [stripe, adyen, checkout],
      ...routing,
    },
  }
}

async function decide(api: ApiClient, paymentId: string, routing: Record<string, unknown> = {}) {
  const response = await api.raw<DecideResponse>('POST', '/decide', { body: body(paymentId, routing) })
  expect(response.status, JSON.stringify(response.body).slice(0, 500)).toBe(200)
  return response.body
}

/** Routes `count` payments and reports each as `status` on `connector`, in /decide's own spelling. */
async function report(api: ApiClient, count: number, connector: Connector, status: string, routing = {}) {
  for (let i = 0; i < count; i++) {
    const paymentId = factory.paymentId(`rt_${connector.connector}`)
    await decide(api, paymentId, routing)
    const update = await api.raw('POST', '/update-gateway-score', {
      body: { payment_id: paymentId, attempted_connector: connector, status },
    })
    expect(update.status, JSON.stringify(update.body)).toBe(200)
  }
}

/** The connector `/decide` puts first, once the asynchronous score updates have landed. */
async function expectFirst(api: ApiClient, connector: Connector, routing = {}) {
  await expect.poll(
    async () => (await decide(api, factory.paymentId('rt_check'), routing)).connectors[0].connector,
    { timeout: 10_000 },
  ).toBe(connector.connector)
}

const elimination = { elimination_enabled: true }

test.describe('Decide in real time (API)', () => {
  test.beforeEach(async ({ api, merchant }) => {
    await api.createSuccessRateConfig(merchant.id, { defaultBucketSize: 20, defaultHedgingPercent: 0 })
    await api.createEliminationConfig(merchant.id, { threshold: 0.35 })
    await api.setMerchantFeature(merchant.id, 'sr-routing', true)
  })

  test('moves traffic off the best connector when its success rate drops', async ({ api }) => {
    await report(api, 10, stripe, 'CHARGED')
    await report(api, 8, adyen, 'CHARGED')
    await report(api, 2, adyen, 'FAILURE')
    await report(api, 10, checkout, 'FAILURE')
    await expectFirst(api, stripe)

    await report(api, 12, stripe, 'FAILURE')
    await expectFirst(api, adyen)
    const decision = await decide(api, factory.paymentId('rt_after'))
    expect(decision.outcome).toMatchObject({ type: 'routed', strategy: 'success_rate', reason: 'success_rate_ranked' })
    expect(decision.success_rate!.scores[0]).toMatchObject(adyen)
  })

  test('counts a DECLINED payment as a failure', async ({ api }) => {
    await report(api, 5, stripe, 'DECLINED')
    await expect.poll(async () => {
      const scores = (await decide(api, factory.paymentId('rt_declined'))).success_rate!.scores
      return scores.find(score => score.connector === 'stripe')!.score
    }, { timeout: 10_000 }).toBeLessThan(1)
  })

  test('routes around a connector that stops responding and names it, then back', async ({ api }) => {
    await report(api, 10, stripe, 'CHARGED', elimination)
    await report(api, 8, adyen, 'CHARGED', elimination)
    await report(api, 2, adyen, 'FAILURE', elimination)
    await report(api, 6, checkout, 'CHARGED', elimination)
    await report(api, 4, checkout, 'FAILURE', elimination)
    await expectFirst(api, stripe, elimination)

    // Payments left pending on stripe wear its elimination score under the 0.35 threshold.
    await report(api, 25, stripe, 'PENDING_VBV', elimination)
    await expectFirst(api, adyen, elimination)
    const down = await decide(api, factory.paymentId('rt_down'), elimination)
    expect(down.outcome).toMatchObject({ strategy: 'success_rate', reason: 'success_rate_downtime' })
    expect(down.success_rate!.down_connectors).toEqual([stripe])
    expect(down.success_rate!.diagnostics).toMatchObject({ head_before_downtime_check: stripe })

    // Without elimination_enabled the payment is ranked on success rate alone.
    const unprotected = await decide(api, factory.paymentId('rt_unprotected'))
    expect(unprotected.outcome.reason).toBe('success_rate_ranked')
    expect(unprotected.success_rate!.down_connectors).toEqual([])

    await report(api, 15, stripe, 'CHARGED', elimination)
    await expect.poll(
      async () => (await decide(api, factory.paymentId('rt_back'), elimination)).success_rate!.down_connectors,
      { timeout: 10_000 },
    ).toEqual([])
  })
})

test.describe('Decide options and feedback a developer gets wrong (API)', () => {
  test('warns about success-rate options when success-rate routing is off', async ({ api, merchant: _merchant }) => {
    const decision = await decide(api, factory.paymentId('rt_off'), { elimination_enabled: true, preferred_connectors: [adyen] })
    expect(decision.success_rate).toBeNull()
    expect(decision.warnings.map(w => [w.code, w.param])).toEqual([
      ['success_rate_off', 'routing_config.elimination_enabled'],
      ['success_rate_off', 'routing_config.preferred_connectors'],
    ])
  })

  test('warns about a preferred connector the payment cannot be routed to', async ({ api, merchant }) => {
    await api.createSuccessRateConfig(merchant.id)
    await api.setMerchantFeature(merchant.id, 'sr-routing', true)
    const razorpay = { connector: 'razorpay', merchant_connector_id: 'mca_razorpay' }
    const decision = await decide(api, factory.paymentId('rt_pref'), { preferred_connectors: [razorpay] })
    expect(decision.warnings.map(w => [w.code, w.param])).toEqual([
      ['preferred_connector_not_eligible', 'routing_config.preferred_connectors'],
    ])
  })

  test('rejects an algorithm type that does not exist', async ({ api, merchant: _merchant }) => {
    const response = await api.raw('POST', '/decide', {
      body: body(factory.paymentId('rt_type'), { algorithm_for: 'payments' }),
      failOnStatusCode: false,
    })
    expect(response.status).toBe(400)
    expect(response.body.message).toContain('routing_config.algorithm_for')
  })

  test('reads short card names and any-case ranking algorithm', async ({ api, merchant: _merchant }) => {
    const request = body(factory.paymentId('rt_alias'), { ranking_algorithm: 'sr_based_routing' })
    request.card = { bin: '001234', network: 'Visa', type: 'credit', issuing_country: 'US' } as any
    const response = await api.raw('POST', '/decide', { body: request })
    expect(response.status, JSON.stringify(response.body)).toBe(200)
  })

  test('says when feedback found no decision to score', async ({ api, merchant }) => {
    // Only a payment success-rate routing decided keeps a decision to score against.
    await api.createSuccessRateConfig(merchant.id)
    await api.setMerchantFeature(merchant.id, 'sr-routing', true)
    const paymentId = factory.paymentId('rt_unknown')
    const update = await api.raw('POST', '/update-gateway-score', {
      body: { payment_id: paymentId, attempted_connector: stripe, status: 'charged' },
    })
    expect(update.status).toBe(200)
    expect(update.body.message).toBe(`No /decide decision is stored for payment ${paymentId}, so no score was updated`)

    await decide(api, paymentId)
    const scored = await api.raw('POST', '/update-gateway-score', {
      body: { payment_id: paymentId, attempted_connector: stripe, status: 'charged' },
    })
    expect(scored.body.message).toBe('Gateway score updated successfully')
  })
})
