<script lang="ts">
  import { label, type Definition } from './journal.ts'
  import { request } from './live.ts'
  import { trackLink } from './navigation.ts'
  import TrendChart from './TrendChart.svelte'
  import {
    adjacent, buckets, firstDay, habitCoverage, isActive, lastDay, metricCoverage, metrics,
    monthLabel, presetRange, presets, rangeLabel, reading, trendsLink, validRange,
    type Bucket, type Coverage, type Metric, type Snapshot, type TrendDay, type TrendRoute,
  } from './trends.ts'

  let { view, today, heading = $bindable() }: {
    view: TrendRoute, today: string, heading?: HTMLHeadingElement,
  } = $props()
  let snapshot = $state.raw<Snapshot>()
  let error = $state(false)
  let retry = $state(0)
  let hover = $state(-1)
  let customStart = $state('')
  let customEnd = $state('')
  let formError = $state('')
  const start = $derived(view.range.start)
  const end = $derived(view.range.end)
  const display = $derived(snapshot?.start === start && snapshot.end === end ? snapshot : undefined)
  const previous = $derived(adjacent(view, -1))
  const next = $derived(adjacent(view, 1))
  const monthly = $derived(view.preset === 'year')
  const groups = $derived(buckets(display?.days ?? [], monthly))
  const dates = $derived(groups.map(group => group.key))
  const chosen = $derived.by(() => {
    const key = monthly ? view.focus?.slice(0, 7) : view.focus
    return (key ? groups.find(group => group.key === key) : undefined) ?? groups.at(-1)
  })
  const chosenIndex = $derived(chosen ? groups.indexOf(chosen) : -1)
  const active = $derived(hover < 0 ? chosenIndex : hover)
  const habits = $derived(display?.habits.filter(habit => view.habits.includes(habit.id)) ?? [])
  const absent = $derived(display ? view.habits.filter(id => !habits.some(habit => habit.id === id)) : [])
  const rows = $derived([
    ...view.metrics.map(metric => ({
      key: metric, ...metrics[metric], metric, habit: undefined,
      summary: metricCoverage(display?.days ?? [], metric),
      values: groups.map(group => metricCoverage(group.days, metric).value),
      partials: groups.map(group => {
        if (monthly) return null
        const value = reading(group.days[0], metric)
        return value && !value.complete ? value.value : null
      }),
    })),
    ...habits.map(habit => ({
      key: habit.id, name: habit.name, color: '#65528b', unit: monthly ? '% checked' : 'Habit',
      metric: undefined, habit,
      summary: habitCoverage(display?.days ?? [], habit),
      values: groups.map(group => habitCoverage(group.days, habit).value),
      partials: [],
    })),
  ])
  const monthSummaries = $derived(rows.map(row => row.habit
    ? habitCoverage(chosen?.days ?? [], row.habit)
    : metricCoverage(chosen?.days ?? [], row.metric!)))
  const number = Intl.NumberFormat('en-GB', { maximumFractionDigits: 2 })
  const dateChoice = Intl.DateTimeFormat('en-GB', { weekday: 'short', day: 'numeric', month: 'short', timeZone: 'UTC' })

  $effect(() => {
    customStart = start
    customEnd = end
    formError = ''
    hover = -1
  })

  $effect(() => {
    void retry
    const query = new URLSearchParams({ start, end })
    const controller = new AbortController()
    snapshot = undefined
    error = false
    request<Snapshot>('analytics?' + query, {
      signal: controller.signal, cache: 'no-store',
    }).then(data => {
      if (!controller.signal.aborted) snapshot = data
    }, () => {
      if (!controller.signal.aborted) error = true
    })
    return () => controller.abort()
  })

  function navigate(next: TrendRoute) {
    location.hash = trendsLink(next)
  }

  function setPreset(preset: TrendRoute['preset']) {
    const range = preset === 'custom' ? view.range : presetRange(preset, today)!
    navigate({ ...view, preset, anchor: today, offset: 0, range, focus: undefined })
  }

  function apply(event: SubmitEvent) {
    event.preventDefault()
    const range = { start: customStart, end: customEnd }
    if (!validRange(range)) {
      formError = 'Choose an end date on or after the start, within 3,660 days.'
      return
    }
    formError = ''
    navigate({ ...view, range, focus: undefined })
  }

  function toggle<T>(selection: T[], key: T) {
    return selection.includes(key) ? selection.filter(item => item !== key) : [...selection, key]
  }

  function select(index: number) {
    const day = groups[index]?.days[0].day
    if (day && day !== view.focus) navigate({ ...view, focus: day })
  }

  function coverage(item: Coverage, habit?: Definition) {
    if (habit) return item.eligible ? `${item.included} / ${item.eligible} active days checked` : 'No active days'
    const missing = item.eligible - item.included - item.partial
    return [
      `${item.included} / ${item.eligible} days`,
      item.partial ? `${item.partial} partial` : '',
      missing ? `${missing} missing` : '',
    ].filter(Boolean).join(' · ')
  }

  function metricText(day: TrendDay, metric: Metric) {
    const item = reading(day, metric)
    if (!item) return '—'
    return number.format(item.value) + (item.complete ? '' : ' · Partial')
  }

  const bucketLabel = (group: Bucket) => monthly
    ? monthLabel(group.days[0].day) : dateChoice.format(new Date(group.key + 'T00:00:00Z'))
</script>

<section class="trends" aria-labelledby="trends-title">
  <div class="line">
    <h1 id="trends-title" tabindex="-1" bind:this={heading}>Trends</h1>
    <div class="range" aria-label="Visible dates">
      <button type="button" aria-label="Previous period" disabled={!previous}
        onclick={() => previous && navigate(previous)}>‹</button>
      <span>{rangeLabel(start)} – {rangeLabel(end)}</span>
      <button type="button" aria-label="Next period" disabled={!next}
        onclick={() => next && navigate(next)}>›</button>
    </div>
  </div>

  <div class="controls">
    <div class="pills" role="group" aria-label="Date range">
      {#each presets as [preset, name] (preset)}
        <button type="button" aria-pressed={preset === view.preset}
          onclick={() => setPreset(preset)}>{name}</button>
      {/each}
    </div>
    {#if view.preset === 'custom'}
      <form class="custom" onsubmit={apply}>
        <label>From <input type="date" min={firstDay} max={lastDay} required bind:value={customStart}/></label>
        <label>Through <input type="date" min={firstDay} max={lastDay} required bind:value={customEnd}/></label>
        <button>Apply</button>
        {#if formError}<small role="alert">{formError}</small>{/if}
      </form>
    {/if}
    <div class="pills series" role="group" aria-label="Measurements">
      {#each Object.entries(metrics) as [key, metric] (key)}
        <button type="button" aria-pressed={view.metrics.includes(key as Metric)}
          onclick={() => navigate({ ...view, metrics: toggle(view.metrics, key as Metric) })}>
          <span class="swatch" style:background={metric.color}></span>{metric.name}
        </button>
      {/each}
    </div>
    {#if display?.habits.length}
      <div class="pills series" role="group" aria-label="Habits">
        {#each display.habits as habit (habit.id)}
          <button type="button" aria-pressed={view.habits.includes(habit.id)}
            onclick={() => navigate({ ...view, habits: toggle(view.habits, habit.id) })}>
            <span class="swatch habit"></span>{habit.name}
          </button>
        {/each}
      </div>
    {/if}
    {#if absent.length}
      <small>{absent.length} selected {absent.length === 1 ? 'habit is' : 'habits are'} outside this range.
        <button class="link" onclick={() => navigate({ ...view, habits: habits.map(habit => habit.id) })}>
          Clear outside habits
        </button>
      </small>
    {/if}
  </div>

  {#if error}
    <p role="alert">Could not load trends. <button onclick={() => retry++}>Try again</button></p>
  {:else if !display}
    <p role="status">Loading trends…</p>
  {:else if !rows.length}
    <p>Select a measurement or habit to see its trend.</p>
  {:else if chosen}
    <div class="timeline">
      <div class="timeline-head">
        <h2>{monthly ? 'Monthly averages' : 'Daily observations'}</h2>
        <label for="trend-detail">{monthly ? 'Inspect month' : 'Inspect date'}</label>
        <select id="trend-detail" value={chosenIndex}
          onchange={event => select(Number(event.currentTarget.value))}>
          {#each groups as group, index (group.key)}
            <option value={index}>{bucketLabel(group)}</option>
          {/each}
        </select>
      </div>
      {#each rows as row, index (row.key)}
        <div class="trend-row">
          <div class="row-label">
            <h2><span class="swatch" style:background={row.color}></span>{row.name}</h2>
            <small>
              {#if row.summary.value !== null}
                <span class="row-average">
                  {number.format(row.summary.value)}{row.habit ? '% checked' : ' ' + row.unit + ' avg'}
                </span>
              {:else}
                {row.unit} ·
              {/if}
              {coverage(row.summary, row.habit)}
            </small>
          </div>
          <TrendChart {dates} values={row.values} partials={row.partials} color={row.color}
            metric={row.metric} {monthly} {active} axis={index === rows.length - 1}
            highlight={index => hover = index} {select}/>
        </div>
      {/each}
      <small class="legend">
        {monthly ? 'Averages use complete daily records. Habit rates use active days.'
          : 'Open circles show partial totals. Gaps indicate missing records or inactive habits.'}
        {#if habits.length && !monthly}Habit marks show checked (✓) and unchecked (–) active days.{/if}
      </small>
    </div>

    <div class="detail">
      <h2>{monthly ? monthLabel(chosen.days[0].day) : rangeLabel(chosen.days[0].day)}</h2>
      <div class="detail-scroll" role="region" aria-label="Daily observations">
        <table aria-label="Trend details">
          <thead>
            <tr>
              <th scope="col">Date</th>
              {#each rows as row (row.key)}
                <th scope="col">{row.name}{row.metric ? ' · ' + row.unit : ''}</th>
              {/each}
            </tr>
          </thead>
          <tbody>
            {#each chosen.days as day (day.day)}
              <tr>
                <th scope="row">
                  <a href={trackLink(day.day, trendsLink({ ...view, focus: day.day }))}>
                    {label(day.day, { weekday: 'short', month: 'short', day: 'numeric' })}
                  </a>
                </th>
                {#each rows as row (row.key)}
                  <td>
                    {#if row.metric}
                      {metricText(day, row.metric)}
                      {#if row.metric === 'weight' && day.weights.length}
                        <small class="weigh-ins">
                          {day.weights.map(weight => `${number.format(weight.value)} ${weight.unit}`).join(', ')}
                        </small>
                      {/if}
                    {:else if row.habit}
                      {isActive(day, row.habit) ? day.checked.includes(row.habit.id) ? 'Checked' : 'Unchecked' : 'Inactive'}
                    {/if}
                  </td>
                {/each}
              </tr>
            {/each}
          </tbody>
          {#if monthly}
            <tfoot>
              <tr>
                <th scope="row">Month summary</th>
                {#each monthSummaries as summary, index (rows[index].key)}
                  <td>
                    {summary.value === null ? '—' : number.format(summary.value) + (rows[index].habit ? '%' : '')}
                    <small class="weigh-ins">{coverage(summary, rows[index].habit)}</small>
                  </td>
                {/each}
              </tr>
            </tfoot>
          {/if}
        </table>
      </div>
      <small>Open a date to edit it in Track. A dash means no reading. Weight uses the daily average in kg.</small>
    </div>
  {/if}
</section>

<style>
  .trends { display: grid; gap: 20px; }
  .controls { display: grid; justify-items: start; gap: 12px; }
  .pills, .custom, .timeline-head { display: flex; flex-wrap: wrap; align-items: center; gap: 8px; }
  .pills button { padding: 6px 12px; min-height: 36px; border-radius: 20px; overflow-wrap: anywhere; }
  .pills button[aria-pressed=true] { border-color: #709b8e; background: #e2ede6; color: #124a3f; }
  .pills button[aria-pressed=false] { color: #54645f; }
  .series button { display: inline-flex; align-items: baseline; gap: 6px; min-width: 0; text-align: left; }
  .swatch { display: inline-block; flex: 0 0 8px; width: 8px; height: 8px; border-radius: 50%; }
  .series button[aria-pressed=false] .swatch { opacity: .46; }
  .swatch.habit { background: #65528b; }
  .custom label { display: flex; align-items: center; gap: 6px; }
  .timeline, .detail { background: #fff; border: var(--rule); border-radius: 12px; }
  .timeline-head, .trend-row, .legend, .detail { padding-inline: clamp(10px, 2vw, 22px); }
  .timeline-head { padding-block: 10px; }
  .timeline-head h2 { margin-right: auto; }
  .timeline-head label, .timeline-head select { font-size: .88rem; }
  .timeline-head select { padding-block: 5px; }
  .trend-row {
    display: grid; grid-template-columns: minmax(0, 180px) minmax(0, 1fr);
    gap: 12px; align-items: center; border-top: var(--rule);
  }
  .row-label h2 { display: flex; align-items: baseline; gap: 6px; }
  .row-average { display: block; font-weight: 600; }
  .legend { display: block; padding-block: 0 10px; }
  .detail { min-width: 0; padding-block: 14px; }
  .detail-scroll { overflow-x: auto; margin-bottom: 8px; }
  table { margin-top: 6px; }
  th, td { padding: 6px 10px; min-width: 6.5rem; }
  th:first-child { padding-left: 0; }
  tbody a { color: var(--green); text-underline-offset: 3px; white-space: nowrap; }
  td:last-child { color: inherit; font-size: inherit; }
  .weigh-ins { display: block; }
  @media (max-width: 680px) {
    .trend-row { grid-template-columns: minmax(0, 1fr); gap: 0; }
    .row-label { padding-top: 7px; }
    .pills { gap: 5px; }
    .pills button { padding-inline: 8px; }
  }
</style>
