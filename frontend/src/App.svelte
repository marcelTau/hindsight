<script lang="ts">
  import { createAppearance, provideAppearance } from './lib/appearance.svelte.ts'
  import { onMount, tick, untrack } from 'svelte'
  import { route, trackLink, weekStart } from './lib/navigation.ts'
  import { provideJournalRequest, type JournalRequest } from './lib/live.ts'
  import type { Definition, HabitWeek } from './lib/journal.ts'
  import WritingFields from './lib/WritingFields.svelte'
  import { writingChanges, type Writing } from './lib/journal.ts'
  import Measurements from './lib/Measurements.svelte'
  import Habits, { type HabitDraft } from './lib/Habits.svelte'
  import Chart from './lib/Chart.svelte'
  import Trends from './lib/Trends.svelte'
  import { trendsLink, type TrendRoute } from './lib/trends.ts'
  import { changes, label, maxSteps, shift, type Journal, type Week, type Day } from './lib/journal.ts'

  const logo = 'data:image/svg+xml,' + encodeURIComponent(`<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32">
    <rect width="32" height="32" rx="9" fill="#165649"/>
    <path d="M6 22h20M8 18a8 8 0 0 1 16 0M12 18a4 4 0 0 1 8 0" fill="none" stroke="#fff9dc" stroke-width="2"/>
  </svg>`)
  let { journal, request, accountKey, signOut, healthSetup }: {
    journal: Journal, request: JournalRequest, accountKey?: string, signOut?: () => void, healthSetup?: boolean,
  } = $props()
  provideJournalRequest(untrack(() => request))
  const { appearance, applyAppearance, rememberAppearance } = provideAppearance(createAppearance(untrack(() => accountKey)))
  let week = $state<Week | HabitWeek>()
  let habits = $state<Definition[]>()
  let habit = $state<number>()
  let choice = $state(0)
  const reasons = {
    missing_rating: 'No rating',
    outside_period: 'Outside active period',
  }
  let entry = $state<Day>()
  const now = new Date()
  const today = [now.getFullYear(), now.getMonth() + 1, now.getDate()]
    .map(value => String(value).padStart(2, '0')).join('-')
  let start = $state(weekStart(today))

  let analytics = $state(false)
  let trendState = $state<TrendRoute>()
  let trendReturn = $state<string>()
  const trendKey = untrack(() => 'hindsight.trends' + (accountKey ? '.' + accountKey : ''))
  function savedTrends() {
    try {
      const link = sessionStorage.getItem(trendKey)
      if (link?.startsWith('#analytics/trends?')) return link
    } catch {
      // Storage can be blocked by browser settings.
    }
    return '#analytics/trends'
  }
  let lastTrends = $state(savedTrends())
  let selected = $state(today)
  let writing = $state<Writing>({ tags: [], reflections: [], tag: '' })
  let question = $state({ id: 0, wording: '' })
  const drafts = new Map<string, { entry: Day, note: string, rating: string, writing: Writing }>()
  const habitDrafts = new Map<string, HabitDraft>()
  let otherDrafts = $state(0)
  let pending = false
  let marking = false

  let threshold = $state('5000')
  let applied = $state(5000)
  let busy = $state(false)
  let note = $state('')
  let rating = $state('')
  let message = $state('')
  let error = $state('')
  let title = $state<HTMLHeadingElement>()

  const edit = $derived(entry ? {
    ...changes(entry, note, rating),
    ...writingChanges(entry, writing),
  } : {})
  const dirty = $derived(Object.keys(edit).length > 0)
  const weekday = (day: string) => label(day, { weekday: 'short' })
  const date = (day: string) => label(day, { day: 'numeric', month: 'short', year: 'numeric' })
  const number = (value: number) => value.toLocaleString('en-GB')

  function groups(review: Week | HabitWeek) {
    return 'completed' in review
      ? [['Yes', review.completed], ['No', review.unchecked],
        ['Excluded', review.excluded], ['Outside period', review.outside]] as const
      : [['≥ ' + number(applied), review.at_or_above], ['< ' + number(applied), review.below],
        ['Excluded', review.excluded]] as const
  }

  function display(day: Day) {
    entry = day
    writing = { tags: [...day.tags], reflections: day.reflections.map(item => ({ ...item })), tag: '' }
    note = day.note ?? ''
    rating = String(day.happiness ?? '')
  }

  const reviewLink = (day: string, value: number, id = habit) =>
    `#analytics/${day}/${value}` + (id ? '/' + id : '')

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
    if (entry && (dirty || writing.tag || writing.reflections.some(item => !item.answer.trim()))) {
      drafts.set(entry.day, { entry, note, rating, writing })
    }
    entry = undefined
    otherDrafts = drafts.size
    message = ''
    error = ''
    week = undefined
    const next = route(location.hash, today)
    analytics = next.analytics
    try {
      if ('trends' in next && next.trends) {
        const refreshHeading = !trendState
        trendState = next.trends
        trendReturn = trendsLink(next.trends)
        lastTrends = trendReturn
        try {
          sessionStorage.setItem(trendKey, lastTrends)
        } catch {
          // Keep the in-memory link for navigation even when storage is unavailable.
        }
        if (!refreshHeading) focus = false
      } else if (next.analytics) {
        trendState = undefined
        trendReturn = undefined
        start = next.start
        applied = next.threshold
        threshold = String(applied)
        habit = next.habit
        choice = habit ?? 0
        habits = undefined
        const options = request<{ habits: Definition[] }>('days/' + start + '/habits')
          .then(result => habits = result.habits, () => undefined)
        try {
          week = habit
            ? await request<HabitWeek>(`comparisons/habits/${habit}?start=${start}`)
            : await journal.compare(start, applied)
        } finally {
          await options
        }
      } else {
        trendState = undefined
        if (next.back) trendReturn = next.back
        selected = next.day
        if (selected < start || selected > shift(start, 6)) start = weekStart(selected)
        const draft = drafts.get(selected)
        if (draft) {
          ;({ entry, note, rating, writing } = draft)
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
    const hash = reviewLink(start, choice ? applied : Number(threshold), choice)
    if (location.hash === hash) navigate()
    else location.hash = hash
  }

  function hasDrafts() {
    return Boolean(dirty || otherDrafts || habitDrafts.size || question.wording || marking)
  }

  function confirmSignOut() {
    if (!hasDrafts() || confirm('Sign out and discard unsaved edits?')) signOut?.()
  }

  function warn(event: BeforeUnloadEvent) {
    if (hasDrafts()) {
      event.preventDefault()
      event.returnValue = true
    }
  }

  async function save() {
    if (!entry || !dirty || busy) return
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

  $effect.pre(applyAppearance)
  onMount(() => { navigate(false) })
</script>

<svelte:window onhashchange={() => navigate()} onbeforeunload={warn}/>
<svelte:head>
  <title>{analytics ? 'Analytics' : 'Track'} · Hindsight</title>
  <link rel="icon" type="image/svg+xml" href={logo}/>
</svelte:head>

<header>
  <strong><img src={logo} width="32" height="32" alt=""/>Hindsight</strong>
  <nav aria-label="Journal">
    <a href={trackLink(selected, trendReturn)} aria-current={!analytics ? 'page' : undefined}>Track</a>
    <a href={trendReturn ?? reviewLink(start, applied)} aria-current={analytics ? 'page' : undefined}>Analytics</a>
  </nav>
  <select class="appearance" aria-label="Appearance" title="Appearance"
    value={appearance.mode} onchange={event => rememberAppearance(event.currentTarget.value)}>
    <option value="system">System</option>
    <option value="light">Light</option>
    <option value="dark">Dark</option>
  </select>
  {#if signOut}
    <div class="account-controls">
      <a href="/">Account</a>
      {#if healthSetup}<a href="/health-setup">Apple Health setup</a>{/if}
      <button type="button" onclick={confirmSignOut}>Sign out</button>
    </div>
  {/if}
</header>

<main>
  {#if analytics}
    <nav class="analytics-views" aria-label="Analytics views">
      <a href={reviewLink(start, applied)} aria-current={!trendState ? 'page' : undefined}>Weekly</a>
      <a href={trendReturn ?? lastTrends} aria-current={trendState ? 'page' : undefined}>Trends</a>
    </nav>
  {/if}
  {#if trendState}
    <Trends view={trendState} {today} bind:heading={title}/>
  {:else if analytics}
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
        <label for="comparison">Compare by</label>
        <select id="comparison" bind:value={choice} disabled={busy}>
          <option value={0}>Steps</option>
          {#each habits ?? [] as item}
            <option value={item.id}>{item.name}{item.end_day ? ' (archived)' : ''}</option>
          {/each}
          {#if habit && !habits?.some(item => item.id === habit)}
            <option value={habit}>Selected habit</option>
          {/if}
        </select>
        {#if !choice}
          <label for="threshold">Step threshold</label>
          <input id="threshold" inputmode="numeric" pattern="[0-9]+" required value={threshold}
            disabled={busy} oninput={event => threshold = event.currentTarget.value}/>
          {#if Number(threshold) > maxSteps}<small>Maximum {number(maxSteps)}</small>{/if}
        {/if}
        <button disabled={busy || (!choice && Number(threshold) > maxSteps)}>Apply</button>
        {#if !busy && !habits}
          <small>Could not load habits. <button type="button" class="link" onclick={() => navigate()}>Retry</button></small>
        {:else if habits?.length === 0}
          <small>Add a habit in Track to compare days you did it with days you didn’t.</small>
        {/if}
      </form>

      {#if week}
        <h2>Average happiness{habit ? ' · ' + (habits?.find(item => item.id === habit)?.name ?? 'Selected habit') : ''}</h2>
        <div class={{ summary: true, comparison: !!habit }}>
          {#each groups(week) as [name, group]}
            <div>
              <small>{name}</small>
              <div class="stat">
                {#if 'mean' in group}
                  <b>{group.mean?.toFixed(1) ?? '—'}</b>
                  {group.count} {group.count === 1 ? 'day' : 'days'}
                {:else}
                  <b>{group.count}</b> {group.count === 1 ? 'day' : 'days'}
                {/if}
              </div>
              {#if habit && 'mean' in group && group.mean !== null}
                <div class="scale" aria-hidden="true"><div style:width={group.mean * 10 + '%'}></div></div>
              {/if}
              {#each group.dates as day}
                <button class="link" disabled={busy} onclick={() => location.hash = '#track/' + day}>{weekday(day)}</button>
              {/each}
            </div>
          {/each}
        </div>

        {#if 'completed' in week}
          <small>Scores range from 1 to 10. Only rated days in the active period count. An empty box counts as No.
            A dash means no average. Open a date to review the entry.</small>
        {:else}
          <Chart days={week.days}/>
        {/if}
        <table aria-label="Daily values">
          <thead><tr><th>Day</th><th>Happiness</th><th>{habit ? 'Outcome' : 'Steps'}</th><th>{habit ? 'Coverage' : 'Group'}</th></tr></thead>
          <tbody>
            {#each week.days as row}
              <tr class={{ selected: selected === row.day }}>
                <th scope="row">
                  <button class="link" disabled={busy} onclick={() => location.hash = '#track/' + row.day}>
                    {weekday(row.day)} {Number(row.day.slice(-2))}
                  </button>
                </th>
                <td>{row.happiness ?? '—'}</td>
                {#if 'checked' in row}
                  <td>{row.reason === 'outside_period' ? '—' : row.checked ? 'Yes' : 'No'}</td>
                  <td>{row.reason ? reasons[row.reason] : 'Included'}</td>
                {:else if 'at_or_above' in week}
                  <td>{row.steps === null ? '—' : number(row.steps)}</td>
                  <td>{week.excluded.dates.includes(row.day) ? 'Excluded' :
                    week.at_or_above.dates.includes(row.day) ? 'At or above' : 'Below'}</td>
                {/if}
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
            if (valid) location.hash = trackLink(day, trendReturn)
          }}/>
      </div>
      {#if entry}
        <h1 tabindex="-1" bind:this={title}>{label(entry.day, { weekday: 'long', month: 'long', day: 'numeric' })}</h1>
        <div class="daily">
          {#key entry.day}
            <Habits {accountKey} day={entry.day} drafts={habitDrafts} {busy} begin={() => marking = busy = true} {finish}/>
          {/key}
          <form onsubmit={event => { event.preventDefault(); save() }} oninput={() => message = ''}>
            <fieldset disabled={busy}>
              <div class="writing-column">
                <label for="note">Note</label>
                <textarea id="note" rows="6" placeholder="What stood out today?" bind:value={note}></textarea>
                {#key entry}
                  <WritingFields {entry} bind:writing bind:question changed={() => message = ''}
                    begin={() => marking = busy = true} {finish}/>
                {/key}
              </div>
              <div class="entry-controls">
                <label for="rating">Happiness <small>1 to 10</small></label>
                <select id="rating" bind:value={rating}>
                  <option value="">No score</option>
                  {#each Array.from({ length: 10 }, (_, i) => String(i + 1)) as score}
                    <option value={score}>{score}</option>
                  {/each}
                </select>
                <button class="save" disabled={!dirty}>Save entry</button>
              </div>
            </fieldset>
          </form>
          {#key entry.day}
            <Measurements {entry} {busy} begin={() => marking = busy = true} {finish}/>
          {/key}
        </div>
      {/if}
      <p role="status">{message || (dirty ? 'Unsaved changes' : '')}</p>
    </section>
  {/if}
  {#if error}
    <p role="alert">{error} <button onclick={() => navigate()}>Try again</button></p>
  {/if}
</main>

<style>
  .account-controls { display: flex; flex-wrap: wrap; align-items: center; gap: 8px; }
  .analytics-views { margin-bottom: 20px; border-bottom: var(--rule); }
  .analytics-views a { border-radius: 0; border-bottom: 2px solid transparent; padding: 8px 14px; }
  .analytics-views a[aria-current] { color: var(--green); background: transparent; border-color: var(--green); }
</style>
