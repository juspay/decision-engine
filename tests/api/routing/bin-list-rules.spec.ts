import { test, expect, factory } from '../../fixtures/test'

/**
 * A rule that routes on a list of BINs, which is what Supergroup asked for: one sub-rule carrying
 * a few hundred BINs rather than a chain of equality conditions.
 *
 * A request supplies `card_bin`; the rule names `card_bins`. The two are joined in Context::new,
 * so these tests also cover that the alias reaches every evaluation path the API exposes.
 */

const RULE_CONNECTOR = 'checkout'
const DEFAULT_CONNECTOR = 'stripe'

/** `count` six-digit BINs, with `000000` first so one member is easy to name. */
function bins(count: number): string[] {
  return Array.from({ length: count }, (_, index) => String(index).padStart(6, '0'))
}

function binListPayload(createdBy: string, values: string[], comparison = 'equal') {
  return factory.advancedRoutingPayload(createdBy, {
    name: factory.ruleName('bin_list'),
    default_selection: { priority: [{ gateway_name: DEFAULT_CONNECTOR, gateway_id: null }] },
    rules: [
      {
        name: 'BIN list rule',
        routing_type: 'priority',
        output: { priority: [{ gateway_name: RULE_CONNECTOR, gateway_id: null }] },
        statements: [
          {
            condition: [
              {
                lhs: 'card_bins',
                comparison,
                value: { type: 'enum_variant_array', value: values },
                metadata: {},
              },
            ],
          },
        ],
      },
    ],
  })
}

async function connectorFor(api: any, createdBy: string, cardBin: string) {
  const evaluation = await api.evaluateRoutingAlgorithm(
    factory.ruleEvaluatePayload(createdBy, {
      card_bin: { type: 'str_value', value: cardBin },
    }),
  )
  expect(evaluation.body.output.type).toBe('priority')
  return evaluation.body.output.connectors[0].gateway_name
}

test.describe('BIN list routing rules', () => {
  test('routes a BIN in the list and falls through for one outside it', async ({ api, merchant }) => {
    const m = merchant.id
    const created = await api.createRoutingAlgorithm(binListPayload(m, bins(500)))
    expect(created.body.rule_id).toBeTruthy()
    expect((await api.activateRoutingAlgorithm(m, created.body.rule_id)).status).toBe(200)

    expect(await connectorFor(api, m, '000499')).toBe(RULE_CONNECTOR)
    expect(await connectorFor(api, m, '000500')).toBe(DEFAULT_CONNECTOR)
  })

  test('matches a leading-zero BIN exactly', async ({ api, merchant }) => {
    const m = merchant.id
    const created = await api.createRoutingAlgorithm(binListPayload(m, ['001234']))
    expect(created.body.rule_id).toBeTruthy()
    expect((await api.activateRoutingAlgorithm(m, created.body.rule_id)).status).toBe(200)

    expect(await connectorFor(api, m, '001234')).toBe(RULE_CONNECTOR)
  })

  test('not_equal excludes only the listed BINs', async ({ api, merchant }) => {
    const m = merchant.id
    const created = await api.createRoutingAlgorithm(binListPayload(m, ['424242'], 'not_equal'))
    expect(created.body.rule_id).toBeTruthy()
    expect((await api.activateRoutingAlgorithm(m, created.body.rule_id)).status).toBe(200)

    expect(await connectorFor(api, m, '424242')).toBe(DEFAULT_CONNECTOR)
    expect(await connectorFor(api, m, '555555')).toBe(RULE_CONNECTOR)
  })

  test('a numeric BIN list is accepted and coerced', async ({ api, merchant }) => {
    // Hyperswitch's migration sends BINs as numbers; the server normalises them to strings.
    const m = merchant.id
    const payload = factory.advancedRoutingPayload(m, {
      name: factory.ruleName('bin_list_numeric'),
      default_selection: { priority: [{ gateway_name: DEFAULT_CONNECTOR, gateway_id: null }] },
      rules: [
        {
          name: 'BIN list rule',
          routing_type: 'priority',
          output: { priority: [{ gateway_name: RULE_CONNECTOR, gateway_id: null }] },
          statements: [
            {
              condition: [
                {
                  lhs: 'card_bins',
                  comparison: 'equal',
                  value: { type: 'number_array', value: [411111, 424242] },
                  metadata: {},
                },
              ],
            },
          ],
        },
      ],
    })

    const created = await api.createRoutingAlgorithm(payload)
    expect(created.body.rule_id).toBeTruthy()
    expect((await api.activateRoutingAlgorithm(m, created.body.rule_id)).status).toBe(200)

    expect(await connectorFor(api, m, '424242')).toBe(RULE_CONNECTOR)
  })

  test.describe('rejected rules', () => {
    const cases: Array<[string, string[], string]> = [
      ['an empty list', [], 'equal'],
      ['a list beyond the cap', bins(10_001), 'equal'],
    ]

    for (const [label, values, comparison] of cases) {
      test(`rejects ${label}`, async ({ api, merchant }) => {
        const response = await api.createRoutingAlgorithm(
          binListPayload(merchant.id, values, comparison),
          { failOnStatusCode: false },
        )
        expect(response.status).toBe(400)
      })
    }

    test('rejects an ordering comparison on a list key', async ({ api, merchant }) => {
      const response = await api.createRoutingAlgorithm(
        binListPayload(merchant.id, bins(3), 'greater_than'),
        { failOnStatusCode: false },
      )
      expect(response.status).toBe(400)
    })

    test('rejects a list holding a value the key cannot take', async ({ api, merchant }) => {
      const response = await api.createRoutingAlgorithm(
        binListPayload(merchant.id, ['424242', '4242']),
        { failOnStatusCode: false },
      )
      expect(response.status).toBe(400)
      expect(JSON.stringify(response.body)).toContain('Element 2')
    })
  })
})
