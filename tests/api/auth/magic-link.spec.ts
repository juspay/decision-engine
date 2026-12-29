import { test, expect, factory, poll } from '../../fixtures/test'
import type { ApiClient } from '../../fixtures/api-client'
import { emailedMagicLinkToken, searchSignInEmails } from '../../helpers/mailpit'
import { Authenticator } from '../../helpers/totp'

/** Magic-link sign-in on the passwords-off instance (API_BASE_URL_MAGIC_LINK); accounts are made on the main one. */

const ML = process.env.API_BASE_URL_MAGIC_LINK || 'http://localhost:8095'
const MAILPIT = process.env.MAILPIT_URL || 'http://localhost:8025'
const PASSWORD = 'Password123!'
const sentTo = (email: string) => `A magic link has been sent to ${email}`

test.beforeAll(async ({ request }) => {
  const reachable = await request.get(`${ML}/health`).then((r) => r.ok(), () => false)
  if (!process.env.CI) test.skip(!reachable, `magic-link instance not running at ${ML}`)
  expect(reachable, `magic-link instance not running at ${ML}`).toBe(true)
})

/** An account made where passwords work; only the email matters on the magic-link instance. */
async function existingUser(api: ApiClient): Promise<string> {
  const email = `${factory.merchantId('ml')}@example.com`.toLowerCase()
  const r = await api.anonymous().raw('POST', '/auth/signup', { body: { email, password: PASSWORD } })
  expect(r.body.token, 'signup returns a session').toBeTruthy()
  return email
}

const bearer = (token: string) => ({ Authorization: `Bearer ${token}` })

/** Requests a link for `email`, opens it, and completes 2FA setup; returns the session and app. */
async function signInByLink(api: ApiClient, email: string) {
  const anon = api.anonymous()
  await anon.raw('POST', `${ML}/auth/magic-link`, { body: { email } })
  const held = await anon.raw('POST', `${ML}/auth/magic-link/verify`, {
    body: { token: await emailedMagicLinkToken(api, email) },
  })
  expect(held.body.next_step, JSON.stringify(held.body)).toBe('setup_totp')
  const authenticator = new Authenticator(held.body.secret)
  const enabled = await anon.raw('POST', `${ML}/auth/2fa/totp/enable`, {
    body: { flow_token: held.body.flow_token, totp: authenticator.code() },
  })
  return { session: enabled.body.session, authenticator }
}

test.describe('Magic-link sign-in (API, password_login_enabled = false)', () => {
  test('the link leads into two-factor setup, then a code on every later sign-in', async ({ api }) => {
    const email = await existingUser(api)
    const anon = api.anonymous()

    const sent = await anon.raw('POST', `${ML}/auth/magic-link`, { body: { email: email.toUpperCase() } })
    expect(sent.status).toBe(200)
    expect(sent.body.message).toBe(sentTo(email))

    const token = await emailedMagicLinkToken(api, email)
    const held = await anon.raw('POST', `${ML}/auth/magic-link/verify`, { body: { token } })
    expect(held.status).toBe(200)
    expect(held.body.two_factor_required).toBe(true)
    expect(held.body.next_step).toBe('setup_totp')
    expect(held.body.token, 'the link alone is not a session').toBeUndefined()

    const again = await anon.raw('POST', `${ML}/auth/magic-link/verify`, { failOnStatusCode: false, body: { token } })
    expect(again.status, 'the link is single-use').toBe(400)

    const authenticator = new Authenticator(held.body.secret)
    const enabled = await anon.raw('POST', `${ML}/auth/2fa/totp/enable`, {
      body: { flow_token: held.body.flow_token, totp: authenticator.code() },
    })
    expect(enabled.body.recovery_codes).toHaveLength(8)
    const me = await anon.raw('GET', `${ML}/auth/me`, { headers: bearer(enabled.body.session.token) })
    expect(me.body.email).toBe(email)
    expect(me.body.email_verified).toBe(true)

    // Next time: a new link, then a code from the app.
    await anon.raw('POST', `${ML}/auth/magic-link`, { body: { email } })
    const next = await anon.raw('POST', `${ML}/auth/magic-link/verify`, {
      body: { token: await emailedMagicLinkToken(api, email, token) },
    })
    expect(next.body.next_step).toBe('verify_totp')
    const session = await anon.raw('POST', `${ML}/auth/2fa/verify`, {
      body: { flow_token: next.body.flow_token, totp: authenticator.code() },
    })
    expect(session.body.email).toBe(email)
  })

  test('an unknown email gets the same answer, and is told by email that signup is invite-only', async ({ api }) => {
    const email = `${factory.merchantId('ml-none')}@example.com`.toLowerCase()
    const r = await api.anonymous().raw('POST', `${ML}/auth/magic-link`, { body: { email } })
    expect(r.status).toBe(200)
    expect(r.body.message, 'same answer as for an account').toBe(sentTo(email))

    const notice = await poll(
      () => api.raw('GET', `${MAILPIT}/api/v1/search`, { failOnStatusCode: false, qs: { query: `to:"${email}" subject:"Sign up"` } }),
      (res) => res.status === 200 && res.body.messages?.length > 0,
      { message: `no invite-only email reached Mailpit for ${email}`, timeout: 20_000, interval: 500 },
    )
    const message = await api.raw('GET', `${MAILPIT}/api/v1/message/${notice.body.messages[0].ID}`)
    expect(message.body.HTML).toContain('invite-only')
    expect(message.body.HTML).not.toContain('magic-link?token=')
    const signIn = await searchSignInEmails(api, email)
    expect(signIn.body.messages ?? [], 'no sign-in link for an email with no account').toHaveLength(0)
  })

  test('the server tells the dashboard which form to show', async ({ api }) => {
    const off = await api.anonymous().raw('GET', `${ML}/auth/options`)
    expect(off.body).toEqual({ password_login_enabled: false })
    const on = await api.anonymous().raw('GET', '/auth/options')
    expect(on.body).toEqual({ password_login_enabled: true })
  })

  test('a made-up token is refused', async ({ api }) => {
    const r = await api.anonymous().raw('POST', `${ML}/auth/magic-link/verify`, {
      failOnStatusCode: false,
      body: { token: 'not-a-real-token' },
    })
    expect(r.status).toBe(400)
  })

  test('every password flow is refused', async ({ api }) => {
    const email = await existingUser(api)
    const anon = api.anonymous()

    const login = await anon.raw('POST', `${ML}/auth/login`, { failOnStatusCode: false, body: { email, password: PASSWORD } })
    expect(login.status).toBe(403)
    expect(login.body.token).toBeUndefined()

    const forgot = await anon.raw('POST', `${ML}/auth/forgot-password`, { failOnStatusCode: false, body: { email } })
    expect(forgot.status).toBe(403)

    const reset = await anon.raw('POST', `${ML}/auth/reset-password`, {
      failOnStatusCode: false,
      body: { token: 'anything', new_password: 'NewPassword123!' },
    })
    expect(reset.status).toBe(403)

    const { session } = await signInByLink(api, email)
    const change = await anon.raw('POST', `${ML}/auth/change-password`, {
      failOnStatusCode: false,
      headers: bearer(session.token),
      body: { current_password: PASSWORD, new_password: 'NewPassword123!' },
    })
    expect(change.status).toBe(403)
  })

  test('an invited member gets no password, and signs in by link', async ({ api, merchant }) => {
    const invitee = `invitee-ml-${merchant.id}@example.com`.toLowerCase()
    const invited = await api.raw('POST', `${ML}/merchant/members/invite`, { body: { email: invitee, role: 'member' } })
    expect(invited.status).toBe(200)
    expect(invited.body.is_new_user).toBe(true)
    expect(invited.body.password).toBeUndefined()

    const invite = await poll(
      () => api.raw('GET', `${MAILPIT}/api/v1/search`, { failOnStatusCode: false, qs: { query: `to:"${invitee}" subject:"invited"` } }),
      (r) => r.status === 200 && r.body.messages?.length > 0,
      { message: `no invite email reached Mailpit for ${invitee}`, timeout: 20_000, interval: 500 },
    )
    const message = await api.raw('GET', `${MAILPIT}/api/v1/message/${invite.body.messages[0].ID}`)
    expect(message.body.HTML).not.toContain('Temporary password')

    const { session } = await signInByLink(api, invitee)
    expect(session.email).toBe(invitee)
    expect(session.merchants.some((m: { merchant_id: string }) => m.merchant_id === merchant.id)).toBe(true)
  })
})
