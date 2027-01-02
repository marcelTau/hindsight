<script module lang="ts">
  export type HabitDraft = { id?: number, name: string, start_day: string }
</script>

<script lang="ts">
  import { onMount, tick } from 'svelte'
  import { useJournalRequest } from './live.ts'

  import { label, shift, type Definition } from './journal.ts'
  import { weekStart } from './navigation.ts'

  const request = useJournalRequest()
  type Habit = Definition & { checked: string[] }
  type List = { habits: Habit[] }

  let { day, drafts, busy, begin, finish }: {
    day: string, drafts: Map<string, HabitDraft>, busy: boolean, begin: () => void, finish: () => void
  } = $props()

  let habits = $state<Habit[]>()
  let draft = $state<HabitDraft>()
  let input = $state<HTMLInputElement>()
  let error = $state('')
  let start = $state('')
  let saving = $state<string[]>([])
  const dates = $derived(start ? Array.from({ length: 7 }, (_, i) => shift(start, i)) : [])
  const here = $derived(dates.includes(day))
  const short = (date: string) => label(date, { day: 'numeric', month: 'short' })
  const current = $derived(habits?.find(item => item.id === draft?.id))

  let drag = $state<{ pointer: number, from: number, to: number }>()
  let controls = $state<number>()
  let message = $state('')

  function move(from: number, to: number) {
    if (!habits || busy || draft || from === to || to < 0 || to >= habits.length) return
    const rows = habits
    const item = rows[from]
    const after = to === 0 ? null : rows[to < from ? to - 1 : to].id
    message = ''
    write(async () => {
      const { ids } = await request<{ ids: number[] }>('habits/order', {
        method: 'PUT',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ id: item.id, after }),
      })
      const rank = new Map(ids.map((id, i) => [id, i]))
      rows.sort((a, b) => (rank.get(a.id) ?? ids.length) - (rank.get(b.id) ?? ids.length))
      message = item.name + ' moved to position ' + (rows.indexOf(item) + 1) + ' of ' + rows.length + '.'
    }, 'Could not save the habit order. Try again.')
  }

  function point(event: PointerEvent) {
    if (!drag || drag.pointer !== event.pointerId) return
    const row = document.elementFromPoint(event.clientX, event.clientY)?.closest('tr')
    drag.to = row?.parentElement === (event.currentTarget as HTMLElement).closest('tbody')
      ? row.sectionRowIndex : drag.from
  }

  function drop(event: PointerEvent) {
    if (drag?.pointer !== event.pointerId) return
    point(event)
    const { from, to } = drag
    drag = undefined
    if (from !== to) {
      controls = undefined
      move(from, to)
    } else if (habits && event.currentTarget === document.elementFromPoint(event.clientX, event.clientY)) {
      toggle(habits[from].id)
    }
  }

  function toggle(id: number) {
    controls = controls === id ? undefined : id
  }

  async function load(monday: string) {
    drag = undefined
    controls = undefined
    message = ''
    habits = undefined
    start = monday
    error = ''
    try {
      habits = (await request<List>('habits?start=' + start)).habits
    } catch {
      error = 'Could not load habits.'
    }
  }

  onMount(() => {
    draft = drafts.get(day)
    load(weekStart(day))
  })

  async function edit(item?: Habit) {
    error = ''
    controls = undefined
    draft = { id: item?.id, name: item?.name ?? '', start_day: item?.start_day ?? day }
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

  // Backfilling several cells can overlap. Apply each result only to its own box.
  async function record(item: Habit, date: string, checked: boolean) {
    if (!saving.length) {
      begin()
      error = ''
    }
    const key = item.id + '/' + date
    saving.push(key)
    function mark(value: boolean) {
      if (value) item.checked.push(date)
      else item.checked = item.checked.filter(d => d !== date)
    }
    mark(checked)
    try {
      await request('days/' + date + '/habits/' + item.id, {
        method: 'PUT',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ outcome: checked ? 'completed' : null }),
      })
    } catch {
      mark(!checked)
      error = 'Could not save ' + item.name + ' for ' + short(date) + '. Try again.'
    } finally {
      saving = saving.filter(value => value !== key)
      if (!saving.length) finish()
    }
  }

  function saveHabit({ id, name, start_day }: HabitDraft) {
    write(async () => {
      const saved = await request<Definition>(id ? 'habits/' + id : 'habits', {
        method: id ? 'PATCH' : 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ name, start_day }),
      })
      if (id) {
        habits = habits?.map(item => item.id === id ? { ...item, ...saved } : item)
      } else {
        habits?.push({ ...saved, checked: [] })
      }
      cancel()
    }, 'Could not save the habit. Check the name and start date and try again.')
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
    {#if start}
      <div class="range">
        <button aria-label="Previous habit week" disabled={busy || !habits || !!draft || start < '0001-01-08'}
          onclick={() => load(shift(start, -7))}>‹</button>
        <span aria-live="polite">{short(start)} – {short(dates[6])} {dates[6].slice(0, 4)}</span>
        <button aria-label="Next habit week" disabled={busy || !habits || !!draft || start > '9999-12-18'}
          onclick={() => load(shift(start, 7))}>›</button>
      </div>
    {/if}
    {#if habits && !draft}
      {#if here}
        <button disabled={busy} onclick={() => edit()}>Add habit</button>
      {:else}
        <button disabled={busy} onclick={() => load(weekStart(day))}>Back to {short(day)}</button>
      {/if}
    {/if}
  </div>
  {#if habits}
    {#if draft}
      <form onsubmit={event => { event.preventDefault(); if (draft) saveHabit(draft) }}>
        <fieldset disabled={busy}>
          <label for="habit">{draft.id ? 'Habit name across all days' : 'New habit'}</label>
          <input id="habit" autocomplete="off" required bind:this={input} bind:value={draft.name}/>
          <label for="habit-start">Start date</label>
          <input id="habit-start" type="date" required min="0001-01-01" max={current?.start_day ?? day}
            bind:value={draft.start_day}/>
          <small>Choose an earlier date to backfill. Unticked days from that date count as No.
            {draft.id ? 'You can only move the start earlier.' : ''}</small>
          <div class="actions">
            <button disabled={!draft.name.trim()}>{draft.id ? 'Save habit' : 'Create'}</button>
            <button type="button" class="link" onclick={cancel}>Cancel</button>
            {#if current && !current.end_day && current.start_day <= day}
              <button type="button" class="link" disabled={draft.name !== current.name || draft.start_day !== current.start_day}
                onclick={() => archive(current)}>Archive</button>
            {/if}
          </div>
        </fieldset>
      </form>
    {/if}
    {#if !habits.length && !draft}
      <p>No habits for this week.{here ? ' Add one to start here.' : ''}</p>
    {:else if habits.length}
      <table aria-label="Weekly habits">
        <thead>
          <tr>
            <th scope="col">Habit</th>
            {#each dates as date}
              <th scope="col" class={{ selected: date === day }}>
                <a href="#track/{date}" aria-current={date === day ? 'date' : undefined}
                  aria-label={'Open ' + date}>
                  {label(date, { weekday: 'short' })}<span>{Number(date.slice(-2))}</span>
                </a>
              </th>
            {/each}
          </tr>
        </thead>
        <tbody>
          {#each habits as item, index (item.id)}
            <tr class={{ before: drag?.to === index && drag.from > index,
              after: drag?.to === index && drag.from < index }}>
              <th scope="row">
                <div class="line">
                  {#if habits.length > 1 && !draft}
                    <button class="grip" aria-disabled={busy} aria-label={'Move ' + item.name}
                      title="Drag to reorder, use arrow keys or click for controls"
                      aria-expanded={controls === item.id}
                      onpointerdown={event => {
                        if (busy || event.button !== 0 || !event.isPrimary || drag) return
                        event.currentTarget.setPointerCapture(event.pointerId)
                        drag = { pointer: event.pointerId, from: index, to: index }
                      }}
                      onpointermove={point}
                      onpointerup={drop}
                      onlostpointercapture={event => {
                        if (drag?.pointer === event.pointerId) drag = undefined
                      }}
                      onclick={event => {
                        if (!busy && !event.detail) toggle(item.id)
                      }}
                      onkeydown={event => {
                        if (event.key === 'Escape') drag = controls = undefined
                        if (event.key === 'ArrowUp' || event.key === 'ArrowDown') {
                          event.preventDefault()
                          move(index, index + (event.key === 'ArrowUp' ? -1 : 1))
                        }
                      }}>⠿</button>
                  {/if}
                  <span class="name">{item.name}</span>
                  {#if here && !draft}
                    <button class="link" disabled={busy} onclick={() => edit(item)}>Edit</button>
                  {/if}
                </div>
                {#if controls === item.id && !draft}
                  <div class="actions">
                    <button disabled={busy || index === 0} onclick={() => move(index, index - 1)}>↑ Up</button>
                    <button disabled={busy || index === habits.length - 1} onclick={() => move(index, index + 1)}>↓ Down</button>
                  </div>
                {/if}
                {#if item.end_day}<small>Last day · {item.end_day}</small>{/if}
              </th>
              {#each dates as date}
                <td class={{ selected: date === day }}>
                  {#if date < item.start_day || (item.end_day && date > item.end_day)}
                    <span title="Outside active period">—</span>
                  {:else}
                    <label>
                      <input type="checkbox" aria-label={item.name + ', ' + date}
                        checked={item.checked.includes(date)}
                        disabled={saving.includes(item.id + '/' + date) || (busy && !saving.length)}
                        onchange={event => record(item, date, event.currentTarget.checked)}/>
                    </label>
                  {/if}
                </td>
              {/each}
            </tr>
          {/each}
        </tbody>
      </table>
      {#if saving.length}<small>Saving…</small>{/if}
    {/if}
  {:else if !error}
    <p>Loading habits…</p>
  {/if}
  <small role="status">{message}</small>
  {#if error}
    <p role="alert">{error} {#if !habits}<button onclick={() => load(start)}>Retry</button>{/if}</p>
  {/if}
</section>

<style>
  .grip {
    touch-action: none; user-select: none; cursor: grab; padding: 0;
    flex: 0 0 32px; min-height: 40px; border: 0; background: transparent; font-size: 1.35rem;
  }
  .grip:active { cursor: grabbing; }
  .grip:hover, .grip[aria-expanded=true] { background: var(--hover); }
  .name { flex: 1; }
  .before > * { box-shadow: inset 0 3px var(--green); }
  .after > * { box-shadow: inset 0 -3px var(--green); }
  fieldset { border-top: var(--rule); padding-top: 10px; margin-top: 12px; }
  form { margin-bottom: 12px; }
  .actions { display: flex; flex-wrap: wrap; align-items: center; gap: 8px; }
  section { min-width: 0; }
  .range span { text-align: center; font-weight: 600; }
  table { table-layout: fixed; margin: 12px 0 6px; }
  th, td { padding: 0; text-align: center; }
  thead th { background: var(--paper); font-size: .82rem; color: var(--muted); }
  th:first-child { width: 30%; padding: 6px 12px; text-align: left; overflow-wrap: anywhere; }
  th small { display: block; font-weight: normal; }
  th a { display: block; padding: 7px 0; text-decoration: none; color: inherit; }
  th a span { display: block; font-size: 1rem; color: var(--ink); }
  th.selected { background: var(--green); color: var(--on-green); }
  .selected a span { color: var(--on-green); }
  td.selected { background: var(--selected); }
  td span { color: #92a19a; }
  td label { display: grid; place-items: center; min-height: 44px; cursor: pointer; }
  td label:hover, th:not(.selected) a:hover { background: var(--hover); }
  input[type=checkbox] {
    width: 21px; height: 21px; padding: 0; margin: 0;
    accent-color: var(--green); cursor: pointer;
  }
  td input:disabled { opacity: .6; }
  [role=alert] { overflow-wrap: anywhere; }
  @media (max-width: 650px) {
    table, thead, tbody { display: block; }
    tr { display: grid; grid-template-columns: repeat(7, minmax(0, 1fr)); }
    thead th:first-child { display: none; }
    tbody th:first-child { grid-column: 1 / -1; width: auto; padding: 4px 0 0; border: 0; }
    .range { order: 1; width: 100%; justify-content: space-between; }
  }
</style>
