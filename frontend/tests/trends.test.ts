import assert from 'node:assert/strict'
import test from 'node:test'
import { route, trackLink } from '../src/lib/navigation.ts'
import {
  adjacent, buckets, habitCoverage, metricCoverage, presetRange, reading, trendsLink,
  trendsRoute, validRange, type TrendDay,
} from '../src/lib/trends.ts'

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
    '#analytics/trends?range=custom&start=2024-02-28&end=2024-02-29&metrics=energy,weight&habits=2,3&day=2024-02-29',
    today,
  )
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

test('trend summaries keep zeros, gaps, partials and daily weighting distinct', () => {
  const empty = { happiness: null, steps: null, energy: null, weights: [], checked: [] }
  const days: TrendDay[] = [
    { ...empty, day: '2024-01-31', steps: { value: 0, complete: true } },
    {
      ...empty, day: '2024-02-01', steps: { value: 8, complete: false },
      energy: { value: 500, complete: false },
      weights: [{ value: 100, unit: 'lb' }, { value: 54.640763, unit: 'kg' }],
      checked: [42],
    },
    { ...empty, day: '2024-02-02', weights: [{ value: 60, unit: 'kg' }] },
    { ...empty, day: '2024-02-03' },
  ]
  assert.deepEqual(metricCoverage(days, 'steps'), { value: 0, eligible: 4, included: 1, partial: 1 })
  assert.deepEqual(metricCoverage(days, 'energy'), { value: null, eligible: 4, included: 0, partial: 1 })
  assert.deepEqual(reading(days[1], 'steps'), { value: 8, complete: false })
  assert.deepEqual(metricCoverage(days, 'weight'), { value: 55, eligible: 4, included: 2, partial: 0 })
  const habit = { id: 42, name: 'Fold stars', start_day: '2024-02-01', end_day: '2024-02-02' }
  assert.deepEqual(habitCoverage(days, habit), { value: 50, eligible: 2, included: 1, partial: 0 })
  assert.equal(habitCoverage([days[0], days[3]], habit).value, null)
  const [january, february] = buckets(days, true)
  assert.deepEqual(january, { key: '2024-01', days: [days[0]] })
  assert.deepEqual(february, { key: '2024-02', days: days.slice(1) })
  assert.equal(buckets(days, false).length, 4)
})
