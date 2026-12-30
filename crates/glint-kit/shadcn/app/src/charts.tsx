// The cases of `chart`: what shadcn's gallery makes of it, each 320 by 200 px. measure.cjs reads
// the parts of the page by their names, as in every case, and all that the SVG draws.
import { GitCommitVertical, TrendingUp } from "lucide-react"
import { useEffect, useRef, type ReactNode } from "react"
import * as R from "recharts"

import * as C from "@/ui/chart"

/** What a hand does: where the pointer is in the chart, or which keys are pressed in it. */
type ChartAct = { at?: [number, number]; keys?: string[] }
export type ChartCase = { draw: () => ReactNode; act?: ChartAct }

const Say = ({ part }: { part: string }) => (
  <span data-part={part} data-text="" style={{ display: "block", width: 40, flex: "none" }}>
    Words
  </span>
)

const months = [
  { month: "January", desktop: 186, mobile: 80, other: 45 },
  { month: "February", desktop: 305, mobile: 200, other: 100 },
  { month: "March", desktop: 237, mobile: 120, other: 150 },
  { month: "April", desktop: 73, mobile: 190, other: 50 },
  { month: "May", desktop: 209, mobile: 130, other: 100 },
  { month: "June", desktop: 214, mobile: 140, other: 160 },
]
const mixed = [
  { month: "January", visitors: 186 },
  { month: "February", visitors: 205 },
  { month: "March", visitors: -207 },
  { month: "April", visitors: 173 },
  { month: "May", visitors: -209 },
  { month: "June", visitors: 214 },
]
const browsers = [
  { browser: "chrome", visitors: 275, fill: "var(--color-chrome)" },
  { browser: "safari", visitors: 200, fill: "var(--color-safari)" },
  { browser: "firefox", visitors: 187, fill: "var(--color-firefox)" },
  { browser: "edge", visitors: 173, fill: "var(--color-edge)" },
  { browser: "other", visitors: 90, fill: "var(--color-other)" },
]
const one = [{ browser: "safari", visitors: 200, fill: "var(--color-safari)" }]
const both = [{ month: "January", desktop: 1260, mobile: 570 }]

const config = {
  visitors: { label: "Visitors" },
  desktop: { label: "Desktop", color: "var(--chart-1)" },
  mobile: { label: "Mobile", color: "var(--chart-2)" },
  chrome: { label: "Chrome", color: "var(--chart-1)" },
  safari: { label: "Safari", color: "var(--chart-2)" },
  firefox: { label: "Firefox", color: "var(--chart-3)" },
  edge: { label: "Edge", color: "var(--chart-4)" },
  other: { label: "Other", color: "var(--chart-5)" },
} satisfies C.ChartConfig
/** The same names as boxes: what is measured is where they are. */
const named = {
  ...config,
  desktop: { label: <Say part="desktop-text" />, color: "var(--chart-1)" },
  mobile: { label: <Say part="mobile-text" />, color: "var(--chart-2)" },
} satisfies C.ChartConfig
const iconic = {
  ...named,
  desktop: { ...named.desktop, icon: TrendingUp },
  mobile: { ...named.mobile, icon: TrendingUp },
} satisfies C.ChartConfig

const PARTS = {
  "chart-tooltip": ".recharts-tooltip-wrapper > div",
  "chart-tooltip-row 0": ".recharts-tooltip-wrapper > div > div:last-child > div:nth-child(1)",
  "chart-tooltip-row 1": ".recharts-tooltip-wrapper > div > div:last-child > div:nth-child(2)",
  "chart-tooltip-indicator 0": ".recharts-tooltip-wrapper > div > div:last-child > div:nth-child(1) > .shrink-0",
  "chart-tooltip-indicator 1": ".recharts-tooltip-wrapper > div > div:last-child > div:nth-child(2) > .shrink-0",
  "chart-tooltip-own-icon": ".recharts-tooltip-wrapper > div > div:last-child > div:nth-child(1) > svg",
  "chart-legend": ".recharts-legend-wrapper > div",
  "chart-legend-item 0": ".recharts-legend-wrapper > div > div:nth-child(1)",
  "chart-legend-item 1": ".recharts-legend-wrapper > div > div:nth-child(2)",
  "chart-legend-color 0": ".recharts-legend-wrapper > div > div:nth-child(1) > .shrink-0",
  "chart-legend-color 1": ".recharts-legend-wrapper > div > div:nth-child(2) > .shrink-0",
  "chart-legend-own-icon": ".recharts-legend-wrapper > div > div:nth-child(1) > svg",
}

function Named({ children }: { children: ReactNode }) {
  const ref = useRef<HTMLDivElement>(null)
  useEffect(() => {
    // The chart draws itself again as it learns its size, and its tooltip after that.
    const name = () => {
      const root = ref.current!.querySelector<HTMLElement>('[data-slot="chart"]')!
      root.dataset.part = "root"
      root.dataset.root = ""
      for (const [part, selector] of Object.entries(PARTS)) {
        const found = root.querySelector<HTMLElement | SVGElement>(selector)
        if (found && found.dataset.part !== part) found.dataset.part = part
      }
    }
    name()
    const watch = new MutationObserver(name)
    watch.observe(ref.current!, { subtree: true, childList: true })
    return () => watch.disconnect()
  })
  return <div ref={ref} style={{ width: "fit-content", margin: 24 }}>{children}</div>
}

function chart(chart: React.ReactElement, more: { config?: C.ChartConfig; act?: ChartAct; style?: object; className?: string } = {}): ChartCase {
  return {
    act: more.act,
    draw: () => (
      <Named>
        <C.ChartContainer
          config={more.config ?? config} className={more.className}
          style={more.style ?? { width: 320, height: 200, aspectRatio: "auto" }}
        >
          {chart}
        </C.ChartContainer>
      </Named>
    ),
  }
}

const short = (value: string) => value.slice(0, 3)
const sides = { left: 12, right: 12 }
const month = <R.XAxis dataKey="month" tickLine={false} axisLine={false} tickMargin={8} tickFormatter={short} />
const lines = <R.CartesianGrid vertical={false} />
const tip = (content?: ReactNode, more = {}) => (
  <C.ChartTooltip cursor={false} defaultIndex={1} content={(content ?? <C.ChartTooltipContent hideLabel />) as never} {...more} />
)
const label = () => <Say part="label-text" />

type Curve = "natural" | "linear" | "step" | "monotone" | "basis" | "bump" | "stepAfter" | "stepBefore"
const area = (type: Curve, stackId?: string, key = "desktop", opacity = 0.4) => (
  <R.Area
    key={key} dataKey={key} type={type} fill={`var(--color-${key})`} fillOpacity={opacity} stroke={`var(--color-${key})`}
    stackId={stackId}
  />
)
const line = (type: Curve, more: Partial<R.LineProps> = {}, key = "desktop") => (
  <R.Line key={key} {...{ dataKey: key, type, stroke: `var(--color-${key})`, strokeWidth: 2, dot: false, ...(more as object) }} />
)
const areas = (children: ReactNode, more = {}) => (
  <R.AreaChart accessibilityLayer data={months} margin={sides} {...more}>{children}</R.AreaChart>
)
const plotted = (children: ReactNode, more = {}) => (
  <R.LineChart accessibilityLayer data={months} margin={sides} {...more}>{children}</R.LineChart>
)
const bars = (children: ReactNode, more = {}) => (
  <R.BarChart accessibilityLayer data={months} {...more}>{children}</R.BarChart>
)
const bar = (key: string, more = {}) => (
  <R.Bar key={key} dataKey={key} fill={`var(--color-${key})`} radius={4} {...more} />
)
const pie = (more = {}, children?: ReactNode) => (
  <R.Pie data={browsers} dataKey="visitors" nameKey="browser" {...more}>{children}</R.Pie>
)
const radars = (children: ReactNode, more = {}) => (
  <R.RadarChart data={months} {...more}><R.PolarAngleAxis dataKey="month" />{children}</R.RadarChart>
)
const radar = (more = {}, key = "desktop") => (
  <R.Radar key={key} dataKey={key} fill={`var(--color-${key})`} fillOpacity={0.6} {...more} />
)
const middle = (down = 24) => (
  <R.Label
    content={({ viewBox }) => {
      const { cx, cy } = viewBox as { cx: number; cy: number }
      return (
        <text x={cx} y={cy} textAnchor="middle" dominantBaseline="middle">
          <tspan x={cx} y={cy} className="fill-foreground text-3xl font-bold">1,125</tspan>
          <tspan x={cx} y={cy + down} className="fill-muted-foreground">Visitors</tspan>
        </text>
      )
    }}
  />
)

const plain: Record<string, ChartCase> = {
  // Areas
  area: chart(areas(<>{lines}{month}{area("natural")}</>)),
  "area-linear": chart(areas(<>{lines}{month}{area("linear")}</>)),
  "area-step": chart(areas(<>{lines}{month}{area("step")}</>)),
  "area-stacked": chart(areas(<>{lines}{month}{area("natural", "a", "mobile")}{area("natural", "a")}</>)),
  "area-expand": chart(
    areas(<>{lines}{month}{area("natural", "a", "other", 0.1)}{area("natural", "a", "mobile")}{area("natural", "a")}</>, {
      stackOffset: "expand", margin: { ...sides, top: 12 },
    }),
  ),
  "area-axes": chart(
    areas(
      <>
        {lines}{month}<R.YAxis tickLine={false} axisLine={false} tickMargin={8} tickCount={3} />
        {area("natural", "a", "mobile")}{area("natural", "a")}
      </>,
      { margin: { left: -20, right: 12 } },
    ),
  ),
  "area-gradient": chart(
    areas(
      <>
        {lines}{month}
        <defs>
          <linearGradient id="fillDesktop" x1="0" y1="0" x2="0" y2="1">
            <stop offset="5%" stopColor="var(--color-desktop)" stopOpacity={0.8} />
            <stop offset="95%" stopColor="var(--color-desktop)" stopOpacity={0.1} />
          </linearGradient>
        </defs>
        <R.Area dataKey="desktop" type="natural" fill="url(#fillDesktop)" fillOpacity={0.4} stroke="var(--color-desktop)" />
      </>,
    ),
  ),
  "area-missing": chart(
    areas(<>{lines}{month}{area("natural")}{line("linear", {}, "mobile")}</>, {
      data: months.map((row, ix) => (ix === 2 ? { month: row.month } : row)),
    }),
  ),
  // Lines
  line: chart(plotted(<>{lines}{month}{line("natural")}</>)),
  "line-multiple": chart(plotted(<>{lines}{month}{line("monotone")}{line("monotone", {}, "mobile")}</>)),
  "line-step": chart(plotted(<>{lines}{month}{line("step")}</>)),
  "line-step-after": chart(plotted(<>{line("stepAfter")}{line("stepBefore", {}, "mobile")}</>)),
  "line-basis": chart(plotted(<>{line("basis")}{line("bump", {}, "mobile")}</>)),
  "line-dots": chart(plotted(<>{lines}{month}{line("natural", { dot: { fill: "var(--color-desktop)" } })}</>)),
  "line-default": chart(
    <R.LineChart data={months}>
      <R.CartesianGrid /><R.XAxis dataKey="month" /><R.YAxis /><R.Line dataKey="desktop" stroke="var(--color-desktop)" />
    </R.LineChart>,
  ),
  "line-dots-custom": chart(
    plotted(
      <>
        {lines}{month}
        {line("natural", {
          dot: (({ cx, cy, payload }: { cx: number; cy: number; payload: { month: string } }) => (
            <GitCommitVertical
              key={payload.month} x={cx - 12} y={cy - 12} width={24} height={24} fill="var(--background)" stroke="var(--color-desktop)"
            />
          )) as never,
        })}
      </>,
    ),
  ),
  "line-label": chart(
    plotted(
      <>
        {lines}{month}
        <R.Line dataKey="desktop" type="natural" stroke="var(--color-desktop)" strokeWidth={2} dot={{ fill: "var(--color-desktop)" }}>
          <R.LabelList position="top" offset={12} className="fill-foreground" fontSize={12} />
        </R.Line>
      </>,
      { margin: { top: 20, left: 12, right: 12 } },
    ),
  ),
  "line-reference": chart(plotted(<>{lines}{month}{line("natural")}<R.ReferenceLine y={150} /><R.ReferenceLine x="March" /></>)),
  // Bars
  bar: chart(bars(<>{lines}{month}{bar("desktop", { radius: 8 })}</>)),
  "bar-multiple": chart(bars(<>{lines}{month}{bar("desktop")}{bar("mobile")}</>)),
  "bar-stacked": chart(
    bars(
      <>
        {lines}{month}{bar("desktop", { stackId: "a", radius: [0, 0, 4, 4] })}{bar("mobile", { stackId: "a", radius: [4, 4, 0, 0] })}
      </>,
    ),
  ),
  "bar-both": chart(
    bars(
      <>
        <R.CartesianGrid /><R.XAxis dataKey="month" /><R.YAxis />
        {bar("desktop", { stackId: "a" })}{bar("mobile")}{bar("other", { stackId: "a" })}
      </>,
    ),
  ),
  "bar-horizontal": chart(
    bars(
      <>
        <R.XAxis type="number" dataKey="desktop" hide />
        <R.YAxis dataKey="month" type="category" tickLine={false} tickMargin={10} axisLine={false} tickFormatter={short} />
        {bar("desktop", { radius: 5 })}
      </>,
      { layout: "vertical", margin: { left: -20 } },
    ),
  ),
  "bar-label": chart(
    bars(
      <>{lines}{month}{bar("desktop", { radius: 8, children: <R.LabelList position="top" offset={12} className="fill-foreground" fontSize={12} /> })}</>,
      { margin: { top: 20 } },
    ),
  ),
  "bar-label-custom": chart(
    bars(
      <>
        <R.CartesianGrid horizontal={false} />
        <R.YAxis dataKey="month" type="category" tickLine={false} tickMargin={10} axisLine={false} tickFormatter={short} hide />
        <R.XAxis dataKey="desktop" type="number" hide />
        {bar("desktop", {
          children: [
            <R.LabelList key="a" dataKey="month" position="insideLeft" offset={8} className="fill-background" fontSize={12} />,
            <R.LabelList key="b" dataKey="desktop" position="right" offset={8} className="fill-foreground" fontSize={12} />,
          ],
        })}
      </>,
      { layout: "vertical", margin: { right: 16 } },
    ),
  ),
  "bar-negative": chart(
    bars(
      <>
        {lines}
        <R.Bar dataKey="visitors">
          <R.LabelList position="top" dataKey="month" fillOpacity={1} />
          {mixed.map((item) => <R.Cell key={item.month} fill={item.visitors > 0 ? "var(--chart-1)" : "var(--chart-2)"} />)}
        </R.Bar>
      </>,
      { data: mixed },
    ),
  ),
  "bar-active": chart(
    bars(
      <>
        {lines}
        <R.XAxis dataKey="browser" tickLine={false} tickMargin={10} axisLine={false} />
        <R.Bar
          dataKey="visitors" strokeWidth={2} radius={8}
          shape={(({ index, ...props }: R.BarShapeProps) =>
            index === 2
              ? <R.Rectangle {...props} fillOpacity={0.8} stroke={(props as never as { payload: { fill: string } }).payload.fill} strokeDasharray={4} />
              : <R.Rectangle {...props} />) as never}
        />
      </>,
      { data: browsers },
    ),
  ),
  // Pies
  pie: chart(<R.PieChart>{pie()}</R.PieChart>),
  "pie-donut": chart(<R.PieChart>{pie({ innerRadius: 40, strokeWidth: 5 })}</R.PieChart>),
  "pie-text": chart(<R.PieChart>{pie({ innerRadius: 60, strokeWidth: 5 }, middle())}</R.PieChart>),
  "pie-label": chart(<R.PieChart>{pie({ label: true })}</R.PieChart>),
  "pie-label-list": chart(
    <R.PieChart>
      {pie({}, <R.LabelList dataKey="browser" className="fill-background" stroke="none" fontSize={12} />)}
    </R.PieChart>,
  ),
  "pie-active": chart(
    <R.PieChart>
      {pie({
        innerRadius: 40,
        shape: ({ index, outerRadius = 0, ...props }: R.PieSectorShapeProps) =>
          index === 0 ? (
            <g>
              <R.Sector {...props} outerRadius={outerRadius + 4} />
              <R.Sector {...props} outerRadius={outerRadius + 15} innerRadius={outerRadius + 6} />
            </g>
          ) : <R.Sector {...props} outerRadius={outerRadius} />,
      })}
    </R.PieChart>,
  ),
  "pie-stacked": chart(
    <R.PieChart>{pie({ outerRadius: 50 })}{pie({ innerRadius: 60, outerRadius: 80, startAngle: 90, endAngle: -270 })}</R.PieChart>,
  ),
  "pie-rounded": chart(<R.PieChart>{pie({ innerRadius: 40, cornerRadius: 6, paddingAngle: 4 })}</R.PieChart>),
  // Radars
  radar: chart(radars(<><R.PolarGrid />{radar()}</>)),
  "radar-dots": chart(radars(<><R.PolarGrid gridType="circle" />{radar({ dot: { r: 4, fillOpacity: 1 } })}</>)),
  "radar-fill": chart(radars(<><R.PolarGrid className="fill-(--color-desktop) opacity-20" />{radar({ fillOpacity: 0.5 })}</>)),
  "radar-custom": chart(radars(<><R.PolarGrid radialLines={false} polarRadius={[50]} strokeWidth={1} />{radar()}</>)),
  "radar-lines": chart(
    radars(
      <>
        <R.PolarGrid radialLines={false} />
        {radar({ fillOpacity: 0, stroke: "var(--color-desktop)", strokeWidth: 2 })}
        {radar({ fillOpacity: 0, stroke: "var(--color-mobile)", strokeWidth: 2 }, "mobile")}
      </>,
    ),
  ),
  "radar-radius": chart(
    radars(
      <>
        <R.PolarGrid />{radar()}{radar({}, "mobile")}
        <R.PolarRadiusAxis angle={60} stroke="var(--foreground)" orientation="middle" axisLine={false} />
      </>,
    ),
  ),
  "radar-radius-default": chart(radars(<><R.PolarGrid />{radar()}<R.PolarRadiusAxis /></>)),
  "radar-label-custom": chart(
    <R.RadarChart data={months} margin={{ top: 10, right: 10, bottom: 10, left: 10 }}>
      <R.PolarAngleAxis
        dataKey="month"
        tick={({ x, y, textAnchor, index, ...props }) => {
          const data = months[index]
          return (
            <text x={x} y={(y as number) + (index === 0 ? -10 : 0)} textAnchor={textAnchor} fontSize={13} fontWeight={500} {...(props as object)} fill="var(--foreground)">
              <tspan>{data.desktop}</tspan>
              <tspan className="fill-muted-foreground">/</tspan>
              <tspan>{data.mobile}</tspan>
              <tspan x={x} dy="1rem" fontSize={12} className="fill-muted-foreground">{data.month}</tspan>
            </text>
          )
        }}
      />
      <R.PolarGrid />{radar()}
    </R.RadarChart>,
  ),
  // Rings
  radial: chart(<R.RadialBarChart data={browsers} innerRadius={30} outerRadius={90}><R.RadialBar dataKey="visitors" background /></R.RadialBarChart>),
  "radial-grid": chart(
    <R.RadialBarChart data={browsers} innerRadius={30} outerRadius={90}><R.PolarGrid gridType="circle" /><R.RadialBar dataKey="visitors" /></R.RadialBarChart>,
  ),
  "radial-label": chart(
    <R.RadialBarChart data={browsers} startAngle={-90} endAngle={380} innerRadius={30} outerRadius={90}>
      <R.RadialBar dataKey="visitors" background>
        <R.LabelList position="insideStart" dataKey="browser" className="fill-white" fontSize={11} />
      </R.RadialBar>
    </R.RadialBarChart>,
  ),
  "radial-label-end": chart(
    <R.RadialBarChart data={browsers} startAngle={90} endAngle={-270} innerRadius={30} outerRadius={90}>
      <R.RadialBar dataKey="visitors"><R.LabelList position="insideEnd" dataKey="browser" className="fill-white" fontSize={11} /></R.RadialBar>
    </R.RadialBarChart>,
  ),
  "radial-shape": chart(
    <R.RadialBarChart data={one} endAngle={100} innerRadius={80} outerRadius={140}>
      <R.PolarGrid gridType="circle" radialLines={false} stroke="none" className="first:fill-muted last:fill-background" polarRadius={[86, 74]} />
      <R.RadialBar dataKey="visitors" background />
      <R.PolarRadiusAxis tick={false} tickLine={false} axisLine={false}>{middle()}</R.PolarRadiusAxis>
    </R.RadialBarChart>,
  ),
  "radial-text": chart(
    <R.RadialBarChart data={one} startAngle={0} endAngle={250} innerRadius={70} outerRadius={95}>
      <R.PolarGrid gridType="circle" radialLines={false} stroke="none" className="first:fill-muted last:fill-background" polarRadius={[76, 64]} />
      <R.RadialBar dataKey="visitors" background cornerRadius={10} />
      <R.PolarRadiusAxis tick={false} tickLine={false} axisLine={false}>{middle()}</R.PolarRadiusAxis>
    </R.RadialBarChart>,
  ),
  "radial-stacked": chart(
    <R.RadialBarChart data={both} endAngle={180} innerRadius={60} outerRadius={95}>
      <R.PolarRadiusAxis tick={false} tickLine={false} axisLine={false} />
      <R.RadialBar dataKey="desktop" stackId="a" cornerRadius={5} fill="var(--color-desktop)" className="stroke-transparent stroke-2" />
      <R.RadialBar dataKey="mobile" fill="var(--color-mobile)" stackId="a" cornerRadius={5} className="stroke-transparent stroke-2" />
    </R.RadialBarChart>,
  ),
  // The container's own shape
  aspect: chart(areas(<>{lines}{month}{area("natural")}</>), { style: { width: 280 } }),
  // The tooltip and the legend
  tooltip: chart(bars(<>{month}{bar("desktop")}{bar("mobile")}{tip(<C.ChartTooltipContent labelFormatter={label} />)}</>), { config: named }),
  "tooltip-line": chart(
    bars(<>{month}{bar("desktop")}{bar("mobile")}{tip(<C.ChartTooltipContent indicator="line" labelFormatter={label} />)}</>), { config: named },
  ),
  "tooltip-dashed": chart(
    bars(<>{month}{bar("desktop")}{bar("mobile")}{tip(<C.ChartTooltipContent indicator="dashed" hideLabel />)}</>), { config: named },
  ),
  "tooltip-none": chart(
    bars(<>{month}{bar("desktop")}{bar("mobile")}{tip(<C.ChartTooltipContent hideIndicator hideLabel />)}</>), { config: named },
  ),
  "tooltip-nested": chart(
    bars(<>{month}{bar("desktop")}{tip(<C.ChartTooltipContent indicator="line" labelFormatter={label} />)}</>), { config: named },
  ),
  "tooltip-nested-dashed": chart(
    bars(<>{month}{bar("desktop")}{tip(<C.ChartTooltipContent indicator="dashed" labelFormatter={label} />)}</>), { config: named },
  ),
  "tooltip-icon": chart(bars(<>{month}{bar("desktop")}{tip(<C.ChartTooltipContent hideLabel />)}</>), { config: iconic }),
  legend: chart(bars(<>{month}{bar("desktop")}{bar("mobile")}<C.ChartLegend content={<C.ChartLegendContent />} /></>), { config: named }),
  "legend-top": chart(
    bars(<>{month}{bar("desktop")}{bar("mobile")}<C.ChartLegend verticalAlign="top" content={<C.ChartLegendContent />} /></>), { config: named },
  ),
  "legend-icon": chart(
    areas(<>{lines}{month}{area("natural")}{area("natural", undefined, "mobile")}<C.ChartLegend content={<C.ChartLegendContent />} /></>),
    { config: iconic },
  ),
  "legend-radar": chart(
    radars(<><R.PolarGrid />{radar()}{radar({}, "mobile")}<C.ChartLegend className="mt-8" content={<C.ChartLegendContent />} /></>, {
      margin: { top: -10, bottom: -10, left: 0, right: 0 },
    }),
    { config: named },
  ),
  // Under the pointer
  "area-hover": chart(
    areas(<>{lines}{month}{area("natural")}<C.ChartTooltip content={<C.ChartTooltipContent hideLabel />} /></>), { config: named, act: { at: [120, 60] } },
  ),
  "line-hover": chart(
    plotted(<>{lines}{month}{line("natural", { activeDot: { r: 6 } })}<C.ChartTooltip cursor={false} content={<C.ChartTooltipContent hideLabel />} /></>),
    { config: named, act: { at: [300, 150] } },
  ),
  "bar-hover": chart(
    bars(<>{lines}{month}{bar("desktop")}<C.ChartTooltip content={<C.ChartTooltipContent hideLabel />} /></>), { config: named, act: { at: [120, 60] } },
  ),
  "bar-horizontal-hover": chart(
    bars(
      <>
        <R.XAxis type="number" dataKey="desktop" hide />
        <R.YAxis dataKey="month" type="category" tickLine={false} tickMargin={10} axisLine={false} tickFormatter={short} />
        {bar("desktop")}<C.ChartTooltip content={<C.ChartTooltipContent hideLabel />} />
      </>,
      { layout: "vertical" },
    ),
    { config: named, act: { at: [120, 60] } },
  ),
  "radar-hover": chart(
    radars(<><R.PolarGrid />{radar()}<C.ChartTooltip content={<C.ChartTooltipContent hideLabel />} /></>), { config: named, act: { at: [190, 80] } },
  ),
  "radial-hover": chart(
    <R.RadialBarChart data={months.slice(0, 3)} innerRadius={30} outerRadius={90}>
      <R.RadialBar dataKey="desktop" fill="var(--color-desktop)" /><C.ChartTooltip content={<C.ChartTooltipContent hideLabel />} />
    </R.RadialBarChart>,
    { config: named, act: { at: [190, 60] } },
  ),
  "pie-hover": chart(
    <R.PieChart>
      <R.Pie data={both} dataKey="desktop" fill="var(--color-desktop)" /><C.ChartTooltip content={<C.ChartTooltipContent hideLabel />} />
    </R.PieChart>,
    { config: named, act: { at: [190, 80] } },
  ),
  "area-keyboard": chart(
    areas(<>{lines}{month}{area("natural")}<C.ChartTooltip content={<C.ChartTooltipContent hideLabel />} /></>),
    { config: named, act: { keys: ["ArrowRight", "ArrowRight"] } },
  ),
}

export const charts: Record<string, ChartCase> = Object.fromEntries(
  Object.entries(plain).map(([name, drawn]) => [`chart/${name}`, drawn]),
)
