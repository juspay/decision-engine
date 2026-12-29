import { createHmac } from 'node:crypto'

const STEP_SECONDS = 30

// ---- TOTP (RFC 6238: SHA-1, 6 digits, 30-second steps — what the server uses) -------------------

function base32Decode(input: string): Buffer {
  const alphabet = 'ABCDEFGHIJKLMNOPQRSTUVWXYZ234567'
  let bits = 0
  let value = 0
  const out: number[] = []
  for (const char of input.replace(/=+$/, '').toUpperCase()) {
    value = (value << 5) | alphabet.indexOf(char)
    bits += 5
    if (bits >= 8) {
      out.push((value >>> (bits - 8)) & 0xff)
      bits -= 8
    }
  }
  return Buffer.from(out)
}

function codeAt(secret: string, step: number): string {
  const counter = Buffer.alloc(8)
  counter.writeBigUInt64BE(BigInt(step))
  const mac = createHmac('sha1', base32Decode(secret)).update(counter).digest()
  const offset = mac[mac.length - 1] & 0x0f
  return String((mac.readUInt32BE(offset) & 0x7fffffff) % 1_000_000).padStart(6, '0')
}

const currentStep = () => Math.floor(Date.now() / 1000 / STEP_SECONDS)

/**
 * The server refuses a code whose step was already used, and accepts one step either side of the
 * current one. Hands out a code for an unused step in that window, preferring the newest so it stays
 * valid the longest.
 */
export class Authenticator {
  private used = new Set<number>()
  constructor(readonly secret: string) {}

  code(): string {
    const now = currentStep()
    const step = [now + 1, now, now - 1].find((s) => !this.used.has(s))
    if (step === undefined) throw new Error('every step in the window is used; wait for the next one')
    this.used.add(step)
    return codeAt(this.secret, step)
  }

  /** A code no step in the window produces. */
  wrongCode(): string {
    const now = currentStep()
    const valid = new Set([now - 1, now, now + 1].map((s) => codeAt(this.secret, s)))
    for (let n = 0; ; n++) {
      const candidate = String(n).padStart(6, '0')
      if (!valid.has(candidate)) return candidate
    }
  }
}
