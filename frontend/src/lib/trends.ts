import { label, type Definition } from './journal.ts'

export const presets = [
  ['week', 'Week'], ['month', 'Month'], ['year', 'Year'],
  ['3-months', '3 months'], ['6-months', '6 months'], ['custom', 'Custom'],
] as const

export const smoothingChoices = [
  ['auto', 'Automatic'], ['raw', 'Raw'], ['7', '7 days'], ['14', '14 days'], ['30', '30 days'],
] as const

const nutrients = {
  energy: { name: 'Calories', unit: 'kcal' },
  protein: { name: 'Protein', unit: 'g' },
  caffeine: { name: 'Caffeine', unit: 'mg' },
}

export type Nutrition = keyof typeof nutrients
const whole = Intl.NumberFormat('en-GB', { maximumFractionDigits: 0 })

export function formatMetric(value: number, metric: Metric | undefined, fallback: Intl.NumberFormat) {
  return (metric && Object.hasOwn(nutrients, metric) ? whole : fallback).format(value)
}

export const metrics = {
  happiness: { name: 'Happiness', unit: '/ 10' },
  steps: { name: 'Steps', unit: 'steps' },
  ...nutrients,
  weight: { name: 'Weight', unit: 'kg' },
}

export type Metric = keyof typeof metrics
const minimumSpans = { happiness: 10, steps: 2000, energy: 500, protein: 25, caffeine: 50, weight: 2 }
type Preset = typeof presets[number][0]
export type Smoothing = typeof smoothingChoices[number][0]
export type Aggregation = 'daily' | 'monthly' | 7 | 14 | 30
export type Range = { start: string, end: string }
export type TrendRoute = {
  preset: Preset, anchor: string, offset: number, range: Range,
  metrics: Metric[], habits: number[], focus?: string,
  smoothing: Smoothing, scale: 'original' | 'relative', baseline?: Range,
}
type Total = { value: number }
export type Weight = { value: number, unit: 'kg' | 'lb' }
export type TrendDay = {
  day: string, happiness: number | null, steps: Total | null, energy: Total | null,
  protein: Total | null, caffeine: Total | null, weights: Weight[], checked: number[],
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
  const smoothing = smoothingChoices.find(([id]) => id === params.get('smooth'))?.[0] ?? 'auto'
  const baseline = { start: params.get('base-start') ?? '', end: params.get('base-end') ?? '' }
  return {
    preset, anchor, offset: range && preset !== 'custom' ? offset : 0, range: bounds,
    metrics: parsedMetrics, habits, focus: validDay(focus) && focus >= bounds.start && focus <= bounds.end
      ? focus : undefined,
    smoothing, scale: params.get('scale') === 'relative' ? 'relative' : 'original',
    baseline: validRange(baseline) ? baseline : undefined,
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
  if (state.smoothing !== 'auto') params.set('smooth', state.smoothing)
  if (state.scale === 'relative') params.set('scale', state.scale)
  if (state.baseline) {
    params.set('base-start', state.baseline.start)
    params.set('base-end', state.baseline.end)
  }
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
export const inspectorLabel = (day: string, crossYear: boolean) => label(day, {
  weekday: 'short', day: 'numeric', month: 'short', ...(crossYear ? { year: 'numeric' } : {}),
})
export const axisDate = (key: string, monthly: boolean, crossYear: boolean) =>
  label(monthly ? key + '-01' : key, {
    month: 'short', ...(!monthly ? { day: 'numeric' } : {}), ...(crossYear ? { year: 'numeric' } : {}),
  })

export function aggregation({ preset, range, smoothing }: TrendRoute): Aggregation {
  if (smoothing === 'raw') return 'daily'
  if (smoothing === '7') return 7
  if (smoothing === '14') return 14
  if (smoothing === '30') return 30
  if (preset === 'year') return 'monthly'
  const days = (+utc(range.end) - +utc(range.start)) / dayMs + 1
  if (days <= 7) return 'daily'
  if (days <= 100) return 7
  if (days <= 190) return 14
  return 30
}

export function trailingMean(values: (number | null)[], window: number) {
  let total = 0
  let observations = 0
  const minimum = Math.ceil(window / 2)
  return values.map((value, index) => {
    const expired = values[index - window]
    if (expired != null) {
      total -= expired
      observations--
    }
    if (value !== null) {
      total += value
      observations++
    }
    return {
      value: value !== null && observations >= minimum ? total / observations : null,
      observations,
      days: Math.min(index + 1, window),
    }
  })
}

export function relativeChange(value: number | null, baseline: number | null) {
  return value === null || baseline === null || baseline === 0 ? null
    : (value - baseline) / baseline * 100
}

export function scaleBounds(values: (number | null)[], metric: Metric | undefined, relative: boolean) {
  if (!relative && metric === 'happiness') return { min: 0, max: 10, interval: 5 }
  if (!relative && !metric) return { min: 0, max: 100, interval: 50 }
  const present = values.filter((value): value is number => value !== null && Number.isFinite(value))
  const minimumSpan = metric && !relative ? minimumSpans[metric] : 10
  if (!present.length) return { min: 0, max: minimumSpan, interval: minimumSpan / 2 }
  const low = Math.min(...present)
  const high = Math.max(...present)
  if (metric === 'weight' && !relative) {
    // Keep at least 400 g in view so a flat series or rounding noise stays readable.
    const range = high - low
    const margin = Math.max(range * .1, (.4 - range) / 2)
    // Round outwards in 20 g units so the middle tick also fits two decimals.
    const lower = Math.max(0, Math.floor((low - margin) * 50))
    const upper = Math.max(lower + 20, Math.ceil((high + margin) * 50))
    return { min: lower / 50, max: upper / 50, interval: (upper - lower) / 100 }
  }
  const padding = Math.max(0, minimumSpan - (high - low)) / 2
  const min = relative ? Math.min(0, low - padding) : 0
  const max = Math.max(relative ? 0 : min + minimumSpan, high + padding)
  const span = (max - min) / 3
  const magnitude = 10 ** Math.floor(Math.log10(span))
  const step = ([1, 2, 2.5, 5, 10].find(factor => factor * magnitude >= span) ?? 10) * magnitude
  return { min: Math.floor(min / step) * step, max: Math.ceil(max / step) * step, interval: step }
}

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

export function habitMark(day: TrendDay, habit: Definition) {
  if (!isActive(day, habit)) return 'inactive'
  return day.checked.includes(habit.id) ? 'checked' : 'unchecked'
}

export function reading(day: TrendDay, metric: Metric): number | null {
  if (metric === 'weight') return weightMean(day.weights)
  if (metric === 'happiness') return day.happiness
  return day[metric]?.value ?? null
}

export type Coverage = { value: number | null, eligible: number, included: number }

export function metricCoverage(days: TrendDay[], metric: Metric): Coverage {
  let sum = 0
  let included = 0
  for (const day of days) {
    const observation = reading(day, metric)
    if (observation !== null) {
      included++
      sum += observation
    }
  }
  return { value: included ? sum / included : null, eligible: days.length, included }
}

export function habitCoverage(days: TrendDay[], habit: Definition): Coverage {
  let eligible = 0
  let included = 0
  for (const day of days) {
    if (!isActive(day, habit)) continue
    eligible++
    if (day.checked.includes(habit.id)) included++
  }
  return { value: eligible ? included / eligible * 100 : null, eligible, included }
}
