import { maxSteps, shift } from './journal.ts'
import { trendsRoute, validDay } from './trends.ts'

export function weekStart(day: string) {
  const weekday = new Date(day + 'T00:00:00Z').getUTCDay()
  const monday = shift(day, -((weekday + 6) % 7))
  return monday > '9999-12-25' ? '9999-12-25' : monday
}

export function trackLink(day: string, from?: string) {
  return '#track/' + day + (from ? '?' + new URLSearchParams({ from }) : '')
}

export function route(hash: string, today: string) {
  const [path, query] = hash.split('?')
  const [page, day, filter, habit] = path.split('/')
  if (path === '#analytics/trends') {
    return { analytics: true as const, trends: trendsRoute(hash, today) }
  }
  if (page === '#analytics') {
    return {
      analytics: true as const,
      habit: /^[1-9]\d*$/.test(habit) && Number.isSafeInteger(Number(habit)) ? Number(habit) : undefined,
      start: validDay(day) && day <= '9999-12-25' ? day : weekStart(today),
      threshold: /^\d+$/.test(filter) && Number(filter) <= maxSteps ? Number(filter) : 5000,
    }
  }
  const back = page === '#track' ? new URLSearchParams(query).get('from') : null
  return {
    analytics: false as const, day: page === '#track' && validDay(day) ? day : today,
    ...(back?.split('?')[0] === '#analytics/trends' ? { back } : {}),
  }
}
