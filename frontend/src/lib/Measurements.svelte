<script lang="ts">
  import { untrack } from 'svelte'
  import type { Day } from './journal.ts'
  import { request } from './live.ts'
  import { formatMetric, type Nutrition } from './trends.ts'

  type Metric = 'steps' | 'weight' | Nutrition
  type Reading = {
    id: number, metric: Metric, value: number, unit: string, source: string,
    observed_at: string | null, complete: boolean, daily_average?: boolean
  }
  type View = {
    steps: Reading | null, energy: Reading | null, protein: Reading | null, caffeine: Reading | null,
    weights: Reading[], pending: Reading[],
    last_import: Partial<Record<Metric, string>>
  }
  let { entry, today, busy, stepDraft, begin, finish, syncSteps }: {
    entry: Day, today: string, busy: boolean, stepDraft: boolean, begin: () => void, finish: () => void,
    syncSteps: (value: Day['steps']) => void
  } = $props()
  let view = $state<View>()
  let error = $state('')
  let status = $state('')
  let editing = $state<Nutrition | 'weight'>()
  let original = $state<Reading>()
  let value = $state<number>()
  let unit = $state('kg')
  let complete = $state(false)
  let loading = $state(false)
  let generation = 0
  const path = $derived('days/' + entry.day + '/measurements')
  const labels = { steps: 'Steps', weight: 'Weight', energy: 'Calories', protein: 'Protein', caffeine: 'Caffeine' }
  const fields = { energy: 'Calories eaten (kcal)', protein: 'Protein (g)', caffeine: 'Caffeine (mg)' }
  const completeLabels = {
    energy: 'Food log is complete', protein: 'Protein log is complete', caffeine: 'Caffeine log is complete',
  }
  const confirmLabels = {
    steps: 'Confirm steps', energy: 'Mark food log complete',
    protein: 'Mark protein complete', caffeine: 'Mark caffeine complete',
  }
  const number = Intl.NumberFormat('en-GB')
  const format = (reading: Reading) => formatMetric(reading.value, reading.metric, number) + ' ' + reading.unit
  const time = (item: Reading) => item.daily_average ? 'Daily average' : item.observed_at?.slice(11, 19) ?? 'Time unknown'
  const stamp = (date: string) => new Date(date).toLocaleString('en-GB', { dateStyle: 'medium', timeStyle: 'short' })

  const metrics: Metric[] = ['steps', 'weight', 'energy', 'protein', 'caffeine']
  const groups = $derived(metrics.map(metric => ({
    metric, last: view?.last_import[metric],
    total: metric === 'weight' ? null : view?.[metric],
  })))
  const pending = $derived(view?.pending.map(item => ({
    item, current: item.metric === 'weight' ? null : view?.[item.metric],
    average: item.daily_average && view?.weights.find(w => w.daily_average),
  })) ?? [])

  function clear() {
    if (!original || !editing) return
    save(editing === 'weight'
      ? { action: 'clear', id: original.id }
      : { action: 'set', metric: editing, value: null, complete: false })
  }

  function show(next: View) {
    view = next
    const s = next.steps
    if (!stepDraft) syncSteps(s ? {
      total: s.value, complete: s.complete, source: s.source, observed_at: s.observed_at, unit: 'steps',
    } : null)
  }

  async function load() {
    const current = ++generation
    loading = true
    error = ''
    status = ''
    try {
      const next = await request<View>(path)
      if (current === generation) show(next)
    } catch {
      if (current === generation) error = 'Could not load measurements.'
    } finally {
      if (current === generation) loading = false
    }
  }

  // Refresh after saving a day as well as when opening a different day.
  $effect(() => {
    void entry
    untrack(load)
    return () => { generation++ }
  })

  async function save(change: object) {
    if (busy || loading) return
    begin()
    status = ''
    error = ''
    try {
      show(await request<View>(path, {
        method: 'PATCH',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify(change),
      }))
      editing = undefined
      status = 'Measurement saved.'
    } catch {
      error = 'Could not save. Refresh measurements to check the latest values before retrying.'
    } finally {
      finish()
    }
  }

  function edit(metric: Nutrition | 'weight', reading?: Reading) {
    editing = metric
    original = reading
    value = reading?.value
    unit = reading?.unit ?? 'kg'
    complete = false
    status = ''
  }

  function submit() {
    if (!editing || value === undefined || !Number.isFinite(value)) return
    if (editing === 'weight') save({ action: 'set', metric: editing, id: original?.id, value, unit, observed_at: original?.observed_at ?? null })
    else save({ action: 'set', metric: editing, value, complete })
  }
</script>

<section aria-label="Measurements" class="measurements">
  <div class="line">
    <h2>Measurements</h2>
    <button class="link" disabled={busy || loading} onclick={load}>Refresh measurements</button>
  </div>
  {#if error}<p role="alert">{error}</p>{/if}
  {#if !view && loading}<small>Loading measurements…</small>{/if}
  {#if view}
    <fieldset disabled={busy || loading || !!editing}>
      <div class="metrics">
        {#each groups as { metric, last, total }}
          <div class="metric">
            <h3>{labels[metric]}</h3>
            {#if metric === 'weight'}
              {#each view.weights as item (item.id)}
                <div class="reading">
                  <span>{format(item)}</span>
                  <small>{time(item)} · {item.source}</small>
                  {#if item.daily_average}
                    <button class="link" onclick={() => {
                      if (window.confirm('Clear this imported daily average?')) save({ action: 'clear', id: item.id })
                    }}>Clear daily average</button>
                  {:else}
                    <button class="link" onclick={() => edit('weight', item)}>Edit weight at {time(item)}</button>
                  {/if}
                </div>
              {:else}
                <span>No weigh-ins</span>
              {/each}
              <button class="link" onclick={() => edit('weight')}>
                {view.weights.some(w => w.daily_average) ? 'Add individual weigh-in' : 'Add weight'}
              </button>
            {:else}
              {#if total}
                <span>{format(total)}</span>
                <small>{total.source} · {total.complete ? 'Complete' : 'Partial'}</small>
                {#if !total.complete && !(entry.day === today && total.source !== 'manual')}
                  <button class="link" disabled={metric === 'steps' && stepDraft}
                    onclick={() => save({ action: 'confirm', id: total.id })}>
                    {confirmLabels[metric]}
                  </button>
                {/if}
              {:else}
                <span>No total</span>
              {/if}
              {#if metric !== 'steps'}
                <button class="link" onclick={() => edit(metric, total ?? undefined)}>
                  {total ? 'Edit' : 'Add'} {labels[metric].toLowerCase()}
                </button>
              {:else if stepDraft}
                <small>Save or undo your step edit above first.</small>
              {:else}
                <small>Edit daily steps above.</small>
              {/if}
            {/if}
            {#if last}<small>Last import {stamp(last)}</small>{/if}
          </div>
        {/each}
      </div>
      {#each pending as { item, current, average } (item.id)}
        <div class="review">
          <h3>Review {labels[item.metric].toLowerCase()}</h3>
          <span>{format(item)} · {item.source}{item.metric === 'weight' ? ' · ' + time(item) : ''}</span>
          <div class="actions">
            {#if item.metric === 'weight'}
              {#if !average}
                <button onclick={() => save({ action: 'accept', id: item.id, replace: null })}>
                  {item.daily_average ? 'Keep daily average' : 'Keep as separate reading'}
                </button>
              {/if}
              {#each average ? [average] : view.weights as old (old.id)}
                <button onclick={() => save({ action: 'accept', id: item.id, replace: old.id })}>
                  Replace {format(old)} · {time(old)}
                </button>
              {/each}
            {:else}
              <button disabled={item.metric === 'steps' && stepDraft}
                onclick={() => save({ action: 'accept', id: item.id, replace: current?.id ?? null })}>
                {current ? 'Replace ' + format(current) : 'Use this total'} as partial
              </button>
            {/if}
            <button onclick={() => save({ action: 'dismiss', id: item.id })}>Dismiss</button>
          </div>
        </div>
      {/each}
    </fieldset>
    {#if editing}
      <form onsubmit={event => { event.preventDefault(); submit() }}>
        <fieldset disabled={busy || loading}>
          <div class="actions">
            <label>{editing === 'weight' ? 'Weight' : fields[editing]}
              <input type="number" step="0.001" min={editing === 'weight' ? 0.001 : 0}
                max={editing === 'weight' ? 2000 : 100000} required bind:value/>
            </label>
            {#if editing !== 'weight'}
              <label><input type="checkbox" bind:checked={complete}/> {completeLabels[editing]}</label>
            {:else}
              <select aria-label="Weight unit" bind:value={unit}>
                <option>kg</option>
                <option>lb</option>
              </select>
            {/if}
          </div>
          <div class="actions">
            <button>Save measurement</button>
            <button type="button" onclick={() => editing = undefined}>Cancel</button>
            {#if original}
              <button type="button" onclick={clear}>Clear reading</button>
            {/if}
          </div>
        </fieldset>
      </form>
    {/if}
    <small aria-live="polite">{status}</small>
  {/if}
</section>

<style>
  .measurements { border-top: var(--rule); padding-top: 12px; overflow-wrap: anywhere; }
  .metrics { display: grid; grid-template-columns: repeat(5, minmax(0, 1fr)); gap: 18px; }
  .metric, .reading { display: grid; align-content: start; justify-items: start; gap: 3px; }
  h3 { margin: 0; font-size: .95rem; color: var(--green); }
  .metric > span, .reading span { font: 1.42rem/1.35 Georgia, serif; }
  .link { text-align: left; padding-inline: 0; }
  .review, form { padding: 14px; background: #f3f5ef; border-radius: 10px; margin-top: 8px; }
  .actions { display: flex; flex-wrap: wrap; align-items: center; gap: 8px; margin-top: 8px; }
  input[type=number] { width: 9rem; max-width: 100%; }
  label { min-width: 0; }
  @media (max-width: 850px) {
    .metrics { grid-template-columns: repeat(3, minmax(0, 1fr)); gap: 12px; }
    .metric { padding-top: 8px; border-top: var(--rule); }
  }
  @media (max-width: 560px) {
    .metrics { grid-template-columns: repeat(2, minmax(0, 1fr)); }
  }
</style>
