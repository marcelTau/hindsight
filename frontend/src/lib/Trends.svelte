<script lang="ts">
  import type { Definition } from './journal.ts'
  import { request } from './live.ts'
  import { trackLink } from './navigation.ts'
  import TrendChart from './TrendChart.svelte'
  import {
    adjacent, aggregation, buckets, firstDay, habitCoverage, habitMark, inspectorLabel, lastDay,
    metricCoverage, metrics, monthLabel, presetRange, presets, rangeLabel, reading, relativeChange,
    smoothingChoices, trailingMean, trendsLink, validRange,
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
  let baselineStart = $state('')
  let baselineEnd = $state('')
  let baselineError = $state('')
  let baselineSnapshot = $state.raw<Snapshot>()
  let baselineFailed = $state(false)
  let baselineRetry = $state(0)
  const start = $derived(view.range.start)
  const end = $derived(view.range.end)
  const mode = $derived(aggregation(view))
  const relative = $derived(view.scale === 'relative')
  const compares = $derived(relative && (mode !== 'daily' || view.metrics.length > 0))
  const baseStart = $derived(view.baseline?.start)
  const baseEnd = $derived(view.baseline?.end)
  const useVisible = $derived(!!baseStart && !!baseEnd && start <= baseStart && baseEnd <= end)
  const display = $derived(snapshot?.start === start && snapshot.end === end ? snapshot : undefined)
  const baselineDays = $derived.by(() => {
    if (!compares || !baseStart || !baseEnd) return
    if (useVisible) return display?.days.filter(day => day.day >= baseStart && day.day <= baseEnd)
    if (baselineSnapshot?.start === baseStart && baselineSnapshot.end === baseEnd) return baselineSnapshot.days
  })
  const previous = $derived(adjacent(view, -1))
  const next = $derived(adjacent(view, 1))
  const monthly = $derived(mode === 'monthly')
  const windowSize = $derived(typeof mode === 'number' ? mode : undefined)
  const crossYear = $derived(start.slice(0, 4) !== end.slice(0, 4))
  const groups = $derived(buckets(display?.days ?? [], monthly))
  const dates = $derived(groups.map(group => group.key))
  const chosen = $derived.by(() => {
    const key = monthly ? view.focus?.slice(0, 7) : view.focus
    return (key ? groups.find(group => group.key === key) : undefined) ?? groups.at(-1)
  })
  const chosenIndex = $derived(chosen ? groups.indexOf(chosen) : -1)
  const active = $derived(hover < 0 ? chosenIndex : hover)
  const habits = $derived(display?.habits.filter(habit => view.habits.includes(habit.id)) ?? [])
  const dailyHabits = $derived(mode === 'daily' && habits.length > 0)
  const hasBars = $derived(mode === 'daily' && !relative
    && view.metrics.some(metric => metric === 'steps' || metric === 'energy'))
  const hasLines = $derived(view.metrics.some(metric => !hasBars || (metric !== 'steps' && metric !== 'energy'))
    || (habits.length > 0 && !dailyHabits))
  const hasPartials = $derived(!monthly && !relative
    && view.metrics.some(metric => metric === 'steps' || metric === 'energy'))
  const absent = $derived(display ? view.habits.filter(id => !habits.some(habit => habit.id === id)) : [])
  const selections = $derived([
    ...view.metrics.map(metric => ({
      key: metric, ...metrics[metric], metric, habit: undefined,
      summarize: (days: TrendDay[]) => metricCoverage(days, metric),
    })),
    ...habits.map(habit => ({
      key: habit.id, name: habit.name, color: '#65528b', unit: '% checked',
      metric: undefined, habit,
      summarize: (days: TrendDay[]) => habitCoverage(days, habit),
    })),
  ])
  const rows = $derived(selections.map(row => {
    const observed = groups.map(group => row.summarize(group.days).value)
    const smoothed = windowSize ? trailingMean(observed, windowSize) : undefined
    const habit = row.habit
    const marks = habit && dailyHabits ? groups.map(group => habitMark(group.days[0], habit)) : undefined
    const baseline = baselineDays && !marks ? row.summarize(baselineDays) : undefined
    const convert = (value: number | null) => relative && !marks ? relativeChange(value, baseline?.value ?? null) : value
    return {
      ...row, baseline, marks, smoothed,
      summary: row.summarize(display?.days ?? []),
      values: (smoothed ? smoothed.map(point => point.value) : observed).map(convert),
      raw: smoothed && row.metric ? observed.map(convert) : [],
      partials: row.metric && !monthly && !relative ? groups.map(group => {
        const value = reading(group.days[0], row.metric!)
        return value && !value.complete ? value.value : null
      }) : [],
    }
  }))
  const inspected = $derived(rows.map(row => ({
    row, point: row.smoothed?.[chosenIndex], value: row.values[chosenIndex],
  })))
  const selectedWindow = $derived(windowSize && chosenIndex >= 0
    ? display?.days.slice(Math.max(0, chosenIndex - windowSize + 1), chosenIndex + 1) : undefined)
  const monthSummaries = $derived(monthly ? rows.map(row => row.summarize(chosen?.days ?? [])) : [])
  const number = Intl.NumberFormat('en-GB', { maximumFractionDigits: 2 })
  const signed = Intl.NumberFormat('en-GB', { maximumFractionDigits: 2, signDisplay: 'exceptZero' })

  $effect(() => {
    customStart = start
    customEnd = end
    formError = ''
    hover = -1
  })

  $effect(() => {
    baselineStart = baseStart ?? ''
    baselineEnd = baseEnd ?? ''
    baselineError = ''
  })

  $effect(() => {
    void baselineRetry
    baselineSnapshot = undefined
    baselineFailed = false
    if (!compares || !baseStart || !baseEnd || useVisible) return
    const query = new URLSearchParams({ start: baseStart, end: baseEnd })
    const controller = new AbortController()
    request<Snapshot>('analytics?' + query, {
      signal: controller.signal, cache: 'no-store',
    }).then(data => {
      if (!controller.signal.aborted) baselineSnapshot = data
    }, () => {
      if (!controller.signal.aborted) baselineFailed = true
    })
    return () => controller.abort()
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

  function applyBaseline(event: SubmitEvent) {
    event.preventDefault()
    const baseline = { start: baselineStart, end: baselineEnd }
    if (!validRange(baseline)) {
      baselineError = 'Choose an end date on or after the start, within 3,660 days.'
      return
    }
    baselineError = ''
    navigate({ ...view, baseline })
  }

  function toggle<T>(selection: T[], key: T) {
    return selection.includes(key) ? selection.filter(item => item !== key) : [...selection, key]
  }

  function select(index: number) {
    const day = groups[index]?.days[0].day
    if (day && day !== view.focus) navigate({ ...view, focus: day })
  }

  function coverage(item: Coverage, habit?: Definition, days = item.eligible) {
    if (habit) {
      const rate = item.eligible ? `${item.included} / ${item.eligible} active days checked` : 'No active days'
      const inactive = days - item.eligible
      return rate + (inactive ? ` · ${inactive} inactive` : '')
    }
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

  function averageText(value: number | null, unit: string) {
    return value === null ? '—' : number.format(value) + (unit === '% checked' ? unit : ' ' + unit)
  }

  const habitLabels = { checked: 'Checked', unchecked: 'Unchecked', inactive: 'Inactive' }
  const bucketLabel = (group: Bucket) => monthly
    ? monthLabel(group.days[0].day) : inspectorLabel(group.key, crossYear)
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
      <div class="display-controls">
        <div class="display-options">
          <label>Smoothing
            <select value={view.smoothing} onchange={event => {
              const smoothing = smoothingChoices.find(([id]) => id === event.currentTarget.value)?.[0]
              if (!smoothing) return
              hover = -1
              navigate({ ...view, smoothing })
            }}>
              {#each smoothingChoices as [id, name] (id)}
                <option value={id}>{name}</option>
              {/each}
            </select>
          </label>
          <label>Chart scale
            <select value={view.scale}
              onchange={event => navigate({ ...view, scale: event.currentTarget.value === 'relative' ? 'relative' : 'original' })}>
              <option value="original">Original units</option>
              <option value="relative">Percent change</option>
            </select>
          </label>
        </div>
        {#if compares}
          <form class="custom" onsubmit={applyBaseline}>
            <label>Baseline from
              <input type="date" min={firstDay} max={lastDay} required bind:value={baselineStart}/>
            </label>
            <label>Baseline through
              <input type="date" min={firstDay} max={lastDay} required bind:value={baselineEnd}/>
            </label>
            <button type="submit">Apply baseline</button>
            {#if baselineError}<small role="alert">{baselineError}</small>{/if}
          </form>
          {#if baselineFailed}
            <small role="alert">Could not load the baseline. <button class="link" onclick={() => baselineRetry++}>Retry baseline</button></small>
          {:else if baseStart && baseEnd}
            <small>Baseline average · {rangeLabel(baseStart)} – {rangeLabel(baseEnd)}
              {#if !baselineDays}<span role="status"> · Loading…</span>{/if}
            </small>
          {:else}
            <small>Choose the dates to average for the baseline.</small>
          {/if}
        {/if}
      </div>
      <div class="timeline-head">
        <h2>{monthly ? 'Monthly averages' : windowSize ? `${windowSize}-day trailing average` : 'Daily observations'}</h2>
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
            {#if !row.marks && (relative || row.metric !== 'steps')}
              <small>{relative ? '% change' : row.unit}</small>
            {/if}
            {#if row.baseline?.value === null}
              <small class="baseline-warning">Baseline unavailable</small>
            {:else if row.baseline?.value === 0}
              <small class="baseline-warning">Percentage unavailable for a zero baseline</small>
            {/if}
          </div>
          <TrendChart {dates} values={row.values} raw={row.raw} partials={row.partials} color={row.color}
            metric={row.metric} marks={row.marks} {mode} {crossYear} relative={relative && !row.marks}
            {active} axis={index === rows.length - 1} highlight={index => hover = index} {select}/>
        </div>
      {/each}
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
                    {inspectorLabel(day.day, crossYear)}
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
                      {habitLabels[habitMark(day, row.habit)]}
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
                    <small class="weigh-ins">{coverage(summary, rows[index].habit, chosen.days.length)}</small>
                  </td>
                {/each}
              </tr>
            </tfoot>
          {/if}
        </table>
      </div>
      <small>
        Open a date to edit it in Track. A dash means no reading.
        {#if view.metrics.includes('weight')}Weight uses the daily average in kg.{/if}
      </small>
      <details class="coverage">
        <summary>Chart details and coverage</summary>
        <!-- svelte-ignore a11y_no_noninteractive_tabindex (Keyboard access to horizontally scroll the table) -->
        <div class="detail-scroll" role="region" aria-label="Chart details and coverage" tabindex="0">
          <table aria-label="Chart coverage">
            <thead>
              <tr>
                <th scope="col">Series</th>
                {#if windowSize || compares}<th scope="col">Selected point</th>{/if}
                <th scope="col">Visible range average</th>
                {#if compares}<th scope="col">Baseline average</th>{/if}
              </tr>
            </thead>
            <tbody>
              {#each inspected as { row, point, value } (row.key)}
                <tr>
                  <th scope="row">{row.name}</th>
                  {#if windowSize || compares}
                    <td>
                      {#if point && windowSize && selectedWindow}
                        {point.value === null ? 'No trailing average' : averageText(point.value, row.unit)}
                        <small class="weigh-ins">
                          {point.observations} / {windowSize} {row.habit ? 'active' : 'recorded'} days
                          {#if point.days < windowSize}· {point.days} in range{/if}
                        </small>
                        <small class="weigh-ins">{coverage(row.summarize(selectedWindow), row.habit, point.days)}</small>
                      {/if}
                      {#if relative && !row.marks && value !== null}
                        <span class="weigh-ins">Selected {signed.format(value)}%</span>
                      {:else if !point}
                        —
                      {/if}
                    </td>
                  {/if}
                  <td>
                    {averageText(row.summary.value, row.unit)}
                    <small class="weigh-ins">{coverage(row.summary, row.habit, display.days.length)}</small>
                  </td>
                  {#if compares}
                    <td>
                      {#if row.baseline}
                        {averageText(row.baseline.value, row.unit)}
                        <small class="weigh-ins">{coverage(row.baseline, row.habit, baselineDays?.length)}</small>
                      {:else}
                        —
                      {/if}
                    </td>
                  {/if}
                </tr>
              {/each}
            </tbody>
          </table>
          {#if windowSize}
            <small>
              A trailing average uses dates inside the visible range. It needs an eligible value on the selected day
              and at least {Math.ceil(windowSize / 2)} eligible values in the window.
            </small>
          {/if}
        </div>
      </details>
    </div>

    <div class="legend" aria-label="Chart key" role="group">
      <ul>
        {#if hasBars}
          <li><span class="key-mark bar" aria-hidden="true"></span>Daily total</li>
          <li><span class="key-mark dot" aria-hidden="true"></span>Recorded zero</li>
        {/if}
        {#if hasLines}
          <li><span class="key-mark line-mark" aria-hidden="true"></span>{monthly ? 'Monthly average' : windowSize ? 'Trailing average' : 'Daily reading'}</li>
        {/if}
        {#if windowSize && view.metrics.length}
          <li><span class="key-mark dot faint" aria-hidden="true"></span>Daily reading</li>
        {/if}
        {#if hasPartials}
          <li><span class="key-mark partial" aria-hidden="true"></span>Partial total</li>
        {/if}
        {#if dailyHabits}
          <li><span class="key-mark checked" aria-hidden="true"></span>Checked</li>
          <li><span class="key-mark unchecked" aria-hidden="true"></span>Unchecked</li>
          <li><span class="key-mark inactive" aria-hidden="true"></span>Inactive</li>
        {/if}
      </ul>
      {#if hasLines || hasBars}
        <small>
          {#if habits.length && !dailyHabits}Habit rates use active days. {/if}
          Gaps mark days or months without an eligible chart value.
        </small>
      {/if}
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
  .display-controls { display: grid; gap: 8px; padding: 10px clamp(10px, 2vw, 22px); border-bottom: var(--rule); }
  .display-options { display: flex; flex-wrap: wrap; gap: 8px 18px; }
  .display-controls label { display: flex; flex-wrap: wrap; align-items: center; gap: 6px; font-size: .88rem; }
  .display-controls select, .display-controls input, .display-controls button { padding-block: 5px; }
  .display-controls [role=status] { margin: 0; }
  .timeline-head h2 { margin-right: auto; }
  .timeline-head label, .timeline-head select { font-size: .88rem; }
  .timeline-head select { padding-block: 5px; }
  .trend-row {
    display: grid; grid-template-columns: minmax(0, 180px) minmax(0, 1fr);
    gap: 12px; align-items: center; border-top: var(--rule);
  }
  .row-label h2 { display: flex; align-items: baseline; gap: 6px; }
  .row-label { padding-block: 7px; }
  .row-label small { display: block; }
  .baseline-warning { color: #8a431d; }
  .legend { display: grid; gap: 6px; }
  .legend ul { display: flex; flex-wrap: wrap; gap: 6px 16px; padding: 0; margin: 0; list-style: none; }
  .legend li { display: inline-flex; align-items: center; gap: 6px; font-size: .85rem; }
  .key-mark { display: inline-block; flex: none; background: #166557; }
  .key-mark.bar { width: 7px; height: 11px; }
  .key-mark.dot, .key-mark.partial { width: 7px; height: 7px; border-radius: 50%; }
  .key-mark.faint { opacity: .46; }
  .key-mark.partial { border: 1px solid #166557; background: transparent; }
  .key-mark.line-mark { width: 14px; height: 2px; }
  .key-mark.checked, .key-mark.unchecked { width: 9px; height: 9px; }
  .key-mark.checked { background: #65528b; }
  .key-mark.unchecked { border: 1px solid #65528b; background: transparent; }
  .key-mark.inactive { width: 9px; height: 2px; background: #778781; }
  .coverage { margin-top: 12px; }
  .coverage summary { cursor: pointer; color: var(--green); font-size: .85rem; font-weight: 600; }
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
    .pills { gap: 5px; }
    .pills button { padding-inline: 8px; }
  }
</style>
