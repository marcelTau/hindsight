import { maxSteps, shift } from './journal.ts'

export function weekStart(day: string) {
  const weekday = new Date(day + 'T00:00:00Z').getUTCDay()
  const monday = shift(day, -((weekday + 6) % 7))
  return monday > '9999-12-25' ? '9999-12-25' : monday
}

function valid(day: string) {
  return /^\d{4}-\d{2}-\d{2}$/.test(day) && day >= '0001-01-01'
    && Number.isFinite(Date.parse(day)) && shift(day, 0) === day
}

export function route(hash: string, today: string) {
  const [page, day, filter, habit] = hash.split('/')
  if (page === '#analytics') {
    return {
      analytics: true as const,
      habit: /^[1-9]\d*$/.test(habit) && Number.isSafeInteger(Number(habit)) ? Number(habit) : undefined,
      start: valid(day) && day <= '9999-12-25' ? day : weekStart(today),
      threshold: /^\d+$/.test(filter) && Number(filter) <= maxSteps ? Number(filter) : 5000,
    }
  }
  return { analytics: false as const, day: page === '#track' && valid(day) ? day : today }
}
