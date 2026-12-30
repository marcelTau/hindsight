import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { randomBytes } from 'node:crypto'
import { once } from 'node:events'
import { mkdtemp, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { createInterface } from 'node:readline'
import test from 'node:test'
import { chromium } from 'playwright-core'

test('the latest isolated upload reaches Track, Weekly and Trends even after edits or replay', async () => {
  const home = await mkdtemp(join(tmpdir(), 'hindsight-import-'))
  const config = join(home, 'profiles')
  const token = randomBytes(32).toString('hex')
  const scaleToken = randomBytes(32).toString('hex')
  try {
    await writeFile(config, JSON.stringify([
      { token, steps: { name: 'Counter', alias: 'counter' }, energy: { name: 'Log', alias: 'food' },
        protein: { name: 'Log', alias: 'macros' }, caffeine: { name: 'Log', alias: 'drinks' },
        daily_weight: { name: 'Scale', alias: 'summary' } },
      { token: scaleToken, weight: { name: 'Scale', alias: 'scale' } },
    ]), { mode: 0o600 })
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
      const date = '2030-04-03 00:00:00 +0200'
      const daily = (calories: number, steps = 33, protein = 64.125) => JSON.stringify({ data: { metrics: [
        { name: 'step_count', units: 'count', data: [{ date, qty: steps, source: 'Counter' }] },
        { name: 'dietary_energy', units: 'kcal', data: [{ date, qty: calories, source: 'Log' }] },
        { name: 'protein', units: 'g', data: [{ date, qty: protein, source: 'Log' }] },
        { name: 'caffeine', units: 'mg', data: [{ date, qty: 0, source: 'Log' }] },
        { name: 'weight_body_mass', units: 'kg', data: [
          { date: '2030-04-02 00:00:00 +0200', qty: 62.25, source: 'Scale' },
        ] },
      ] } })
      const body = daily(800)
      const weights = JSON.stringify({ data: { metrics: [{
        name: 'weight', units: 'kg', data: [
          { date: '2030-04-03 00:05:00 +0200', qty: 61.125, source: 'Scale' },
          { date: '2030-04-03 18:02:00 +0200', qty: 61.5, source: 'Scale' },
        ],
      }] } })
      const headers = { 'Content-Type': 'application/json', Authorization: 'Bearer ' + token }
      const post = (url: string, payload = body, credential = token) => fetch(url, {
        method: 'POST', body: payload, redirect: 'error',
        headers: { ...headers, Authorization: 'Bearer ' + credential },
      })
      assert.equal((await fetch(receiver + view, { headers, redirect: 'error' })).status, 404)
      assert.equal((await post(journal + upload)).status, 404)
      assert.equal((await fetch(receiver + upload, { method: 'POST', body })).status, 401)
      for (let i = 0; i < 2; i++) {
        assert.equal((await post(receiver + upload)).status, 204)
        assert.equal((await post(receiver + upload, weights, scaleToken)).status, 204)
      }
      const result = await (await fetch(journal + view)).json()
      assert.equal(result.steps.value, 33)
      assert.equal(result.protein.value, 64.125)
      assert.equal(result.caffeine.value, 0)
      assert.equal(result.weights.length, 2)
      assert.equal(Object.hasOwn(result, 'pending'), false)
      assert.equal(Object.hasOwn(result.steps, 'complete'), false)

      const browser = await chromium.launch({ channel: 'chrome' })
      try {
        const page = await browser.newPage({ viewport: { width: 360, height: 800 }, timezoneId: 'America/Los_Angeles' })
        await page.clock.setFixedTime(new Date('2030-04-03T18:00:00Z'))
        page.setDefaultTimeout(7500)
        await page.goto(journal + '/#track/2030-04-03')
        const panel = page.getByRole('region', { name: 'Measurements' })
        const see = (text: string) => panel.getByText(text, { exact: true }).waitFor()
        const click = (name: string) => panel.getByRole('button', { name, exact: true }).click()
        await see('33 steps')
        await see('800 kcal')
        await see('64 g')
        await see('0 mg')
        await see('61.125 kg')
        await see('61.5 kg')
        assert.equal(await panel.getByRole('button', { name: 'Confirm steps' }).count(), 0)
        assert.equal(await panel.getByRole('button', { name: /Mark .* complete/ }).count(), 0)
        assert.equal((await post(receiver + upload, daily(800, 40, 77.625))).status, 204)
        await click('Refresh measurements')
        await see('40 steps')
        await see('78 g')
        assert.equal(await page.getByLabel('Daily steps').count(), 0)

        const note = page.locator('#note')
        await note.fill('Draft')
        assert.equal((await post(receiver + upload, daily(700.5, 21, 55.25))).status, 204)
        await click('Refresh measurements')
        await see('21 steps')
        await see('701 kcal')
        await see('55 g')
        assert.equal(await panel.getByRole('heading', { name: /^Review / }).count(), 0)
        assert.equal(await note.inputValue(), 'Draft')
        await page.locator('#rating').selectOption('8')
        await page.getByRole('button', { name: 'Save entry' }).click()
        await page.getByText('Saved.', { exact: true }).waitFor()
        assert.equal((await (await fetch(journal + view)).json()).steps.value, 21)
        await see('21 steps')
        assert.equal(await panel.getByText('counter', { exact: true }).count(), 0)
        await click('Edit calories')
        await panel.getByLabel('Calories eaten (kcal)').fill('690')
        await click('Save measurement')
        await see('690 kcal')

        assert.equal((await post(receiver + upload)).status, 204)
        await click('Refresh measurements')
        await see('33 steps')
        await see('800 kcal')
        await see('64 g')
        assert.equal(await panel.getByText('counter', { exact: true }).count(), 0)
        assert.equal(await note.inputValue(), 'Draft')

        const sameDayAverage = JSON.stringify({ data: { metrics: [{
          name: 'weight_body_mass', units: 'kg', data: [{ date, qty: 62, source: 'Scale' }],
        }] } })
        assert.equal((await post(receiver + upload, sameDayAverage)).status, 204)
        await click('Refresh measurements')
        await see('62 kg')
        assert.equal(await panel.getByText('61.125 kg', { exact: true }).count(), 0)
        assert.equal(await panel.getByText('61.5 kg', { exact: true }).count(), 0)
        assert.equal((await post(receiver + upload, weights, scaleToken)).status, 204)
        await click('Refresh measurements')
        await see('61.125 kg')
        await see('61.5 kg')
        assert.equal(await panel.getByText('62 kg', { exact: true }).count(), 0)

        await page.goto(journal + '/#track/2030-04-02')
        await see('62.25 kg')
        assert.doesNotMatch(await panel.innerText(), /Daily average|summary|Edit daily steps above/i)
        await panel.locator('time[title^="Last import"]').first().waitFor()
        await panel.getByRole('button', { name: 'Clear imported weight' }).waitFor()
        await panel.getByRole('button', { name: 'Add weight' }).waitFor()
        assert.equal(await panel.getByRole('button', { name: /Edit weight|Edit daily/ }).count(), 0)

        await page.goto(journal + '/#analytics/2030-04-01/34')
        const weekly = page.getByRole('table', { name: 'Daily values' })
        await weekly.getByRole('cell', { name: '33', exact: true }).waitFor()
        const weeklyRow = weekly.getByRole('row').filter({ has: page.getByRole('cell', { name: '33', exact: true }) })
        assert.deepEqual((await weeklyRow.getByRole('cell').allTextContents()).map(text => text.trim()), ['8', '33', 'Below'])

        await page.goto(journal + '/#analytics/trends?range=week&metrics=steps,weight&day=2030-04-03')
        const measurements = page.getByRole('group', { name: 'Measurements' })
        for (const metric of ['Calories', 'Protein', 'Caffeine']) {
          await measurements.getByRole('button', { name: metric, exact: true }).click()
        }
        const trends = page.getByRole('table', { name: 'Trend details' })
        for (const heading of ['Calories · kcal', 'Protein · g', 'Caffeine · mg']) {
          await trends.getByRole('columnheader', { name: heading, exact: true }).waitFor()
        }
        const values = () => trends.getByRole('cell').allTextContents().then(items => items.map(item => item.trim()))
        assert.deepEqual((await values()).slice(0, 4), ['33', '800', '64', '0'])
        await page.locator('.trend-row svg').nth(4).waitFor()
        assert.equal(await page.locator('.trend-row svg').count(), 5)
        assert.equal(await page.evaluate(() => document.documentElement.scrollWidth), 360)
      } finally {
        await browser.close()
      }
    } finally {
      lines.close()
      child.kill()
      await finished
    }
  } finally {
    await rm(home, { recursive: true, force: true })
  }
})
