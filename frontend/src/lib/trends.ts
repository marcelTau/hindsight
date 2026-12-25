import { label, type Definition } from './journal.ts'

export const presets = [
  ['week', 'Week'], ['month', 'Month'], ['year', 'Year'],
  ['3-months', '3 months'], ['6-months', '6 months'], ['custom', 'Custom'],
] as const

export const metrics = {
  happiness: { name: 'Happiness', unit: '/ 10', color: '#166557' },
  steps: { name: 'Steps', unit: 'steps', color: '#905224' },
  energy: { name: 'Calories', unit: 'kcal', color: '#905264' },
  weight: { name: 'Weight', unit: 'kg', color: '#395e9b' },
}

export type Metric = keyof typeof metrics
type Preset = typeof presets[number][0]
export type Range = { start: string, end: string }
export type TrendRoute = {
  preset: Preset, anchor: string, offset: number, range: Range,
  metrics: Metric[], habits: number[], focus?: string,
}
type Total = { value: number, complete: boolean }
export type Weight = { value: number, unit: 'kg' | 'lb' }
export type TrendDay = {
  day: string, happiness: number | null, steps: Total | null, energy: Total | null,
  weights: Weight[], checked: number[],
}
export type Snapshot = Range & { habits: Definition[], days: TrendDay[] }

export const firstDay = '0001-01-01'
export const lastDay = '9999-12-31'
const dayMs = 86400000
const utc = (day: string) => new Date(day + 'T00:00:00Z')
const iso = (date: Date) => date.toISOString().split('T')[0]
const withinCalendar = (date: Date) => {
  const year = date.getUTCFullYear()
  if (year < 1) return firstDay
  if (year > 9999) return lastDay
  return iso(date)
}
const dateOffset = (day: string, count: number) => new Date(+utc(day) + count * dayMs)

export function validDay(day: string) {
  return /^\d{4}-\d{2}-\d{2}$/.test(day) && day >= firstDay
    && Number.isFinite(+utc(day)) && iso(utc(day)) === day
}

function monthsFrom(day: string, count: number) {
  const date = utc(day)
  const targetDay = date.getUTCDate()
  date.setUTCDate(1)
  date.setUTCMonth(date.getUTCMonth() + count + 1, 0)
  date.setUTCDate(Math.min(targetDay, date.getUTCDate()))
  return date
}

export function validRange({ start, end }: Range) {
  return validDay(start) && validDay(end) && start <= end && (+utc(end) - +utc(start)) / dayMs < 3660
}

export function presetRange(preset: Exclude<Preset, 'custom'>, anchor: string, offset = 0): Range | undefined {
  let start: Date
  let end: Date
  if (preset === 'week') {
    start = dateOffset(anchor, -((utc(anchor).getUTCDay() + 6) % 7) - offset * 7)
    end = new Date(+start + 6 * dayMs)
  } else if (preset === 'month' || preset === 'year') {
    const months = preset === 'month' ? 1 : 12
    start = monthsFrom(preset === 'month' ? anchor.slice(0, 7) + '-01' : anchor.slice(0, 4) + '-01-01',
      -offset * months)
    if (!Number.isFinite(+start) || start.getUTCFullYear() < 1) return
    end = new Date(+monthsFrom(iso(start), months) - dayMs)
  } else {
    const months = preset === '3-months' ? 3 : 6
    end = monthsFrom(anchor, -offset * months)
    start = new Date(+monthsFrom(anchor, -(offset + 1) * months) + dayMs)
  }
  if (!Number.isFinite(+end) || end.getUTCFullYear() < 1) return
  return { start: withinCalendar(start), end: offset ? withinCalendar(end) : anchor }
}

export function trendsRoute(hash: string, today: string): TrendRoute {
  const params = new URLSearchParams(hash.split('?')[1])
  const requested = params.get('range')
  const preset = presets.find(([id]) => id === requested)?.[0] ?? 'month'
  const requestedAnchor = params.get('anchor') ?? ''
  const anchor = validDay(requestedAnchor) && requestedAnchor <= today ? requestedAnchor : today
  const requestedOffset = Number(params.get('back'))
  const offset = Number.isSafeInteger(requestedOffset) && requestedOffset >= 0 && requestedOffset <= 522000
    ? requestedOffset : 0
  const metricsParam = params.get('metrics')
  const selection = metricsParam === null ? ['happiness', 'steps'] : metricsParam.split(',')
  const parsedMetrics = (Object.keys(metrics) as Metric[]).filter(key => selection.includes(key))
  const habits = [...new Set((params.get('habits') ?? '').split(',').filter(id => /^[1-9]\d*$/.test(id))
    .map(Number).filter(Number.isSafeInteger))]
  const focus = params.get('day') ?? ''
  const custom = { start: params.get('start') ?? '', end: params.get('end') ?? '' }
  const range = preset === 'custom' ? (validRange(custom) ? custom : presetRange('month', anchor)!)
    : presetRange(preset, anchor, offset)
  const bounds = range ?? presetRange(preset === 'custom' ? 'month' : preset, anchor)!
  return {
    preset, anchor, offset: range && preset !== 'custom' ? offset : 0, range: bounds,
    metrics: parsedMetrics, habits, focus: validDay(focus) && focus >= bounds.start && focus <= bounds.end
      ? focus : undefined,
  }
}

export function trendsLink(state: TrendRoute) {
  const params = new URLSearchParams({ range: state.preset, anchor: state.anchor })
  if (state.preset === 'custom') {
    params.set('start', state.range.start)
    params.set('end', state.range.end)
  } else if (state.offset) {
    params.set('back', String(state.offset))
  }
  params.set('metrics', state.metrics.join(','))
  if (state.habits.length) params.set('habits', state.habits.join(','))
  if (state.focus) params.set('day', state.focus)
  return '#analytics/trends?' + params
}

export function adjacent(state: TrendRoute, direction: -1 | 1): TrendRoute | undefined {
  const { preset, range, anchor } = state
  const offset = preset === 'custom' ? 0 : state.offset - direction
  if (offset < 0) return
  const span = (+utc(range.end) - +utc(range.start)) / dayMs + 1
  const start = dateOffset(range.start, span * direction)
  const end = dateOffset(range.end, span * direction)
  const bounds = preset === 'custom'
    ? { start: iso(start), end: iso(end) }
    : presetRange(preset, anchor, offset)
  if (bounds && validRange(bounds)) return { ...state, offset, range: bounds, focus: undefined }
}

export const rangeLabel = (day: string) => label(day, { day: 'numeric', month: 'short', year: 'numeric' })
export const monthLabel = (day: string) => label(day, { month: 'long', year: 'numeric' })

export type Bucket = { key: string, days: TrendDay[] }

export function buckets(days: TrendDay[], monthly: boolean): Bucket[] {
  const groups: Bucket[] = []
  for (const day of days) {
    const key = monthly ? day.day.slice(0, 7) : day.day
    const last = groups.at(-1)
    if (last?.key === key) last.days.push(day)
    else groups.push({ key, days: [day] })
  }
  return groups
}

export const weightKg = (weight: Weight) => weight.value * (weight.unit === 'lb' ? 0.45359237 : 1)
export const weightMean = (weights: Weight[]) => weights.length
  ? weights.reduce((sum, weight) => sum + weightKg(weight), 0) / weights.length : null
export const isActive = (day: TrendDay, habit: Definition) =>
  day.day >= habit.start_day && (habit.end_day === null || day.day <= habit.end_day)

export function reading(day: TrendDay, metric: Metric): Total | null {
  if (metric === 'steps' || metric === 'energy') return day[metric]
  const value = metric === 'weight' ? weightMean(day.weights) : day.happiness
  return value === null ? null : { value, complete: true }
}

export type Coverage = { value: number | null, eligible: number, included: number, partial: number }

export function metricCoverage(days: TrendDay[], metric: Metric): Coverage {
  let sum = 0
  let included = 0
  let partial = 0
  for (const day of days) {
    const observation = reading(day, metric)
    if (observation?.complete) {
      included++
      sum += observation.value
    } else if (observation) partial++
  }
  return { value: included ? sum / included : null, eligible: days.length, included, partial }
}

export function habitCoverage(days: TrendDay[], habit: Definition): Coverage {
  let eligible = 0
  let included = 0
  for (const day of days) {
    if (!isActive(day, habit)) continue
    eligible++
    if (day.checked.includes(habit.id)) included++
  }
  return { value: eligible ? included / eligible * 100 : null, eligible, included, partial: 0 }
}
