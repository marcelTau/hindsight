<script lang="ts">
  import { onMount, tick } from 'svelte'
  import Chart from './lib/Chart.svelte'
  import { changes, label, maxSteps, shift, type Journal, type Week, type Day } from './lib/journal.ts'

  let { journal }: { journal: Journal } = $props()
  let week = $state<Week>()
  let entry = $state<Day>()
  const now = new Date()
  const today = [now.getFullYear(), now.getMonth() + 1, now.getDate()]
    .map(value => String(value).padStart(2, '0')).join('-')
  let start = $state(weekStart(today))

  function weekStart(day: string) {
    const weekday = new Date(day + 'T00:00:00Z').getUTCDay()
    const monday = shift(day, -((weekday + 6) % 7))
    return monday > '9999-12-25' ? '9999-12-25' : monday
  }

  let threshold = $state('5000')
  let applied = $state(5000)
  let busy = $state(false)
  let note = $state('')
  let rating = $state('')
  let steps = $state('')
  let complete = $state(false)
  let message = $state('')
  let error = $state('')
  let title = $state<HTMLHeadingElement>()

  const edit = $derived(entry ? changes(entry, note, rating, steps, complete) : {})
  const dirty = $derived(Object.keys(edit).length > 0)
  const weekday = (day: string) => label(day, { weekday: 'short' })
  const date = (day: string) => label(day, { day: 'numeric', month: 'short', year: 'numeric' })
  const number = (value: number) => value.toLocaleString('en-GB')

  function display(day: Day) {
    entry = day
    note = day.note ?? ''
    rating = String(day.happiness ?? '')
    steps = String(day.steps?.total ?? '')
    complete = false
  }

  async function review(next = start, value = applied) {
    busy = true
    error = ''
    try {
      week = await journal.compare(next, value)
      start = next
      applied = value
      threshold = String(value)
    } catch {
      week = undefined
      error = 'Could not load the comparison. Try again.'
    } finally {
      busy = false
    }
  }

  async function openDay(day: string, focus = true) {
    if (busy || (dirty && !window.confirm('Discard your unsaved changes?'))) return
    busy = true
    message = ''
    try {
      display(await journal.read(day))
      if (day < start || day > shift(start, 6)) {
        await review(weekStart(day))
      }
      await tick()
      if (focus) title?.focus()
    } catch {
      message = 'Could not open that day. Try again.'
    } finally {
      busy = false
    }
  }

  async function save() {
    if (!entry || !dirty || busy) return
    // JSON would encode an overflowing number as a request to clear the total.
    if (Number(steps) > maxSteps) {
      message = 'Could not save. Maximum daily steps is ' + number(maxSteps) + '.'
      return
    }
    busy = true
    message = ''
    try {
      display(await journal.save(entry.day, edit))
      message = 'Saved.'
      await review()
    } catch {
      message = 'Could not save. Check the values and try again.'
    } finally {
      busy = false
    }
  }

  onMount(async () => {
    await review()
    await openDay(today, false)
  })
</script>

<header>
  <strong><svg width="32" height="32" viewBox="0 0 32 32" aria-hidden="true">
    <rect width="32" height="32" rx="9" fill="#165649"/>
    <path d="M6 22h20M8 18a8 8 0 0 1 16 0M12 18a4 4 0 0 1 8 0" fill="none" stroke="#fff9dc" stroke-width="2"/>
  </svg>Hindsight</strong>
</header>

<main>
  <section aria-label="Weekly review">
    <div class="line">
      <h1>Weekly review</h1>
      <div class="range">
        <button aria-label="Previous week" disabled={busy || start < '0001-01-08'}
          onclick={() => review(shift(start, -7))}>‹</button>
        {date(start)} – {date(shift(start, 6))}
        <button aria-label="Next week" disabled={busy || start > '9999-12-18'}
          onclick={() => review(shift(start, 7))}>›</button>
      </div>
    </div>

    <form class="threshold" onsubmit={event => { event.preventDefault(); review(start, Number(threshold)) }}>
      <label for="threshold">Step threshold</label>
      <input id="threshold" inputmode="numeric" pattern="[0-9]+" required value={threshold}
        disabled={busy} oninput={event => threshold = event.currentTarget.value}/>
      <button disabled={busy || Number(threshold) > maxSteps}>Apply</button>
      {#if Number(threshold) > maxSteps}<small>Maximum {number(maxSteps)}</small>{/if}
    </form>

    {#if error}<p role="alert">{error}</p>{/if}
    {#if week}
      <h2>Average happiness</h2>
      <div class="summary">
        {#each [week.at_or_above, week.below, week.excluded] as group, i}
          <div>
            <small>{i === 0 ? '≥ ' + number(applied) : i === 1 ? '< ' + number(applied) : 'Excluded'}</small>
            <div class="stat">
              {#if i === 2}
                <b>{group.count}</b> {group.count === 1 ? 'day' : 'days'}
              {:else}
                <b>{(i === 0 ? week.at_or_above : week.below).mean?.toFixed(1) ?? '—'}</b>
                {group.count} {group.count === 1 ? 'day' : 'days'}
              {/if}
            </div>
            {#each group.dates as day}
              <button class="link" disabled={busy} onclick={() => openDay(day)}>{weekday(day)}</button>
            {/each}
          </div>
        {/each}
      </div>

      <Chart days={week.days}/>
      <table aria-label="Daily values">
        <thead><tr><th>Day</th><th>Happiness</th><th>Steps</th><th>Group</th></tr></thead>
        <tbody>
          {#each week.days as row}
            <tr class={{ selected: entry?.day === row.day }}>
              <th scope="row">
                <button class="link" disabled={busy} onclick={() => openDay(row.day)}>
                  {weekday(row.day)} {Number(row.day.slice(-2))}
                </button>
              </th>
              <td>{row.happiness ?? '—'}</td>
              <td>{row.steps === null ? '—' : number(row.steps)}</td>
              <td>{week.excluded.dates.includes(row.day) ? 'Excluded' :
                week.at_or_above.dates.includes(row.day) ? 'At or above' : 'Below'}</td>
            </tr>
          {/each}
        </tbody>
      </table>
    {/if}
  </section>

  <aside>
    <div class="line">
      <h2>Daily entry</h2>
      <input type="date" aria-label="Choose a day" value={entry?.day ?? today} disabled={busy}
        min="0001-01-01" max="9999-12-31" onchange={event => {
          const input = event.currentTarget
          const day = input.value
          const valid = day && input.validity.valid
          input.value = entry?.day ?? today
          if (valid) openDay(day)
        }}/>
    </div>
    {#if entry}
      <h3 tabindex="-1" bind:this={title}>{label(entry.day, { weekday: 'long', month: 'long', day: 'numeric' })}</h3>
      <form onsubmit={event => { event.preventDefault(); save() }} oninput={() => message = ''}>
        <fieldset disabled={busy}>
          <label for="note">Note</label>
          <textarea id="note" rows="6" placeholder="What stood out today?" bind:value={note}></textarea>
          <label for="rating">Happiness <small>1 to 10</small></label>
          <select id="rating" bind:value={rating}>
            <option value="">No score</option>
            {#each Array.from({ length: 10 }, (_, i) => String(i + 1)) as score}
              <option value={score}>{score}</option>
            {/each}
          </select>
          <label for="steps">Daily steps</label>
          <input id="steps" inputmode="numeric" pattern="[0-9]+" title="Use a whole number"
            placeholder="No total" bind:value={steps}/>
          {#if entry.steps && !entry.steps.complete}
            <label><input type="checkbox" bind:checked={complete}/> Confirm partial total</label>
          {/if}
          <small>Leave any field blank. A recorded zero counts.</small>
          <button class="save" disabled={!dirty}>Save entry</button>
        </fieldset>
      </form>
    {/if}
    <p role="status">{message || (dirty ? 'Unsaved changes' : '')}</p>
  </aside>
</main>
