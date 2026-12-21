import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { once } from 'node:events'
import { copyFile, mkdtemp, rm } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { createInterface } from 'node:readline'
import test from 'node:test'
import { chromium, type Page } from 'playwright-core'

// Only use the port printed by our own process, never an existing journal.
async function start(home: string) {
  const child = spawn('./target/debug/hindsight', ['--port', '0'], {
    cwd: '../backend',
    env: { HOME: home },
    stdio: ['ignore', 'pipe', 'inherit'],
  })
  const finished = once(child, 'close')
  const lines = createInterface({ input: child.stdout })
  const stop = async () => {
    child.kill()
    await finished
  }
  try {
    const url = await Promise.race([
      once(lines, 'line', { signal: AbortSignal.timeout(10000) }).then(([line]) => String(line)),
      finished.then(() => { throw Error('Journal stopped before startup') }),
    ])
    assert.match(url, /^http:\/\/127\.0\.0\.1:[0-9]+$/)
    return { url, stop }
  } catch (error) {
    await stop()
    throw error
  } finally {
    lines.close()
  }
}

async function open(page: Page, url: string, width: number) {
  await page.setViewportSize({ width, height: 800 })
  await page.goto(url)
  await page.locator('figure svg').waitFor()
  await page.locator('#note:enabled').waitFor()
  assert.equal(await page.getByLabel('Choose a day').inputValue(), '2026-03-25')
  const narrow = await page.evaluate(() => {
    const review = document.querySelector('section')!.getBoundingClientRect()
    const editor = document.querySelector('aside')!.getBoundingClientRect()
    return editor.top >= review.bottom
  })
  assert.equal(narrow, width === 360)
  assert.equal(await page.evaluate(() => document.documentElement.scrollWidth), width)
}

async function checkWeek(page: Page, below: string) {
  const groups = page.locator('.summary > div')
  assert.deepEqual(await groups.locator('b').allTextContents(), ['7.0', below, '3'])
  for (const [index, days] of [['Mon', 'Tue'], ['Wed', 'Thu'], ['Fri', 'Sat', 'Sun']].entries()) {
    const group = groups.nth(index)
    assert.deepEqual(await group.getByRole('button').allTextContents(), days)
    const stat = await group.locator('.stat').innerText()
    assert.match(stat, index === 2 ? /3\s*days/ : /2\s*days/)
  }
}

test('live journal edits, restart and restore on laptop and phone', async context => {
  const home = await mkdtemp(join(tmpdir(), 'hindsight-'))
  const database = join(home, '.local/share/hindsight/journal.sqlite')
  const backup = join(home, 'backup.sqlite')
  let server: Awaited<ReturnType<typeof start>> | undefined
  context.after(async () => {
    await server?.stop()
    await rm(home, { recursive: true, force: true })
  })
  server = await start(home)
  const browser = await chromium.launch({ channel: 'chrome' })
  context.after(() => browser.close())
  const page = await browser.newPage({ timezoneId: 'Pacific/Auckland' })
  page.setDefaultTimeout(7500)
  // The local date is already Wednesday, although UTC is still Tuesday.
  await page.clock.setFixedTime(new Date('2026-03-24T12:15:00Z'))
  await open(page, server.url, 1280)
  const summary = page.locator('.summary')
  const day = (name: string) => summary.getByRole('button', { name, exact: true })
  const note = page.getByLabel('Note', { exact: true })
  const steps = page.getByLabel('Daily steps')
  const rating = page.locator('#rating')
  const save = page.getByRole('button', { name: 'Save entry' })
  const ready = () => page.locator('#note:enabled').waitFor()
  async function saveEntry() {
    await save.click()
    await page.getByText('Saved.', { exact: true }).waitFor()
    await ready()
  }

  assert.deepEqual(await summary.locator('b').allTextContents(), ['—', '—', '7'])
  assert.equal((await page.request.get(server.url + '/journal.sqlite')).status(), 404)
  assert.equal((await page.request.get(server.url + '/assets/private.js')).status(), 404)
  await day('Mon').focus()
  await page.keyboard.press('Tab')
  await page.keyboard.press('Enter')
  await page.locator('h3:focus').waitFor()
  assert.match(await page.locator('h3').innerText(), /Tuesday/)
  await note.fill('Test revision')
  await steps.fill('5000')
  await page.route('**/api/v1/days/*', route => route.fulfill({ status: 503 }), { times: 1 })
  await save.click()
  await page.getByText(/Could not save/).waitFor()
  assert.equal(await note.inputValue(), 'Test revision')
  assert.equal(await steps.inputValue(), '5000')
  await rating.selectOption('6')
  await saveEntry()

  for (const [name, total, score] of [
    ['Mon', '6000', '8'], ['Wed', '0', '4'], ['Thu', '2000', '6'],
    ['Fri', '', '9'], ['Sat', '7000', ''],
  ]) {
    await day(name).click()
    await ready()
    await steps.fill(total)
    await rating.selectOption(score)
    await saveEntry()
  }
  const repeated = await page.request.patch(server.url + '/api/v1/days/2026-03-24', { data: { steps: 5000 } })
  assert.equal(repeated.status(), 200)
  await open(page, server.url, 1280)
  await checkWeek(page, '5.0')
  await server.stop()
  await copyFile(database, backup)

  server = await start(home)
  await open(page, server.url, 360)
  await day('Tue').click()
  await ready()
  assert.equal(await note.inputValue(), 'Test revision')
  assert.equal(await steps.inputValue(), '5000')
  await day('Wed').click()
  await ready()
  assert.equal(await steps.inputValue(), '0')
  assert.equal(await rating.inputValue(), '4')
  await rating.selectOption('8')
  await saveEntry()
  await checkWeek(page, '7.0')
  await server.stop()

  server = await start(home)
  await open(page, server.url, 1280)
  await checkWeek(page, '7.0')
  assert.equal(await rating.inputValue(), '8')
  assert.equal(await steps.inputValue(), '0')
  await server.stop()
  await copyFile(backup, database)
  server = await start(home)
  await open(page, server.url, 360)
  await checkWeek(page, '5.0')
  assert.equal(await rating.inputValue(), '4')
})
