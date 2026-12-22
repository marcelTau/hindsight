<script lang="ts">
  import { onMount, tick } from 'svelte'
  import { request } from './live.ts'

  type Outcome = 'completed' | 'skipped' | null
  type Definition = { id: number, name: string, end_day: string | null }
  type Habit = Definition & { active: boolean, outcome: Outcome }
  type List = { habits: Habit[] }
  type Draft = { id?: number, name: string }

  let { day, drafts, busy, begin, finish }: {
    day: string, drafts: Map<string, Draft>, busy: boolean, begin: () => void, finish: () => void
  } = $props()

  let habits = $state<Habit[]>()
  let draft = $state<Draft>()
  let input = $state<HTMLInputElement>()
  let error = $state('')
  const path = $derived('days/' + day + '/habits')
  const current = $derived(habits?.find(item => item.id === draft?.id))

  async function load() {
    error = ''
    try {
      habits = (await request<List>(path)).habits.filter(item => item.active)
    } catch {
      error = 'Could not load habits.'
    }
  }

  onMount(() => {
    draft = drafts.get(day)
    load()
  })

  async function edit(item?: Habit) {
    error = ''
    draft = { id: item?.id, name: item?.name ?? '' }
    drafts.set(day, draft)
    await tick()
    input?.select()
  }

  function cancel() {
    draft = undefined
    drafts.delete(day)
    error = ''
  }

  async function write(action: () => Promise<void>, failure: string) {
    if (busy) return
    begin()
    error = ''
    try {
      await action()
    } catch {
      error = failure
    } finally {
      finish()
    }
  }

  function record(id: number, outcome: Outcome) {
    write(async () => {
      const result = await request<List>(path + '/' + id, {
        method: 'PUT',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ outcome }),
      })
      habits = result.habits.filter(item => item.active)
    }, 'Could not save this mark. Try again.')
  }

  function saveName({ id, name }: Draft) {
    write(async () => {
      const saved = await request<Definition>(id ? 'habits/' + id : 'habits', {
        method: id ? 'PATCH' : 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify(id ? { name } : { name, start_day: day }),
      })
      if (id) {
        habits = habits?.map(item => item.id === id ? { ...item, ...saved } : item)
      } else {
        habits?.push({ ...saved, active: true, outcome: null })
      }
      cancel()
    }, 'Could not save the habit. Check the name and try again.')
  }

  function archive(item: Habit) {
    if (!confirm('Make ' + day + ' the last day? Earlier records stay editable. This cannot be undone.')) return
    write(async () => {
      const saved = await request<Definition>('habits/' + item.id, {
        method: 'PATCH',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ end_day: day }),
      })
      item.end_day = saved.end_day
      cancel()
    }, 'Could not archive. Check the connection and choose a date on or after the last mark.')
  }
</script>

<section aria-label="Habits">
  <div class="line">
    <h2>Habits</h2>
    {#if habits && !draft}
      <button disabled={busy} onclick={() => edit()}>Add habit</button>
    {/if}
  </div>
  {#if habits}
    {#if draft}
      <form onsubmit={event => { event.preventDefault(); if (draft) saveName(draft) }}>
        <fieldset disabled={busy}>
          <label for="habit">{draft.id ? 'Rename across all days' : 'New habit from ' + day}</label>
          <input id="habit" autocomplete="off" required bind:this={input} bind:value={draft.name}/>
          <div class="actions">
            <button disabled={!draft.name.trim()}>{draft.id ? 'Rename' : 'Create'}</button>
            <button type="button" class="link" onclick={cancel}>Cancel</button>
            {#if current && !current.end_day}
              <button type="button" class="link" disabled={draft.name !== current.name}
                onclick={() => archive(current)}>Archive</button>
            {/if}
          </div>
        </fieldset>
      </form>
    {/if}
    {#if !habits.length && !draft}
      <p>No habits for this date. Add one to start here.</p>
    {:else if habits.length}
      <small>Marks save immediately. Clear returns to unrecorded.</small>
    {/if}
    {#each habits as item (item.id)}
      <fieldset disabled={busy} aria-label={item.name}>
        <div class="line">
          <span>{item.name}</span>
          {#if !draft}
            <button class="link" onclick={() => edit(item)}>Edit</button>
          {/if}
        </div>
        {#if item.end_day}<small>Last day · {item.end_day}</small>{/if}
        <div class="actions">
          <button aria-pressed={item.outcome === 'completed'} onclick={() => record(item.id, 'completed')}>Done</button>
          <button class="skip" aria-pressed={item.outcome === 'skipped'} onclick={() => record(item.id, 'skipped')}>Skipped</button>
          {#if item.outcome}
            <button class="link" onclick={() => record(item.id, null)}>Clear</button>
          {:else}
            <small>Unrecorded</small>
          {/if}
        </div>
      </fieldset>
    {/each}
  {:else if !error}
    <p>Loading habits…</p>
  {/if}
  {#if error}
    <p role="alert">{error} {#if !habits}<button onclick={load}>Retry</button>{/if}</p>
  {/if}
</section>

<style>
  fieldset { border-top: var(--rule); padding-top: 10px; margin-top: 12px; }
  form { margin-bottom: 12px; }
  span { font-weight: 600; overflow-wrap: anywhere; flex: 1; }
  .actions { display: flex; flex-wrap: wrap; align-items: center; gap: 8px; }
  [aria-pressed=true] { color: white; background: var(--green); }
  .skip[aria-pressed=true] { background: #884818; }
</style>
