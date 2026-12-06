# dji-log-viewer-js

The DJI log viewer as a JavaScript library: a flight in a canvas of a host page, configured by
options, driven by commands, telling what happens by events. The typings of the package name
every option, command and event.

```js
import init, { createViewer } from "dji-log-viewer-js";

await init();
const viewer = await createViewer(document.querySelector("canvas"), {
  state: saved,                                 // what viewer.state() gave last time
  disabledFeatures: ["layout_edit", "export"],  // a fixed viewer
  fixed: { units: "metric" },
  layouts: [{ template: "flight" }, { name: "Mine", panels: { row: ["map", "telemetry"], shares: [2, 1] } }],
  map: { vector: null, elevation: null, satellite: null },  // no outside request
  theme: { dark: { accent: "#ff7a00" } },
  fetchKeychains: (request) => myServer.keychains(request), // or djiApi: { apiKey, endpoint }
});

await viewer.open(file.name, new Uint8Array(await file.arrayBuffer()));
await viewer.execute("playback_seek", { t: 42 });
const off = viewer.on("state_changed", () => save(viewer.state()));
viewer.destroy();
```

The page needs WebGPU or WebGL2, and, with a Content Security Policy, `wasm-unsafe-eval` and the
map's hosts.

## Build

```bash
wasm-pack build --target web --release
```

## Demo

A host page that tests the package: open a log, run commands, read the events, keep the state,
switch to a fixed viewer.

```bash
wasm-pack build --target web --release
python3 -m http.server 8765
# http://localhost:8765/demo/
```
