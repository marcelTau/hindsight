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

async function analytics(page: Page) {
  await page.getByRole('link', { name: 'Analytics' }).click()
  await page.locator('figure svg').waitFor()
}

async function open(page: Page, url: string, width: number) {
  await page.setViewportSize({ width, height: 800 })
  await page.goto(url)
  await page.locator('#note:enabled').waitFor()
  assert.equal(await page.getByLabel('Choose a day').inputValue(), '2026-03-25')
  assert.equal(await page.locator('figure').count(), 0)
  assert.equal(await page.evaluate(() => document.documentElement.scrollWidth), width)
  await analytics(page)
  assert.equal(await page.locator('#note').count(), 0)
  assert.equal(await page.evaluate(() => document.documentElement.scrollWidth), width)
  assert.equal(await page.evaluate(() => document.querySelector('figure')!.clientWidth
    === document.querySelector('main')!.clientWidth), true)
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
  const comparisons: string[] = []
  page.on('request', request => {
    if (request.url().includes('/comparisons/')) comparisons.push(request.url())
  })
  await page.goto(server.url + '/#track/2026-03-10')
  await page.locator('#note:enabled').waitFor()
  assert.equal(await page.getByLabel('Choose a day').inputValue(), '2026-03-10')
  assert.deepEqual(comparisons, [])
  await page.locator('#note').fill('Draft')
  await analytics(page)
  assert.equal(page.url(), server.url + '/#analytics/2026-03-09/5000')
  await page.goBack()
  await page.locator('#note:enabled').waitFor()
  assert.equal(await page.locator('#note').inputValue(), 'Draft')
  await page.locator('#note').fill('')
  await page.goForward()
  await page.locator('figure svg').waitFor()
  await page.reload()
  await page.locator('figure svg').waitFor()
  assert.match(await page.locator('.range').innerText(), /9 Mar 2026/)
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
  await page.locator('h1:focus').waitFor()
  assert.match(await page.locator('h1').innerText(), /Tuesday/)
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
    await analytics(page)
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
  await analytics(page)
  await page.locator('#threshold').fill('4500')
  await page.getByRole('button', { name: 'Apply' }).click()
  await page.getByText('≥ 4,500').waitFor()
  await day('Wed').click()
  await ready()
  assert.equal(await steps.inputValue(), '0')
  assert.equal(await rating.inputValue(), '4')
  await rating.selectOption('8')
  await saveEntry()
  await page.goBack()
  await page.locator('figure svg').waitFor()
  assert.equal(page.url(), server.url + '/#analytics/2026-03-23/4500')
  assert.equal(await page.locator('#threshold').inputValue(), '4500')
  await checkWeek(page, '7.0')
  await server.stop()

  server = await start(home)
  await open(page, server.url, 1280)
  await checkWeek(page, '7.0')
  await day('Wed').click()
  await ready()
  assert.equal(await rating.inputValue(), '8')
  assert.equal(await steps.inputValue(), '0')
  await server.stop()
  await copyFile(backup, database)
  server = await start(home)
  await open(page, server.url, 360)
  await checkWeek(page, '5.0')
  await day('Wed').click()
  await ready()
  assert.equal(await rating.inputValue(), '4')
})

test('habit outcomes and journal drafts survive independent edits', async context => {
  const home = await mkdtemp(join(tmpdir(), 'hindsight-'))
  let server = await start(home)
  context.after(async () => {
    await server.stop()
    await rm(home, { recursive: true, force: true })
  })
  const browser = await chromium.launch({ channel: 'chrome' })
  context.after(() => browser.close())
  const page = await browser.newPage({ viewport: { width: 1280, height: 800 } })
  page.setDefaultTimeout(7500)
  const button = (name: string) => page.getByRole('button', { name, exact: true })
  const note = page.locator('#note')
  const name = page.locator('#habit')
  const grid = page.getByRole('table', { name: 'Weekly habits' })
  const box = (day: string) => grid.getByRole('checkbox', { name: new RegExp('2026-03-' + day + '$') })
  async function saved() {
    await page.locator('#note:enabled').waitFor()
    await page.getByText(/Checks save automatically/).waitFor()
  }
  async function visit(day: string) {
    await page.goto(server.url + '/#track/2026-03-' + day)
    await page.locator('h1').filter({ hasText: day }).waitFor()
    await page.locator('#note:enabled').waitFor()
    await button('Add habit').waitFor()
  }

  await visit('10')
  await note.fill('Test draft')
  await button('Add habit').click()
  await name.fill('Sketch stars')
  await page.route('**/api/v1/habits', route => route.fulfill({ status: 503 }), { times: 1 })
  await name.press('Enter')
  await page.getByRole('alert').waitFor()
  assert.equal(await name.inputValue(), 'Sketch stars')
  await analytics(page)
  await page.goBack()
  await name.waitFor()
  assert.equal(await name.inputValue(), 'Sketch stars')
  await name.press('Enter')
  await grid.waitFor()
  assert.equal(await grid.getByRole('columnheader').count(), 8)
  assert.equal(await grid.getByRole('checkbox').count(), 6)
  assert.equal(await box('09').count(), 0)
  await box('10').press('Space')
  await saved()
  assert.ok(await box('10').isChecked())
  assert.equal(await note.inputValue(), 'Test draft')
  await button('Save entry').click()
  await page.getByText('Saved.', { exact: true }).waitFor()

  await visit('12')
  await note.fill('Only a note')
  await page.route('**/api/v1/days/2026-03-11/habits/*', route => route.fulfill({ status: 503 }), { times: 1 })
  await box('11').click()
  await page.getByText(/Could not save Sketch stars/).waitFor()
  assert.equal(await box('11').isChecked(), false)
  await box('11').check()
  await saved()
  assert.equal(await page.getByLabel('Choose a day').inputValue(), '2026-03-12')
  assert.equal(await note.inputValue(), 'Only a note')
  assert.equal(await box('12').isChecked(), false)
  await button('Save entry').click()
  await page.getByText('Saved.', { exact: true }).waitFor()

  // On Monday, fill in Sunday without moving the open journal day.
  await visit('16')
  await note.fill('Monday draft')
  await button('Previous habit week').click()
  await box('15').check()
  await saved()
  await button('Next habit week').click()
  await box('16').waitFor()
  assert.equal(await note.inputValue(), 'Monday draft')
  await note.fill('')
  await button('Previous habit week').click()
  await box('15').waitFor()
  assert.ok(await box('15').isChecked())
  await box('15').uncheck()
  await saved()
  await grid.getByRole('link', { name: 'Open 2026-03-12' }).click()
  await page.locator('h1').filter({ hasText: '12' }).waitFor()
  assert.equal(await note.inputValue(), 'Only a note')
  await page.goto('about:blank')
  await server.stop()

  server = await start(home)
  await page.setViewportSize({ width: 360, height: 800 })
  await visit('12')
  assert.ok(await box('11').isChecked())
  assert.equal(await page.evaluate(() => document.documentElement.scrollWidth), 360)
  await button('Edit').click()
  await name.fill('Sketch moons')
  await button('Rename').click()
  await page.getByText('Sketch moons', { exact: true }).waitFor()
  await visit('11')
  await button('Edit').click()
  page.once('dialog', dialog => dialog.accept())
  await button('Archive').click()
  await page.getByText('Last day · 2026-03-11').waitFor()
  assert.ok(await box('11').isChecked())
  assert.equal(await box('12').count(), 0)
  await visit('16')
  await page.getByText(/No habits for this week/).waitFor()
  await visit('10')
  await box('10').uncheck()
  await saved()
  await page.reload()
  await grid.waitFor()
  assert.equal(await box('10').isChecked(), false)
  assert.ok(await box('11').isChecked())
  assert.equal(await note.inputValue(), 'Test draft')
})

test('archived habit averages follow a rating correction and retain the step filter', async context => {
  const home = await mkdtemp(join(tmpdir(), 'hindsight-'))
  const server = await start(home)
  context.after(async () => {
    await server.stop()
    await rm(home, { recursive: true, force: true })
  })
  const browser = await chromium.launch({ channel: 'chrome' })
  context.after(() => browser.close())
  const page = await browser.newPage({ viewport: { width: 360, height: 800 } })
  page.setDefaultTimeout(7500)
  const api = server.url + '/api/v1/'
  const created = await page.request.post(api + 'habits', {
    data: { name: 'Fold paper stars', start_day: '2026-03-23' },
  })
  const { id } = await created.json()
  for (const [index, happiness] of [8, 6, 4, 6, 9, null].entries()) {
    const path = api + 'days/2026-03-' + (23 + index)
    if (happiness) assert.ok((await page.request.patch(path, { data: { happiness } })).ok())
    if (index === 4) continue
    const outcome = index === 2 || index === 3 ? 'skipped' : 'completed'
    assert.ok((await page.request.put(path + '/habits/' + id, { data: { outcome } })).ok())
  }
  assert.ok((await page.request.patch(api + 'habits/' + id, { data: { end_day: '2026-03-29' } })).ok())

  const steps = server.url + '/#analytics/2026-03-23/3500'
  await page.goto(steps)
  const select = page.getByLabel('Compare by')
  const button = (name: string) => page.getByRole('button', { name, exact: true })
  await select.selectOption({ label: 'Fold paper stars (archived)' })
  await button('Apply').press('Enter')
  const summary = page.locator('.summary.comparison')
  async function check(values: string[]) {
    await summary.waitFor()
    assert.deepEqual(await summary.locator('b').allTextContents(), values)
    assert.equal(await select.inputValue(), String(id))
    assert.equal(await page.evaluate(() => document.documentElement.scrollWidth), 360)
  }
  await check(['7.0', '6.3', '2', '0'])
  assert.equal(page.url(), steps + '/' + id)
  assert.deepEqual(await page.locator('tbody td:last-child').allTextContents(), [
    'Included', 'Included', 'Included', 'Included', 'Included', 'No rating', 'No rating',
  ])
  await button('Wed').click()
  await page.locator('#rating').selectOption('8')
  await button('Save entry').click()
  await page.getByText('Saved.', { exact: true }).waitFor()
  await page.goBack()
  await check(['7.0', '7.7', '2', '0'])
  await page.reload()
  await check(['7.0', '7.7', '2', '0'])
  await button('Next week').click()
  await page.getByText('Outside active period', { exact: true }).first().waitFor()
  await check(['—', '—', '0', '7'])
  await select.selectOption({ label: 'Steps' })
  await button('Apply').click()
  await page.locator('figure svg').waitFor()
  assert.equal(await page.locator('#threshold').inputValue(), '3500')
})

test('optional answers, tags, drafts and archived history on Track', async context => {
  const home = await mkdtemp(join(tmpdir(), 'hindsight-'))
  const server = await start(home)
  context.after(async () => {
    await server.stop()
    await rm(home, { recursive: true, force: true })
  })
  const browser = await chromium.launch({ channel: 'chrome' })
  context.after(() => browser.close())
  const page = await browser.newPage({ viewport: { width: 360, height: 800 } })
  page.setDefaultTimeout(7500)
  const button = (name: string) => page.getByRole('button', { name, exact: true })
  const manage = page.getByText('Manage questions', { exact: true })
  const prompts = page.getByText('Add a reflection', { exact: true })
  const save = async () => {
    await button('Save entry').click()
    await page.getByText('Saved.', { exact: true }).waitFor()
  }
  const visit = async (day: string) => {
    await page.goto(server.url + '/#track/2026-03-' + day)
    await page.locator('h1').filter({ hasText: day }).waitFor()
    await prompts.waitFor()
  }
  await visit('10')
  await prompts.click()
  assert.equal(await page.locator('.writing textarea').count(), 0)
  await manage.click()
  await page.getByLabel('New question').fill('Which colour?')
  await button('Save question').click()
  // The question list refreshes after saving.
  const custom = page.locator('.row').filter({ has: page.locator('span').filter({ hasText: 'Which colour?' }) })
  await page.locator('span').filter({ hasText: 'Which colour?' }).waitFor({ state: 'attached' })
  await prompts.click()
  await button('Which colour?').click()
  const answer = page.getByLabel('Which colour?', { exact: true })
  await answer.fill('Blue')
  await page.getByLabel('Choose a day').fill('2026-03-11')
  await page.locator('h1').filter({ hasText: '11' }).waitFor()
  await page.goBack()
  await answer.waitFor()
  assert.equal(await answer.inputValue(), 'Blue')
  await page.route('**/api/v1/days/*', route => route.fulfill({ status: 503 }), { times: 1 })
  await button('Save entry').click()
  await page.getByText(/Could not save/).waitFor()
  assert.equal(await answer.inputValue(), 'Blue')
  await save()
  await manage.click()
  await custom.getByRole('button', { name: 'Edit question' }).click()
  await page.locator('#question').fill('Which shade?')
  await button('Save question').click()
  await page.locator('span').filter({ hasText: 'Which shade?' }).waitFor({ state: 'attached' })
  await prompts.click()
  await button('What surprised you?').click()
  await page.getByLabel('What surprised you?').fill('A new tile')
  await page.getByLabel('Tags').fill('Mosaic')
  await button('Add tag').click()
  await page.getByLabel('Tags').fill(' mosaic ')
  assert.equal(await button('Add tag').isDisabled(), true)
  await save()
  await visit('11')
  await page.locator('#known-tags option[value="Mosaic"]').waitFor({ state: 'attached' })
  await manage.click()
  page.once('dialog', dialog => dialog.accept())
  await page.locator('.row').filter({ hasText: 'Which shade?' }).getByRole('button', { name: 'Archive question' }).click()
  await page.getByText('Which shade? (archived)').waitFor({ state: 'attached' })
  await page.getByText('Browse answers', { exact: true }).click()
  await page.getByLabel('Browse by question').selectOption({ label: 'Which shade? (archived)' })
  await page.getByRole('link', { name: '2026-03-10' }).click()
  await answer.waitFor()
  assert.equal(await answer.inputValue(), 'Blue')
  await button('Remove tag Mosaic').click()
  await button('Remove answer').first().click()
  await save()
  await page.reload()
  await prompts.waitFor()
  assert.equal(await page.locator('.writing textarea').count(), 1)
  assert.equal(await button('Remove tag Mosaic').count(), 0)
  assert.equal(await page.evaluate(() => document.documentElement.scrollWidth), 360)
})

test('measurements preserve journal drafts and handle partial totals, retries and conflicts', async context => {
  const home = await mkdtemp(join(tmpdir(), 'hindsight-'))
  context.after(() => rm(home, { recursive: true, force: true }))
  const server = await start(home)
  context.after(server.stop)
  const browser = await chromium.launch({ channel: 'chrome' })
  context.after(() => browser.close())
  const page = await browser.newPage({ viewport: { width: 360, height: 800 } })
  page.setDefaultTimeout(7500)
  const date = '2030-04-03'
  const endpoint = server.url + '/api/v1/days/' + date + '/measurements'
  const seed = async (data: object) => {
    const response = await page.request.patch(endpoint, { data })
    assert.equal(response.status(), 200)
    return response.json()
  }
  await seed({ action: 'set', metric: 'steps', value: 0, complete: false })
  for (const hour of ['07', '18']) {
    await seed({ action: 'set', metric: 'weight', value: 51, unit: 'kg', observed_at: date + 'T' + hour + ':15:00+02:00' })
  }
  await page.goto(server.url + '/#track/' + date)
  const panel = page.getByRole('region', { name: 'Measurements' })
  const click = (name: string) => panel.getByRole('button', { name, exact: true }).click()
  const text = (name: string) => panel.getByText(name, { exact: true }).waitFor()
  await text('0 steps')
  assert.equal(await panel.getByText('No total', { exact: true }).count(), 3)
  assert.equal(await panel.getByText('51 kg').count(), 2)
  assert.equal(await page.evaluate(() => document.documentElement.scrollWidth), 360)
  const note = page.locator('#note')
  await note.fill('Unfinished')
  await click('Confirm steps')
  await text('manual · Complete')
  await click('Add calories')
  const field = panel.getByLabel('Calories eaten (kcal)')
  await field.fill('540.75')
  await page.route(endpoint, route => route.fulfill({ status: 503 }), { times: 1 })
  await click('Save measurement')
  await panel.getByRole('alert').waitFor()
  assert.equal(await field.inputValue(), '540.75')
  await click('Save measurement')
  await text('541 kcal')
  await text('manual · Partial')
  await click('Mark food log complete')
  await panel.getByText('manual · Partial').waitFor({ state: 'hidden' })
  await click('Edit weight at 07:15:00')
  await panel.getByRole('spinbutton').fill('52')
  await click('Save measurement')
  await text('52 kg')
  await text('51 kg')
  assert.equal(await note.inputValue(), 'Unfinished')
  await page.getByRole('button', { name: 'Save entry' }).click()
  await page.getByText('Saved.', { exact: true }).waitFor()
  await page.reload()
  await text('541 kcal')
  assert.equal(await panel.getByText('manual · Complete').count(), 2)
  assert.equal(await note.inputValue(), 'Unfinished')
  // Only the adapter creates imported records. Supply a synthetic conflict
  // at the browser boundary while exercising real journal operations above.
  const snapshot = await (await page.request.get(endpoint)).json()
  const proposed = { ...snapshot.energy, source: 'feed', value: 510, complete: false, id: 99 }
  let accepted = false
  await page.route(endpoint, async route => {
    if (route.request().method() === 'PATCH') {
      assert.deepEqual(route.request().postDataJSON(), { action: 'accept', id: 99, replace: snapshot.energy.id })
      accepted = true
    }
    await route.fulfill({ json: {
      ...snapshot, energy: accepted ? proposed : snapshot.energy,
      pending: accepted ? [] : [proposed], last_import: { energy: date + 'T10:00:00Z' },
    } })
  })
  await click('Refresh measurements')
  await text('Review calories')
  await click('Replace 541 kcal as partial')
  await text('feed · Partial')
  await page.reload()
  await text('510 kcal')
  assert.equal(await panel.getByText('Review calories').count(), 0)
  await page.unroute(endpoint)
  await click('Refresh measurements')
  await text('541 kcal')
  await click('Add protein')
  await panel.getByLabel('Protein (g)', { exact: true }).fill('72.125')
  await panel.getByLabel('Protein log is complete').check()
  await click('Save measurement')
  await text('72 g')
  await click('Add caffeine')
  await panel.getByLabel('Caffeine (mg)', { exact: true }).fill('0')
  assert.equal(await panel.getByLabel('Caffeine log is complete').isChecked(), false)
  await click('Save measurement')
  await text('0 mg')
  await click('Mark caffeine complete')
  await panel.getByRole('button', { name: 'Mark caffeine complete' }).waitFor({ state: 'hidden' })
  await click('Edit protein')
  assert.equal(await panel.getByLabel('Protein (g)', { exact: true }).inputValue(), '72.125')
  await click('Clear reading')
  await panel.getByRole('button', { name: 'Add protein' }).waitFor()
  await text('0 mg')
  assert.equal(await page.evaluate(() => document.documentElement.scrollWidth), 360)
  assert.equal(page.url(), server.url + '/#track/' + date)
})

test('Trends loads one range, inspects dates and reloads edits with the same selections', async context => {
  const home = await mkdtemp(join(tmpdir(), 'hindsight-'))
  const server = await start(home)
  context.after(async () => {
    await server.stop()
    await rm(home, { recursive: true, force: true })
  })
  const browser = await chromium.launch({ channel: 'chrome' })
  context.after(() => browser.close())
  const page = await browser.newPage({ viewport: { width: 360, height: 800 }, timezoneId: 'Pacific/Auckland' })
  page.setDefaultTimeout(7500)
  await page.clock.setFixedTime(new Date('2024-02-28T12:15:00Z'))
  const api = server.url + '/api/v1'
  const day = api + '/days/2024-02-29'
  assert.ok((await page.request.patch(day, { data: { happiness: 7, steps: 0 } })).ok())
  const partial = await page.request.patch(api + '/days/2024-02-28/measurements', {
    data: { action: 'set', metric: 'steps', value: 123, complete: false },
  })
  assert.ok(partial.ok())
  const created = await page.request.post(api + '/habits', {
    data: { name: 'Fold stars', start_day: '2024-02-28' },
  })
  assert.ok(created.ok())
  const { id } = await created.json()
  assert.ok((await page.request.put(day + '/habits/' + id, { data: { outcome: 'completed' } })).ok())
  const requests: string[] = []
  page.on('request', request => {
    if (request.url().startsWith(api)) requests.push(request.url())
  })
  let respond = () => {}
  const release = new Promise<void>(resolve => respond = resolve)
  context.after(() => respond())
  await page.route(url => url.pathname === '/api/v1/analytics', async route => {
    await release
    await route.fulfill({ status: 503 })
  }, { times: 1 })

  await page.goto(server.url + '/#analytics/2024-02-26/3000')
  await page.getByRole('link', { name: 'Trends' }).click()
  await page.getByRole('status').filter({ hasText: 'Loading trends' }).waitFor()
  respond()
  await page.getByRole('alert').filter({ hasText: 'Could not load trends' }).waitFor()
  requests.length = 0
  await page.getByRole('button', { name: 'Try again' }).click()
  const details = page.getByRole('table', { name: 'Trend details' })
  await details.waitFor()
  assert.deepEqual(requests, [api + '/analytics?start=2024-02-01&end=2024-02-29'])
  const dailyValues = () => details.locator('tbody td').allTextContents().then(values => values.map(value => value.trim()))
  assert.deepEqual(await dailyValues(), ['7', '0'])
  const coverage = page.getByRole('table', { name: 'Chart coverage' })
  await coverage.waitFor({ state: 'hidden' })
  await page.locator('summary').filter({ hasText: 'Chart details and coverage' }).press('Enter')
  await coverage.getByText('1 / 29 days · 1 partial · 27 missing', { exact: true }).waitFor()
  await page.getByLabel('Inspect date').selectOption('27')
  await details.getByText('123 · Partial', { exact: true }).waitFor()
  await page.getByLabel('Inspect date').selectOption('28')
  await details.getByText('0', { exact: true }).waitFor()
  assert.equal(await page.evaluate(() => document.documentElement.scrollWidth), 360)
  assert.equal(await page.locator('.trend-row svg').count(), 2)

  await page.getByRole('button', { name: 'Fold stars' }).click()
  await details.getByText('Checked', { exact: true }).waitFor()
  assert.equal(requests.length, 1)
  await page.getByRole('button', { name: 'Year', exact: true }).click()
  await page.getByLabel('Inspect month').waitFor()
  await details.getByRole('rowheader', { name: 'Month summary' }).waitFor()
  assert.equal(await page.getByLabel('Inspect month').locator('option').count(), 2)
  assert.deepEqual(requests, [
    api + '/analytics?start=2024-02-01&end=2024-02-29',
    api + '/analytics?start=2024-01-01&end=2024-02-29',
  ])
  const monthSummary = details.getByRole('row').filter({ hasText: 'Month summary' })
  assert.match(await monthSummary.locator('td').nth(1).innerText(), /^0\s+1 \/ 29 days · 1 partial/)
  assert.match(await monthSummary.locator('td').nth(2).innerText(), /^50%\s+1 \/ 2 active days checked · 27 inactive/)
  let respondSlow = () => {}
  const releaseSlow = new Promise<void>(resolve => respondSlow = resolve)
  context.after(() => respondSlow())
  await page.route(url => url.searchParams.get('start') === '2023-08-30', async route => {
    const response = await route.fetch()
    await releaseSlow
    await route.fulfill({ response }).catch(() => undefined)
  }, { times: 1 })
  const slow = page.waitForRequest(url => url.url() === api + '/analytics?start=2023-08-30&end=2024-02-29')
  await page.getByRole('button', { name: '6 months' }).click()
  await slow
  await page.getByRole('button', { name: 'Year', exact: true }).click()
  await page.getByLabel('Inspect month').waitFor()
  respondSlow()
  await details.getByRole('link', { name: /29 Feb/ }).click()
  await page.locator('#note:enabled').waitFor()
  assert.equal(await page.getByLabel('Choose a day').inputValue(), '2024-02-29')
  await page.locator('#rating').selectOption('8')
  await page.getByRole('button', { name: 'Save entry' }).click()
  await page.getByText('Saved.', { exact: true }).waitFor()
  await page.reload()
  await page.getByRole('link', { name: 'Analytics', exact: true }).click()
  await details.getByRole('row').filter({ has: page.getByRole('link', { name: /29 Feb/ }) })
    .getByRole('cell', { name: '8', exact: true }).waitFor()
  assert.equal(await page.getByRole('button', { name: 'Year', exact: true }).getAttribute('aria-pressed'), 'true')
  assert.equal(await page.getByRole('button', { name: 'Fold stars' }).getAttribute('aria-pressed'), 'true')
  assert.equal(await page.getByLabel('Inspect month').inputValue(), '1')
  await page.getByRole('link', { name: 'Weekly' }).click()
  await page.locator('figure svg').waitFor()
})

test('trend controls preserve the selected day, show baseline coverage and disambiguate years', async context => {
  const home = await mkdtemp(join(tmpdir(), 'hindsight-'))
  const server = await start(home)
  context.after(async () => {
    await server.stop()
    await rm(home, { recursive: true, force: true })
  })
  const browser = await chromium.launch({ channel: 'chrome' })
  context.after(() => browser.close())
  const page = await browser.newPage({ viewport: { width: 360, height: 800 }, timezoneId: 'UTC' })
  page.setDefaultTimeout(7500)
  await page.clock.setFixedTime(new Date('2024-01-07T12:15:00Z'))
  const api = server.url + '/api/v1'
  for (const [day, happiness, steps] of [
    ['2023-01-04', 4, 0],
    ['2024-01-01', 4, 4000], ['2024-01-02', 6, 5000], ['2024-01-03', 8, 6000], ['2024-01-04', 8, 7000],
  ] as const) {
    assert.ok((await page.request.patch(api + '/days/' + day, { data: { happiness, steps } })).ok())
  }
  const requests: string[] = []
  page.on('request', request => {
    if (request.url().startsWith(api + '/analytics?')) requests.push(request.url())
  })
  await page.goto(server.url + '/#analytics/trends?range=custom&start=2024-01-01&end=2024-01-07&day=2024-01-04')
  const details = page.getByRole('table', { name: 'Trend details' })
  const happiness = page.locator('.trend-row').filter({ has: page.getByRole('heading', { name: 'Happiness', exact: true }) })
  const happinessCoverage = page.getByRole('table', { name: 'Chart coverage' }).getByRole('row')
    .filter({ has: page.getByRole('rowheader', { name: 'Happiness', exact: true }) })
  const disclosure = page.locator('summary').filter({ hasText: 'Chart details and coverage' })
  const smoothing = page.getByLabel('Smoothing')
  const scale = page.getByLabel('Chart scale')
  const inspector = page.getByLabel('Inspect date')
  await details.getByRole('cell', { name: '8', exact: true }).waitFor()
  await page.getByRole('heading', { name: 'Daily observations' }).waitFor()
  assert.equal(await inspector.inputValue(), '3')
  await smoothing.selectOption('7')
  await page.getByRole('heading', { name: '7-day trailing average' }).waitFor()
  await disclosure.press('Enter')
  await happinessCoverage.getByText('4 / 7 recorded days · 4 in range').waitFor()
  await details.getByRole('cell', { name: '8', exact: true }).waitFor()
  await inspector.selectOption('4')
  await happinessCoverage.getByText(/No trailing average/).waitFor()
  await inspector.selectOption('3')
  await happinessCoverage.getByText('4 / 7 recorded days · 4 in range').waitFor()
  await smoothing.selectOption('raw')
  await page.getByRole('heading', { name: 'Daily observations' }).waitFor()
  await scale.selectOption('relative')
  await page.getByLabel('Baseline from').fill('2023-01-04')
  await page.getByLabel('Baseline through').fill('2023-01-04')
  await page.getByRole('button', { name: 'Apply baseline' }).click()
  await happinessCoverage.getByText('Selected +100%').waitFor()
  await page.getByText(/Percentage unavailable for a zero baseline/).waitFor()
  assert.deepEqual(requests, [
    api + '/analytics?start=2024-01-01&end=2024-01-07',
    api + '/analytics?start=2023-01-04&end=2023-01-04',
  ])
  assert.equal(await page.evaluate(() => document.documentElement.scrollWidth), 360)
  await page.getByRole('button', { name: 'Calories', exact: true }).click()
  await page.getByText(/Baseline unavailable/).waitFor()
  await details.getByRole('link', { name: /4 Jan/ }).click()
  await page.locator('#note:enabled').waitFor()
  assert.equal(await page.getByLabel('Choose a day').inputValue(), '2024-01-04')
  await page.locator('#rating').selectOption('9')
  await page.getByRole('button', { name: 'Save entry' }).click()
  await page.getByText('Saved.', { exact: true }).waitFor()
  await page.reload()
  await page.getByRole('link', { name: 'Analytics', exact: true }).click()
  await disclosure.press('Enter')
  await happinessCoverage.getByText('Selected +125%').waitFor()
  await details.getByRole('cell', { name: '9', exact: true }).waitFor()
  assert.equal(await inspector.inputValue(), '3')
  assert.equal(await smoothing.inputValue(), 'raw')
  assert.equal(await scale.inputValue(), 'relative')
  assert.equal(await page.getByLabel('Baseline from').inputValue(), '2023-01-04')

  await page.goto(server.url + '/#analytics/trends?range=custom&start=2023-01-04&end=2024-01-04&smooth=raw&metrics=happiness')
  await inspector.locator('option').filter({ hasText: /\b4 Jan 2023\b/ }).waitFor({ state: 'attached' })
  assert.equal(await inspector.locator('option').filter({ hasText: /\b4 Jan 2024\b/ }).count(), 1)
  await inspector.selectOption('0')
  await details.getByRole('cell', { name: '4', exact: true }).waitFor()
  await inspector.selectOption('365')
  await details.getByRole('cell', { name: '9', exact: true }).waitFor()

  const key = page.getByRole('group', { name: 'Chart key' })
  assert.equal(await key.getByText('Daily reading', { exact: true }).count(), 1)
  assert.equal(await key.getByText('Inactive', { exact: true }).count(), 0)
  assert.equal(await key.getByText('Partial total', { exact: true }).count(), 0)

  const sparseTrend = server.url + '/#analytics/trends?range=year&anchor=2022-12-31&smooth=raw&metrics=happiness'
  assert.ok((await page.request.patch(api + '/days/2022-01-18', { data: { happiness: 5 } })).ok())
  await page.goto(sparseTrend)
  const bar = happiness.locator('svg path[fill="#166557"]')
  await bar.waitFor()
  const box = await bar.boundingBox()
  assert.ok(box && box.width > 0 && box.height > 0)
  for (const day of ['2022-01-15', '2022-01-16', '2022-01-17']) {
    assert.ok((await page.request.patch(api + '/days/' + day, { data: { happiness: 5 } })).ok())
  }
  await page.reload()
  await smoothing.selectOption('7')
  await page.getByRole('heading', { name: '7-day trailing average' }).waitFor()
  await bar.waitFor()
  assert.equal(await bar.count(), 1)
  await smoothing.selectOption('raw')
  await bar.nth(3).waitFor()
  assert.equal(await bar.count(), 4)
})

test('daily habit marks share date selection with measurements and stay categorical on the relative scale', async context => {
  const home = await mkdtemp(join(tmpdir(), 'hindsight-'))
  const server = await start(home)
  context.after(async () => {
    await server.stop()
    await rm(home, { recursive: true, force: true })
  })
  const browser = await chromium.launch({ channel: 'chrome' })
  context.after(() => browser.close())
  const page = await browser.newPage({ viewport: { width: 360, height: 800 }, timezoneId: 'UTC' })
  page.setDefaultTimeout(7500)
  await page.clock.setFixedTime(new Date('2024-01-08T12:15:00Z'))
  const api = server.url + '/api/v1'
  const created = await page.request.post(api + '/habits', {
    data: { name: 'Draw spirals', start_day: '2024-01-02' },
  })
  assert.ok(created.ok())
  const { id } = await created.json()
  assert.ok((await page.request.put(api + '/days/2024-01-02/habits/' + id, { data: { outcome: 'completed' } })).ok())
  assert.ok((await page.request.patch(api + '/habits/' + id, { data: { end_day: '2024-01-06' } })).ok())
  assert.ok((await page.request.patch(api + '/days/2024-01-02', { data: { happiness: 7 } })).ok())

  const range = '/#analytics/trends?range=custom&start=2024-01-01&end=2024-01-07'
  await page.goto(server.url + range + '&metrics=happiness&habits=' + id)
  const habit = page.locator('.trend-row').filter({ has: page.getByRole('heading', { name: 'Draw spirals' }) })
  const measurement = page.locator('.trend-row').filter({ has: page.getByRole('heading', { name: 'Happiness' }) })
  const details = page.getByRole('table', { name: 'Trend details' })
  const key = page.getByRole('group', { name: 'Chart key' })
  const inspector = page.getByLabel('Inspect date')
  const smoothing = page.getByLabel('Smoothing')
  const checked = habit.locator('svg path[fill="#65528b"]')
  const unchecked = habit.locator('svg path[stroke="#65528b"]')
  const inactive = habit.locator('svg path[fill="#778781"]')
  await checked.waitFor()
  const checkedBar = await checked.boundingBox()
  const uncheckedBar = await unchecked.first().boundingBox()
  const inactiveBar = await inactive.first().boundingBox()
  assert.ok(checkedBar && uncheckedBar && inactiveBar)
  assert.ok(checkedBar.height > uncheckedBar.height && uncheckedBar.height > inactiveBar.height)
  assert.equal(await smoothing.inputValue(), 'auto')
  assert.equal(await unchecked.count(), 4)
  assert.equal(await inactive.count(), 2)
  for (const mark of [checked, unchecked.first(), inactive.first()]) {
    const box = await mark.boundingBox()
    assert.ok(box && box.width > 0 && box.height > 0)
  }
  for (const label of ['Checked', 'Unchecked', 'Inactive']) {
    await key.getByText(label, { exact: true }).waitFor()
  }
  await checked.click()
  await details.getByRole('cell', { name: 'Checked', exact: true }).waitFor()
  assert.equal(await inspector.inputValue(), '1')
  const habitHighlight = await habit.locator('.highlight div').boundingBox()
  const metricHighlight = await measurement.locator('.highlight div').boundingBox()
  assert.ok(habitHighlight && metricHighlight)
  assert.equal(habitHighlight.x, metricHighlight.x)

  await page.getByLabel('Chart scale').selectOption('relative')
  await smoothing.selectOption('raw')
  await checked.waitFor()
  await inspector.press('ArrowDown')
  await details.getByRole('cell', { name: 'Unchecked', exact: true }).waitFor()
  assert.equal(await inspector.inputValue(), '2')
  await inactive.first().click()
  await details.getByRole('cell', { name: 'Inactive', exact: true }).waitFor()
  assert.equal(await inspector.inputValue(), '0')
  await page.getByRole('button', { name: 'Happiness', exact: true }).click()
  await page.getByLabel('Baseline from').waitFor({ state: 'hidden' })
  await checked.waitFor()
  assert.equal(await page.evaluate(() => document.documentElement.scrollWidth), 360)

  await page.getByLabel('Chart scale').selectOption('original')
  await smoothing.selectOption('7')
  await page.getByRole('heading', { name: '7-day trailing average' }).waitFor()
  await checked.nth(1).waitFor()
  assert.equal(await checked.count(), 2)
  assert.equal(await inactive.count(), 0)
  assert.equal(await key.getByText('Checked', { exact: true }).count(), 0)
  await inspector.selectOption('4')
  await page.locator('summary').filter({ hasText: 'Chart details and coverage' }).press('Enter')
  const coverage = page.getByRole('table', { name: 'Chart coverage' })
  await coverage.getByText('4 / 7 active days · 5 in range', { exact: true }).waitFor()
  await coverage.getByText('1 / 4 active days checked · 1 inactive', { exact: true }).waitFor()
  assert.match(await coverage.getByRole('row').nth(1).getByRole('cell').first().innerText(), /^25% checked/)
})
