//! The DJI log viewer as a JavaScript library: `createViewer(canvas, options)` draws a flight in
//! a canvas of the host's page; the host runs commands with `execute`, listens to events with
//! `on`, and keeps what `state()` gives. The options and the events are JSON: their conversion
//! is in plain Rust, tested on any target; only the glue with the page needs the browser.

pub mod events;
pub mod options;
#[cfg(target_arch = "wasm32")]
mod web;

/// The TypeScript types of the options, the commands and the events, in the package's typings
pub const TYPESCRIPT: &str = r##"
/** A part of the viewer a host may switch off. A group switches its members off: `layout_edit`
 * those of the panels. */
export type Feature =
  | "layout_tabs"
  | "layout_edit"
  | "panel_add"
  | "panel_close"
  | "panel_move"
  | "panel_maximize"
  | "timeline"
  | "export"
  | "shortcuts"
  | "toasts";

export type ThemeChoice = "dark" | "light" | "system";
export type Units = "metric" | "kmh" | "imperial";
export type Template = "flight" | "battery" | "controls" | "navigation" | "data";

/** A panel by its id: "map", "telemetry", "attitude", "sticks", "events", "details", "frames", or a chart,
 * "chart_height", "chart_speed", "chart_battery"… An unknown id is left out. */
export type PanelId = string;

/** Panels and how they share their room. */
export type PanelNode =
  | PanelId
  | { row: PanelNode[]; shares?: number[] }
  | { column: PanelNode[]; shares?: number[] }
  | { tabs: PanelNode[] }
  | { grid: PanelNode[] };

/** A layout: a template, its own panels, or its panels with the template to reset them to. */
export interface LayoutSpec {
  name?: string;
  template?: Template;
  panels?: PanelNode;
  /** What its map shows: its template's, or everything in 2D, without */
  map?: MapOverlays;
}

/** What a layout shows of its map: in 3D or 2D, and what is over it. Each one left out is on,
 * but `three_d`. */
export interface MapOverlays {
  three_d?: boolean;
  status?: boolean;
  values?: boolean;
  attitude?: boolean;
  battery?: boolean;
  obstacles?: boolean;
  gimbal?: boolean;
  traffic?: boolean;
  sticks?: boolean;
}

/** A server of map tiles, and the credit its terms ask for. */
export interface TileServer {
  /** With {z}, {x} and {y} in it */
  url: string;
  credit: string;
  credit_url: string;
  /** 256 by default */
  tile_size?: number;
  /** 19 by default */
  max_zoom?: number;
  /** For vector tiles, the schema of their layers: "openmaptiles" by default */
  schema?: "openmaptiles" | "mapbox_streets";
}

/** Where the map's tiles come from. A source set to null leaves it out: no imagery draws the land
 * in a plain color, no elevation leaves it flat, no vector tiles leave out the buildings; all three
 * null, the map makes no request. A source left out is the viewer's own. */
export interface MapSources {
  /** Vector tiles, for the map and the buildings: of OpenMapTiles' schema, OpenFreeMap's by
   * default, or of Mapbox Streets v8's */
  vector?: TileServer | null;
  /** Elevation in Terrarium's encoding */
  elevation?: TileServer | null;
  /** Raster imagery draped on the land, Esri World Imagery by default */
  imagery?: TileServer | null;
}

/** Colors as "#rrggbb" or "#rrggbbaa", over the viewer's own. */
export interface ThemeTokens {
  accent?: string;
  chrome?: string;
  bg?: string;
  panel?: string;
  controls?: string;
  sunken?: string;
  /** Four levels, the strongest first */
  ink?: [string, string, string, string];
  line?: string;
  wash?: string;
  warning?: string;
  error?: string;
  success?: string;
}

/** The keychains of an encrypted log, as the DJI API gives them. `KeychainFeaturePoint` and
 * `KeychainsRequest`, what the DJI API is asked, are the parser's, below. */
export type Keychains = KeychainFeaturePoint[][];

export interface ViewerOptions {
  /** What `viewer.state()` gave earlier */
  state?: ViewerState;
  disabledFeatures?: Feature[];
  /** Settings chosen for the user: they win over the state, and leave the viewer's controls */
  fixed?: { theme?: ThemeChoice; units?: Units; sticks?: boolean };
  /** The layouts of the first launch and of a reset; the state's win while `layout_edit` is on */
  layouts?: LayoutSpec[];
  /** The templates the user may add a layout from: all by default */
  templates?: Template[];
  /** The panels the user may add: all by default */
  panels?: PanelId[];
  map?: MapSources;
  theme?: { dark?: ThemeTokens; light?: ThemeTokens };
  /** The keychains of encrypted logs from the DJI API, through `endpoint`: browsers get no answer
   * from the DJI API itself (CORS) */
  djiApi?: { apiKey: string; endpoint?: string };
  /** The keychains of encrypted logs from the host, which may hold the DJI key on its server.
   * Called for each request until one gives keychains. */
  fetchKeychains?: (request: KeychainsRequest) => Promise<Keychains>;
}

/** What a viewer keeps between visits: opaque, versioned */
export type ViewerState = { [key: string]: unknown };

export type CommandId =
  | "flight_open"
  | "flight_close"
  | "flight_export"
  | "flight_summary"
  | "channel_list"
  | "channel_values"
  | "telemetry_at"
  | "event_list"
  | "playback_seek"
  | "playback_play"
  | "playback_pause"
  | "playback_set_speed"
  | "playback_step_event"
  | "playback_step_flight_mode"
  | "selection_set"
  | "selection_clear"
  | "layout_list"
  | "layout_open"
  | "layout_add"
  | "theme_set"
  | "units_set"
  | "map_imagery_set"
  | "map_view_set";

/** A command's description, with the JSON schema of its parameters */
export interface CommandSpec {
  id: CommandId;
  title: string;
  summary: string;
  params: object;
  readOnly: boolean;
  requiresFlight: boolean;
}

/** The error of a command: the promise of `execute` rejects with it */
export interface CommandError extends Error {
  code:
    | "unknown_command"
    | "invalid_params"
    | "unavailable"
    | "not_found"
    | "unknown_format"
    | "parse"
    | "pending"
    | "network"
    | "internal";
  /** What people can do about it */
  fix?: string;
}

export interface ViewerEvents {
  "finished": { id: CommandId; ok: boolean; result?: unknown; error?: { code: string; message: string; fix?: string } };
  "notified": { message: string; tone: "neutral" | "accent" | "warning" | "error" };
  "flight_loaded": {};
  "flight_closed": {};
  "flight_failed": { error: { code: string; message: string; fix?: string } };
  "keychains_needed": { error: { code: string; message: string; fix?: string } };
  "playhead_changed": { t: number };
  "playing_changed": { playing: boolean };
  "speed_changed": { speed: number };
  "selection_changed": { selection: [number, number] | null };
  "layout_changed": { index: number; name: string };
  "state_changed": {};
}

export interface Viewer {
  /** Runs a command: its result, or a `CommandError` */
  execute(id: CommandId, params?: object, file?: { name: string; bytes: Uint8Array }): Promise<unknown>;
  /** Opens a log: its keychains, if the host has them, spare the fetch */
  open(name: string, bytes: Uint8Array, keychains?: Keychains): Promise<unknown>;
  /** Calls `listener` on each event of that name, or on every one with "*"; gives the function
   * that stops it. The event's name is in its `type`. */
  on<K extends keyof ViewerEvents>(event: K, listener: (event: ViewerEvents[K] & { type: K }) => void): () => void;
  on(event: "*", listener: (event: { type: keyof ViewerEvents; [key: string]: unknown }) => void): () => void;
  /** What to keep for next time, to give back in the options */
  state(): ViewerState;
  /** Every command a host can run */
  commands(): CommandSpec[];
  /** Switches features off, the others on */
  setDisabledFeatures(features: Feature[]): void;
  /** Frees the canvas, the GPU's resources and the listeners */
  destroy(): void;
}

/** Starts a viewer in `canvas`: resolves once it draws */
export function createViewer(canvas: HTMLCanvasElement, options?: ViewerOptions): Promise<Viewer>;
"##;
