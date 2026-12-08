import { execFileSync } from 'node:child_process'
import { randomUUID } from 'node:crypto'
import { test, expect } from '../../fixtures/test'
import type { ApiClient } from '../../fixtures/api-client'

/**
 * A settlement-report job whose instance stopped mid-run stays `processing` with no one to finish
 * it, and the connector's re-delivery is deduplicated. The ingest worker releases such jobs:
 * - a webhook job is queued again and runs, up to three times;
 * - a manual upload, whose file only the stopped instance had, fails with "upload the report again";
 * - a job that is still being worked on is left alone.
 *
 * An abandoned job can't be produced through the API, so the rows are written straight to Postgres
 * with an old `updated_at`.
 */

/** Compose's Postgres container, found by its service label, so the project name doesn't matter. */
function postgresContainer(): string | undefined {
  if (process.env.POSTGRES_CONTAINER) return process.env.POSTGRES_CONTAINER
  try {
    const out = execFileSync(
      'docker',
      ['ps', '-q', '--filter', 'label=com.docker.compose.service=postgresql'],
      { stdio: 'pipe' },
    )
    return out.toString().trim().split('\n')[0] || undefined
  } catch {
    return undefined
  }
}

const container = postgresContainer()

function sql(statement: string) {
  execFileSync(
    'docker',
    ['exec', '-i', container!, 'psql', '-v', 'ON_ERROR_STOP=1', '-U', 'db_user', '-d', 'decision_engine_db', '-c', statement],
    { stdio: 'pipe' },
  )
}

type Job = { source: string; attempts?: number; ageMinutes: number }

/** Writes a `processing` row for `merchantId` last updated `ageMinutes` ago, and returns its id. */
function insertProcessing(merchantId: string, { source, attempts = 0, ageMinutes }: Job): string {
  const id = randomUUID()
  const notification = source === 'manual' ? 'NULL' : `'${id}'`
  sql(
    `INSERT INTO cost_ingestion (id, merchant_id, connector, account, source, notification_id, report_ref, status, attempts, created_at, updated_at)
     VALUES ('${id}', '${merchantId}', 'adyen', 'acc_stale', '${source}', ${notification}, 'ref_${id}', 'processing', ${attempts},
             NOW() - INTERVAL '${ageMinutes} minutes', NOW() - INTERVAL '${ageMinutes} minutes')`,
  )
  return id
}

async function job(api: ApiClient, merchantId: string, id: string) {
  const r = await api.raw('GET', `/merchant-account/${merchantId}/cost-ingestions`)
  expect(r.status).toBe(200)
  return (r.body as any[]).find((row) => row.id === id)
}

test.describe('Cost ingestion — abandoned jobs (API)', () => {
  test.beforeAll(() => {
    // CI always runs Postgres in compose; a run against another database skips instead of failing.
    if (!process.env.CI) test.skip(!container, 'no compose Postgres container to write rows into')
    expect(container, 'no compose Postgres container to write rows into').toBeTruthy()
  })

  test('the worker releases abandoned jobs and leaves running ones alone', async ({ api, merchant }) => {
    test.setTimeout(120_000)
    const webhook = insertProcessing(merchant.id, { source: 'webhook', ageMinutes: 120 })
    const exhausted = insertProcessing(merchant.id, { source: 'webhook', attempts: 3, ageMinutes: 120 })
    const manual = insertProcessing(merchant.id, { source: 'manual', ageMinutes: 120 })
    const running = insertProcessing(merchant.id, { source: 'webhook', ageMinutes: 1 })
    try {
      // Released and run again: it now fails on its own merits (this account has no credentials),
      // not as an interrupted job.
      await expect
        .poll(async () => (await job(api, merchant.id, webhook))?.status, { timeout: 90_000 })
        .toBe('failed')
      expect((await job(api, merchant.id, webhook)).last_error).not.toContain('interrupted')

      expect(await job(api, merchant.id, exhausted)).toMatchObject({
        status: 'failed',
        last_error: expect.stringContaining('not retried again'),
      })
      expect(await job(api, merchant.id, manual)).toMatchObject({
        status: 'failed',
        last_error: expect.stringContaining('upload the report again'),
      })
      expect((await job(api, merchant.id, running)).status).toBe('processing')
    } finally {
      sql(`DELETE FROM cost_ingestion WHERE merchant_id = '${merchant.id}'`)
    }
  })
})
