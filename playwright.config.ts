import { defineConfig, devices } from '@playwright/test'
import { SUPER_ADMIN_EMAIL } from './tests/fixtures/super-admin'

/**
 * Playwright config for Decision Engine e2e.
 *
 * Datastores (Postgres/Redis/Kafka/ClickHouse) are brought up out of band — by `docker compose` in
 * CI, or by `scripts/run-e2e.js` locally. The two APPLICATION processes are started by the
 * `webServer` block below, so Playwright owns their readiness and teardown.
 *
 * `reuseExistingServer` is on outside CI: if you already have the API and dashboard running, Playwright
 * attaches to them instead of starting its own. Set PW_NO_WEBSERVER=1 to opt out entirely (e.g. when
 * run-e2e.js has already booted everything).
 *
 * Two projects:
 *   - `api` — no browser; API-contract specs in tests/api (baseURL = decision-engine API).
 *   - `ui`  — chromium; user-journey specs in tests/e2e (baseURL = dashboard UI).
 *
 * Local: `node scripts/run-e2e.js source` (or `just e2e`),
 * or against an already-up stack: `npx playwright test --project=api`.
 */

const API_BASE_URL = process.env.API_BASE_URL || 'http://localhost:8080'
// A second instance on the same datastores, for the specs that check behaviour across instances.
const API_BASE_URL_B = process.env.API_BASE_URL_B || 'http://localhost:8099'
// A third instance with two-factor authentication required, for tests/api/auth/two-factor.spec.ts.
const API_BASE_URL_2FA = process.env.API_BASE_URL_2FA || 'http://localhost:8097'
// Password sign-in off, as sandbox and production run, for the magic-link tests in tests/api/auth/two-factor.spec.ts.
const API_BASE_URL_MAGIC_LINK = process.env.API_BASE_URL_MAGIC_LINK || 'http://localhost:8095'
// A fourth instance on a Redis of its own (compose's `redis-outage`), which
// tests/api/platform/redis-outage.spec.ts pauses and stops. Started in CI; locally only with
// PW_REDIS_OUTAGE=1, after `docker compose up -d redis-outage`.
const API_BASE_URL_REDIS_OUTAGE = process.env.API_BASE_URL_REDIS_OUTAGE || 'http://localhost:8096'
const REDIS_OUTAGE_PORT = process.env.REDIS_OUTAGE_PORT || '6380'
const START_REDIS_OUTAGE_INSTANCE = !!(process.env.CI || process.env.PW_REDIS_OUTAGE)
const UI_BASE_URL = process.env.UI_BASE_URL || 'http://localhost:5173'
// tests/helpers/cards-stub.js, standing in for Hyperswitch's cards API for every API instance.
const CARDS_STUB_URL = process.env.CARDS_STUB_URL || 'http://localhost:4455'
const CARDS_STUB_ENV = { DECISION_ENGINE__HYPERSWITCH_SERVICE__BASE_URL: CARDS_STUB_URL }

/**
 * Start the app processes ourselves unless something else already owns them — `run-e2e.js` boots the
 * whole stack via oneclick.sh, so it sets PW_NO_WEBSERVER to stay in charge.
 */
const webServer = process.env.PW_NO_WEBSERVER
  ? undefined
  : [
      {
        command: `node tests/helpers/cards-stub.js ${new URL(CARDS_STUB_URL).port}`,
        url: `${CARDS_STUB_URL}/health`,
        reuseExistingServer: !process.env.CI,
      },
      {
        // Built by CI's `cargo build --no-default-features --features postgres` step.
        command: './target/debug/open_router',
        url: `${API_BASE_URL}/health`,
        reuseExistingServer: !process.env.CI,
        // A debug build on a loaded runner needs well over the 60s default to finish booting.
        timeout: 180_000,
        stdout: 'pipe' as const,
        stderr: 'pipe' as const,
        // Inject the super-admin roster for the super-admin-view spec, so the test identity lives
        // with the tests instead of in shipped config. A custom serde deserializer on
        // UserAuthConfig.super_admin_emails (src/config.rs) accepts this comma-separated string.
        // Merged over process.env, so CI's other DECISION_ENGINE__ overrides still apply.
        env: {
          ...(process.env as Record<string, string>),
          ...CARDS_STUB_ENV,
          DECISION_ENGINE__USER_AUTH__SUPER_ADMIN_EMAILS: SUPER_ADMIN_EMAIL,
          // This instance runs the settlement ingest worker; a short tick keeps
          // tests/api/cost/stale-ingestion.spec.ts from waiting out the 60s default.
          DECISION_ENGINE__COST_INGESTION__WORKER_INTERVAL_SECS: '2',
        },
      },
      {
        // The second instance, for tests/api/routing/multi-pod.spec.ts. Like a production pod that
        // doesn't own them, it runs no singleton background workers.
        command: './target/debug/open_router',
        url: `${API_BASE_URL_B}/health`,
        reuseExistingServer: !process.env.CI,
        timeout: 180_000,
        stdout: 'pipe' as const,
        stderr: 'pipe' as const,
        env: {
          ...(process.env as Record<string, string>),
          ...CARDS_STUB_ENV,
          DECISION_ENGINE__SERVER__PORT: new URL(API_BASE_URL_B).port,
          DECISION_ENGINE__VOLUME_COMMITMENT__ENABLED: 'false',
          DECISION_ENGINE__COST_INGESTION__WORKER_ENABLED: 'false',
          DECISION_ENGINE__USER_AUTH__SUPER_ADMIN_EMAILS: SUPER_ADMIN_EMAIL,
        },
      },
      {
        // The two-factor instance, for tests/api/auth/two-factor.spec.ts. Same datastores, with
        // two-factor authentication required and email sent to the Mailpit that CI starts beside the
        // datastores (config/development.toml's [email.smtp] already points at it). A separate process
        // because the mode is per deployment: on the suite's own server, every login would be held.
        command: './target/debug/open_router',
        url: `${API_BASE_URL_2FA}/health`,
        reuseExistingServer: !process.env.CI,
        timeout: 180_000,
        stdout: 'pipe' as const,
        stderr: 'pipe' as const,
        env: {
          ...(process.env as Record<string, string>),
          ...CARDS_STUB_ENV,
          DECISION_ENGINE__SERVER__PORT: new URL(API_BASE_URL_2FA).port,
          DECISION_ENGINE__VOLUME_COMMITMENT__ENABLED: 'false',
          DECISION_ENGINE__COST_INGESTION__WORKER_ENABLED: 'false',
          DECISION_ENGINE__EMAIL__ACTIVE_EMAIL_CLIENT: 'smtp',
          DECISION_ENGINE__USER_AUTH__TWO_FACTOR_AUTH__MODE: 'required',
          // A test key: it seals only the secrets of the throwaway users this spec creates.
          DECISION_ENGINE__USER_AUTH__TWO_FACTOR_AUTH__SECRET_KEY:
            '000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f',
        },
      },
      {
        // The magic-link instance: passwords off (so 2FA required), email to Mailpit.
        command: './target/debug/open_router',
        url: `${API_BASE_URL_MAGIC_LINK}/health`,
        reuseExistingServer: !process.env.CI,
        timeout: 180_000,
        stdout: 'pipe' as const,
        stderr: 'pipe' as const,
        env: {
          ...(process.env as Record<string, string>),
          ...CARDS_STUB_ENV,
          DECISION_ENGINE__SERVER__PORT: new URL(API_BASE_URL_MAGIC_LINK).port,
          DECISION_ENGINE__VOLUME_COMMITMENT__ENABLED: 'false',
          DECISION_ENGINE__COST_INGESTION__WORKER_ENABLED: 'false',
          DECISION_ENGINE__EMAIL__ACTIVE_EMAIL_CLIENT: 'smtp',
          DECISION_ENGINE__USER_AUTH__PASSWORD_LOGIN_ENABLED: 'false',
          // Passwords off makes two-factor authentication required, which needs its key.
          DECISION_ENGINE__USER_AUTH__TWO_FACTOR_AUTH__SECRET_KEY:
            '000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f',
        },
      },
      ...(START_REDIS_OUTAGE_INSTANCE ? [{
        // The Redis-outage instance. Same database, its own Redis, no background workers.
        command: './target/debug/open_router',
        url: `${API_BASE_URL_REDIS_OUTAGE}/health`,
        reuseExistingServer: !process.env.CI,
        timeout: 180_000,
        stdout: 'pipe' as const,
        stderr: 'pipe' as const,
        env: {
          ...(process.env as Record<string, string>),
          ...CARDS_STUB_ENV,
          DECISION_ENGINE__SERVER__PORT: new URL(API_BASE_URL_REDIS_OUTAGE).port,
          DECISION_ENGINE__REDIS__PORT: REDIS_OUTAGE_PORT,
          DECISION_ENGINE__VOLUME_COMMITMENT__ENABLED: 'false',
          DECISION_ENGINE__COST_INGESTION__WORKER_ENABLED: 'false',
        },
      }] : []),
      {
        command: 'npm --prefix website run dev',
        url: UI_BASE_URL,
        reuseExistingServer: !process.env.CI,
        timeout: 180_000,
        stdout: 'pipe' as const,
        stderr: 'pipe' as const,
      },
    ]

export default defineConfig({
  testDir: 'tests',
  testMatch: '**/*.spec.ts',
  fullyParallel: true,
  forbidOnly: !!process.env.CI,
  retries: process.env.CI ? 2 : 0,
  workers: Number(process.env.PW_WORKERS) || (process.env.CI ? 1 : undefined),
  reporter: [['list'], ['html', { open: 'never' }]],
  webServer,
  timeout: 60_000,
  expect: { timeout: 10_000 },
  use: {
    // Sent to APIRequestContext and page.goto for relative URLs. Overridden per-project.
    baseURL: API_BASE_URL,
    trace: 'on-first-retry',
    screenshot: 'only-on-failure',
    actionTimeout: 15_000,
    navigationTimeout: 30_000,
    extraHTTPHeaders: {
      'x-tenant-id': 'public',
    },
  },
  projects: [
    {
      name: 'api',
      testDir: 'tests/api',
      use: {
        baseURL: API_BASE_URL,
      },
    },
    {
      // Pure logic shared with the dashboard; needs no server, but runs with the rest.
      name: 'unit',
      testDir: 'tests/unit',
    },
    {
      name: 'ui',
      testDir: 'tests/e2e',
      use: {
        ...devices['Desktop Chrome'],
        baseURL: UI_BASE_URL,
        viewport: { width: 1280, height: 720 },
      },
    },
  ],
})
