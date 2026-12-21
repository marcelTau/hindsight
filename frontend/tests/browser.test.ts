import assert from 'node:assert/strict'
import test from 'node:test'
import { chromium } from 'playwright-core'
import { preview } from 'vite'

// Run against the local production build with Chrome already installed.
test('review and edit by keyboard on laptop and phone', async context => {
  const server = await preview({ preview: { host: '127.0.0.1', port: 4173, strictPort: true } })
  context.after(() => server.close())
  const browser = await chromium.launch({ channel: 'chrome' })
  context.after(() => browser.close())

  for (const width of [1280, 360]) {
    const page = await browser.newPage({ viewport: { width, height: 800 } })
    page.setDefaultTimeout(5000)
    await page.goto('http://127.0.0.1:4173')
    await page.locator('figure svg').waitFor()
    const narrow = await page.evaluate(() => {
      const review = document.querySelector('section')!.getBoundingClientRect()
      const editor = document.querySelector('aside')!.getBoundingClientRect()
      return editor.top >= review.bottom
    })
    assert.equal(narrow, width === 360)
    assert.equal(await page.evaluate(() => document.documentElement.scrollWidth), width)

    await page.getByRole('button', { name: 'Mon', exact: true }).focus()
    await page.keyboard.press('Tab')
    await page.keyboard.press('Enter')
    await page.locator('h3:focus').waitFor()
    assert.match(await page.locator('h3').innerText(), /Tuesday/)
    const note = page.getByLabel('Note', { exact: true })
    const steps = page.getByLabel('Daily steps')
    const save = page.getByRole('button', { name: 'Save entry' })
    await note.fill('Test revision')
    await steps.fill('2147483648')
    await save.click()
    await page.getByText(/Could not save/).waitFor()
    assert.equal(await note.inputValue(), 'Test revision')
    assert.equal(await steps.inputValue(), '2147483648')
    await steps.fill('0')
    await save.click()
    await page.getByText(/Saved for this session/).waitFor()
    await page.getByRole('button', { name: 'Wed', exact: true }).click()
    await page.getByRole('button', { name: 'Tue', exact: true }).click()
    assert.equal(await note.inputValue(), 'Test revision')
    assert.equal(await steps.inputValue(), '0')
    await page.close()
  }
})
