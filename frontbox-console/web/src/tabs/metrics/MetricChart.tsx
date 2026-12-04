import { BarChart } from 'echarts/charts'
import { DataZoomComponent, GridComponent, TooltipComponent } from 'echarts/components'
import * as echarts from 'echarts/core'
import { CanvasRenderer } from 'echarts/renderers'
import { createEffect, onCleanup, onMount } from 'solid-js'
import type { Bars } from '../../types/generated/Bars'
import type { CounterBars } from '../../types/generated/CounterBars'
import { axisLabel, barDetail, barTime, barValues, formatValue, type MetricForm } from './metricForms'

echarts.use([BarChart, GridComponent, TooltipComponent, DataZoomComponent, CanvasRenderer])

/** With more bars than this, a slider under the chart picks which part shows */
const BARS_BEFORE_SLIDER = 60

/** A large bar chart of one counter: a tooltip on each bar, and a slider and scroll-to-zoom to look closer */
/** `color` is the CSS variable of the hue its bars are drawn in. A `compact` chart is shorter, with no slider. */
export default function MetricChart(props: {
  bars: Bars
  counter: CounterBars
  form: MetricForm
  color: string
  compact?: boolean
}) {
  let element!: HTMLDivElement
  let chart: echarts.ECharts | undefined

  const render = () => {
    if (!chart) return
    const style = getComputedStyle(document.documentElement)
    const color = (name: string) => style.getPropertyValue(name).trim()
    const { bars, counter, form } = props
    const values = barValues(bars, counter, form)
    const slider = !props.compact && values.length > BARS_BEFORE_SLIDER
    chart.setOption(
      {
        animationDuration: 300,
        grid: { left: 8, right: 8, top: 12, bottom: slider ? 56 : 8, containLabel: true },
        tooltip: {
          trigger: 'axis',
          axisPointer: { type: 'shadow', shadowStyle: { color: color('--surface-hover') } },
          backgroundColor: color('--surface'),
          borderColor: color('--border'),
          textStyle: { color: color('--text'), fontSize: 13 },
          formatter: (params: unknown) => {
            const bar = (params as { dataIndex: number }[])[0]?.dataIndex ?? 0
            return `<b>${barTime(bars, bar)}</b><br/>${barDetail(bars, counter, form, bar)}`
          },
        },
        xAxis: {
          type: 'category',
          data: values.map((_, bar) => axisLabel(bars, bar)),
          axisLine: { lineStyle: { color: color('--border') } },
          axisTick: { show: false },
          axisLabel: { color: color('--muted'), fontSize: 12, hideOverlap: true },
        },
        yAxis: {
          type: 'value',
          minInterval: form === 'total' ? 1 : undefined,
          max: form === 'share_of_games' ? 100 : undefined,
          splitLine: { lineStyle: { color: color('--border') } },
          axisLabel: { color: color('--muted'), fontSize: 12, formatter: (value: number) => formatValue(value, form) },
        },
        dataZoom: slider
          ? [
              { type: 'inside' },
              {
                type: 'slider',
                height: 24,
                bottom: 8,
                borderColor: color('--border'),
                fillerColor: 'transparent',
                handleStyle: { color: color('--surface'), borderColor: color('--muted') },
                moveHandleStyle: { color: color('--border') },
                textStyle: { color: color('--muted') },
                dataBackground: { lineStyle: { color: color('--muted') }, areaStyle: { color: color('--border') } },
                selectedDataBackground: { lineStyle: { color: color(props.color) }, areaStyle: { color: color(props.color), opacity: 0.3 } },
              },
            ]
          : [],
        series: [
          {
            type: 'bar',
            data: values,
            barCategoryGap: values.length > 120 ? '10%' : '25%',
            itemStyle: { color: color(props.color), borderRadius: [4, 4, 0, 0] },
            emphasis: { disabled: true },
          },
        ],
      },
      { notMerge: true },
    )
  }

  onMount(() => {
    chart = echarts.init(element, undefined, { renderer: 'canvas' })
    const resize = new ResizeObserver(() => chart?.resize())
    resize.observe(element)
    // follow the theme, whether it comes from the OS or a data-theme attribute
    const darkQuery = matchMedia('(prefers-color-scheme: dark)')
    darkQuery.addEventListener('change', render)
    const themeObserver = new MutationObserver(render)
    themeObserver.observe(document.documentElement, { attributes: true, attributeFilter: ['data-theme'] })
    onCleanup(() => {
      resize.disconnect()
      darkQuery.removeEventListener('change', render)
      themeObserver.disconnect()
      chart?.dispose()
    })
  })

  createEffect(render)

  return <div class="metric-chart" classList={{ compact: props.compact }} ref={element} />
}
