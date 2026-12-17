// Run: node --test scripts/contract-run-plan.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'

import { contractRunPlan } from '../src/lib/contractRunPlan.ts'

test('a $1k/day contract on 10s days over 4 days runs at 20/s, $5, 800 payments', () => {
  assert.deepEqual(contractRunPlan(1000, 10, 40), { rate: 20, ticket: 5, totalPayments: 800 })
})

test('rate × ticket delivers the declared volume within half a ticket a second', () => {
  for (const [daily, day] of [[1000, 10], [200000, 30], [250, 10], [37, 10], [200000, 86400]]) {
    const { rate, ticket } = contractRunPlan(daily, day, null)
    assert.ok(rate >= 1 && rate <= 20 && Number.isInteger(ticket) && ticket >= 1)
    assert.ok(Math.abs(rate * ticket - daily / day) <= ticket / 2 + 1e-9, `${daily}/${day}`)
  }
})

test('the ticket is whole, so the page does not round it away', () => {
  // $25/s: was 20/s × $1.25, which the page rounded to $1 and delivered 20% short.
  assert.deepEqual(contractRunPlan(250, 10, null), { rate: 13, ticket: 2, totalPayments: null })
  assert.deepEqual(contractRunPlan(37, 10, null), { rate: 4, ticket: 1, totalPayments: null })
  assert.deepEqual(contractRunPlan(5, 60, null), { rate: 1, ticket: 1, totalPayments: null })
})
