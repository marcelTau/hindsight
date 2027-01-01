<script lang="ts">
  import { useAppearance } from './appearance.svelte.ts'
  import { init, use } from 'echarts/core'
  import { BarChart, LineChart } from 'echarts/charts'
  import { GridComponent } from 'echarts/components'
  import { SVGRenderer } from 'echarts/renderers'
  import { label, type Row } from './journal.ts'

  const { chartColors } = useAppearance()
  const palette = $derived(chartColors())
  let { days }: { days: Row[] } = $props()
  let host: HTMLDivElement
  use([GridComponent, BarChart, LineChart, SVGRenderer])

  $effect(() => {
    const chart = init(host, undefined, { renderer: 'svg' })
    chart.setOption({
      animation: false,
      grid: { top: 14, bottom: 30, left: 25, right: 51 },
      xAxis: {
        type: 'category',
        data: days.map(row => label(row.day, { weekday: 'short' })),
        axisTick: { show: false },
        axisLabel: { interval: 0, color: palette.text },
        axisLine: { lineStyle: { color: palette.grid } },
      },
      yAxis: [
        { type: 'value', min: 0, max: 10, interval: 5, axisLabel: { color: palette.text },
          splitLine: { lineStyle: { color: palette.grid } } },
        {
          type: 'value', min: 0, splitNumber: 2, minInterval: 1,
          splitLine: { show: false },
          axisLabel: { color: palette.text, formatter: (n: number) => Intl.NumberFormat('en', { notation: 'compact' }).format(n) },
        },
      ],
      series: [
        {
          type: 'bar', yAxisIndex: 1, data: days.map(row => row.steps),
          barMaxWidth: 32, barMinHeight: 2, itemStyle: { color: palette.weekly, borderRadius: [4, 4, 0, 0] },
        },
        {
          type: 'line', data: days.map(row => row.happiness), connectNulls: false,
          symbol: 'circle', symbolSize: 9, itemStyle: { color: palette.happiness }, lineStyle: { width: 3 },
        },
      ],
    })
    const observer = new ResizeObserver(() => chart.resize())
    observer.observe(host)
    return () => {
      observer.disconnect()
      chart.dispose()
    }
  })
</script>

<figure>
  <figcaption>
    <span>● Happiness / 10</span>
    <span>▮ Steps</span>
  </figcaption>
  <div class="chart" bind:this={host} aria-hidden="true"></div>
  <small>Gaps and dashes mean no score or step total. See daily values below.</small>
</figure>
