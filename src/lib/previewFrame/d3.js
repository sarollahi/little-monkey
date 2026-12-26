/** Adds d3 to the preview's frame; see `react.tsx`. */
import * as d3 from "d3";

window.$preview.modules.d3 = { ...d3, default: d3 };
