/**
 * Stands in for Hyperswitch's cards API (`GET /cards/{bin}`) for the e2e suite's servers, so no
 * test calls a real Hyperswitch, and counts the lookups each BIN gets.
 *
 * - A BIN starting `99` gets its card info (200).
 * - A BIN starting `98` gets a 500.
 * - Any other BIN is unknown (404), so the suite's other payments go unenriched.
 *
 * `GET /calls/{bin}` answers `{ "calls": n }`, the lookups that BIN has had.
 *
 * Run: `node tests/helpers/cards-stub.js [port]` (default 4455).
 */
const http = require('http')

const port = Number(process.argv[2]) || 4455
const calls = new Map()

const send = (res, status, body) => {
  res.writeHead(status, { 'content-type': 'application/json' })
  res.end(JSON.stringify(body))
}

http
  .createServer((req, res) => {
    const [, resource, bin] = (req.url || '').split('?')[0].split('/')
    if (resource === 'health') return send(res, 200, { ok: true })
    if (resource === 'calls' && bin) return send(res, 200, { calls: calls.get(bin) || 0 })
    if (resource !== 'cards' || !bin) return send(res, 404, { error: 'not found' })

    calls.set(bin, (calls.get(bin) || 0) + 1)
    if (bin.startsWith('99')) {
      return send(res, 200, {
        card_iin: bin,
        card_network: 'Visa',
        card_type: 'CREDIT',
        card_sub_type: 'CLASSIC',
        card_segment_type: 'Consumer',
        country_code: 'US',
        numeric_country_code: '840',
      })
    }
    if (bin.startsWith('98')) return send(res, 500, { error: 'unavailable' })
    return send(res, 404, { error: 'unknown BIN' })
  })
  .listen(port)
