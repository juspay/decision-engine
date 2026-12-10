import { test, expect } from '../../fixtures/test'

/**
 * Smoke check: the decision-engine API is up and healthy. This is the cheapest possible
 * reliability signal — if it fails, nothing else in the suite is meaningful.
 *
 * Both health routes are nested OUTSIDE the auth middleware, which is what makes them usable as a
 * load-balancer probe; auth-guards.spec.ts asserts that stays true.
 */
test.describe('Health (API smoke)', () => {
  test('GET /health returns 200', async ({ api }) => {
    const r = await api.raw('GET', '/health', { failOnStatusCode: false })
    expect(r.status).toBe(200)
    expect(r.body.message).toBe('Health is good')
  })

  test('GET /health/ready reports the server as up', async ({ api }) => {
    const r = await api.raw('GET', '/health/ready', { failOnStatusCode: false })

    // Readiness answers 400 (not 503) while draining. The suite only ever runs against a live server,
    // so anything other than Up here means the stack came up wrong.
    expect(r.status).toBe(200)
    expect(r.body.message).toBe('Up')
  })
})
