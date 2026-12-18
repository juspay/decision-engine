import { test, expect, factory } from '../../fixtures/test'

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
})
