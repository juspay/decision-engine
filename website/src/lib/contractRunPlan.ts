/** How a contract run is driven so rate × ticket = daily volume / contract-day length. */

/** The fastest pace a contract run is set to: what a browser sustains against a remote backend. */
export const MAX_CONTRACT_RUN_RATE = 20

export type ContractRunPlan = {
  /** Payments per second (the simulator throttles to this). */
  rate: number
  /** Whole major units per payment. */
  ticket: number
  /** Payments that fill `runSecs`, or null when no run length was given. */
  totalPayments: number | null
}

export function contractRunPlan(
  dailyVolume: number,
  daySecs: number,
  runSecs: number | null,
): ContractRunPlan | null {
  if (!(dailyVolume > 0) || !(daySecs > 0)) return null
  const perSec = dailyVolume / daySecs
  // Whole-unit ticket (the page's amount is an integer); off by at most half a ticket a second.
  const ticket = Math.max(1, Math.ceil(perSec / MAX_CONTRACT_RUN_RATE))
  const rate = Math.min(MAX_CONTRACT_RUN_RATE, Math.max(1, Math.round(perSec / ticket)))
  const totalPayments = runSecs != null && runSecs > 0 ? Math.ceil(rate * runSecs) : null
  return { rate, ticket, totalPayments }
}
