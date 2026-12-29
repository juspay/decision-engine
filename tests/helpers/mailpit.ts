import { expect } from '@playwright/test'
import type { ApiClient } from '../fixtures/api-client'
import { poll } from './poll'

const MAILPIT = process.env.MAILPIT_URL || 'http://localhost:8025'

export const searchSignInEmails = (api: ApiClient, email: string) =>
  api.raw('GET', `${MAILPIT}/api/v1/search`, {
    failOnStatusCode: false,
    qs: { query: `to:"${email}" subject:"sign-in link"` },
  })

/** The token from the newest sign-in email sent to `email`, waiting past `previous` if given. */
export async function emailedMagicLinkToken(api: ApiClient, email: string, previous?: string): Promise<string> {
  let token: string | undefined
  await poll(
    async () => {
      const search = await searchSignInEmails(api, email)
      if (search.status !== 200 || !search.body.messages?.length) return { status: 404, body: null }
      const message = await api.raw('GET', `${MAILPIT}/api/v1/message/${search.body.messages[0].ID}`)
      token = /\/magic-link\?token=([A-Za-z0-9-]+)/.exec(message.body.HTML)?.[1]
      return { status: token && token !== previous ? 200 : 404, body: null }
    },
    (r) => r.status === 200,
    { message: `no new sign-in email reached Mailpit for ${email}`, timeout: 20_000, interval: 500 },
  )
  expect(token, 'the email carries a sign-in link').toBeTruthy()
  return token as string
}
