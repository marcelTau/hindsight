import { globSync, readFileSync } from 'node:fs'
import assert from 'node:assert/strict'

// Keep layout checks deterministic with the pinned Node runtime.
for (const path of globSync(['src/**/*.*', 'tests/*.ts', '*.ts', '*.html', '*.json'])) {
  const source = readFileSync(path, 'utf8')
  assert.match(source, /[^\n]\n$/, path)
  assert.doesNotMatch(source, /[\t\r]| +$|\n\n\n/m, path)
  for (const line of source.split('\n')) {
    assert.equal(line.search(/\S|$/) % 2, 0, path + ' requires two-space indentation')
  }
}
