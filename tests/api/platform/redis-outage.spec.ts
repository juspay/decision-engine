import { execFileSync } from 'node:child_process'
import { test, expect, factory } from '../../fixtures/test'
import type { ApiClient } from '../../fixtures/api-client'
import { decideBody } from '../../helpers/decide'

/**
 * Routing while Redis cannot answer. This instance (API_BASE_URL_REDIS_OUTAGE) runs on a Redis of its
 * own, compose's `redis-outage` container, which these tests pause and stop:
 * - /decide-gateway refuses with 503 SCORES_UNAVAILABLE instead of routing on default scores;
 * - /decide answers with the request's connectors and reports the success-rate step as failed;
 * - neither waits for the routing deadline (`server.routing_request_timeout_ms`, which answers 504);
 * - both route on scores again once Redis answers, without a restart.
 */

const POD = process.env.API_BASE_URL_REDIS_OUTAGE || 'http://localhost:8096'
const CONTAINER = process.env.REDIS_OUTAGE_CONTAINER || 'decision-engine-redis-outage'
const CONNECTORS = ['stripe', 'adyen', 'checkout']
/** Well under the 2 s routing deadline. */
const ANSWERED_WITHIN_MS = 1_500

// The tests share one Redis that each of them takes down.
test.describe.configure({ mode: 'serial' })

let merchantId: string
let service: ApiClient

test.beforeAll(async ({ request }) => {
  // Undoes an outage left behind by an aborted run.
  restoreRedis()
  const reachable = await request.get(`${POD}/health`).then((r) => r.ok(), () => false)
  // CI always starts this instance; a local run without it skips instead of failing.
  if (!process.env.CI) test.skip(!reachable, `Redis-outage instance not running at ${POD}`)
  expect(reachable, `Redis-outage instance not running at ${POD}`).toBe(true)
})

test.beforeEach(async ({ api }) => {
  service = api.asService()
  merchantId = factory.merchantId('redis_outage')
  // Configured through this instance: it clears its cached config through its own Redis, which the
  // suite's other instances do not share.
  const configure = (path: string, body: unknown) => service.raw('POST', `${POD}${path}`, { body })
  await configure('/merchant-account/create', { merchant_id: merchantId, gateway_success_rate_based_decider_input: null })
  await configure('/rule/create', { merchant_id: merchantId, config: { type: 'successRate', data: factory.srConfigData() } })
  await configure('/rule/create', { merchant_id: merchantId, config: { type: 'elimination', data: factory.eliminationConfigData() } })
  await configure(`/merchant-account/${merchantId}/features/sr-routing`, { enabled: true })
  // Both endpoints route on scores before Redis is taken down.
  await expectRoutesOnScores()
})

test.afterEach(async () => {
  restoreRedis()
  await service.cleanupTestData(merchantId)
})

function docker(...args: string[]) {
  execFileSync('docker', args, { stdio: 'pipe' })
}

/** Starts and unpauses the container, whatever state a test left it in. */
function restoreRedis() {
  for (const command of ['start', 'unpause']) {
    try {
      docker(command, CONTAINER)
    } catch {
      // Already in that state.
    }
  }
}

async function decideGateway() {
  const started = Date.now()
  const r = await service.raw('POST', `${POD}/decide-gateway`, {
    failOnStatusCode: false,
    body: factory.srDecideGatewayRequest({ merchantId, eligibleGatewayList: CONNECTORS }),
  })
  return { ...r, elapsedMs: Date.now() - started }
}

async function decide() {
  const started = Date.now()
  const r = await service.raw('POST', `${POD}/decide`, {
    failOnStatusCode: false,
    headers: { 'x-connected-merchant-id': merchantId },
    body: decideBody(factory.paymentId('redis_outage'), CONNECTORS),
  })
  return { ...r, elapsedMs: Date.now() - started }
}

/** Polls until both endpoints route on scores: Redis reconnects in the background. */
async function expectRoutesOnScores() {
  await expect.poll(async () => (await decideGateway()).status, { timeout: 20_000, intervals: [500] }).toBe(200)
  await expect.poll(async () => (await decide()).body.success_rate?.status, { timeout: 20_000, intervals: [500] })
    .toBe('applied')
}

async function expectRefusedAndRoutedAround() {
  // Scores read in the last 75 ms are served from memory, so the first refusal can trail the outage.
  await expect.poll(async () => (await decideGateway()).status, { timeout: 5_000, intervals: [200] }).toBe(503)
  const gateway = await decideGateway()
  expect(gateway.status, JSON.stringify(gateway.body)).toBe(503)
  expect(gateway.body.error_info?.code).toBe('SCORES_UNAVAILABLE')
  expect(JSON.stringify(gateway.body).toLowerCase()).not.toContain('redis')
  expect(gateway.elapsedMs).toBeLessThan(ANSWERED_WITHIN_MS)

  const routed = await decide()
  expect(routed.status, JSON.stringify(routed.body)).toBe(200)
  expect(routed.body.success_rate?.status).toBe('failed')
  expect(routed.body.outcome?.reason).toBe('success_rate_unavailable')
  expect(routed.body.connectors.map((c: { connector: string }) => c.connector).sort()).toEqual([...CONNECTORS].sort())
  expect(routed.elapsedMs).toBeLessThan(ANSWERED_WITHIN_MS)
}

test('a Redis that stops answering refuses score-based decisions, and routing resumes when it answers', async () => {
  test.setTimeout(90_000)
  docker('pause', CONTAINER)
  await expectRefusedAndRoutedAround()

  docker('unpause', CONTAINER)
  await expectRoutesOnScores()
})

test('a Redis that is gone refuses score-based decisions, and routing resumes when it is back', async () => {
  test.setTimeout(90_000)
  docker('kill', CONTAINER)
  await expectRefusedAndRoutedAround()

  docker('start', CONTAINER)
  await expectRoutesOnScores()
})
