import { maxSteps, shift, type Day, type Group, type Journal, type Row } from './journal.ts'

const start = '2026-03-23'

function manual(total: number): Day['steps'] {
  return { total, unit: 'steps', source: 'manual', complete: true, observed_at: null }
}

function integer(value: number, min: number, max: number) {
  if (!Number.isInteger(value) || value < min || value > max) throw Error('Invalid value')
}

function group(rows: Row[]): Group {
  const count = rows.length
  const sum = rows.reduce((total, row) => total + row.happiness!, 0)
  return {
    dates: rows.map(row => row.day),
    count,
    mean: count ? Math.round(sum * 10 / count) / 10 : null,
  }
}

export function demo(): Journal {
  const records = new Map<string, Day>()
  const samples = [[6000, 8], [5000, 6], [0, 4], [2000, 6], [null, 9], [7000, null]]
  samples.forEach(([steps, happiness], index) => {
    const day = shift(start, index)
    const note = index === 0 ? 'Finished a puzzle.' : null
    records.set(day, { day, tags: [], reflections: [], note, happiness, steps: steps === null ? null : manual(steps) })
  })

  function get(day: string): Day {
    if (!/^\d{4}-\d{2}-\d{2}$/.test(day) || day < '0001-01-01' || shift(day, 0) !== day) {
      throw Error('Invalid date')
    }
    return structuredClone(records.get(day) ?? { day, tags: [], reflections: [], note: null, happiness: null, steps: null })
  }

  return {
    async read(day) {
      return get(day)
    },
    async save(day, edit) {
      const result = get(day)
      if (!Object.keys(edit).length) throw Error('Empty edit')
      if (edit.happiness !== undefined) {
        if (edit.happiness !== null) integer(edit.happiness, 1, 10)
        result.happiness = edit.happiness
      }
      if (edit.steps !== undefined) {
        if (edit.steps !== null) integer(edit.steps, 0, maxSteps)
        result.steps = edit.steps === null ? null : manual(edit.steps)
      }
      if (edit.note !== undefined) result.note = edit.note?.trim() || null
      if (edit.tags) result.tags = [...edit.tags]
      for (const item of edit.reflections ?? []) {
        result.reflections = result.reflections.filter(old => old.id !== item.id)
        if (item.answer !== null) result.reflections.push({ ...item })
      }
      records.set(day, result)
      return get(day)
    },
    async compare(start, threshold) {
      integer(threshold, 0, maxSteps)
      const days: Row[] = Array.from({ length: 7 }, (_, index) => {
        const { day, steps, happiness } = get(shift(start, index))
        return { day, happiness, steps: steps?.complete ? steps.total : null }
      })
      const eligible = days.filter(row => row.steps !== null && row.happiness !== null)
      const dates = days.filter(row => !eligible.includes(row)).map(row => row.day)
      return {
        start, threshold, days,
        at_or_above: group(eligible.filter(row => row.steps! >= threshold)),
        below: group(eligible.filter(row => row.steps! < threshold)),
        excluded: { count: dates.length, dates },
      }
    },
  }
}
