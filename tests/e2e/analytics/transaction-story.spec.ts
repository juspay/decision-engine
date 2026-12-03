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
