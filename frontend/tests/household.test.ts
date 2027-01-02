import assert from 'node:assert/strict'
import { readFile } from 'node:fs/promises'
import test from 'node:test'
import { chromium } from 'playwright-core'

const origin = 'https://hindsight.test'
const journalUrl = origin + '/journal#track/2026-05-07'
const alice = { login: 'alice', account_key: 'test-key-a', binding: 'test-session-a' }
const bob = { login: 'bob', account_key: 'test-key-b', binding: 'test-session-b' }

test('household journal checks the session before revealing or editing private data', async context => {
  const browser = await chromium.launch({ channel: 'chrome' })
  context.after(() => browser.close())
  const page = await browser.newPage()
  let session: typeof alice | undefined = alice
  let releaseSession = () => {}
  let pendingSession: Promise<void> | undefined = new Promise(resolve => { releaseSession = resolve })
  const invalidBindings: string[] = []
  const operations: { method: string, path: string, binding: string, origin: string | undefined }[] = []
  const entry = { day: '2026-05-07', happiness: null, steps: null, tags: [], reflections: [] }

  await page.route(origin + '/**', async route => {
    const request = route.request()
    const { pathname: path } = new URL(request.url())
    const headers = request.headers()
    const binding = headers['x-hindsight-session']
    if (path === '/auth/session') {
      await pendingSession
      return route.fulfill(session ? { json: session } : { status: 401 })
    }
    if (path === '/auth/logout' || path.startsWith('/api/v1/')) {
      operations.push({ method: request.method(), path, binding, origin: headers.origin })
      if (binding !== session?.binding) {
        invalidBindings.push(binding)
        return route.fulfill({ status: 401 })
      }
      if (path === '/auth/logout') {
        session = undefined
        return route.fulfill({ status: 204 })
      }
      if (path.endsWith('/writing')) return route.fulfill({ json: { tags: [], questions: [] } })
      if (path.endsWith('/habits')) return route.fulfill({ json: { habits: [] } })
      if (path.endsWith('/measurements')) return route.fulfill({ json: { weights: [], last_import: {} } })
      return route.fulfill({ json: { ...entry, note: session?.login + ' entry' } })
    }
    if (path === '/journal') {
      return route.fulfill({
        body: await readFile('dist/index.html', 'utf8'),
        contentType: 'text/html',
        headers: { 'Referrer-Policy': 'no-referrer' },
      })
    }
    if (path.startsWith('/assets/')) return route.fulfill({ path: 'dist' + path })
    return route.fulfill({ body: '<h1>Account page</h1>', contentType: 'text/html' })
  })

  await page.goto(journalUrl)
  await page.getByText('Checking your session…', { exact: true }).waitFor()
  assert.equal(await page.locator('#note').count(), 0)
  assert.equal(operations.length, 0)
  releaseSession()
  pendingSession = undefined

  const note = page.getByLabel('Note', { exact: true })
  await note.waitFor()
  assert.equal(await note.inputValue(), 'alice entry')
  await page.getByRole('button', { name: 'Add habit' }).waitFor()
  await page.getByLabel('Appearance').selectOption('dark')
  assert.equal(await page.evaluate(() => localStorage.getItem('hindsight.appearance.test-key-a')), 'dark')
  assert.equal(await page.evaluate(() => localStorage.getItem('hindsight.appearance')), null)

  await note.fill('A draft while this session was current')
  session = bob
  await page.getByRole('button', { name: 'Save entry' }).click()
  await page.getByRole('heading', { name: 'Account page' }).waitFor()
  assert.deepEqual(invalidBindings, [alice.binding])
  assert.deepEqual(operations.find(operation => operation.method === 'PATCH'), {
    method: 'PATCH', path: '/api/v1/days/2026-05-07', binding: alice.binding, origin,
  })
  assert.equal(await page.locator('#note').count(), 0)

  await page.goto(journalUrl)
  await note.waitFor()
  assert.equal(await note.inputValue(), 'bob entry')
  assert.equal(await page.getByLabel('Appearance').inputValue(), 'system')
  await page.evaluate(() => window.dispatchEvent(new PageTransitionEvent('pagehide', { persisted: true })))
  assert.equal(await page.locator('#note').count(), 0)
  assert.equal(await page.locator('#app').isHidden(), true)
  session = alice
  await page.evaluate(() => window.dispatchEvent(new PageTransitionEvent('pageshow', { persisted: true })))
  await page.getByRole('heading', { name: 'Account page' }).waitFor()
  assert.equal(await page.locator('#note').count(), 0)

  await page.goto(journalUrl)
  await note.waitFor()
  assert.equal(await note.inputValue(), 'alice entry')
  assert.equal(await page.getByLabel('Appearance').inputValue(), 'dark')
  await page.getByRole('button', { name: 'Sign out' }).click()
  await page.getByRole('heading', { name: 'Account page' }).waitFor()
  assert.deepEqual(operations.find(operation => operation.path === '/auth/logout'), {
    method: 'POST', path: '/auth/logout', binding: alice.binding, origin,
  })
  await page.goto(journalUrl)
  await page.getByRole('heading', { name: 'Account page' }).waitFor()
  assert.equal(await page.locator('#note').count(), 0)
})
