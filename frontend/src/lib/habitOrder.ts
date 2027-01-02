type Row = { id: number }

export function habitOrder(accountKey?: string) {
  const key = 'hindsight.habit-order.' + (accountKey ?? 'legacy')
  let ids: number[] = []
  try {
    const saved: unknown = JSON.parse(localStorage.getItem(key) ?? '[]')
    if (Array.isArray(saved)) ids = [...new Set(saved.filter(Number.isSafeInteger))]
  } catch {
    // A blocked or malformed preference must never prevent journal access.
  }

  return {
    apply<T extends Row>(rows: T[]) {
      const rank = new Map(ids.map((id, index) => [id, index]))
      const position = (row: T) => rank.get(row.id) ?? ids.length
      return [...rows].sort((a, b) => position(a) - position(b))
    },
    save(rows: Row[]) {
      // Keep the slots of habits outside the displayed week.
      const visible = new Set(rows.map(row => row.id))
      const all = new Set([...ids, ...visible])
      let next = 0
      ids = [...all].map(id => visible.has(id) ? rows[next++].id : id)
      try {
        localStorage.setItem(key, JSON.stringify(ids))
        return true
      } catch {
        return false
      }
    },
  }
}
