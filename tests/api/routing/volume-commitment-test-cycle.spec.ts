import { test, expect, factory, poll } from '../../fixtures/test'

const PAYMENTS = 30
const TICKET = 10

function testCycleContract(createdBy: string) {
  const cycle = { type: 'test_minutes', anchor: 4, timezone: 'UTC' }
  const contract = (connector: string, target: number) => ({
    id: `${connector}_commitment`,
    connector,
    billing_cycle: cycle,
    archetype: 'lumpsum',
    terms: { target, reward: { kind: 'percentage', value: { rebate_bps: 150 } } },
  })
  return {
    name: factory.ruleName('vc_test_cycle'),
    description: 'volume commitment test cycle (playwright)',
    created_by: createdBy,
    algorithm_for: 'volume_commitment',
    algorithm: {
      type: 'volume_contract',
      data: {
        routing_mode: 'pace_guarded',
        tolerance: '5pp',
        currency: { denomination: 'USD', amount_units: 'major' },
        expected_daily_traffic: 1_000,
        volume_contracts: [contract('adyen', 3_000), contract('stripe', 1_000)],
      },
    },
  }
}

test.describe('Volume commitment test cycle (API)', () => {
  // ClickHouse sees a decision only after the Kafka flush, which outlasts a test contract day; the
  // dashboard and impact view must count every payment as soon as it is decided.
  test('counts test-cycle payments immediately, from Redis', async ({ api, merchant }) => {
    const m = merchant.id
    const created = await api.raw('POST', '/routing/create', {
      failOnStatusCode: false,
      body: testCycleContract(m),
    })
    test.skip(created.status === 400, 'test_minutes cycles are disabled on this deployment')
    expect(created.status).toBe(200)

    expect((await api.setMerchantFeature(m, 'volume-contracts', true)).status).toBe(200)
    await api.activateRoutingAlgorithm(m, created.body.rule_id)

    const decided: Record<string, number> = { adyen: 0, stripe: 0 }
    for (let i = 0; i < PAYMENTS; i++) {
      const res = await api.decideGateway({
        merchantId: m,
        eligibleGatewayList: ['adyen', 'stripe'],
        eliminationEnabled: false,
        paymentInfo: { amount: TICKET },
      })
      expect(res.status).toBe(200)
      decided[res.body.decided_gateway] += 1
    }

    // Logged off the response path, so allow a moment for the last writes to land.
    await expect
      .poll(async () => {
        const impact = await api.raw('GET', `/merchant-account/${m}/volume-commitment/impact`)
        expect(impact.status).toBe(200)
        return Object.fromEntries(
          impact.body.connectors.map((c: any) => [c.connector, c.withContract.payments]),
        )
      }, { timeout: 5_000 })
      .toEqual(decided)

    const dashboard = await api.raw('GET', `/merchant-account/${m}/volume-commitment/dashboard`)
    expect(dashboard.status).toBe(200)
    const charted = dashboard.body.series.connectors
      .flatMap((c: any) => c.points)
      .reduce((sum: number, p: any) => sum + p.payments, 0)
    expect(charted).toBe(PAYMENTS)
  })

  // A count contract weighs its reward against what each steered payment risks, so a tiny lump sum
  // never pays for a lower approval rate, while a percentage rebate still does.
  test.describe('approval budget on a payment-count contract', () => {
    const GAP_PAYMENTS = 20

    async function stripeBehindAdyen(api: any, m: string, reward: object) {
      await api.createSuccessRateConfig(m, { defaultBucketSize: 50, defaultHedgingPercent: 0 })
      const decide = (eligible: string[], paymentId?: string) =>
        api.decideGateway(
          factory.srDecideGatewayRequest({
            merchantId: m,
            eligibleGatewayList: eligible,
            eliminationEnabled: false,
            paymentInfo: { amount: TICKET, ...(paymentId ? { paymentId } : {}) },
          }),
        )
      const pid = factory.paymentId('vc_gap')
      expect((await decide(['stripe'], pid)).status).toBe(200)
      await api.updateGatewayScore(
        factory.updateGatewayScoreRequest({ merchantId: m, gateway: 'stripe', paymentId: pid, status: 'FAILURE' }),
      )
      const scored = await poll(
        () => decide(['adyen', 'stripe']),
        ({ body }: any) => body.gateway_priority_map.stripe < body.gateway_priority_map.adyen,
        { message: 'expected the failure to put stripe below adyen' },
      )
      const gap = scored.body.gateway_priority_map.adyen - scored.body.gateway_priority_map.stripe
      expect(gap).toBeLessThanOrEqual(0.05)

      const created = await api.raw('POST', '/routing/create', {
        failOnStatusCode: false,
        body: {
          name: factory.ruleName('vc_budget'),
          description: 'volume commitment approval budget (playwright)',
          created_by: m,
          algorithm_for: 'volume_commitment',
          algorithm: {
            type: 'volume_contract',
            data: {
              routing_mode: 'pace_guarded',
              tolerance: '5pp',
              metric: 'volume',
              currency: { denomination: 'USD' },
              expected_daily_traffic: 1_000,
              volume_contracts: [
                {
                  id: 'stripe_commitment',
                  connector: 'stripe',
                  billing_cycle: { type: 'test_minutes', anchor: 4, timezone: 'UTC' },
                  archetype: 'lumpsum',
                  terms: { target: 1_000, reward },
                },
              ],
            },
          },
        },
      })
      test.skip(created.status === 400, 'test_minutes cycles are disabled on this deployment')
      expect(created.status).toBe(200)
      expect((await api.setMerchantFeature(m, 'volume-contracts', true)).status).toBe(200)
      await api.activateRoutingAlgorithm(m, created.body.rule_id)
      await poll(
        () => api.raw('GET', `/merchant-account/${m}/volume-commitment/dashboard`),
        ({ body }: any) => body.pacing.psps.some((p: any) => p.connector === 'stripe' && p.steering),
        { message: 'expected a plan that steers towards stripe' },
      )

      let steered = 0
      for (let i = 0; i < GAP_PAYMENTS; i++) {
        const res = await decide(['adyen', 'stripe'])
        expect(res.status).toBe(200)
        if (res.body.routing_approach === 'SR_SELECTION_VOLUME_COMMITMENT') steered += 1
      }
      return steered
    }

    test('a tiny lump sum is outside the approval budget', async ({ api, merchant }) => {
      const m = merchant.id
      const steered = await stripeBehindAdyen(api, m, { kind: 'flat', value: { flat_amount: 1 } })
      expect(steered).toBe(0)
      await expect
        .poll(async () => {
          const impact = await api.raw('GET', `/merchant-account/${m}/volume-commitment/impact`)
          const stripe = impact.body.connectors.find((c: any) => c.connector === 'stripe')
          return stripe?.blocked?.OUTSIDE_TOLERANCE ?? 0
        }, { timeout: 5_000 })
        .toBe(GAP_PAYMENTS)
    })

    test('a percentage rebate still pays for a small gap', async ({ api, merchant }) => {
      const steered = await stripeBehindAdyen(api, merchant.id, {
        kind: 'percentage',
        value: { rebate_bps: 500 },
      })
      expect(steered).toBeGreaterThan(0)
    })
  })
})
