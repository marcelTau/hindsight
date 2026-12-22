import assert from 'node:assert/strict'
import test from 'node:test'
import { route, weekStart } from '../src/lib/navigation.ts'

test('bookmarks use calendar dates and bounded step filters', () => {
  const today = '2026-03-25'
  const home = { analytics: false, day: today }
  assert.deepEqual(route('', today), home)
  assert.deepEqual(route('#track/2026-02-29', today), home)
  assert.deepEqual(route('#track/2024-02-29', today), { ...home, day: '2024-02-29' })
  assert.deepEqual(route('#analytics/2026-03-16/0', today), {
    analytics: true, habit: undefined, start: '2026-03-16', threshold: 0,
  })
  assert.deepEqual(route('#analytics/9999-12-31/2147483648', today), {
    analytics: true, habit: undefined, start: '2026-03-23', threshold: 5000,
  })
  assert.equal(weekStart('9999-12-31'), '9999-12-25')
})

test('habit bookmarks preserve the step threshold and only accept positive integer IDs', () => {
  const today = '2026-03-25'
  const hash = '#analytics/2026-03-16/3200/'
  assert.deepEqual(route(hash + '42', today), {
    analytics: true, habit: 42, start: '2026-03-16', threshold: 3200,
  })
  for (const id of ['0', '-1', '1e3', '2.5', '9007199254740992']) {
    assert.deepEqual(route(hash + id, today), route(hash, today))
  }
})
