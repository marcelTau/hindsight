import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { randomBytes } from 'node:crypto'
import { once } from 'node:events'
import { mkdtemp, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { createInterface } from 'node:readline'
import test from 'node:test'

test('the optional receiver and journal use separate listeners', async () => {
  const home = await mkdtemp(join(tmpdir(), 'hindsight-import-'))
  const config = join(home, 'profiles')
  const token = randomBytes(32).toString('hex')
  try {
    await writeFile(config, JSON.stringify([{ token, steps: { name: 'Counter', alias: 'counter' } }]), { mode: 0o600 })
    const child = spawn('./target/debug/hindsight', ['--port', '0'], {
      cwd: '../backend',
      env: { HOME: home, HINDSIGHT_IMPORT_CONFIG: config },
      stdio: ['ignore', 'pipe', 'inherit'],
    })
    const finished = once(child, 'close')
    const lines = createInterface({ input: child.stdout })
    try {
      // The process announces its journal URL only after binding both ports.
      const journal = await Promise.race([
        once(lines, 'line', { signal: AbortSignal.timeout(10000) }).then(([line]) => String(line)),
        finished.then(() => { throw Error('Receiver stopped before startup') }),
      ])
      assert.match(journal, /^http:\/\/127\.0\.0\.1:[0-9]+$/)
      const receiver = 'http://127.0.0.1:3001'
      const upload = '/imports/v1/health'
      const view = '/api/v1/days/2030-04-03/measurements'
      const body = JSON.stringify({ data: { metrics: [{
        name: 'step_count', units: 'count',
        data: [{ date: '2030-04-03 00:00:00 +0200', qty: 33, source: 'Counter' }],
      }] } })
      const headers = { 'Content-Type': 'application/json', Authorization: 'Bearer ' + token }
      const post = (url: string) => fetch(url, { method: 'POST', headers, body, redirect: 'error' })
      assert.equal((await fetch(receiver + view, { headers, redirect: 'error' })).status, 404)
      assert.equal((await post(journal + upload)).status, 404)
      assert.equal((await fetch(receiver + upload, { method: 'POST', body })).status, 401)
      for (let i = 0; i < 2; i++) assert.equal((await post(receiver + upload)).status, 204)
      const result = await (await fetch(journal + view)).json()
      assert.equal(result.steps.value, 33)
      assert.equal(result.steps.complete, false)
      assert.deepEqual(result.pending, [])
    } finally {
      lines.close()
      child.kill()
      await finished
    }
  } finally {
    await rm(home, { recursive: true, force: true })
  }
})
