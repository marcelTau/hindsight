import { flushSync, mount, unmount } from 'svelte'
import App from '../App.svelte'
import { liveJournal, type JournalRequest } from './live.ts'

type Session = { login: string, account_key: string, binding: string, health_setup?: boolean }

const sessionOptions = {
  cache: 'no-store',
  credentials: 'same-origin',
  redirect: 'error',
  referrerPolicy: 'same-origin',
} as const

const changeKey = 'hindsight.session-changed'

async function readSession(signal: AbortSignal): Promise<Session | undefined> {
  const response = await fetch('/auth/session', { ...sessionOptions, signal })
  if (response.status === 401 || response.status === 403) return
  if (!response.ok) throw new Error('Session check failed')
  const session: Session | null = await response.json()
  if (!session || typeof session.login !== 'string' || !session.login
    || typeof session.account_key !== 'string' || !session.account_key
    || typeof session.binding !== 'string' || !session.binding) {
    throw new Error('Invalid session response')
  }
  return session
}

export function startHousehold(target: HTMLElement, notice: HTMLElement) {
  let session: Session | undefined
  let journal: { app: Record<string, unknown>, lifetime: AbortController } | undefined
  let verification: AbortController | undefined
  let leaving = false
  let signingOut = false
  let suspended = false
  const message = notice.querySelector('p')!
  const retry = notice.querySelector('button')!
  const accountLink = notice.querySelector('a')!

  function showNotice(text: string, canRetry = false) {
    target.hidden = true
    target.inert = true
    notice.hidden = false
    message.textContent = text
    retry.hidden = !canRetry
    accountLink.hidden = !canRetry
  }

  function conceal() {
    target.hidden = true
    target.inert = true
    notice.hidden = true
  }

  function unmountJournal() {
    if (journal) {
      journal.lifetime.abort()
      const { app } = journal
      journal = undefined
      flushSync(() => { void unmount(app) })
    }
    delete document.documentElement.dataset.theme
  }

  function leave() {
    leaving = true
    conceal()
    verification?.abort()
    unmountJournal()
    if (session) {
      try {
        sessionStorage.removeItem('hindsight.trends.' + session.account_key)
      } catch {
        // Tab storage may be disabled.
      }
    }
    location.replace('/')
  }

  async function signOut(binding: string) {
    if (signingOut || leaving || suspended || target.inert) return
    signingOut = true
    conceal()
    verification?.abort()
    unmountJournal()
    showNotice('Signing out…')
    try {
      const response = await fetch('/auth/logout', {
        ...sessionOptions,
        method: 'POST',
        headers: { 'X-Hindsight-Session': binding },
        keepalive: true,
      })
      if (response.status === 204) {
        try {
          localStorage.setItem(changeKey, crypto.randomUUID())
        } catch {
          // A different tab also checks its session when brought forward.
        }
        leave()
      } else if (response.status === 401 || response.status === 403) {
        leave()
      } else {
        throw new Error('Sign-out failed')
      }
    } catch {
      if (!suspended) showNotice('Could not confirm sign-out.', true)
    } finally {
      signingOut = false
    }
  }

  function mountJournal({ account_key, binding, health_setup }: Session) {
    const lifetime = new AbortController()
    const request: JournalRequest = async (path, options) => {
      lifetime.signal.throwIfAborted()
      const headers = new Headers(options?.headers)
      headers.set('X-Hindsight-Session', binding)
      const signal = options?.signal ? AbortSignal.any([lifetime.signal, options.signal]) : lifetime.signal
      const response = await fetch('/api/v1/' + path, { ...options, ...sessionOptions, headers, signal })
      lifetime.signal.throwIfAborted()
      if (response.status === 401 || response.status === 403) leave()
      if (!response.ok) throw new Error('Journal request failed')
      const data = await response.json()
      lifetime.signal.throwIfAborted()
      return data
    }

    const app = mount(App, {
      target,
      props: {
        journal: liveJournal(request), request, accountKey: account_key,
        signOut: () => signOut(binding), healthSetup: health_setup === true,
      },
    })
    journal = { app, lifetime }
  }

  async function verify(background = false) {
    if (leaving || signingOut || suspended || verification || document.hidden) return
    if (!background || !journal) showNotice('Checking your session…')
    const check = new AbortController()
    verification = check
    try {
      const current = await readSession(check.signal)
      if (check.signal.aborted || document.hidden) return
      if (!current || (session && (current.binding !== session.binding || current.account_key !== session.account_key
        || current.login !== session.login))) {
        leave()
        return
      }

      session = current
      target.hidden = false
      target.inert = false
      notice.hidden = true
      if (!journal) mountJournal(current)
    } catch {
      if (!check.signal.aborted && !document.hidden) showNotice('Could not check your session.', true)
    } finally {
      if (verification === check) verification = undefined
    }
  }

  function recheck() {
    verification?.abort()
    verification = undefined
    void verify()
  }

  retry.addEventListener('click', recheck)
  document.addEventListener('visibilitychange', () => {
    if (document.hidden) {
      verification?.abort()
      verification = undefined
      conceal()
    } else {
      void verify()
    }
  })
  window.addEventListener('focus', () => { void verify() })
  window.addEventListener('storage', event => {
    if (event.key === changeKey) recheck()
  })
  window.addEventListener('pagehide', () => {
    suspended = true
    verification?.abort()
    verification = undefined
    conceal()
    unmountJournal()
  })
  window.addEventListener('pageshow', () => {
    suspended = false
    void verify()
  })
  window.setInterval(() => { if (journal) void verify(true) }, 30_000)

  conceal()
  void verify()
}
