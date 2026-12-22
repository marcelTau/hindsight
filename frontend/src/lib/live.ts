import type { Day, Journal, Week } from './journal.ts'

export async function request<T>(path: string, options?: RequestInit): Promise<T> {
  const response = await fetch('/api/v1/' + path, { ...options, redirect: 'error' })
  if (!response.ok) throw new Error('Journal request failed')
  return response.json()
}

export const live: Journal = {
  read: day => request<Day>('days/' + day),
  save: (day, edit) => request<Day>('days/' + day, {
    method: 'PATCH',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(edit),
  }),
  compare: (start, threshold) => request<Week>(`comparisons/steps?start=${start}&threshold=${threshold}`),
}
