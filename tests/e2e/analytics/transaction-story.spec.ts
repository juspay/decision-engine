import { test, expect } from '../../fixtures/test'
import type { Page, Route } from '@playwright/test'

/**
 * The Transaction story view decides in the browser which bars are worth a merchant's attention
 * (website/src/lib/transactionStory.ts). These specs stub `/analytics/transaction-timeline` with
 * fixed traffic so the detection is checked deterministically: a real outage must be coloured,
 * explained on hover and listed, and ordinary noise must stay green and silent.
 */

test.use({ viewport: { width: 1440, height: 1100 } })

const BUCKET_MS = 5 * 60_000
const BUCKETS = 12
const OUTAGE_INDEX = 6

type Bucket = { adyen: [number, number]; stripe: [number, number] }

/** A 1h timeline for two connectors; `shape` gives [success, failure] per connector per bucket. */
function timeline(shape: (index: number) => Bucket, reason?: { index: number; text: string; count: number }) {
  const endMs = Date.now()
  const startMs = Math.floor((endMs - BUCKETS * BUCKET_MS) / BUCKET_MS) * BUCKET_MS + BUCKET_MS
  const points = []
  const failureReasons = []
  for (let index = 0; index < BUCKETS; index += 1) {
    const bucketMs = startMs + index * BUCKET_MS
    for (const [connector, [success, failure]] of Object.entries(shape(index))) {
      points.push({ bucket_ms: bucketMs, value: connector, connector, total: success + failure, success, failure, pending: 0 })
    }
    if (reason && reason.index === index) {
      failureReasons.push({ bucket_ms: bucketMs, value: 'adyen', connector: 'adyen', reason: reason.text, count: reason.count })
    }
  }
  return {
    merchant_id: 'merchant_story_e2e',
    range: '1h',
    dimension: 'connector',
    start_ms: startMs,
    end_ms: endMs,
    bucket_ms: BUCKET_MS,
    points,
    failure_reasons: failureReasons,
    approaches: [],
    api_errors: [],
  }
}

async function stubTimeline(page: Page, body: unknown) {
  await page.route(
    (url) => url.pathname.endsWith('/analytics/transaction-timeline'),
    (route: Route) => route.fulfill({ json: body }),
  )
}

async function stubDimensions(page: Page, body: unknown) {
  await page.route(
    (url) => url.pathname.endsWith('/analytics/transaction-timeline/dimensions'),
    (route: Route) => route.fulfill({ json: body }),
  )
}

type Counts = [success: number, failure: number, pending?: number]

/** A timeline over any window; `shape` gives [success, failure, pending] per connector per bucket. */
function windowTimeline({
  startMs,
  endMs,
  buckets,
  shape,
  apiErrors = () => 0,
  truncated = false,
}: {
  startMs: number
  endMs: number
  buckets: number
  shape: (index: number) => Record<string, Counts>
  apiErrors?: (index: number) => number
  truncated?: boolean
}) {
  const points = []
  const errors = []
  for (let index = 0; index < buckets; index += 1) {
    const bucketMs = startMs + index * BUCKET_MS
    for (const [connector, [success, failure, pending = 0]] of Object.entries(shape(index))) {
      points.push({ bucket_ms: bucketMs, value: connector, connector, total: success + failure + pending, success, failure, pending })
    }
    const count = apiErrors(index)
    if (count > 0) {
      errors.push({ bucket_ms: bucketMs, route: 'decide_gateway', error_code: 'IR_01', error_message: 'Merchant not found', count })
    }
  }
  return {
    merchant_id: 'merchant_story_e2e',
    range: '1h',
    dimension: 'connector',
    sr_dimension: null,
    start_ms: startMs,
    end_ms: endMs,
    bucket_ms: BUCKET_MS,
    truncated,
    points,
    failure_reasons: [],
    approaches: [],
    api_errors: errors,
  }
}

/** A bucket-aligned start this many buckets before now. */
const alignedStart = (bucketsAgo: number) => Math.floor(Date.now() / BUCKET_MS) * BUCKET_MS - bucketsAgo * BUCKET_MS

const steady = (): Record<string, Counts> => ({ adyen: [184, 16], stripe: [46, 4] })

const bars = (page: Page) => page.locator('[data-testid=story-chart] path[data-severity]')
const tooltip = (page: Page) => page.locator('[data-testid=story-chart] [data-testid=story-tooltip]')

test.describe('Transaction story', () => {
  test('a connector outage is coloured, explained on hover and listed', async ({ authedPage }) => {
    // Both connectors approve ~92%; adyen collapses to 10% in one bucket.
    await stubTimeline(
      authedPage,
      timeline(
        (index) => ({
          stripe: [92, 8],
          adyen: index === OUTAGE_INDEX ? [10, 90] : [92, 8],
        }),
        { index: OUTAGE_INDEX, text: 'Processor unavailable', count: 90 },
      ),
    )
    await authedPage.goto('/analytics')
    await expect(authedPage.getByTestId('transaction-story')).toBeVisible({ timeout: 30_000 })
    await expect(bars(authedPage)).toHaveCount(BUCKETS)

    const severities = await bars(authedPage).evaluateAll((els) => els.map((el) => el.getAttribute('data-severity')))
    expect(severities[OUTAGE_INDEX]).toBe('critical')
    expect(severities.filter((severity) => severity !== 'ok')).toHaveLength(1)

    await expect(authedPage.getByTestId('story-headline')).toContainText('adyen')
    await expect(authedPage.getByTestId('story-headline')).not.toContainText('All clear')

    // The flagged bar explains itself on hover...
    await bars(authedPage).nth(OUTAGE_INDEX).hover()
    await expect(tooltip(authedPage)).toBeVisible()
    await expect(tooltip(authedPage)).toContainText('adyen')

    // ...a healthy one shows nothing.
    await bars(authedPage).nth(1).hover()
    await expect(tooltip(authedPage)).toHaveCount(0)

    // The feed names the connector and the reason the PSP gave.
    const incident = authedPage.getByTestId('story-incident').filter({ hasText: 'adyen' }).first()
    await expect(incident).toBeVisible()
    await expect(incident).toContainText('Processor unavailable')
  })

  test('a milder dip beside a deep outage is still flagged', async ({ authedPage }) => {
    // adyen dips to 80% for three buckets, then collapses to 5% for two. The outage drags a
    // single-pass "usual rate" down to ~85%, where the 80% buckets would pass as normal.
    const dip = [3, 4, 5]
    const outage = [7, 8]
    await stubTimeline(
      authedPage,
      timeline((index) => ({
        stripe: [230, 20],
        adyen: outage.includes(index) ? [12, 238] : dip.includes(index) ? [200, 50] : [235, 15],
      })),
    )
    await authedPage.goto('/analytics')
    await expect(authedPage.getByTestId('transaction-story')).toBeVisible({ timeout: 30_000 })
    const adyenStrip = authedPage.getByTestId('story-strip').filter({ hasText: 'adyen' })
    await expect(adyenStrip.locator('[data-severity]')).toHaveCount(BUCKETS)

    const severities = await adyenStrip
      .locator('[data-severity]')
      .evaluateAll((els) => els.map((el) => el.getAttribute('data-severity')))
    for (const index of outage) expect(severities[index]).toBe('critical')
    for (const index of dip) expect(severities[index]).not.toBe('ok')
    expect(severities[1]).toBe('ok')
  })

  test('a dimension narrows the story and only splits that vary are offered', async ({ authedPage }) => {
    const VISA_CREDIT = 'ORDER_PAYMENT, CREDIT, CARD, VISA, USD'
    await stubDimensions(authedPage, {
      merchant_id: 'merchant_story_e2e',
      range: '1h',
      start_ms: 0,
      end_ms: 0,
      configured_fields: ['card_network', 'currency', 'country'],
      dimensions: [
        {
          value: VISA_CREDIT,
          payments: 900,
          fixed: { payment_method: 'CARD', payment_method_type: 'CREDIT', card_network: 'VISA', currency: 'USD' },
          splits: ['connector'],
        },
        {
          value: 'ORDER_PAYMENT, UPI_COLLECT, UPI',
          payments: 300,
          fixed: { payment_method: 'UPI', payment_method_type: 'UPI_COLLECT' },
          splits: ['connector'],
        },
      ],
      // No payment carries a country, so it must not be offered.
      splits: ['connector', 'sr_dimension', 'payment_method', 'card_network'],
    })
    // VISA credit on adyen collapses in one bucket while stripe is fine: a connector-specific problem.
    const requested: string[] = []
    await authedPage.route(
      (url) => url.pathname.endsWith('/analytics/transaction-timeline'),
      (route: Route) => {
        const srDimension = new URL(route.request().url()).searchParams.get('sr_dimension')
        requested.push(srDimension ?? '')
        return route.fulfill({
          json: {
            ...timeline(
              (index) => ({ stripe: [92, 8], adyen: index === OUTAGE_INDEX ? [10, 90] : [92, 8] }),
              { index: OUTAGE_INDEX, text: 'Acquirer error', count: 90 },
            ),
            // The API echoes the dimension it narrowed to; the page only trusts a matching answer.
            sr_dimension: srDimension,
          },
        })
      },
    )
    await authedPage.goto('/analytics')
    await expect(authedPage.getByTestId('transaction-story')).toBeVisible({ timeout: 30_000 })

    await authedPage.getByRole('button', { name: /^Split by:/ }).click()
    const splitMenu = authedPage.getByRole('menu', { name: 'Split by' })
    await expect(splitMenu.getByRole('menuitemradio', { name: 'Card network' })).toBeVisible()
    await expect(splitMenu.getByRole('menuitemradio', { name: 'Country' })).toHaveCount(0)
    await authedPage.keyboard.press('Escape')

    await authedPage.getByRole('button', { name: /^Payment clusters:/ }).click()
    await authedPage.getByRole('menuitemradio', { name: 'ORDER_PAYMENT · CREDIT · CARD · VISA · USD' }).click()

    // A picked cluster opens on "All"; inside it only connector varies, which narrows into it.
    await authedPage.getByRole('button', { name: /^Split by:/ }).click()
    await expect(authedPage.getByRole('menu', { name: 'Split by' }).getByRole('menuitemradio')).toHaveText(['All', 'Connector'])
    await authedPage.getByRole('menuitemradio', { name: 'Connector' }).click()
    await expect.poll(() => requested.at(-1)).toBe(VISA_CREDIT)

    await expect(authedPage.getByTestId('story-headline')).toContainText('ORDER_PAYMENT · CREDIT · CARD · VISA · USD')
    await expect(authedPage.getByTestId('story-headline')).toContainText('adyen')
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
    await stubDimensions(authedPage, {
      merchant_id: 'merchant_story_e2e',
      range: '1h',
      start_ms: 0,
      end_ms: 0,
      configured_fields: ['card_network', 'currency', 'auth_type'],
      // DEBIT · MASTERCARD · USD has a network sibling (VISA) and a type sibling (CREDIT), but no
      // currency or auth type sibling.
      dimensions: [dim('DEBIT', 'MASTERCARD', 'USD'), dim('DEBIT', 'VISA', 'USD'), dim('CREDIT', 'MASTERCARD', 'USD')],
      splits: ['connector', 'sr_dimension', 'payment_method_type', 'card_network'],
    })
    const requests: URLSearchParams[] = []
    await authedPage.route(
      (url) => url.pathname.endsWith('/analytics/transaction-timeline'),
      (route: Route) => {
        const params = new URL(route.request().url()).searchParams
        requests.push(params)
        const base = timeline(() => ({ stripe: [92, 8], adyen: [92, 8] }))
        if (params.get('dimension') !== 'card_network') return route.fulfill({ json: { ...base, sr_dimension: params.get('sr_dimension') } })
        // Mastercard collapses on adyen only; Mastercard on stripe and Visa everywhere are fine.
        const points = []
        for (let index = 0; index < BUCKETS; index += 1) {
          const bucketMs = base.start_ms + index * BUCKET_MS
          for (const [value, connector, success, failure] of [
            ['MASTERCARD', 'adyen', index === OUTAGE_INDEX ? 10 : 92, index === OUTAGE_INDEX ? 90 : 8],
            ['MASTERCARD', 'stripe', 92, 8],
            ['VISA', 'adyen', 92, 8],
            ['VISA', 'stripe', 92, 8],
          ] as const) {
            points.push({ bucket_ms: bucketMs, value, connector, total: success + failure, success, failure, pending: 0 })
          }
        }
        return route.fulfill({ json: { ...base, dimension: 'card_network', sr_dimension: null, points } })
      },
    )
    await authedPage.goto('/analytics')
    await expect(authedPage.getByTestId('transaction-story')).toBeVisible({ timeout: 30_000 })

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

    // It opens focused on the dimension's own network, and the feed pins the drop on adyen.
    await expect(authedPage.getByRole('tab', { name: /MASTERCARD/ })).toHaveAttribute('aria-selected', 'true')
    await expect(authedPage.getByTestId('story-headline')).toContainText('any card network')
    await expect(authedPage.getByTestId('story-headline')).toContainText('adyen')
    const strips = authedPage.getByTestId('story-strip')
    await expect(strips).toHaveCount(2)
    const visa = await strips.filter({ hasText: 'VISA' }).locator('[data-severity]').evaluateAll((els) => els.map((el) => el.getAttribute('data-severity')))
    expect(visa.every((severity) => severity === 'ok')).toBe(true)
  })

  test('the headline states why approval dropped and opens the view that shows it', async ({ authedPage }) => {
    await stubDimensions(authedPage, {
      merchant_id: 'merchant_story_e2e',
      range: '1h',
      start_ms: 0,
      end_ms: 0,
      configured_fields: ['card_network'],
      dimensions: [],
      splits: ['connector', 'card_network', 'country'],
    })
    // The connector view flags adyen; the explanation finds the drop is Visa's, on every connector.
    await authedPage.route(
      (url) => url.pathname.endsWith('/analytics/transaction-timeline'),
      (route: Route) => {
        const dimension = new URL(route.request().url()).searchParams.get('dimension')
        const base = timeline((index) => ({ stripe: [92, 8], adyen: index === OUTAGE_INDEX ? [10, 90] : [92, 8] }))
        if (dimension !== 'card_network') return route.fulfill({ json: { ...base, sr_dimension: null } })
        const points = []
        for (let index = 0; index < BUCKETS; index += 1) {
          const bucketMs = base.start_ms + index * BUCKET_MS
          for (const [value, success, failure] of [
            ['VISA', index === OUTAGE_INDEX ? 30 : 92, index === OUTAGE_INDEX ? 70 : 8],
            ['MASTERCARD', 92, 8],
          ] as const) {
            points.push({ bucket_ms: bucketMs, value, connector: 'adyen', total: success + failure, success, failure, pending: 0 })
          }
        }
        return route.fulfill({ json: { ...base, dimension: 'card_network', sr_dimension: null, points } })
      },
    )
    const explained: URLSearchParams[] = []
    await authedPage.route(
      (url) => url.pathname.endsWith('/analytics/transaction-timeline/explain'),
      (route: Route) => {
        explained.push(new URL(route.request().url()).searchParams)
        return route.fulfill({
          json: {
            merchant_id: 'merchant_story_e2e',
            start_ms: 0,
            end_ms: 0,
            baseline_start_ms: 0,
            baseline_end_ms: 0,
            kind: 'concentrated',
            slice: [{ attribute: 'card_network', value: 'VISA' }],
            payments: 889,
            approval: 30.8,
            usual_approval: 93,
            share_of_drop: 0.99,
            spread: [
              { attribute: 'connector', degraded: ['adyen', 'stripe'], healthy: [], values: [] },
              { attribute: 'country', degraded: ['GB', 'US'], healthy: [], values: [] },
            ],
            siblings: [{ attribute: 'card_network', degraded: [], healthy: ['MASTERCARD', 'AMEX'], values: [] }],
            confounded: [],
            top_reason: 'Do not honor',
            mix: null,
            impact: [
              {
                currency: 'USD',
                payments: 889,
                priced_payments: 889,
                failed_payments: 615,
                excess_failed_payments: 553.2,
                attempted_amount: 88_900,
                failed_amount: 61_500,
                excess_failed_amount: 55_277,
                recovered_payments: 40,
                recovered_amount: 3_120,
              },
            ],
          },
        })
      },
    )
    // adyen's extra failures are beyond chance; stripe's few are noise and show no loss.
    const impactOf = (value: string, payments: number, failed: number, excess: number, amount: number) => ({
      value,
      currency: 'USD',
      payments,
      priced_payments: payments,
      failed_payments: failed,
      excess_failed_payments: excess,
      attempted_amount: payments * 100,
      failed_amount: failed * 100,
      excess_failed_amount: amount,
      recovered_payments: 0,
      recovered_amount: 0,
    })
    await authedPage.route(
      (url) => url.pathname.endsWith('/analytics/transaction-timeline/impact'),
      (route: Route) =>
        route.fulfill({
          json: {
            merchant_id: 'merchant_story_e2e',
            dimension: new URL(route.request().url()).searchParams.get('dimension'),
            start_ms: 0,
            end_ms: 0,
            baseline_start_ms: 0,
            baseline_end_ms: 0,
            values: [impactOf('adyen', 889, 615, 553, 55_277), impactOf('stripe', 660, 50, 4, 380)],
          },
        }),
    )
    await authedPage.goto('/analytics')
    await expect(authedPage.getByTestId('transaction-story')).toBeVisible({ timeout: 30_000 })

    // The explanation is asked for the headline incident's own window.
    await expect.poll(() => explained.length).toBeGreaterThan(0)
    const asked = explained[0]
    expect(Number(asked.get('end_ms'))).toBeGreaterThan(Number(asked.get('start_ms')))

    const headline = authedPage.getByTestId('story-headline')
    await expect(headline).toContainText('VISA failing · 30.8% approved (usually 93%)')
    // It answers why: what is failing and how, then what shows it.
    await expect(authedPage.getByTestId('story-why')).toHaveText(
      'Why: VISA cards are being declined with “Do not honor” — on every connector and country, while MASTERCARD and AMEX are normalShow me',
    )
    const impact = headline.getByTestId('story-impact')
    await expect(impact).toHaveText('$55,277 lost· $3,120 recovered by retry')
    // The tooltip names the explained slice, the extra failures and the total failed.
    await expect(impact).toHaveAttribute('title', /^Lost on VISA: .*553 more failed payments than usual; \$61,500 failed in all\./)
    const adyenStrip = authedPage.getByTestId('story-strip').filter({ hasText: 'adyen' })
    await expect(adyenStrip.getByTestId('story-strip-loss')).toHaveText('$55.3K lost')
    await expect(authedPage.getByTestId('story-strip-loss')).toHaveCount(1)
    await expect(authedPage.getByTestId('story-incident').first()).toContainText('VISA failing')

    await authedPage.getByRole('button', { name: 'Show me' }).click()
    await expect(authedPage.getByRole('button', { name: /^Split by:/ })).toContainText('Card network')
    await expect(authedPage.getByRole('tab', { name: /VISA/ })).toHaveAttribute('aria-selected', 'true')
  })

  test('the page opens on every payment cluster, and a cluster can be compared with all the others', async ({
    authedPage,
  }) => {
    const VISA_DEBIT = 'ORDER_PAYMENT, DEBIT, CARD, VISA, USD'
    await stubDimensions(authedPage, {
      merchant_id: 'merchant_story_e2e',
      range: '1h',
      start_ms: 0,
      end_ms: 0,
      configured_fields: ['card_network', 'currency'],
      dimensions: [
        { value: VISA_DEBIT, payments: 500, fixed: { payment_method: 'CARD', payment_method_type: 'DEBIT', card_network: 'VISA', currency: 'USD' }, splits: ['connector'] },
        { value: 'ORDER_PAYMENT, CREDIT, CARD, AMEX, USD', payments: 200, fixed: { payment_method: 'CARD', payment_method_type: 'CREDIT', card_network: 'AMEX', currency: 'USD' }, splits: ['connector'] },
      ],
      splits: ['connector', 'sr_dimension', 'payment_method_type', 'card_network'],
    })
    const requests: URLSearchParams[] = []
    await authedPage.route(
      (url) => url.pathname.endsWith('/analytics/transaction-timeline'),
      (route: Route) => {
        const params = new URL(route.request().url()).searchParams
        requests.push(params)
        const base = timeline(() => ({ stripe: [92, 8], adyen: [92, 8] }))
        const points = base.points.map((point, index) => ({ ...point, value: index % 2 ? VISA_DEBIT : 'ORDER_PAYMENT, CREDIT, CARD, AMEX, USD' }))
        return route.fulfill({ json: { ...base, dimension: params.get('dimension'), sr_dimension: params.get('sr_dimension'), points } })
      },
    )
    await authedPage.goto('/analytics')
    await expect(authedPage.getByTestId('transaction-story')).toBeVisible({ timeout: 30_000 })

    await expect(authedPage.getByRole('button', { name: /^Payment clusters:/ })).toContainText('All')
    await expect(authedPage.getByRole('button', { name: /^Split by:/ })).toContainText('All')
    await expect.poll(() => requests.at(-1)?.get('dimension')).toBe('sr_dimension')

    // Pick one cluster: Split by opens on "All", every cluster focused on the picked one.
    await authedPage.getByRole('button', { name: /^Payment clusters:/ }).click()
    await authedPage.getByRole('menuitemradio', { name: 'ORDER_PAYMENT · DEBIT · CARD · VISA · USD' }).click()
    await expect(authedPage.getByRole('button', { name: /^Split by:/ })).toContainText('All')
    // Same request as the default view (may be served from cache, so check the load requests).
    expect(requests.some((params) => params.get('dimension') === 'sr_dimension' && !params.get('sr_dimension') && !params.get('card_network'))).toBe(true)
    await expect(authedPage.getByRole('tab', { name: /VISA · USD/ })).toHaveAttribute('aria-selected', 'true')
    await expect(authedPage.getByTestId('story-strip')).toHaveCount(2)
    await expect(authedPage.getByTestId('story-headline')).toContainText('All payment clusters')

    // Rows show only differing parts, on one line with their rate.
    await expect(authedPage.getByText('All ORDER_PAYMENT · CARD · USD')).toBeVisible()
    const visaStrip = authedPage.getByTestId('story-strip').filter({ hasText: 'DEBIT · VISA' })
    await expect(visaStrip.getByRole('button')).toHaveAttribute('title', /^ORDER_PAYMENT · DEBIT · CARD · VISA · USD\n/)
    const name = await visaStrip.getByText('DEBIT · VISA', { exact: true }).boundingBox()
    const rate = await visaStrip.getByText(/approved$/).boundingBox()
    expect(Math.abs((name?.y ?? 0) + (name?.height ?? 0) / 2 - ((rate?.y ?? 0) + (rate?.height ?? 0) / 2))).toBeLessThan(4)
  })

  test('a thin connector failing through an incident is flagged, and traffic stopping everywhere flags no connector', async ({
    authedPage,
  }) => {
    // adyen collapses; stripe fails 4 of 5 thin buckets; then all traffic stops.
    const incident = [5, 6, 7, 8, 9]
    const stripeIncident: [number, number][] = [[0, 1], [1, 0], [0, 1], [0, 1], [0, 1]]
    await stubTimeline(
      authedPage,
      timeline((index) =>
        index >= 10
          ? { adyen: [0, 0], stripe: [0, 0] }
          : incident.includes(index)
            ? { adyen: [70, 130], stripe: stripeIncident[index - 5] }
            : { adyen: [186, 14], stripe: [45, 3] },
      ),
    )
    await authedPage.goto('/analytics')
    await expect(authedPage.getByTestId('transaction-story')).toBeVisible({ timeout: 30_000 })

    const severitiesOf = (name: string) =>
      authedPage
        .getByTestId('story-strip')
        .filter({ hasText: name })
        .locator('[data-severity]')
        .evaluateAll((els) => els.map((el) => el.getAttribute('data-severity')))
    await expect(authedPage.getByTestId('story-strip').filter({ hasText: 'stripe' }).locator('[data-severity]')).toHaveCount(BUCKETS)
    const stripe = await severitiesOf('stripe')
    const adyen = await severitiesOf('adyen')
    // stripe's thin incident buckets are flagged as one approval problem...
    for (const index of [5, 7, 8, 9]) expect(stripe[index]).not.toBe('ok')
    // ...and neither connector is flagged for the merchant-wide quiet spell.
    expect(stripe[10]).toBe('ok')
    expect(adyen[10]).toBe('ok')

    // Focusing stripe tells its incident instead of "All clear".
    await authedPage.getByRole('tab', { name: /^stripe/ }).click()
    await expect(authedPage.getByTestId('story-headline')).not.toContainText('All clear')
    await expect(authedPage.getByTestId('story-incident').first()).toContainText('Approval rate 20% over 25 min')

    // The quiet spell is still told once, on all payments.
    await authedPage.getByRole('tab', { name: /^All payments/ }).click()
    await expect(authedPage.getByTestId('story-incident').filter({ hasText: 'No traffic' })).toHaveCount(1)
  })

  test('noise and a small-sample dip stay green and the headline says all clear', async ({ authedPage }) => {
    // stripe wobbles between 88% and 94% on 100 payments a bucket. adyen sees 10 a bucket at 90%
    // and once 6 of 10: a 30-point drop, but 4 failures in 10 happens by chance ~1% of the time,
    // so the binomial test must keep it quiet.
    const wobble = [92, 90, 94, 88, 93, 91, 89, 94, 90, 92, 88, 93]
    await stubTimeline(
      authedPage,
      timeline((index) => ({
        stripe: [wobble[index], 100 - wobble[index]],
        adyen: index === OUTAGE_INDEX ? [6, 4] : [9, 1],
      })),
    )
    await authedPage.goto('/analytics')
    await expect(authedPage.getByTestId('transaction-story')).toBeVisible({ timeout: 30_000 })
    await expect(bars(authedPage)).toHaveCount(BUCKETS)

    const severities = await bars(authedPage).evaluateAll((els) => els.map((el) => el.getAttribute('data-severity')))
    expect(severities.every((severity) => severity === 'ok')).toBe(true)
    await expect(authedPage.getByTestId('story-headline')).toContainText('All clear')
    await expect(authedPage.getByTestId('story-incident')).toHaveCount(0)
    await expect(authedPage.getByTestId('story-impact')).toHaveCount(0)

    await bars(authedPage).nth(OUTAGE_INDEX).hover()
    await expect(tooltip(authedPage)).toHaveCount(0)
  })
})

test.describe('Transaction story edge cases', () => {
  test('a truncated range says so and draws no empty bars where the data stops', async ({ authedPage }) => {
    const startMs = alignedStart(12)
    await stubTimeline(
      authedPage,
      windowTimeline({ startMs, endMs: startMs + 8 * BUCKET_MS, buckets: 8, shape: steady, truncated: true }),
    )
    await authedPage.goto('/analytics')
    await expect(authedPage.getByTestId('transaction-story')).toBeVisible({ timeout: 30_000 })
    await expect(authedPage.getByTestId('story-truncated')).toContainText('Too many payments to show all of this range')
    await expect(bars(authedPage)).toHaveCount(8)
    await expect(authedPage.getByTestId('story-incident').filter({ hasText: /No traffic|Traffic down/ })).toHaveCount(0)
  })

  test('a complete range shows no truncation notice', async ({ authedPage }) => {
    const startMs = alignedStart(12)
    await stubTimeline(authedPage, windowTimeline({ startMs, endMs: startMs + 12 * BUCKET_MS, buckets: 12, shape: steady }))
    await authedPage.goto('/analytics')
    await expect(authedPage.getByTestId('transaction-story')).toBeVisible({ timeout: 30_000 })
    await expect(bars(authedPage)).toHaveCount(12)
    await expect(authedPage.getByTestId('story-truncated')).toHaveCount(0)
  })

  test('when every routing request was rejected, the rejections are still listed', async ({ authedPage }) => {
    const startMs = alignedStart(12)
    await stubTimeline(
      authedPage,
      windowTimeline({ startMs, endMs: startMs + 12 * BUCKET_MS, buckets: 12, shape: () => ({}), apiErrors: () => 40 }),
    )
    await authedPage.goto('/analytics')
    await expect(authedPage.getByTestId('transaction-story')).toBeVisible({ timeout: 30_000 })
    await expect(authedPage.getByRole('heading', { name: 'What happened' })).toBeVisible()
    await expect(authedPage.getByTestId('story-incident').filter({ hasText: 'rejected' }).first()).toBeVisible()
    // With no payments there is nothing to split.
    await expect(authedPage.getByRole('heading', { name: /^By / })).toHaveCount(0)
  })

  test("merchant-wide rejections are not blamed on a focused connector", async ({ authedPage }) => {
    const startMs = alignedStart(12)
    await stubTimeline(
      authedPage,
      windowTimeline({
        startMs,
        endMs: startMs + 12 * BUCKET_MS,
        buckets: 12,
        shape: () => ({ adyen: [184, 16], stripe: [10, 0] }),
        apiErrors: (index) => (index === OUTAGE_INDEX ? 6 : 0),
      }),
    )
    await authedPage.goto('/analytics')
    await expect(authedPage.getByTestId('transaction-story')).toBeVisible({ timeout: 30_000 })
    await expect(authedPage.getByTestId('story-incident').filter({ hasText: 'rejected' })).toHaveCount(1)

    await authedPage.getByRole('tab', { name: /^stripe/ }).click()
    await expect(authedPage.getByTestId('story-incident').filter({ hasText: 'rejected' })).toHaveCount(0)
    const severities = await bars(authedPage).evaluateAll((els) => els.map((el) => el.getAttribute('data-severity')))
    expect(severities.every((severity) => severity === 'ok')).toBe(true)
  })

  test('missing outcomes link to the pending payments only', async ({ authedPage }) => {
    // Old enough for outcomes to be overdue.
    const startMs = alignedStart(36)
    await stubTimeline(
      authedPage,
      windowTimeline({
        startMs,
        endMs: startMs + 12 * BUCKET_MS,
        buckets: 12,
        shape: (index) => (index === OUTAGE_INDEX ? { adyen: [92, 8, 100], stripe: [46, 4] } : steady()),
      }),
    )
    await authedPage.goto('/analytics')
    await expect(authedPage.getByTestId('transaction-story')).toBeVisible({ timeout: 30_000 })
    const incident = authedPage.getByTestId('story-incident').filter({ hasText: 'missing outcomes' }).first()
    await expect(incident).toBeVisible()
    const link = incident.getByRole('link', { name: /View 100 pending payments/ })
    await expect(link).toBeVisible()
    await expect(link).toHaveAttribute('href', /outcome=pending/)
  })

  test('a last bucket cut short by the window end is not a traffic drop', async ({ authedPage }) => {
    // A past window ending a fifth of the way into its last bucket, which holds a fifth of the traffic.
    const startMs = alignedStart(36)
    await stubTimeline(
      authedPage,
      windowTimeline({
        startMs,
        endMs: startMs + 11 * BUCKET_MS + BUCKET_MS / 5,
        buckets: 12,
        shape: (index) => (index === 11 ? { adyen: [37, 3], stripe: [9, 1] } : steady()),
      }),
    )
    await authedPage.goto('/analytics')
    await expect(authedPage.getByTestId('transaction-story')).toBeVisible({ timeout: 30_000 })
    await expect(bars(authedPage)).toHaveCount(12)
    await expect(authedPage.getByTestId('story-incident').filter({ hasText: /No traffic|Traffic down/ })).toHaveCount(0)
    await expect(authedPage.getByTestId('story-headline')).toContainText('All clear')
  })
})
