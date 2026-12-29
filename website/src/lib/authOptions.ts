import { useEffect, useState } from 'react'
import { apiFetch } from './api'
import { passwordLoginEnabled as builtDefault } from './appConfig'

let known: boolean | null = null
let loading: Promise<boolean> | null = null

/** Asks the server whether it accepts passwords; the build's guess stands in until it answers. */
function loadPasswordLoginEnabled(): Promise<boolean> {
  loading ??= apiFetch<{ password_login_enabled: boolean }>('/auth/options')
    .then((res) => (known = res.password_login_enabled))
    .catch(() => builtDefault)
  return loading
}

/** Whether this deployment signs in with a password, or only by an emailed link. */
export function usePasswordLoginEnabled(): boolean {
  const [enabled, setEnabled] = useState(known ?? builtDefault)
  useEffect(() => {
    void loadPasswordLoginEnabled().then(setEnabled)
  }, [])
  return enabled
}
