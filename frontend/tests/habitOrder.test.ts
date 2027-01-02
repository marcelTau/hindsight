import assert from 'node:assert/strict'
import test from 'node:test'
import { habitOrder } from '../src/lib/habitOrder.ts'

test('order survives reload per account, keeping hidden slots and appending new habits', t => {
  const data = new Map<string, string>()
  Object.defineProperty(globalThis, 'localStorage', { configurable: true, value: {
    getItem: (key: string) => data.get(key),
    setItem: (key: string, value: string) => data.set(key, value),
  } })
  t.after(() => Reflect.deleteProperty(globalThis, 'localStorage'))
  const rows = [1, 2, 3, 4].map(id => ({ id, name: 'Example ' + id, checked: [id] }))
  const [a, b, c, d] = rows
  assert.ok(habitOrder('one').save([c, b, a]))
  assert.deepEqual(habitOrder('one').apply([a, c]), [c, a])
  assert.ok(habitOrder('one').save([a, c]))
  assert.deepEqual(habitOrder('one').apply(rows), [a, b, c, d])
  assert.ok(habitOrder('one').save([c, a]))
  assert.deepEqual(habitOrder('one').apply(rows), [c, b, a, d])
  assert.deepEqual(habitOrder('two').apply(rows), rows)
  assert.deepEqual(habitOrder().apply(rows), rows)
  assert.deepEqual([...data.values()], ['[3,2,1]'])
})

test('blocked storage still allows temporary ordering', () => {
  const order = habitOrder()
  const a = { id: 1 }, b = { id: 2 }
  assert.equal(order.save([b, a]), false)
  assert.deepEqual(order.apply([a, b]), [b, a])
})
