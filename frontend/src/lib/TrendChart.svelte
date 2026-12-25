<script lang="ts">
  import { init, use } from 'echarts/core'
  import { LineChart, ScatterChart } from 'echarts/charts'
  import { GridComponent } from 'echarts/components'
  import { SVGRenderer } from 'echarts/renderers'
  import { label } from './journal.ts'
  import type { Metric } from './trends.ts'

  let { dates, values, partials, color, metric, monthly, active, axis, highlight, select }: {
    dates: string[], values: (number | null)[], partials: (number | null)[], color: string,
    metric?: Metric, monthly: boolean, active: number, axis: boolean,
    highlight: (index: number) => void, select: (index: number) => void,
  } = $props()
  let host: HTMLDivElement
  const left = 36
  const right = 16
  const compact = Intl.NumberFormat('en-GB', { notation: 'compact', maximumFractionDigits: 1 })
  const decimals = Intl.NumberFormat('en-GB', { maximumFractionDigits: 1 })
  use([GridComponent, LineChart, ScatterChart, SVGRenderer])

  $effect(() => {
    const chart = init(host, undefined, { renderer: 'svg' })
    const dailyHabit = !metric && !monthly
    chart.setOption({
      animation: false,
      grid: { top: 10, bottom: axis ? 26 : 10, left, right, outerBoundsMode: 'none' },
      xAxis: {
        type: 'category', data: dates, boundaryGap: true,
        axisTick: { show: false },
        axisLine: { lineStyle: { color: '#dfe4da' } },
        axisLabel: {
          show: axis, hideOverlap: true, color: '#54645f',
          formatter: (key: string) => monthly
            ? label(key + '-01', { month: 'short' })
            : label(key, { day: 'numeric', month: 'short' }),
        },
      },
      yAxis: {
        type: 'value',
        min: metric === 'happiness' ? 1 : metric === 'weight' || metric === 'energy'
          ? ({ min, max }: { min: number, max: number }) =>
            Math.max(0, Math.min(min, max - (metric === 'weight' ? 2 : 500)))
          : 0,
        max: metric === 'happiness' ? 10 : !metric ? 100 : undefined,
        interval: dailyHabit ? 100 : undefined,
        splitNumber: 2,
        axisLabel: {
          color: '#54645f',
          formatter: (value: number) => dailyHabit ? (value ? '✓' : '–')
            : !metric ? value + '%' : value >= 1000 ? compact.format(value) : decimals.format(value),
        },
        splitLine: { lineStyle: { color: '#e5e9e4' } },
      },
      series: [
        {
          type: dailyHabit ? 'scatter' : 'line', data: values, connectNulls: false,
          symbol: 'circle', symbolSize: dates.length > 62 ? 3 : 6,
          itemStyle: { color }, lineStyle: { width: 1.75 },
        },
        {
          type: 'scatter', data: partials, symbol: 'emptyCircle',
          symbolSize: dates.length > 62 ? 4 : 7, itemStyle: { color },
        },
      ],
    })
    const observer = new ResizeObserver(() => chart.resize())
    observer.observe(host)
    const indexAt = (x: number) => {
      const width = chart.getWidth() - left - right
      return x < left || x >= left + width ? -1 : Math.floor((x - left) / width * dates.length)
    }
    const surface = chart.getZr()
    surface.on('mousemove', event => highlight(indexAt(event.offsetX)))
    surface.on('globalout', () => highlight(-1))
    surface.on('click', event => {
      const index = indexAt(event.offsetX)
      if (index >= 0) select(index)
    })
    return () => {
      observer.disconnect()
      chart.dispose()
    }
  })
</script>

<div class={{ plot: true, axis }} aria-hidden="true">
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
  .surface { height: 100%; }
  .highlight { pointer-events: none; position: absolute; top: 10px; bottom: 10px; }
  .axis .highlight { bottom: 26px; }
  .highlight div { position: absolute; top: 0; bottom: 0; border-left: 1px solid #6f8880; }
</style>
