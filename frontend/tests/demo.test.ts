import assert from 'node:assert/strict'
import test from 'node:test'
import { changes, shift, writingChanges, withTag } from '../src/lib/journal.ts'
import { demo } from '../src/lib/demo.ts'

const start = '2026-03-23'
const wed = shift(start, 2)

test('threshold equality, zero and each exclusion', async () => {
  const client = demo()
  const week = await client.compare(start, 5000)
  assert.deepEqual(week.at_or_above, { count: 2, mean: 7, dates: [start, shift(start, 1)] })
  assert.deepEqual(week.below, { count: 2, mean: 5, dates: [wed, shift(start, 3)] })
  assert.deepEqual(week.excluded, { count: 3, dates: [4, 5, 6].map(i => shift(start, i)) })
  assert.equal(week.days[5].happiness, null)
  assert.equal(week.days[2].steps, 0)
  const high = await client.compare(start, 8000)
  assert.deepEqual(high.at_or_above, { count: 0, mean: null, dates: [] })
  assert.equal(high.below.mean, 6)
  assert.equal((await client.compare('2026-03-30', 0)).excluded.count, 7)
})

test('atomic errors, isolated corrections and clears', async () => {
  const client = demo()
  const original = await client.read(start)
  await assert.rejects(client.save(start, { note: 'New', happiness: 11, steps: 20 }))
  assert.deepEqual(await client.read(start), original)
  const week = await client.compare(start, 5000)
  await client.save(start, { note: '  New  ' })
  assert.equal((await client.read(start)).note, 'New')
  assert.deepEqual(await client.compare(start, 5000), week)
  const edit = changes(await client.read(wed), '', '8', '0')
  assert.deepEqual(edit, { happiness: 8 })
  await client.save(wed, edit)
  assert.deepEqual((await client.read(wed)).steps, { total: 0, source: 'manual', unit: 'steps', observed_at: null })
  assert.equal((await client.compare(start, 5000)).below.mean, 7)
  await client.save(wed, { steps: null })
  assert.equal((await client.read(wed)).steps, null)
})

test('writing patches omit unselected prompts and unchanged answers', async () => {
  const client = demo()
  const first = { id: 1, wording: 'Which colour?', answer: 'Green' }
  const second = { id: 2, wording: 'Which shape?', answer: 'Circle' }
  const day = await client.save(start, { reflections: [first, second], tags: ['Tile'] })
  assert.deepEqual(withTag(day.tags, ' tile '), ['Tile'])
  assert.deepEqual(withTag(day.tags, '  '), ['Tile'])
  const empty = { id: 3, wording: 'Which size?', answer: ' ' }
  assert.deepEqual(writingChanges(day, { ...day, tag: '', reflections: [first, second, empty] }), {})
  const edit = writingChanges(day, { tag: ' Round ', tags: [], reflections: [second] })
  assert.deepEqual(edit, { tags: ['Round'], reflections: [{ id: 1, answer: null }] })
  const saved = await client.save(start, edit)
  assert.deepEqual(saved.reflections, [second])
  assert.equal(saved.note, day.note)
})
