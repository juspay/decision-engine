import { useEffect, useRef, useState } from 'react'
import { useNavigate, useSearchParams } from 'react-router-dom'
import { Loader2, XCircle } from 'lucide-react'
import { apiErrorMessage, apiFetch } from '../lib/api'
import { AuthResponse, useCompleteSignIn } from '../hooks/useCompleteSignIn'
import { AUTH_PRIMARY_BUTTON, AuthCardLayout, AuthStatus } from '../components/auth/AuthCardLayout'
import {
  isTwoFactorChallenge,
  TwoFactorChallenge,
  TwoFactorFlow,
} from '../components/auth/TwoFactorFlow'

/** Where the sign-in email lands: redeems the single-use link, then any second factor still owed. */
export function MagicLinkPage() {
  const [searchParams] = useSearchParams()
  const navigate = useNavigate()
  const completeSignIn = useCompleteSignIn()
  const [challenge, setChallenge] = useState<TwoFactorChallenge | null>(null)
  const [error, setError] = useState<string | null>(null)
  const redeemedToken = useRef<string | null>(null)

  useEffect(() => {
    const token = searchParams.get('token')
    // Single-use, so a second run (StrictMode, a re-render) must not spend it again.
    if (token === redeemedToken.current) return
    redeemedToken.current = token

    if (!token) {
      setError('This link is missing its token. Use the link from your email.')
      return
    }

    apiFetch<AuthResponse | TwoFactorChallenge>('/auth/magic-link/verify', {
      method: 'POST',
      body: JSON.stringify({ token }),
    })
      .then((res) => (isTwoFactorChallenge(res) ? setChallenge(res) : completeSignIn(res)))
      .catch((err: unknown) => setError(apiErrorMessage(err, 'Sign-in failed')))
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [searchParams])

  const backToSignIn = () => navigate('/login', { replace: true })

  if (challenge) {
    return (
      <AuthCardLayout>
        <TwoFactorFlow challenge={challenge} onAuthenticated={(session) => completeSignIn(session)} onCancel={backToSignIn} />
      </AuthCardLayout>
    )
  }

  return (
    <AuthCardLayout size="status">
      {error ? (
        <AuthStatus
          icon={XCircle}
          tone="error"
          title="Sign-in failed"
          action={
            <div className="pt-2">
              <button onClick={backToSignIn} className={AUTH_PRIMARY_BUTTON}>
                Back to sign in
              </button>
            </div>
          }
        >
          {error} Request a new link from the sign-in page.
        </AuthStatus>
      ) : (
        <AuthStatus icon={Loader2} tone="progress" spin title="Signing you in">
          Hang on while we check your link…
        </AuthStatus>
      )}
    </AuthCardLayout>
  )
}
