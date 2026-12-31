import assert from 'node:assert/strict'
import test from 'node:test'
import { route, trackLink } from '../src/lib/navigation.ts'
import {
  adjacent, aggregation, axisDate, buckets, formatMetric, habitCoverage, inspectorLabel, metricCoverage, presetRange,
  reading, relativeChange, scaleBounds, trailingMean, trendsLink, trendsRoute, validRange, type TrendDay,
} from '../src/lib/trends.ts'

test('nutrient labels round to whole units while other measurements retain precision', () => {
  const decimals = Intl.NumberFormat('en-GB')
  assert.equal(formatMetric(1234.5, 'energy', decimals), '1,235')
  assert.equal(formatMetric(82.49, 'protein', decimals), '82')
  assert.equal(formatMetric(45.75, 'caffeine', decimals), '46')
  assert.equal(formatMetric(0, 'caffeine', decimals), '0')
  assert.equal(formatMetric(62.125, 'weight', decimals), '62.125')
  assert.equal(formatMetric(14.25, undefined, decimals), '14.25')
})

test('calendar periods use local date keys and inclusive boundaries', () => {
  const leap = '2024-02-29'
  assert.deepEqual(presetRange('week', leap), { start: '2024-02-26', end: leap })
  assert.deepEqual(presetRange('week', leap, 1), { start: '2024-02-19', end: '2024-02-25' })
  assert.deepEqual(presetRange('month', leap), { start: '2024-02-01', end: leap })
  assert.deepEqual(presetRange('year', leap, 1), { start: '2023-01-01', end: '2023-12-31' })
  assert.deepEqual(presetRange('3-months', '2024-05-31'), { start: '2024-03-01', end: '2024-05-31' })
  assert.deepEqual(presetRange('3-months', '2024-05-31', 1), { start: '2023-12-01', end: leap })
  assert.deepEqual(presetRange('6-months', '2024-03-31'), { start: '2023-10-01', end: '2024-03-31' })
  for (const preset of ['week', 'month', 'year', '3-months', '6-months'] as const) {
    const current = trendsRoute('#analytics/trends?range=' + preset, '2024-05-31')
    assert.deepEqual(adjacent(adjacent(current, -1)!, 1), current)
    assert.equal(adjacent(current, 1), undefined)
    const first = trendsRoute('#analytics/trends?range=' + preset, '0001-01-01')
    assert.deepEqual(first.range, { start: '0001-01-01', end: '0001-01-01' })
    assert.equal(adjacent(first, -1), undefined)
  }
  assert.equal(adjacent(trendsRoute('#analytics/trends?range=custom&start=9999-12-31&end=9999-12-31', leap), 1),
    undefined)
  assert.equal(validRange({ start: '2020-01-01', end: '2030-01-07' }), true)
  assert.equal(validRange({ start: '2020-01-01', end: '2030-01-08' }), false)
  assert.equal(validRange({ start: '2024-03-01', end: leap }), false)
})

test('bookmarks preserve dates, selection and day inspection through Track', () => {
  const today = '2024-02-29'
  const view = trendsRoute(
    '#analytics/trends?range=custom&start=2024-02-28&end=2024-02-29&metrics=energy,protein,caffeine,weight&habits=2,3&day=2024-02-29',
    today,
  )
  assert.deepEqual(view.metrics, ['energy', 'protein', 'caffeine', 'weight'])
  const hash = trendsLink(view)
  assert.deepEqual(route(hash, '2024-03-01'), { analytics: true, trends: view })
  assert.deepEqual(route(trackLink(today, hash), today), { analytics: false, day: today, back: hash })
  assert.deepEqual(adjacent(view, -1)?.range, { start: '2024-02-26', end: '2024-02-27' })
  assert.deepEqual(adjacent(view, 1)?.range, { start: '2024-03-01', end: '2024-03-02' })
  assert.equal(route('#track/2024-02-29?from=https://example.invalid/', today).analytics, false)
  const bad = trendsRoute(
    '#analytics/trends?range=custom&start=2023-02-29&end=0000-01-01&metrics=steps,bad&habits=0,2,2,1.3,1e2&day=2023-03-01',
    today,
  )
  assert.deepEqual(bad.range, { start: '2024-02-01', end: today })
  assert.deepEqual(bad.metrics, ['steps'])
  assert.deepEqual(bad.habits, [2])
  assert.equal(bad.focus, undefined)
  for (const preset of ['year', 'month', 'week', '3-months', '6-months']) {
    assert.equal(trendsRoute('#analytics/trends?range=' + preset + '&back=522000', today).offset, 0)
  }
})

test('trend summaries include every reading and keep zeros, gaps and daily weighting distinct', () => {
  const empty = { happiness: null, steps: null, energy: null, protein: null, caffeine: null, weights: [], checked: [] }
  const days: TrendDay[] = [
    { ...empty, day: '2024-01-31', steps: { value: 0 }, caffeine: { value: 0 } },
    {
      ...empty, day: '2024-02-01', steps: { value: 8 },
      energy: { value: 500 },
      protein: { value: 72.125 },
      caffeine: { value: 95 },
      weights: [{ value: 100, unit: 'lb' }, { value: 54.640763, unit: 'kg' }],
      checked: [42],
    },
    { ...empty, day: '2024-02-02', weights: [{ value: 60, unit: 'kg' }], protein: { value: 75.875 } },
    { ...empty, day: '2024-02-03' },
  ]
  assert.deepEqual(metricCoverage(days, 'steps'), { value: 4, eligible: 4, included: 2 })
  assert.deepEqual(metricCoverage(days, 'energy'), { value: 500, eligible: 4, included: 1 })
  assert.deepEqual(metricCoverage(days, 'protein'), { value: 74, eligible: 4, included: 2 })
  assert.deepEqual(metricCoverage(days, 'caffeine'), { value: 47.5, eligible: 4, included: 2 })
  assert.equal(reading(days[0], 'steps'), 0)
  assert.equal(reading(days[3], 'steps'), null)
  assert.deepEqual(metricCoverage(days, 'weight'), { value: 55, eligible: 4, included: 2 })
  const habit = { id: 42, name: 'Fold stars', start_day: '2024-02-01', end_day: '2024-02-02' }
  assert.deepEqual(habitCoverage(days, habit), { value: 50, eligible: 2, included: 1 })
  assert.equal(habitCoverage([days[0], days[3]], habit).value, null)
  const [january, february] = buckets(days, true)
  assert.deepEqual(january, { key: '2024-01', days: [days[0]] })
  assert.deepEqual(february, { key: '2024-02', days: days.slice(1) })
  assert.equal(buckets(days, false).length, 4)
})

test('automatic chart aggregation follows the range and explicit overrides round trip', () => {
  const today = '2024-12-31'
  assert.equal(aggregation(trendsRoute('#analytics/trends?range=week', today)), 'daily')
  assert.equal(aggregation(trendsRoute('#analytics/trends?range=month', today)), 7)
  assert.equal(aggregation(trendsRoute('#analytics/trends?range=3-months', today)), 7)
  assert.equal(aggregation(trendsRoute('#analytics/trends?range=6-months', today)), 14)
  assert.equal(aggregation(trendsRoute('#analytics/trends?range=year', today)), 'monthly')
  assert.equal(aggregation(trendsRoute('#analytics/trends?range=year&smooth=raw', today)), 'daily')
  assert.equal(aggregation(trendsRoute('#analytics/trends?range=custom&start=2023-01-03&end=2024-01-03', today)), 30)
  for (const window of [7, 14, 30]) {
    const view = trendsRoute('#analytics/trends?range=week&smooth=' + window
      + '&day=2024-12-31&scale=relative&base-start=2023-01-01&base-end=2023-01-03', today)
    assert.equal(aggregation(view), window)
    assert.equal(view.scale, 'relative')
    assert.deepEqual(view.baseline, { start: '2023-01-01', end: '2023-01-03' })
    assert.equal(view.focus, '2024-12-31')
    assert.deepEqual(trendsRoute(trendsLink(view), today), view)
    assert.deepEqual(adjacent(view, -1)?.baseline, view.baseline)
  }
  const invalid = trendsRoute('#analytics/trends?smooth=bogus&base-start=2024-03-01&base-end=2024-02-29', today)
  assert.equal(invalid.smoothing, 'auto')
  assert.equal(invalid.baseline, undefined)
})

test('trailing averages stay within the range and retain missing values', () => {
  const window = trailingMean([0, null, 2, 4, 6, null, 8, 10, null, null, null, null, 12], 7)
  assert.deepEqual(window[0], { value: null, observations: 1, days: 1 })
  assert.deepEqual(window[4], { value: 3, observations: 4, days: 5 })
  assert.deepEqual(window[5], { value: null, observations: 4, days: 6 })
  assert.deepEqual(window[6], { value: 4, observations: 5, days: 7 })
  assert.deepEqual(window[7], { value: 6, observations: 5, days: 7 })
  assert.deepEqual(window[12], { value: null, observations: 3, days: 7 })
  for (const size of [7, 14, 30]) {
    const constant = trailingMean(Array.from({ length: 31 }, () => 2300), size)
    assert.equal(constant[Math.ceil(size / 2) - 2].value, null)
    assert.equal(constant[Math.ceil(size / 2) - 1].value, 2300)
    assert.deepEqual(constant.at(-1), { value: 2300, observations: size, days: size })
  }
})

test('weight fits the visible readings with room above and below, including sparse ranges', () => {
  const bounds = (values: (number | null)[]) => scaleBounds(values, 'weight', false)
  assert.deepEqual(bounds([null, 70, 71, null]), { min: 69.9, max: 71.1, interval: .6 })
  assert.deepEqual(bounds([70, 70, null]), { min: 69.8, max: 70.2, interval: .2 })
  assert.deepEqual(bounds([null, 70]), bounds([70, 70]))
  assert.deepEqual(bounds([null]), { min: 0, max: 2, interval: 1 })
  assert.equal(bounds([0, 1]).min, 0)
  const narrow = bounds([70.02, null, 70.12])
  assert.ok(narrow.min < 70.02 && narrow.max > 70.12 && narrow.max - narrow.min < .45)
  const wide = bounds([62.1, 70.02, 80.5])
  assert.ok(wide.min <= 62.1 - 1.84 && wide.max >= 80.5 + 1.84)
})

test('other bars start at zero and retain signed changes, fixed rating scales and outliers', () => {
  assert.deepEqual(scaleBounds([1, 10], 'happiness', false), { min: 0, max: 10, interval: 5 })
  assert.deepEqual(scaleBounds([0, 100], undefined, false), { min: 0, max: 100, interval: 50 })
  for (const metric of ['steps', 'energy', 'protein', 'caffeine'] as const) {
    for (const readings of [[77, 77], [2380, 2400], [0, 5500]]) {
      const bounds = scaleBounds(readings, metric, false)
      assert.equal(bounds.min, 0)
      assert.ok(bounds.max >= Math.max(...readings))
    }
  }
  assert.deepEqual(scaleBounds([null], 'energy', false), { min: 0, max: 500, interval: 250 })
  const relative = scaleBounds([-30, 2], 'happiness', true)
  assert.ok(relative.min <= -30 && relative.max >= 2)
  assert.equal(scaleBounds([20, 30], 'weight', true).min, 0)
  assert.equal(relativeChange(6, 4), 50)
  assert.equal(relativeChange(0, 4), -100)
  assert.equal(relativeChange(4, 4), 0)
  assert.equal(relativeChange(0, 0), null)
  assert.equal(relativeChange(4, null), null)
  assert.equal(relativeChange(null, 4), null)
})

test('daily and monthly labels distinguish calendar years when they share an axis', () => {
  for (const year of ['2023', '2024']) {
    assert.match(inspectorLabel(year + '-02-28', true), new RegExp(year))
    assert.match(axisDate(year + '-02-28', false, true), new RegExp(year))
    assert.match(axisDate(year + '-02', true, true), new RegExp(year))
    assert.doesNotMatch(axisDate(year + '-02-28', false, false), new RegExp(year))
  }
})
