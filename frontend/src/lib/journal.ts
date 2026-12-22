// Resolve only on successful responses. Keep the server's groups and means.
// Calendar keys are local dates. UTC arithmetic here only counts calendar days.
export interface Row {
  day: string
  happiness: number | null
  steps: number | null
}

export type Reflection = { id: number, wording: string, answer: string }
export type Writing = { tags: string[], reflections: Reflection[], tag: string }
type ResponseEdit = Reflection | { id: number, answer: null }
export type Edit = Partial<Omit<Row, 'day'> & {
  note: string | null
  tags: string[]
  reflections: ResponseEdit[]
}>

export function withTag(tags: string[], input: string) {
  const name = input.trim()
  if (!name || tags.some(tag => tag.toLowerCase() === name.toLowerCase())) return tags
  return [...tags, name]
}

export function writingChanges(day: Day, draft: Writing): Edit {
  const edit: Edit = {}
  const tags = withTag(draft.tags, draft.tag)
  if (tags.length !== day.tags.length || tags.some(tag => !day.tags.includes(tag))) edit.tags = tags
  const responses: ResponseEdit[] = []
  for (const saved of day.reflections) {
    if (!draft.reflections.some(item => item.id === saved.id && item.answer.trim())) {
      responses.push({ id: saved.id, answer: null })
    }
  }
  for (const item of draft.reflections) {
    if (item.answer.trim() && !day.reflections.some(old => old.id === item.id && old.answer === item.answer)) {
      responses.push(item)
    }
  }
  if (responses.length) edit.reflections = responses
  return edit
}

export interface Day extends Omit<Row, 'steps'>, Omit<Writing, 'tag'> {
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
