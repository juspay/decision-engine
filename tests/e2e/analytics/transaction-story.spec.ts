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

    await authedPage.getByRole('button', { name: /^Dimension:/ }).click()
    await authedPage.getByRole('menuitemradio', { name: 'ORDER_PAYMENT · CREDIT · CARD · VISA · USD' }).click()
    await expect.poll(() => requested.at(-1)).toBe(VISA_CREDIT)

    // Inside one dimension only connector varies, so it is the only split.
    await authedPage.getByRole('button', { name: /^Split by:/ }).click()
    await expect(authedPage.getByRole('menu', { name: 'Split by' }).getByRole('menuitemradio')).toHaveText(['Connector'])
    await authedPage.keyboard.press('Escape')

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

    await authedPage.getByRole('button', { name: /^Dimension:/ }).click()
    await authedPage.getByRole('menuitemradio', { name: 'ORDER_PAYMENT · DEBIT · CARD · MASTERCARD · USD · THREE_DS' }).click()
    await authedPage.getByRole('button', { name: /^Split by:/ }).click()
    await expect(authedPage.getByRole('menu', { name: 'Split by' }).getByRole('menuitemradio')).toHaveText([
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

    await bars(authedPage).nth(OUTAGE_INDEX).hover()
    await expect(tooltip(authedPage)).toHaveCount(0)
  })
})
