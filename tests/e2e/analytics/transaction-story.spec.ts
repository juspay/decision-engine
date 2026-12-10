import { test, expect } from '../../fixtures/test'
import type { Page, Route } from '@playwright/test'

// Stubs the server's `health` verdict (tested in timeline_health.rs) and checks how the page tells it.

test.use({ viewport: { width: 1440, height: 1100 } })

const BUCKET_MS = 5 * 60_000
const BUCKETS = 12
const OUTAGE_INDEX = 6

type Counts = [success: number, failure: number, pending?: number]
type Signal = Record<string, unknown>
type Row = { value: string | null; buckets: { bucket_ms: number; severity: string; signals: Signal[] }[] }

/** A bucket-aligned start this many buckets before now. */
const alignedStart = (bucketsAgo: number) => Math.floor(Date.now() / BUCKET_MS) * BUCKET_MS - bucketsAgo * BUCKET_MS

/** A server signal with every field the API sends. */
function signal(fields: Signal): Signal {
  return {
    connector: null,
    value: null,
    payments: 0,
    approval: null,
    usual_approval: null,
    failed: null,
    outcomes: null,
    flagged_ms: null,
    across_incident: false,
    reason: null,
    error_code: null,
    ...fields,
  }
}

/** A timeline response; `shape` gives [success, failure, pending] per value (and connector) per bucket. */
function timeline({
  startMs = alignedStart(BUCKETS),
  endMs = startMs + BUCKETS * BUCKET_MS,
  buckets = BUCKETS,
  dimension = 'connector',
  shape = () => ({ adyen: [92, 8], stripe: [92, 8] }),
  health = () => [],
  apiErrors = () => 0,
  extra = {},
}: {
  startMs?: number
  endMs?: number
  buckets?: number
  dimension?: string
  shape?: (index: number) => Record<string, Counts>
  health?: (bucketMs: (index: number) => number) => Row[]
  apiErrors?: (index: number) => number
  extra?: Record<string, unknown>
} = {}) {
  const bucketMs = (index: number) => startMs + index * BUCKET_MS
  const points = []
  const errors = []
  for (let index = 0; index < buckets; index += 1) {
    for (const [value, [success, failure, pending = 0]] of Object.entries(shape(index))) {
      const connector = dimension === 'connector' ? value : 'adyen'
      points.push({ bucket_ms: bucketMs(index), value, connector, total: success + failure + pending, success, failure, pending })
    }
    const count = apiErrors(index)
    if (count > 0) {
      errors.push({ bucket_ms: bucketMs(index), route: 'decide_gateway', error_code: 'IR_01', error_message: 'Merchant not found', count })
    }
  }
  return {
    merchant_id: 'merchant_story_e2e',
    range: '1h',
    dimension,
    sr_dimension: null,
    start_ms: startMs,
    end_ms: endMs,
    bucket_ms: BUCKET_MS,
    truncated: false,
    points,
    failure_reasons: [],
    approaches: [],
    api_errors: errors,
    health: health(bucketMs),
    untracked_until_ms: null,
    dimensions: [],
    splits: ['connector', 'sr_dimension', 'card_network'],
    ...extra,
  }
}

/** adyen failing in one interval, on every payment and on adyen's own row. */
const adyenOutage = (bucketMs: (index: number) => number): Row[] => {
  const failing = signal({
    kind: 'connector',
    severity: 'critical',
    connector: 'adyen',
    payments: 90,
    approval: 10,
    usual_approval: 92,
    failed: 18,
    outcomes: 20,
    flagged_ms: 60_000,
    reason: 'Processor unavailable',
  })
  return [
    { value: null, buckets: [{ bucket_ms: bucketMs(OUTAGE_INDEX), severity: 'critical', signals: [failing] }] },
    {
      value: 'adyen',
      buckets: [
        {
          bucket_ms: bucketMs(OUTAGE_INDEX),
          severity: 'critical',
          signals: [signal({ kind: 'auth', severity: 'critical', payments: 90, approval: 10, usual_approval: 92, failed: 18, outcomes: 20 })],
        },
      ],
    },
  ]
}

async function stubTimeline(page: Page, body: unknown | ((params: URLSearchParams) => unknown)) {
  await page.route(
    (url) => url.pathname.endsWith('/analytics/transaction-timeline'),
    (route: Route) => {
      const params = new URL(route.request().url()).searchParams
      return route.fulfill({ json: typeof body === 'function' ? body(params) : body })
    },
  )
}

const bars = (page: Page) => page.locator('[data-testid=story-chart] path[data-severity]')
const tooltip = (page: Page) => page.locator('[data-testid=story-chart] [data-testid=story-tooltip]')

async function open(page: Page) {
  await page.goto('/analytics')
  await expect(page.getByTestId('transaction-story')).toBeVisible({ timeout: 30_000 })
}

test.describe('Transaction story', () => {
  test("the server's verdict colours the bar, explains it on hover and lists it", async ({ authedPage }) => {
    await stubTimeline(authedPage, timeline({ health: adyenOutage }))
    await open(authedPage)
    await expect(bars(authedPage)).toHaveCount(BUCKETS)

    const severities = await bars(authedPage).evaluateAll((els) => els.map((el) => el.getAttribute('data-severity')))
    expect(severities[OUTAGE_INDEX]).toBe('critical')
    expect(severities.filter((severity) => severity !== 'ok')).toHaveLength(1)
    await expect(authedPage.getByTestId('story-headline')).toContainText('adyen failing · 10% approved')

    await bars(authedPage).nth(OUTAGE_INDEX).hover()
    await expect(tooltip(authedPage)).toContainText('adyen')
    await bars(authedPage).nth(1).hover()
    await expect(tooltip(authedPage)).toHaveCount(0)

    // A one-minute outage inside a longer bar says how long it lasted.
    const incident = authedPage.getByTestId('story-incident').filter({ hasText: 'adyen' }).first()
    await expect(incident).toContainText('Usually 92% · Processor unavailable · for 1 min')
    await expect(incident.getByRole('link')).toHaveAttribute('href', /gateway=adyen/)

    // The incidents tile says what each count is.
    await expect(authedPage.getByTestId('story-incident-counts')).toHaveText('Incidents1critical')
    const adyen = authedPage.getByTestId('story-strip').filter({ hasText: 'adyen' }).locator('[data-severity]')
    await expect(adyen.nth(OUTAGE_INDEX)).toHaveAttribute('data-severity', 'critical')
  })

  test('an all-healthy answer says all clear', async ({ authedPage }) => {
    await stubTimeline(authedPage, timeline())
    await open(authedPage)
    await expect(authedPage.getByTestId('story-headline')).toContainText('All clear')
    await expect(authedPage.getByTestId('story-incident')).toHaveCount(0)
    await expect(authedPage.getByTestId('story-incident-counts')).toHaveText('IncidentsNone')
  })

  test('a dimension narrows the story and only splits that vary are offered', async ({ authedPage }) => {
    const VISA_CREDIT = 'ORDER_PAYMENT, CREDIT, CARD, VISA, USD'
    const dimensions = [
      {
        value: VISA_CREDIT,
        payments: 900,
        fixed: { payment_method: 'CARD', payment_method_type: 'CREDIT', card_network: 'VISA', currency: 'USD' },
        splits: ['connector'],
      },
      { value: 'ORDER_PAYMENT, UPI_COLLECT, UPI', payments: 300, fixed: { payment_method: 'UPI', payment_method_type: 'UPI_COLLECT' }, splits: ['connector'] },
    ]
    const requested: string[] = []
    await stubTimeline(authedPage, (params: URLSearchParams) => {
      requested.push(params.get('sr_dimension') ?? '')
      // No payment carries a country, so it must not be offered.
      return timeline({
        health: adyenOutage,
        extra: { sr_dimension: params.get('sr_dimension'), dimensions, splits: ['connector', 'sr_dimension', 'payment_method', 'card_network'] },
      })
    })
    await open(authedPage)

    await authedPage.getByRole('button', { name: /^Split by:/ }).click()
    const splitMenu = authedPage.getByRole('menu', { name: 'Split by' })
    await expect(splitMenu.getByRole('menuitemradio', { name: 'Card network' })).toBeVisible()
    await expect(splitMenu.getByRole('menuitemradio', { name: 'Country' })).toHaveCount(0)
    await authedPage.keyboard.press('Escape')

    await authedPage.getByRole('button', { name: /^Payment clusters:/ }).click()
    await authedPage.getByRole('menuitemradio', { name: 'ORDER_PAYMENT · CREDIT · CARD · VISA · USD' }).click()
    await authedPage.getByRole('button', { name: /^Split by:/ }).click()
    await expect(authedPage.getByRole('menu', { name: 'Split by' }).getByRole('menuitemradio')).toHaveText(['All', 'Connector'])
    await authedPage.getByRole('menuitemradio', { name: 'Connector' }).click()
    await expect.poll(() => requested.at(-1)).toBe(VISA_CREDIT)

    await expect(authedPage.getByTestId('story-headline')).toContainText('ORDER_PAYMENT · CREDIT · CARD · VISA · USD')
    const link = authedPage.getByTestId('story-incident').getByRole('link').first()
    await expect(link).toHaveAttribute('href', /gateway=adyen/)
    await expect(link).toHaveAttribute('href', /card_network=VISA/)
    await expect(link).toHaveAttribute('href', /payment_method_type=CREDIT/)
  })

  test('splitting a dimension by a component compares it with its siblings', async ({ authedPage }) => {
    const dim = (pmt: string, network: string, currency: string) => ({
      value: `ORDER_PAYMENT, ${pmt}, CARD, ${network}, ${currency}, THREE_DS`,
      payments: 300,
      fixed: { payment_method: 'CARD', payment_method_type: pmt, card_network: network, currency, auth_type: 'THREE_DS' },
      splits: ['connector'],
    })
    // DEBIT · MASTERCARD · USD has network and type siblings, but no currency or auth type sibling.
    const dimensions = [dim('DEBIT', 'MASTERCARD', 'USD'), dim('DEBIT', 'VISA', 'USD'), dim('CREDIT', 'MASTERCARD', 'USD')]
    const splits = ['connector', 'sr_dimension', 'payment_method_type', 'card_network']
    const requests: URLSearchParams[] = []
    await stubTimeline(authedPage, (params: URLSearchParams) => {
      requests.push(params)
      if (params.get('dimension') !== 'card_network') return timeline({ extra: { dimensions, splits } })
      return timeline({
        dimension: 'card_network',
        shape: () => ({ MASTERCARD: [92, 8], VISA: [92, 8] }),
        extra: { dimensions, splits },
      })
    })
    await open(authedPage)

    await authedPage.getByRole('button', { name: /^Payment clusters:/ }).click()
    await authedPage.getByRole('menuitemradio', { name: 'ORDER_PAYMENT · DEBIT · CARD · MASTERCARD · USD · THREE_DS' }).click()
    await authedPage.getByRole('button', { name: /^Split by:/ }).click()
    await expect(authedPage.getByRole('menu', { name: 'Split by' }).getByRole('menuitemradio')).toHaveText([
      'All',
      'Connector',
      'Payment method type',
      'Card network',
    ])
    await authedPage.getByRole('menuitemradio', { name: 'Card network' }).click()

    // The other components become filters; the network is left open and no SR dimension is sent.
    await expect.poll(() => requests.at(-1)?.get('dimension')).toBe('card_network')
    const last = requests.at(-1)!
    expect(last.get('payment_method_type')).toBe('DEBIT')
    expect(last.get('currency')).toBe('USD')
    expect(last.get('auth_type')).toBe('THREE_DS')
    expect(last.get('card_network')).toBeNull()
    expect(last.get('sr_dimension')).toBeNull()
    await expect(authedPage.getByRole('tab', { name: /MASTERCARD/ })).toHaveAttribute('aria-selected', 'true')
    await expect(authedPage.getByTestId('story-headline')).toContainText('any card network')
    await expect(authedPage.getByTestId('story-strip')).toHaveCount(2)
  })

  test('the headline says why, what it cost, how routing reacted, and the rows add up to the cost', async ({ authedPage }) => {
    await stubTimeline(authedPage, timeline({ health: adyenOutage, extra: { splits: ['connector', 'card_network'] } }))
    const cost = (value: string | null, failed: number, excess: number) => ({
      ...(value === null ? {} : { value }),
      currency: 'USD',
      payments: 400,
      priced_payments: 400,
      failed_payments: failed,
      excess_failed_payments: excess / 100,
      attempted_amount: 40_000,
      failed_amount: failed * 100,
      excess_failed_amount: excess,
      recovered_payments: 10,
      recovered_amount: 1_000,
    })
    const explained: URLSearchParams[] = []
    await authedPage.route(
      (url) => url.pathname.endsWith('/analytics/transaction-timeline/explain'),
      (route: Route) => {
        const params = new URL(route.request().url()).searchParams
        explained.push(params)
        return route.fulfill({
          json: {
            merchant_id: 'merchant_story_e2e',
            start_ms: Number(params.get('start_ms')),
            end_ms: Number(params.get('end_ms')),
            baseline_start_ms: 0,
            baseline_end_ms: 0,
            kind: 'concentrated',
            slice: [{ attribute: 'connector', value: 'adyen' }],
            payments: 400,
            approval: 10,
            usual_approval: 92,
            share_of_drop: 1,
            spread: [],
            siblings: [{ attribute: 'connector', degraded: [], healthy: ['stripe'], values: [] }],
            confounded: [],
            top_reason: 'Processor unavailable',
            routing: {
              connector: 'adyen',
              onset_ms: Number(params.get('start_ms')),
              share_before: 60,
              share_after: 4,
              reacted_in_ms: 60_000,
              moved_to: 'stripe',
              moved_to_share: 96,
            },
            impact: [cost(null, 360, 32_800)],
            split: params.get('dimension'),
            impact_by_value: [cost('adyen', 360, 32_800)],
          },
        })
      },
    )
    await open(authedPage)

    // Asked for the headline incident's window, with the split the rows are drawn with.
    await expect.poll(() => explained.length).toBeGreaterThan(0)
    expect(explained[0].get('dimension')).toBe('connector')

    const headline = authedPage.getByTestId('story-headline')
    await expect(headline).toContainText('adyen failing · 10% approved (usually 92%)')
    await expect(authedPage.getByTestId('story-why')).toContainText('adyen is failing with “Processor unavailable”')
    await expect(authedPage.getByTestId('story-routing')).toHaveText(
      'Routing: Routing moved traffic off adyen within 1 min: 96% went to stripe (adyen had 60%, then 4%)',
    )
    await expect(headline.getByTestId('story-impact')).toHaveText('$32,800 lost· $1,000 recovered by retry')
    await expect(authedPage.getByTestId('story-strip').filter({ hasText: 'adyen' }).getByTestId('story-strip-loss')).toHaveText('$32.8K lost')
    await expect(authedPage.getByTestId('story-strip-loss')).toHaveCount(1)
  })

  test('the page opens on every payment cluster, and a cluster can be compared with all the others', async ({
    authedPage,
  }) => {
    const VISA_DEBIT = 'ORDER_PAYMENT, DEBIT, CARD, VISA, USD'
    const AMEX_CREDIT = 'ORDER_PAYMENT, CREDIT, CARD, AMEX, USD'
    const dimensions = [
      { value: VISA_DEBIT, payments: 500, fixed: { payment_method: 'CARD', payment_method_type: 'DEBIT', card_network: 'VISA', currency: 'USD' }, splits: ['connector'] },
      { value: AMEX_CREDIT, payments: 200, fixed: { payment_method: 'CARD', payment_method_type: 'CREDIT', card_network: 'AMEX', currency: 'USD' }, splits: ['connector'] },
    ]
    const requests: URLSearchParams[] = []
    await stubTimeline(authedPage, (params: URLSearchParams) => {
      requests.push(params)
      return timeline({
        dimension: params.get('dimension') ?? 'connector',
        shape: () => ({ [VISA_DEBIT]: [92, 8], [AMEX_CREDIT]: [92, 8] }),
        extra: { sr_dimension: params.get('sr_dimension'), dimensions, splits: ['connector', 'sr_dimension', 'payment_method_type', 'card_network'] },
      })
    })
    await open(authedPage)

    await expect(authedPage.getByRole('button', { name: /^Payment clusters:/ })).toContainText('All')
    await expect(authedPage.getByRole('button', { name: /^Split by:/ })).toContainText('All')
    await expect.poll(() => requests.at(-1)?.get('dimension')).toBe('sr_dimension')

    await authedPage.getByRole('button', { name: /^Payment clusters:/ }).click()
    await authedPage.getByRole('menuitemradio', { name: 'ORDER_PAYMENT · DEBIT · CARD · VISA · USD' }).click()
    await expect(authedPage.getByRole('button', { name: /^Split by:/ })).toContainText('All')
    await expect(authedPage.getByRole('tab', { name: /VISA · USD/ })).toHaveAttribute('aria-selected', 'true')
    await expect(authedPage.getByTestId('story-strip')).toHaveCount(2)
    await expect(authedPage.getByTestId('story-headline')).toContainText('All payment clusters')
    await expect(authedPage.getByText('All ORDER_PAYMENT · CARD · USD')).toBeVisible()
  })
})

test.describe('Transaction story edge cases', () => {
  test('a truncated range says so and draws no empty bars where the data stops', async ({ authedPage }) => {
    const startMs = alignedStart(12)
    await stubTimeline(authedPage, timeline({ startMs, endMs: startMs + 8 * BUCKET_MS, buckets: 8, extra: { truncated: true } }))
    await open(authedPage)
    await expect(authedPage.getByTestId('story-truncated')).toContainText('Too many payments to show all of this range')
    await expect(bars(authedPage)).toHaveCount(8)
  })

  test('a complete range shows no truncation notice', async ({ authedPage }) => {
    await stubTimeline(authedPage, timeline())
    await open(authedPage)
    await expect(bars(authedPage)).toHaveCount(BUCKETS)
    await expect(authedPage.getByTestId('story-truncated')).toHaveCount(0)
  })

  test('payments with outcomes recorded before tracking began are called out, not shown as pending', async ({ authedPage }) => {
    const startMs = alignedStart(BUCKETS)
    await stubTimeline(authedPage, timeline({ startMs, extra: { untracked_until_ms: startMs + 3 * BUCKET_MS } }))
    await open(authedPage)
    await expect(authedPage.getByTestId('story-untracked')).toContainText('their outcomes were recorded before outcome tracking started')
  })

  test('when every routing request was rejected, the rejections are still listed', async ({ authedPage }) => {
    await stubTimeline(
      authedPage,
      timeline({
        shape: () => ({}),
        apiErrors: () => 40,
        health: (bucketMs) => [
          {
            value: null,
            buckets: Array.from({ length: BUCKETS }, (_, index) => ({
              bucket_ms: bucketMs(index),
              severity: 'critical',
              signals: [signal({ kind: 'api_errors', severity: 'critical', payments: 40, reason: 'Merchant not found', error_code: 'IR_01' })],
            })),
          },
        ],
      }),
    )
    await open(authedPage)
    const incident = authedPage.getByTestId('story-incident').filter({ hasText: 'rejected' }).first()
    await expect(incident).toContainText('Merchant not found')
    await expect(incident.getByRole('link')).toHaveAttribute('href', /error_code=IR_01/)
    // With no payments there is nothing to split.
    await expect(authedPage.getByRole('heading', { name: /^By / })).toHaveCount(0)
  })

  test('missing outcomes link to the pending payments only', async ({ authedPage }) => {
    await stubTimeline(
      authedPage,
      timeline({
        shape: (index) => (index === OUTAGE_INDEX ? { adyen: [92, 8, 100], stripe: [46, 4] } : { adyen: [184, 16], stripe: [46, 4] }),
        health: (bucketMs) => [
          {
            value: null,
            buckets: [{ bucket_ms: bucketMs(OUTAGE_INDEX), severity: 'notice', signals: [signal({ kind: 'pending', severity: 'notice', payments: 100 })] }],
          },
        ],
      }),
    )
    await open(authedPage)
    const incident = authedPage.getByTestId('story-incident').filter({ hasText: 'missing outcomes' }).first()
    const link = incident.getByRole('link', { name: /View 100 pending payments/ })
    await expect(link).toHaveAttribute('href', /outcome=pending/)
  })
})
