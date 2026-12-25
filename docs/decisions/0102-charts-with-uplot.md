# 0102: Charts drawn with uPlot

**Context.** A dashboard draws dozens of lines, refreshed every few seconds, in an app whose CSP blocks inline styles added as
text and whose first screen must stay light.

**Decision.** uPlot, which draws on a canvas. It has no dependencies, is under the MIT license, and adds 50 KB of code (22 KB
compressed) in a file of its own, loaded with the first chart. It works with the production CSP. The larger libraries bring many
chart types that no widget uses.

uPlot only draws lines and axes. The rest is ours, in `SeriesChart.vue`: units, tooltip, legend, colours from the design tokens,
reading by keyboard, a spoken summary, and a table with the same data. A chart shows at most 12 series, the ones with the highest
peaks, and says how many were left out. From the seventh on, the lines are dashed, because there are no 12 colours that everyone can
tell apart.

**Consequences.** The canvas has no text for a screen reader, so the summary and the table have to be kept up to date with it. In
the `claude` and `ayu-dark` themes two neighbouring colours are close to each other: the legend, the tooltip and the table make up
for it, and fixing it needs chart colours of their own in the tokens. Other kinds of chart mean drawing them or changing library.
