<script lang="ts">
  import { init, use, type EChartsType } from 'echarts/core'
  import { BarChart, LineChart, ScatterChart } from 'echarts/charts'
  import { GridComponent } from 'echarts/components'
  import { SVGRenderer } from 'echarts/renderers'
  import { axisDate, scaleBounds, type Aggregation, type Metric } from './trends.ts'

  let { dates, values, raw, partials, color, metric, mode, crossYear, relative, active, axis, highlight, select }: {
    dates: string[], values: (number | null)[], raw: (number | null)[], partials: (number | null)[], color: string,
    metric?: Metric, mode: Aggregation, crossYear: boolean, relative: boolean, active: number, axis: boolean,
    highlight: (index: number) => void, select: (index: number) => void,
  } = $props()
  let host: HTMLDivElement
  let chart = $state.raw<EChartsType>()
  const left = 52
  const right = 16
  const compact = Intl.NumberFormat('en-GB', { notation: 'compact', maximumFractionDigits: 1 })
  const decimals = Intl.NumberFormat('en-GB', { maximumFractionDigits: 1 })
  use([GridComponent, BarChart, LineChart, ScatterChart, SVGRenderer])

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
    const dailyHabit = !metric && mode === 'daily'
    const bars = !relative && mode === 'daily' && (metric === 'steps' || metric === 'energy')
    const bounds = scaleBounds([...values, ...raw, ...partials], metric, bars, relative)
    const size = dates.length > 62 ? 3 : 6
    const points = bars ? values.map(value => value === 0 ? 0 : null) : raw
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
        interval: dailyHabit && !relative ? 100 : bounds.interval,
        axisLabel: {
          color: '#54645f',
          formatter: (value: number) => {
            if (dailyHabit && !relative) return value ? '✓' : '–'
            const formatted = Math.abs(value) >= 1000 ? compact.format(value) : decimals.format(value)
            return relative || !metric ? formatted + '%' : formatted
          },
        },
        splitLine: { lineStyle: { color: '#e5e9e4' } },
      },
      series: [
        { type: 'scatter', data: points, symbolSize: size, itemStyle: { color, opacity: bars ? 1 : .46 } },
        bars ? { type: 'bar', data: values, barMaxWidth: 18, itemStyle: { color } } : {
          type: dailyHabit ? 'scatter' : 'line', data: values, connectNulls: false,
          symbol: 'circle', symbolSize: size, showAllSymbol: true,
          itemStyle: { color }, lineStyle: { width: 1.75 },
        },
        {
          type: 'scatter', data: partials, symbol: 'emptyCircle',
          symbolSize: dates.length > 62 ? 4 : 7, itemStyle: { color },
        },
      ],
    }, { notMerge: true })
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
