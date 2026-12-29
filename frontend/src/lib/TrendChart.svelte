<script lang="ts">
  import { init, use, type EChartsType } from 'echarts/core'
  import { BarChart } from 'echarts/charts'
  import { GridComponent } from 'echarts/components'
  import { SVGRenderer } from 'echarts/renderers'
  import { axisDate, formatMetric, scaleBounds, type Aggregation, type habitMark, type Metric } from './trends.ts'

  let { dates, values, partials, color, metric, marks, mode, crossYear, relative, active, axis, highlight, select }: {
    dates: string[], values: (number | null)[], partials: (number | null)[], color: string,
    metric?: Metric, marks?: ReturnType<typeof habitMark>[], mode: Aggregation, crossYear: boolean, relative: boolean, active: number, axis: boolean,
    highlight: (index: number) => void, select: (index: number) => void,
  } = $props()
  let host: HTMLDivElement
  let chart = $state.raw<EChartsType>()
  const left = 52
  const right = 16
  const compact = Intl.NumberFormat('en-GB', { notation: 'compact', maximumFractionDigits: 1 })
  const decimals = Intl.NumberFormat('en-GB', { maximumFractionDigits: 1 })
  use([GridComponent, BarChart, SVGRenderer])

  $effect(() => {
    const instance = init(host, undefined, { renderer: 'svg' })
    chart = instance
    const observer = new ResizeObserver(() => instance.resize())
    observer.observe(host)
    const indexAt = (x: number) => {
      const width = instance.getWidth() - left - right
      return x < left || x >= left + width ? -1 : Math.floor((x - left) / width * dates.length)
    }
    const surface = instance.getZr()
    surface.on('mousemove', event => highlight(indexAt(event.offsetX)))
    surface.on('globalout', () => highlight(-1))
    surface.on('click', event => {
      const index = indexAt(event.offsetX)
      if (index >= 0) select(index)
    })
    return () => {
      observer.disconnect()
      instance.dispose()
    }
  })

  $effect(() => {
    if (!chart) return
    const bounds = marks ? { min: 0, max: 1 } : scaleBounds([...values, ...partials], metric, relative)
    const columns = values.map((value, i) => {
      // Habit heights encode states only. The numeric scale is hidden on these rows.
      if (marks) {
        if (marks[i] === 'inactive') return { value: 0, itemStyle: { color: '#778781' } }
        if (marks[i] === 'unchecked') return {
          value: .3, itemStyle: { color: '#f0ecf7', borderColor: color, borderWidth: 1 },
        }
        return 1
      }
      if (partials[i] != null) return {
        value: partials[i], itemStyle: { color: '#fff', borderColor: color, borderWidth: 1 },
      }
      return value
    })
    chart.setOption({
      animation: false,
      grid: { top: 10, bottom: axis ? 26 : 10, left, right, outerBoundsMode: 'none' },
      xAxis: {
        type: 'category', data: dates, boundaryGap: true,
        axisTick: { show: false },
        axisLine: { onZero: false, lineStyle: { color: '#dfe4da' } },
        axisLabel: {
          show: axis, hideOverlap: true, color: '#54645f',
          formatter: (key: string) => axisDate(key, mode === 'monthly', crossYear),
        },
      },
      yAxis: {
        type: 'value',
        ...bounds,
        show: !marks,
        axisLabel: {
          color: '#54645f',
          formatter: (value: number) => {
            const fallback = Math.abs(value) >= 1000 ? compact : decimals
            const formatted = formatMetric(value, relative ? undefined : metric, fallback)
            return relative || !metric ? formatted + '%' : formatted
          },
        },
        splitLine: { lineStyle: { color: '#e5e9e4' } },
      },
      series: [{
        type: 'bar', data: columns, barWidth: '74%', barMaxWidth: 32, barMinWidth: .1,
        barMinHeight: 2, clip: false, itemStyle: { color },
      }],
    }, { notMerge: true })
  })
</script>

<div class={{ plot: true, axis, strip: !!marks }} aria-hidden="true">
  <div class="surface" bind:this={host}></div>
  {#if active >= 0}
    <div class="highlight" style:left={left + 'px'} style:right={right + 'px'}>
      <div style:left={(active + .5) / dates.length * 100 + '%'}></div>
    </div>
  {/if}
</div>

<style>
  .plot { position: relative; min-width: 0; height: 94px; }
  .plot.axis { height: 110px; }
  .plot.strip { height: 44px; }
  .plot.strip.axis { height: 60px; }
  .surface { height: 100%; }
  .highlight { pointer-events: none; position: absolute; top: 10px; bottom: 10px; }
  .axis .highlight { bottom: 26px; }
  .highlight div { position: absolute; top: 0; bottom: 0; border-left: 1px solid #6f8880; }
</style>
