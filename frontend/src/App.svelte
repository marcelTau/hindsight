<script lang="ts">
  import { onMount, tick } from 'svelte'
  import { route, weekStart } from './lib/navigation.ts'
  import Habits from './lib/Habits.svelte'
  import Chart from './lib/Chart.svelte'
  import { changes, label, maxSteps, shift, type Journal, type Week, type Day } from './lib/journal.ts'

  let { journal }: { journal: Journal } = $props()
  let week = $state<Week>()
  let entry = $state<Day>()
  const now = new Date()
  const today = [now.getFullYear(), now.getMonth() + 1, now.getDate()]
    .map(value => String(value).padStart(2, '0')).join('-')
  let start = $state(weekStart(today))

  let analytics = $state(false)
  let selected = $state(today)
  const drafts = new Map<string, { entry: Day, note: string, rating: string, steps: string, complete: boolean }>()
  const habitDrafts = new Map<string, { id?: number, name: string }>()
  let otherDrafts = $state(0)
  let pending = false
  let marking = false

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

  const reviewLink = (day: string, value: number) => `#analytics/${day}/${value}`

  function finish() {
    marking = false
    busy = false
    if (pending) navigate()
  }

  // Back and Forward remain available during a read or save. Finish that
  // request before loading the latest destination, including any saved edit.
  async function navigate(focus = true) {
    if (busy) {
      pending = true
      return
    }
    pending = false
    busy = true
    if (entry && dirty) drafts.set(entry.day, { entry, note, rating, steps, complete })
    entry = undefined
    otherDrafts = drafts.size
    message = ''
    error = ''
    week = undefined
    const next = route(location.hash, today)
    analytics = next.analytics
    try {
      if (next.analytics) {
        start = next.start
        applied = next.threshold
        threshold = String(applied)
        week = await journal.compare(start, applied)
      } else {
        selected = next.day
        if (selected < start || selected > shift(start, 6)) start = weekStart(selected)
        const draft = drafts.get(selected)
        if (draft) {
          ;({ entry, note, rating, steps, complete } = draft)
          drafts.delete(selected)
          otherDrafts = drafts.size
        } else {
          display(await journal.read(selected))
        }
      }
    } catch {
      error = analytics ? 'Could not load the comparison.' : 'Could not open that day.'
    } finally {
      await tick()
      if (focus && !pending) title?.focus()
      finish()
    }
  }

  function apply() {
    const hash = reviewLink(start, Number(threshold))
    if (location.hash === hash) navigate()
    else location.hash = hash
  }

  function warn(event: BeforeUnloadEvent) {
    if (dirty || otherDrafts || habitDrafts.size || marking) {
      event.preventDefault()
      event.returnValue = true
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
    } catch {
      message = 'Could not save. Check the values and try again.'
    } finally {
      finish()
    }
  }

  onMount(() => { navigate(false) })
</script>

<svelte:window onhashchange={() => navigate()} onbeforeunload={warn}/>
<svelte:head><title>{analytics ? 'Analytics' : 'Track'} · Hindsight</title></svelte:head>

<header>
  <strong><svg width="32" height="32" viewBox="0 0 32 32" aria-hidden="true">
    <rect width="32" height="32" rx="9" fill="#165649"/>
    <path d="M6 22h20M8 18a8 8 0 0 1 16 0M12 18a4 4 0 0 1 8 0" fill="none" stroke="#fff9dc" stroke-width="2"/>
  </svg>Hindsight</strong>
  <nav aria-label="Journal">
    <a href="#track/{selected}" aria-current={!analytics ? 'page' : undefined}>Track</a>
    <a href={reviewLink(start, applied)} aria-current={analytics ? 'page' : undefined}>Analytics</a>
  </nav>
</header>

<main>
  {#if analytics}
    <section aria-label="Weekly review">
      <div class="line">
        <h1 tabindex="-1" bind:this={title}>Weekly review</h1>
        <div class="range">
          <button aria-label="Previous week" disabled={busy || start < '0001-01-08'}
            onclick={() => location.hash = reviewLink(shift(start, -7), applied)}>‹</button>
          {date(start)} – {date(shift(start, 6))}
          <button aria-label="Next week" disabled={busy || start > '9999-12-18'}
            onclick={() => location.hash = reviewLink(shift(start, 7), applied)}>›</button>
        </div>
      </div>

      <form class="threshold" onsubmit={event => { event.preventDefault(); apply() }}>
        <label for="threshold">Step threshold</label>
        <input id="threshold" inputmode="numeric" pattern="[0-9]+" required value={threshold}
          disabled={busy} oninput={event => threshold = event.currentTarget.value}/>
        <button disabled={busy || Number(threshold) > maxSteps}>Apply</button>
        {#if Number(threshold) > maxSteps}<small>Maximum {number(maxSteps)}</small>{/if}
      </form>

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
                <button class="link" disabled={busy} onclick={() => location.hash = '#track/' + day}>{weekday(day)}</button>
              {/each}
            </div>
          {/each}
        </div>

        <Chart days={week.days}/>
        <table aria-label="Daily values">
          <thead><tr><th>Day</th><th>Happiness</th><th>Steps</th><th>Group</th></tr></thead>
          <tbody>
            {#each week.days as row}
              <tr class={{ selected: selected === row.day }}>
                <th scope="row">
                  <button class="link" disabled={busy} onclick={() => location.hash = '#track/' + row.day}>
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
  {:else}
    <section class="editor" aria-label="Daily entry">
      <div class="line">
        <h2>Daily entry</h2>
        <input type="date" aria-label="Choose a day" value={selected} disabled={busy}
          min="0001-01-01" max="9999-12-31" onchange={event => {
            const input = event.currentTarget
            const day = input.value
            const valid = day && input.validity.valid
            input.value = selected
            if (valid) location.hash = '#track/' + day
          }}/>
      </div>
      {#if entry}
        <h1 tabindex="-1" bind:this={title}>{label(entry.day, { weekday: 'long', month: 'long', day: 'numeric' })}</h1>
        <div class="daily">
          {#key entry.day}
            <Habits day={entry.day} drafts={habitDrafts} {busy} begin={() => marking = busy = true} {finish}/>
          {/key}
          <form onsubmit={event => { event.preventDefault(); save() }} oninput={() => message = ''}>
            <fieldset disabled={busy}>
              <label for="note">Note</label>
              <textarea id="note" rows="6" placeholder="What stood out today?" bind:value={note}></textarea>
              <div class="fields">
                <div>
                  <label for="rating">Happiness <small>1 to 10</small></label>
                  <select id="rating" bind:value={rating}>
                    <option value="">No score</option>
                    {#each Array.from({ length: 10 }, (_, i) => String(i + 1)) as score}
                      <option value={score}>{score}</option>
                    {/each}
                  </select>
                </div>
                <div>
                  <label for="steps">Daily steps</label>
                  <input id="steps" inputmode="numeric" pattern="[0-9]+" title="Use a whole number"
                    placeholder="No total" bind:value={steps}/>
                </div>
              </div>
              {#if entry.steps && !entry.steps.complete}
                <label><input type="checkbox" bind:checked={complete}/> Confirm partial total</label>
              {/if}
              <small>Leave any field blank. A recorded zero counts.</small>
              <button class="save" disabled={!dirty}>Save entry</button>
            </fieldset>
          </form>
        </div>
      {/if}
      <p role="status">{message || (dirty ? 'Unsaved changes' : '')}</p>
    </section>
  {/if}
  {#if error}
    <p role="alert">{error} <button onclick={() => navigate()}>Try again</button></p>
  {/if}
</main>
