<script lang="ts">
  import { untrack } from 'svelte'
  import type { Day } from './journal.ts'
  import { useJournalRequest } from './live.ts'
  import { formatMetric, type Nutrition } from './trends.ts'

  const request = useJournalRequest()

  type Metric = 'steps' | 'weight' | Nutrition
  type Reading = {
    id: number, metric: Metric, value: number, unit: string, source: string,
    observed_at: string | null, daily_average?: boolean
  }
  type View = {
    steps: Reading | null, energy: Reading | null, protein: Reading | null, caffeine: Reading | null,
    weights: Reading[],
    last_import: Partial<Record<Metric, string>>
  }
  let { entry, busy, begin, finish }: {
    entry: Day, busy: boolean, begin: () => void, finish: () => void,
  } = $props()
  let view = $state<View>()
  let error = $state('')
  let status = $state('')
  let editing = $state<Nutrition | 'weight'>()
  let original = $state<Reading>()
  let value = $state<number>()
  let unit = $state('kg')
  let loading = $state(false)
  let generation = 0
  const path = $derived('days/' + entry.day + '/measurements')
  const labels = { steps: 'Steps', weight: 'Weight', energy: 'Calories', protein: 'Protein', caffeine: 'Caffeine' }
  const fields = { energy: 'Calories eaten (kcal)', protein: 'Protein (g)', caffeine: 'Caffeine (mg)' }
  const number = Intl.NumberFormat('en-GB')
  const format = (reading: Reading) => formatMetric(reading.value, reading.metric, number) + ' ' + reading.unit
  const time = (item: Reading) => item.observed_at?.slice(11, 19) ?? 'Time unknown'
  const stamp = (date: string) => new Date(date).toLocaleString('en-GB', { dateStyle: 'medium', timeStyle: 'short' })

  const metrics: Metric[] = ['steps', 'weight', 'energy', 'protein', 'caffeine']
  const groups = $derived(metrics.map(metric => ({
    metric, last: view?.last_import[metric],
    total: metric === 'weight' ? null : view?.[metric],
  })))
  function clear() {
    if (!original || !editing) return
    save(editing === 'weight'
      ? { action: 'clear', id: original.id }
      : { action: 'set', metric: editing, value: null })
  }

  async function load() {
    const current = ++generation
    loading = true
    error = ''
    status = ''
    try {
      const next = await request<View>(path, { cache: 'no-store' })
      if (current === generation) view = next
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
      view = await request<View>(path, {
        method: 'PATCH',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify(change),
      })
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
    status = ''
  }

  function submit() {
    if (!editing || value === undefined || !Number.isFinite(value)) return
    if (editing === 'weight') save({ action: 'set', metric: editing, id: original?.id, value, unit, observed_at: original?.observed_at ?? null })
    else save({ action: 'set', metric: editing, value })
  }
</script>

<section aria-label="Measurements" class="measurements">
  <div class="line">
    <h2>Measurements</h2>
    <button class="link" disabled={busy || loading} onclick={load} aria-label="Refresh measurements">Refresh</button>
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
                <span>{format(item)}</span>
                <div class="reading">
                  {#if item.daily_average}
                    <button class="link" onclick={() => {
                      if (window.confirm('Clear this imported daily average?')) save({ action: 'clear', id: item.id })
                    }} aria-label="Clear imported weight">Clear</button>
                  {:else}
                    <button class="link" aria-label={'Edit weight at ' + time(item)}
                      onclick={() => edit('weight', item)}>Edit{view.weights.length > 1 ? ' · ' + time(item) : ''}</button>
                  {/if}
                  {#if item === view.weights.at(-1)}
                    <button class="link" aria-label="Add weight" onclick={() => edit('weight')}>Add</button>
                  {/if}
                </div>
              {:else}
                <span>No weigh-ins</span>
                <button class="link" aria-label="Add weight" onclick={() => edit('weight')}>Add</button>
              {/each}
            {:else}
              {#if total}
                <span>{format(total)}</span>
              {:else}
                <span>No total</span>
              {/if}
              {#if metric !== 'steps'}
                <button class="link" aria-label={(total ? 'Edit ' : 'Add ') + labels[metric].toLowerCase()}
                  onclick={() => edit(metric, total ?? undefined)}>
                  {total ? 'Edit' : 'Add'}
                </button>
              {/if}
            {/if}
            {#if last}
              <time datetime={last} title={'Last import ' + stamp(last)}>
                Imported {new Date(last).toLocaleString('en-GB', {
                  day: 'numeric', month: 'short', hour: '2-digit', minute: '2-digit',
                })}
              </time>
            {/if}
          </div>
        {/each}
      </div>
    </fieldset>
    {#if editing}
      <form onsubmit={event => { event.preventDefault(); submit() }}>
        <fieldset disabled={busy || loading}>
          <div class="actions">
            <label>{editing === 'weight' ? 'Weight' : fields[editing]}
              <input type="number" step="0.001" min={editing === 'weight' ? 0.001 : 0}
                max={editing === 'weight' ? 2000 : 100000} required bind:value/>
            </label>
            {#if editing === 'weight'}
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
  .metric { display: flex; flex-direction: column; align-items: start; gap: 3px; }
  .reading { display: flex; flex-wrap: wrap; gap: 0 12px; }
  h3 { margin: 0; font-size: .95rem; color: var(--green); }
  .metric > span { font: 1.42rem/1.35 Georgia, serif; }
  .link { text-align: left; padding-inline: 0; font-size: .85rem; font-weight: 500; text-decoration: none; }
  .link:hover { text-decoration: underline; }
  time { color: var(--muted); font-size: .8rem; line-height: 1.4; }
  .metric > time { margin-top: auto; }
  form { padding: 14px; background: var(--tint); border-radius: 10px; margin-top: 8px; }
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
