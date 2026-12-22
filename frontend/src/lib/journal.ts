// Resolve only on successful responses. Keep the server's groups and means.
// Calendar keys are local dates. UTC arithmetic here only counts calendar days.
export interface Row {
  day: string
  happiness: number | null
  steps: number | null
}

export type Edit = Partial<Omit<Row, 'day'> & { note: string | null }>

export interface Day extends Omit<Row, 'steps'> {
  note: string | null
  steps: null | {
    total: number
    unit: 'steps'
    source: string
    complete: boolean
    observed_at: string | null
  }
}

export interface Group {
  dates: string[]
  count: number
  mean: number | null
}

export interface Week {
  start: string
  threshold: number
  days: Row[]
  at_or_above: Group
  below: Group
  excluded: Omit<Group, 'mean'>
}

export interface Journal {
  // GET and PATCH /api/v1/days/{day}, JSON bodies
  read(day: string): Promise<Day>
  save(day: string, edit: Edit): Promise<Day>
  // GET /api/v1/comparisons/steps?start={start}&threshold={threshold}
  compare(start: string, threshold: number): Promise<Week>
}

export const maxSteps = 2147483647

export function shift(day: string, offset: number) {
  const date = new Date(day + 'T00:00:00Z')
  date.setUTCDate(date.getUTCDate() + offset)
  return date.toISOString().split('T')[0]
}

export function label(day: string, style: Intl.DateTimeFormatOptions) {
  return new Date(day + 'T00:00:00Z').toLocaleDateString('en-GB', { ...style, timeZone: 'UTC' })
}

export function changes(day: Day, note: string, rating: string, steps: string, confirm: boolean) {
  const edit: Edit = {}
  if (note !== (day.note ?? '')) edit.note = note.trim() || null
  if (rating !== String(day.happiness ?? '')) edit.happiness = rating ? Number(rating) : null
  if (confirm || steps !== String(day.steps?.total ?? '')) edit.steps = steps ? Number(steps) : null
  return edit
}

export type Outcome = 'completed' | 'skipped' | null
export type Definition = { id: number, name: string, end_day: string | null }

export interface HabitRow {
  day: string
  happiness: number | null
  outcome: Outcome
  reason: 'missing_outcome' | 'missing_rating' | 'missing_both' | 'outside_period' | null
}

export interface HabitWeek {
  start: string
  habit_id: number
  completed: Group
  skipped: Group
  excluded: Omit<Group, 'mean'>
  outside: Omit<Group, 'mean'>
  days: HabitRow[]
}
