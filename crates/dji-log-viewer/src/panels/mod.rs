//! The panels, as tiles the user can split, move and tab. A panel reads the session and asks for
//! commands; it never changes the session itself nor talks to another panel.

use std::sync::Arc;

use egui::{Stroke, Ui, WidgetText};
use egui_tiles::{Behavior, SimplificationOptions, TabState, TileId, Tiles, UiResponse};
use flight_model::FlightLog;
use flight_session::{Call, Session};

use crate::features::{Feature, Features};
use crate::theme;
use crate::ui::icons::Icon;
use crate::ui::widgets;
use crate::units::Units;

mod attitude;
pub mod charts;
mod details;
mod events;
pub mod frames;
pub use events::kind_label as event_label;
pub mod map;
mod proximity;
mod pyramid;
pub(crate) mod scene;
mod states;
mod sticks;
mod telemetry;

/// A panel. Saved by its id (`map`, `chart_height`), never by its place in the enum.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(from = "String", into = "String")]
pub enum Pane {
    Map,
    Chart(charts::Chart),
    Telemetry,
    Attitude,
    Sticks,
    /// The obstacles around the aircraft, from above
    Proximity,
    Events,
    Details,
    /// The frames of the log as a table
    Frames,
    /// Saved by a newer version, or no longer there: dropped from the layout
    Unknown,
}

/// The panels the user can add, by group
pub const CATALOG: [(&str, &[Pane]); 4] = [
    ("Map", &[Pane::Map]),
    (
        "Charts",
        &[
            Pane::Chart(charts::Chart::Height),
            Pane::Chart(charts::Chart::Speed),
            Pane::Chart(charts::Chart::DistanceToHome),
            Pane::Chart(charts::Chart::Battery),
            Pane::Chart(charts::Chart::FlightTime),
            Pane::Chart(charts::Chart::Voltage),
            Pane::Chart(charts::Chart::Current),
            Pane::Chart(charts::Chart::Temperature),
            Pane::Chart(charts::Chart::Cells(1)),
            Pane::Chart(charts::Chart::Attitude),
            Pane::Chart(charts::Chart::Gimbal),
            Pane::Chart(charts::Chart::Sticks),
            Pane::Chart(charts::Chart::Signal),
            Pane::Chart(charts::Chart::Gps),
            Pane::Chart(charts::Chart::Rtk),
            Pane::Chart(charts::Chart::Obstacles),
            Pane::Chart(charts::Chart::States),
        ],
    ),
    (
        "Instruments",
        &[
            Pane::Attitude,
            Pane::Sticks,
            Pane::Proximity,
            Pane::Telemetry,
        ],
    ),
    ("Lists", &[Pane::Events, Pane::Details, Pane::Frames]),
];

impl Pane {
    pub fn title(self) -> &'static str {
        match self {
            Pane::Map => "Map",
            Pane::Chart(chart) => chart.title(),
            Pane::Telemetry => "Telemetry",
            Pane::Attitude => "Attitude",
            Pane::Sticks => "Sticks",
            Pane::Proximity => "Proximity",
            Pane::Events => "Events",
            Pane::Details => "Details",
            Pane::Frames => "Frames",
            Pane::Unknown => "Unknown",
        }
    }

    pub fn icon(self) -> Icon {
        match self {
            Pane::Map => Icon::Map,
            Pane::Chart(charts::Chart::States) => Icon::Lanes,
            Pane::Chart(_) => Icon::Chart,
            Pane::Telemetry => Icon::Gauge,
            Pane::Attitude => Icon::Aircraft,
            Pane::Sticks => Icon::Sticks,
            Pane::Proximity => Icon::Proximity,
            Pane::Events => Icon::List,
            Pane::Details => Icon::Info,
            Pane::Frames => Icon::Table,
            Pane::Unknown => Icon::Warning,
        }
    }

    /// The id it is saved by
    pub fn id(self) -> String {
        match self {
            Pane::Map => "map".into(),
            Pane::Chart(chart) => format!("chart_{}", chart.id()),
            Pane::Telemetry => "telemetry".into(),
            Pane::Attitude => "attitude".into(),
            Pane::Sticks => "sticks".into(),
            Pane::Proximity => "proximity".into(),
            Pane::Events => "events".into(),
            Pane::Details => "details".into(),
            Pane::Frames => "frames".into(),
            Pane::Unknown => "unknown".into(),
        }
    }

    /// Whether the flight has something to show in it: the catalog shows the others disabled
    pub fn has_data(self, flight: Option<&FlightLog>) -> bool {
        match (self, flight) {
            (Pane::Chart(chart), Some(flight)) => chart.has_data(flight),
            (Pane::Sticks, Some(flight)) => sticks::has_sticks(flight),
            (Pane::Proximity, Some(flight)) => proximity::has_obstacles(flight),
            _ => true,
        }
    }
}

impl From<String> for Pane {
    fn from(id: String) -> Self {
        CATALOG
            .iter()
            .flat_map(|(_, panes)| panes.iter())
            .copied()
            // The cells of the second pack, which the catalog lists as the cells
            .chain([Pane::Chart(charts::Chart::Cells(2))])
            .find(|pane| pane.id() == id)
            .unwrap_or(Pane::Unknown)
    }
}

impl From<Pane> for String {
    fn from(pane: Pane) -> Self {
        pane.id()
    }
}

/// A layout the app has ready
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Template {
    Flight,
    Battery,
    Controls,
    Navigation,
    Data,
}

impl Template {
    /// In the order of the default layouts: the whole flight first, then by subject
    pub const ALL: [Template; 5] = [
        Template::Flight,
        Template::Battery,
        Template::Controls,
        Template::Navigation,
        Template::Data,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Template::Flight => "Flight",
            Template::Battery => "Battery",
            Template::Controls => "Controls",
            Template::Navigation => "Navigation",
            Template::Data => "Data",
        }
    }

    pub fn detail(self) -> &'static str {
        match self {
            Template::Flight => "Map, states, telemetry, events, details",
            Template::Battery => "Charge, voltage, current and cells",
            Template::Controls => "Sticks, attitude and gimbal",
            Template::Navigation => "Height, speed, GPS and obstacles",
            Template::Data => "Every frame in a table, with the map and the events",
        }
    }

    pub fn icon(self) -> Icon {
        match self {
            Template::Flight => Icon::Aircraft,
            Template::Battery => Icon::Battery,
            Template::Controls => Icon::Sticks,
            Template::Navigation => Icon::Navigation,
            Template::Data => Icon::Table,
        }
    }

    /// Its panels, in the format a host gives its own layouts in
    pub fn panels(self) -> Node {
        use charts::Chart::*;
        let chart = |chart| Node::Panel(Pane::Chart(chart));
        let charts = |list: &[charts::Chart]| list.iter().map(|&c| chart(c)).collect();
        match self {
            // The whole flight: the map, large, above the states and the events side by side,
            // both in view; the details down the right side. The values at the playhead are
            // over the map; the charts are in the layouts of their subjects.
            Template::Flight => Node::row(
                vec![
                    Node::column(
                        vec![
                            Node::Panel(Pane::Map),
                            Node::row(vec![chart(States), Node::Panel(Pane::Events)], &[1.8, 1.0]),
                        ],
                        &[2.5, 1.0],
                    ),
                    Node::Panel(Pane::Details),
                ],
                &[3.0, 1.0],
            ),
            Template::Battery => Node::column(
                vec![
                    Node::row(vec![chart(Battery), chart(FlightTime)], &[2.0, 1.0]),
                    Node::Grid {
                        grid: charts(&[Voltage, Current, Temperature, Cells(1)]),
                    },
                ],
                &[1.0, 2.0],
            ),
            Template::Controls => Node::column(
                vec![
                    Node::row(
                        vec![Node::Panel(Pane::Sticks), Node::Panel(Pane::Attitude)],
                        &[],
                    ),
                    chart(Sticks),
                    chart(Attitude),
                    chart(Gimbal),
                ],
                &[1.6, 1.0, 1.0, 1.0],
            ),
            // The map, large, with the obstacles around the aircraft; height and speed beside, in
            // view, the distance, GPS, radio link and obstacles in tabs below
            Template::Navigation => Node::row(
                vec![
                    Node::column(
                        vec![Node::Panel(Pane::Map), Node::Panel(Pane::Proximity)],
                        &[1.6, 1.0],
                    ),
                    Node::column(
                        vec![
                            chart(Height),
                            chart(Speed),
                            Node::Tabs {
                                tabs: charts(&[DistanceToHome, Gps, Signal, Obstacles]),
                            },
                        ],
                        &[],
                    ),
                ],
                &[1.3, 1.0],
            ),
            // The frames as rows across the whole width, for their columns; where the aircraft
            // is and what happened above them
            Template::Data => Node::column(
                vec![
                    Node::row(
                        vec![Node::Panel(Pane::Map), Node::Panel(Pane::Events)],
                        &[2.4, 1.0],
                    ),
                    Node::Panel(Pane::Frames),
                ],
                &[1.0, 1.0],
            ),
        }
    }

    /// What its map shows: everything over the whole flight, no sticks to follow the path, the
    /// least in 2D beside the frames
    pub fn map(self) -> map::MapOverlays {
        let all = map::MapOverlays::default();
        match self {
            Template::Flight | Template::Battery | Template::Controls => all,
            Template::Navigation => map::MapOverlays {
                sticks: false,
                ..all
            },
            Template::Data => map::MapOverlays {
                three_d: false,
                status: true,
                values: false,
                attitude: false,
                battery: false,
                obstacles: false,
                gimbal: false,
                traffic: true,
                sticks: false,
            },
        }
    }

    /// The tree of tiles, under `id`
    pub fn tree(self, id: egui::Id) -> egui_tiles::Tree<Pane> {
        self.panels().tree(id)
    }
}

/// Panels and how they share their room: a layout as data. In JSON, a panel is its id
/// (`"map"`), and a group an object: `{"row": [...], "shares": [3, 1]}`, `{"column": [...]}`,
/// `{"tabs": [...]}` or `{"grid": [...]}`.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(untagged)]
pub enum Node {
    Panel(Pane),
    /// Side by side, each taking its share of the width: equal shares without
    Row {
        row: Vec<Node>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        shares: Vec<f32>,
    },
    /// One above the other, each taking its share of the height
    Column {
        column: Vec<Node>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        shares: Vec<f32>,
    },
    /// Tabs, the first one open
    Tabs {
        tabs: Vec<Node>,
    },
    /// A grid, of two columns while two panels show
    Grid {
        grid: Vec<Node>,
    },
}

impl Node {
    pub fn row(row: Vec<Node>, shares: &[f32]) -> Node {
        Node::Row {
            row,
            shares: shares.to_vec(),
        }
    }

    pub fn column(column: Vec<Node>, shares: &[f32]) -> Node {
        Node::Column {
            column,
            shares: shares.to_vec(),
        }
    }

    /// Its tree of tiles, under `id`; panels unknown to this version are left out
    pub fn tree(&self, id: egui::Id) -> egui_tiles::Tree<Pane> {
        let mut tiles = Tiles::default();
        match self.insert(&mut tiles) {
            Some(root) => egui_tiles::Tree::new(id, root, tiles),
            None => egui_tiles::Tree::empty(id),
        }
    }

    /// Its children first, then itself; nothing for a group left without a known panel
    fn insert(&self, tiles: &mut Tiles<Pane>) -> Option<TileId> {
        fn children(tiles: &mut Tiles<Pane>, nodes: &[Node]) -> Vec<TileId> {
            nodes.iter().filter_map(|node| node.insert(tiles)).collect()
        }
        // The shares of the children kept, a share staying with its node
        fn kept(nodes: &[Node], shares: &[f32]) -> Vec<f32> {
            nodes
                .iter()
                .zip(shares.iter().copied().chain(std::iter::repeat(1.0)))
                .filter(|(node, _)| node.has_panel())
                .map(|(_, share)| share)
                .collect()
        }
        let (tile, children, shares) = match self {
            Node::Panel(Pane::Unknown) => return None,
            Node::Panel(pane) => return Some(tiles.insert_pane(*pane)),
            Node::Tabs { tabs } => {
                let tabs = children(tiles, tabs);
                return (!tabs.is_empty()).then(|| tiles.insert_tab_tile(tabs));
            }
            Node::Grid { grid } => {
                let grid = children(tiles, grid);
                return (!grid.is_empty()).then(|| tiles.insert_grid_tile(grid));
            }
            Node::Row { row, shares } => {
                let ids = children(tiles, row);
                if ids.is_empty() {
                    return None;
                }
                (
                    tiles.insert_horizontal_tile(ids.clone()),
                    ids,
                    kept(row, shares),
                )
            }
            Node::Column { column, shares } => {
                let ids = children(tiles, column);
                if ids.is_empty() {
                    return None;
                }
                (
                    tiles.insert_vertical_tile(ids.clone()),
                    ids,
                    kept(column, shares),
                )
            }
        };
        if let Some(egui_tiles::Tile::Container(egui_tiles::Container::Linear(linear))) =
            tiles.get_mut(tile)
        {
            if shares.iter().any(|&share| share != 1.0) {
                for (child, share) in children.into_iter().zip(shares) {
                    linear.shares.set_share(child, share);
                }
            }
        }
        Some(tile)
    }

    /// Whether a panel this version knows is in it
    fn has_panel(&self) -> bool {
        match self {
            Node::Panel(pane) => *pane != Pane::Unknown,
            Node::Row { row: nodes, .. }
            | Node::Column { column: nodes, .. }
            | Node::Tabs { tabs: nodes }
            | Node::Grid { grid: nodes } => nodes.iter().any(Node::has_panel),
        }
    }
}

/// The columns of a grid: two, or one when a single tile shows (the others hidden by full
/// screen)
const GRID_COLUMNS: usize = 2;

/// The panels of a tree
pub fn panes(tree: &egui_tiles::Tree<Pane>) -> Vec<Pane> {
    tree.tiles
        .tiles()
        .filter_map(|tile| match tile {
            egui_tiles::Tile::Pane(pane) if *pane != Pane::Unknown => Some(*pane),
            _ => None,
        })
        .collect()
}

/// Adds `pane` as a tab of the group `to`, else beside everything on the right
pub fn add_pane(tree: &mut egui_tiles::Tree<Pane>, to: Option<TileId>, pane: Pane) {
    if panes(tree).is_empty() {
        *tree = egui_tiles::Tree::new_tabs(tree.id(), vec![pane]);
        return;
    }
    let id = tree.tiles.insert_pane(pane);
    if let Some(egui_tiles::Tile::Container(egui_tiles::Container::Tabs(tabs))) =
        to.and_then(|to| tree.tiles.get_mut(to))
    {
        tabs.add_child(id);
        tabs.set_active(id);
        return;
    }
    let tabs = tree.tiles.insert_tab_tile(vec![id]);
    match tree.root {
        Some(root)
            if matches!(
                tree.tiles.get(root),
                Some(egui_tiles::Tile::Container(egui_tiles::Container::Linear(linear)))
                    if linear.dir == egui_tiles::LinearDir::Horizontal
            ) =>
        {
            if let Some(egui_tiles::Tile::Container(container)) = tree.tiles.get_mut(root) {
                container.add_child(tabs);
            }
        }
        Some(root) => tree.root = Some(tree.tiles.insert_horizontal_tile(vec![root, tabs])),
        None => tree.root = Some(tabs),
    }
}

/// Shows the tab of `pane`
pub fn show_pane(tree: &mut egui_tiles::Tree<Pane>, pane: Pane) {
    tree.make_active(|_, tile| matches!(tile, egui_tiles::Tile::Pane(p) if *p == pane));
}

/// The color of the panels' tab bar, lighter than a wash: the open tab, of the content's color,
/// stands out just enough. The open layout tab has it too, to flow into the bar
pub fn bar_color() -> egui::Color32 {
    theme::over(theme::wash().gamma_multiply(0.6), theme::bg())
}

/// A button of a tab bar: an icon with a rounded wash on hover, or while its menu is `open`
fn bar_button(ui: &mut Ui, icon: Icon, tooltip: &str, open: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(BAR_BUTTON, ui.available_height()),
        egui::Sense::click(),
    );
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tooltip));
    let painter = ui.painter();
    let lit = open || response.hovered();
    if lit {
        painter.rect_filled(
            egui::Rect::from_center_size(rect.center(), egui::Vec2::splat(BAR_BUTTON - 2.0)),
            egui::CornerRadius::same(theme::CONTROL_RADIUS),
            theme::wash_hover(),
        );
    }
    crate::ui::icons::paint(
        painter,
        egui::Rect::from_center_size(rect.center(), egui::Vec2::splat(14.0)),
        icon,
        if lit { theme::ink() } else { theme::ink_3() },
    );
    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(tooltip)
}

/// Shows the group `tile` alone: every other branch on the way to the root is hidden
pub fn maximize(tree: &mut egui_tiles::Tree<Pane>, tile: TileId) {
    restore(tree);
    let mut child = tile;
    while let Some(parent) = tree.tiles.parent_of(child) {
        let siblings: Vec<TileId> = match tree.tiles.get(parent) {
            Some(egui_tiles::Tile::Container(container)) => container
                .children()
                .copied()
                .filter(|&c| c != child)
                .collect(),
            _ => Vec::new(),
        };
        for sibling in siblings {
            tree.tiles.set_visible(sibling, false);
        }
        // A grid of fixed columns (saved before they followed what shows) would keep the
        // empty ones
        if let Some(egui_tiles::Tile::Container(egui_tiles::Container::Grid(grid))) =
            tree.tiles.get_mut(parent)
        {
            grid.layout = egui_tiles::GridLayout::Auto;
        }
        child = parent;
    }
}

/// Shows every tile again
pub fn restore(tree: &mut egui_tiles::Tree<Pane>) {
    let ids: Vec<TileId> = tree.tiles.tile_ids().collect();
    for id in ids {
        tree.tiles.set_visible(id, true);
    }
}

/// What the user did to the tiles of a layout, applied once it is drawn
pub enum Edit {
    /// Shows a group of tabs alone
    Maximize(TileId),
    /// Shows every group again
    Restore,
    /// Adds a panel to a group of tabs
    Add { to: TileId, pane: Pane },
    /// Shows a panel already in the layout
    Show(Pane),
    /// Moves a panel to another layout, by its index
    Move { tile: TileId, to: usize },
}

/// What panels see while they draw
pub struct Panels<'a> {
    pub session: &'a Session,
    pub map: &'a mut map::MapView,
    pub charts: &'a mut charts::ChartsView,
    /// The ground's channels of the open flight, once known
    pub ground: Option<&'a Arc<FlightLog>>,
    pub frames: &'a mut frames::FramesView,
    pub units: Units,
    /// The serial numbers shown only by their ends
    pub hide_serials: bool,
    pub features: &'a Features,
    /// The panels the user may add: all of them without
    pub catalog: Option<&'a [Pane]>,
    pub switches: map::Switches,
    /// Commands the panels ask for, run once the frame is drawn
    pub calls: &'a mut Vec<Call>,
    /// The panels in this layout, checked in the catalog
    pub present: Vec<Pane>,
    /// The names of the other layouts, with their index, for Move to
    pub others: Vec<(usize, String)>,
    pub edits: &'a mut Vec<Edit>,
    /// The group of tabs shown alone, over the whole layout
    pub maximized: Option<TileId>,
    /// The open tabs drawn this frame, where the layout's tab must not merge with them
    pub open_tabs: Vec<egui::Rect>,
}

/// The height of the tab bars of the panels
const TAB_BAR_HEIGHT: f32 = 32.0;
/// The side of a tab's close button
const CLOSE_SIZE: f32 = 14.0;
/// Between the close button and the tab's right edge
const CLOSE_MARGIN: f32 = 4.0;
/// Room on each side of a tab's centered title: the close button fits in it on the right,
/// shown on hover without moving the title
const TAB_PAD: f32 = CLOSE_SIZE + CLOSE_MARGIN + 4.0;
/// The buttons at the right of a tab bar, side by side
const BAR_BUTTON: f32 = 22.0;
/// Room between the buttons and the bar's right edge
const BAR_BUTTONS_PAD: f32 = 5.0;

impl Behavior<Pane> for Panels<'_> {
    #[profiling::function]
    fn pane_ui(&mut self, ui: &mut Ui, _tile_id: TileId, pane: &mut Pane) -> UiResponse {
        if *pane == Pane::Map && self.session.flight().is_some() {
            map::ui(
                ui,
                self.map,
                self.session,
                self.ground.map(|g| &**g),
                self.units,
                self.switches,
                self.calls,
            );
            return UiResponse::None;
        }
        // A chart runs closer to its panel's edges: its axes have room of their own
        let margin = match pane {
            Pane::Chart(_) => egui::Margin {
                left: 6,
                right: 10,
                top: 4,
                bottom: 4,
            },
            _ => egui::Margin::same(12),
        };
        egui::Frame::new().inner_margin(margin).show(ui, |ui| {
            ui.set_min_size(ui.available_size());
            match (pane, self.session.flight()) {
                (Pane::Chart(chart), Some(_)) => charts::ui(
                    ui,
                    self.charts,
                    self.session,
                    self.ground,
                    self.units,
                    self.calls,
                    chart,
                ),
                (Pane::Attitude, Some(flight)) => attitude::ui(ui, flight, self.session.playhead()),
                (Pane::Sticks, Some(flight)) => sticks::ui(ui, flight, self.session.playhead()),
                (Pane::Proximity, Some(flight)) => {
                    proximity::ui(ui, flight, self.session.playhead(), self.units)
                }
                (Pane::Telemetry, Some(flight)) => {
                    telemetry::ui(ui, flight, self.ground, self.session, self.units)
                }
                (Pane::Events, Some(flight)) => {
                    events::ui(ui, flight, self.session.playhead(), self.calls)
                }
                (Pane::Details, Some(flight)) => {
                    details::ui(ui, flight, self.units, self.hide_serials)
                }
                (Pane::Frames, Some(_)) => {
                    let export = self.features.has(Feature::Export);
                    frames::ui(
                        ui,
                        self.frames,
                        self.session,
                        self.units,
                        self.calls,
                        export,
                    )
                }
                (Pane::Unknown, _) => {}
                (pane, Some(_)) => {
                    widgets::placeholder(ui, pane.icon(), pane.title(), "Coming in the viewer v0.1")
                }
                (pane, None) => {
                    widgets::placeholder(ui, pane.icon(), pane.title(), "No flight open")
                }
            }
        });
        UiResponse::None
    }

    fn tab_title_for_pane(&mut self, pane: &Pane) -> WidgetText {
        pane.title().into()
    }

    fn retain_pane(&mut self, pane: &Pane) -> bool {
        *pane != Pane::Unknown
    }

    fn is_tab_closable(&self, _tiles: &Tiles<Pane>, _tile_id: TileId) -> bool {
        self.features.has(Feature::PanelClose)
    }

    fn is_tile_draggable(&self, _tiles: &Tiles<Pane>, _tile_id: TileId) -> bool {
        self.features.has(Feature::PanelMove)
    }

    fn tab_ui(
        &mut self,
        tiles: &mut Tiles<Pane>,
        ui: &mut Ui,
        id: egui::Id,
        tile_id: TileId,
        state: &TabState,
    ) -> egui::Response {
        let title = match tiles.get(tile_id) {
            Some(egui_tiles::Tile::Pane(pane)) => pane.title(),
            _ => "",
        };
        let font = theme::body(13.0);
        let galley =
            ui.painter()
                .layout_no_wrap(title.to_owned(), font, egui::Color32::PLACEHOLDER);
        let width = galley.size().x + 2.0 * TAB_PAD;
        let (_, rect) = ui.allocate_space(egui::vec2(width, ui.available_height()));
        let draggable = self.is_tile_draggable(tiles, tile_id);
        let sense = if draggable {
            egui::Sense::click_and_drag()
        } else {
            egui::Sense::click()
        };
        let response = ui.interact(rect, id, sense);
        response.widget_info(|| {
            egui::WidgetInfo::selected(egui::Role::Tab, ui.is_enabled(), state.active, title)
        });
        let hovered = ui.rect_contains_pointer(rect);
        if ui.is_rect_visible(rect) && !state.is_being_dragged {
            let painter = ui.painter();
            let line = Stroke::new(1.0, theme::line());
            // The lines are translucent: none is drawn over another. A tab draws the line on
            // its right only, the one on its left is the previous tab's.
            if state.active {
                self.open_tabs.push(rect);
                // Cut out of the strip: the color of the content, over the line below
                painter.rect_filled(rect, 0.0, theme::bg());
                painter.vline(rect.right() - 0.5, rect.y_range(), line);
            } else {
                // Above the line below
                let above = rect.top()..=rect.bottom() - 1.0;
                if hovered {
                    let wash = egui::Rect::from_x_y_ranges(
                        rect.left()..=rect.right() - 1.0,
                        above.clone(),
                    );
                    painter.rect_filled(wash, 0.0, theme::wash());
                }
                painter.vline(rect.right() - 0.5, above, line);
            }
            let ink = if state.active {
                theme::ink()
            } else if hovered {
                theme::ink_2()
            } else {
                theme::ink_3()
            };
            painter.galley(rect.center() - galley.size() / 2.0, galley, ink);
        }
        // The close button shows while the pointer is over the tab
        let mut over_close = false;
        if state.closable && hovered && !state.is_being_dragged {
            let close = egui::Rect::from_center_size(
                egui::pos2(
                    rect.right() - CLOSE_MARGIN - CLOSE_SIZE / 2.0,
                    rect.center().y,
                ),
                egui::Vec2::splat(CLOSE_SIZE),
            );
            let button = ui
                .interact(close, id.with("close"), egui::Sense::click())
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text("Close");
            over_close = button.hovered();
            button.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Close"));
            let painter = ui.painter();
            let color = if button.hovered() {
                painter.rect_filled(
                    close,
                    egui::CornerRadius::same(theme::CONTROL_RADIUS),
                    theme::wash_hover(),
                );
                theme::ink()
            } else {
                theme::ink_3()
            };
            // The icon's cross is half its square: 6 points
            crate::ui::icons::paint(painter, close.shrink(1.0), Icon::Close, color);
            if button.clicked() && self.on_tab_close(tiles, tile_id) {
                tiles.remove(tile_id);
            }
        }
        if response.clicked_by(egui::PointerButton::Middle) && state.closable {
            tiles.remove(tile_id);
        }
        // The hand of a button over the close button, not the grab of the tab
        let response = if draggable && !over_close {
            response.on_hover_cursor(egui::CursorIcon::Grab)
        } else {
            response
        };
        self.on_tab_button(tiles, tile_id, response)
    }

    fn on_tab_button(
        &mut self,
        tiles: &mut Tiles<Pane>,
        tile_id: TileId,
        response: egui::Response,
    ) -> egui::Response {
        let close = self.features.has(Feature::PanelClose);
        let others = self.features.has(Feature::PanelMove) && !self.others.is_empty();
        if !matches!(tiles.get(tile_id), Some(egui_tiles::Tile::Pane(_))) || !(close || others) {
            return response;
        }
        widgets::context_menu(&response, 180.0, |ui| {
            if close && widgets::menu_row(ui, None, "Close", None, false).clicked() {
                tiles.remove(tile_id);
                ui.close();
            }
            if others {
                if close {
                    widgets::menu_separator(ui);
                }
                widgets::menu_heading(ui, "Move to");
                for (index, name) in &self.others {
                    if widgets::menu_row(ui, None, name, None, false).clicked() {
                        self.edits.push(Edit::Move {
                            tile: tile_id,
                            to: *index,
                        });
                        ui.close();
                    }
                }
            }
        });
        response
    }

    fn top_bar_right_ui(
        &mut self,
        _tiles: &Tiles<Pane>,
        ui: &mut Ui,
        tile_id: TileId,
        _tabs: &egui_tiles::Tabs,
        _scroll_offset: &mut f32,
    ) {
        // Called before the tabs: the line below the strip, that the open tab cuts through
        let bar = ui.max_rect();
        let painter = ui.painter();
        painter.hline(
            bar.x_range(),
            bar.bottom() - 0.5,
            Stroke::new(1.0, theme::line()),
        );
        // The buttons, right to left, side by side: full screen, then add
        let add_id = ui.make_persistent_id(("add_panel", tile_id));
        ui.spacing_mut().item_spacing.x = 0.0;
        ui.add_space(BAR_BUTTONS_PAD);
        let maximized = self.maximized == Some(tile_id);
        let (icon, tip) = if maximized {
            (Icon::Restore, "Restore the layout")
        } else {
            (Icon::Maximize, "Show this alone")
        };
        // A layout saved maximized can always show its other groups again
        let can = maximized || self.features.has(Feature::PanelMaximize);
        if can && bar_button(ui, icon, tip, false).clicked() {
            self.edits.push(if maximized {
                Edit::Restore
            } else {
                Edit::Maximize(tile_id)
            });
        }
        if !self.features.has(Feature::PanelAdd) {
            return;
        }
        let open = egui::Popup::is_id_open(ui.ctx(), add_id);
        let response = bar_button(ui, Icon::Add, "Add a panel here", open);
        ui.add_space(BAR_BUTTONS_PAD);
        egui::Popup::menu(&response)
            .id(add_id)
            .gap(2.0)
            .align(egui::RectAlign::BOTTOM_END)
            .frame(widgets::popup_frame())
            .show(|ui| {
                let flight = self.session.flight().map(|f| &**f);
                if let Some(pane) = catalog_menu(ui, &self.present, flight, self.catalog) {
                    self.edits.push(if self.present.contains(&pane) {
                        Edit::Show(pane)
                    } else {
                        Edit::Add { to: tile_id, pane }
                    });
                }
            });
    }

    fn simplification_options(&self) -> SimplificationOptions {
        SimplificationOptions {
            all_panes_must_have_tabs: true,
            ..SimplificationOptions::default()
        }
    }

    fn grid_auto_column_count(&self, visible: usize, _rect: egui::Rect, _gap: f32) -> usize {
        visible.clamp(1, GRID_COLUMNS)
    }

    fn gap_width(&self, _style: &egui::Style) -> f32 {
        1.0
    }

    fn tab_bar_height(&self, _style: &egui::Style) -> f32 {
        TAB_BAR_HEIGHT
    }

    fn tab_bar_color(&self, _visuals: &egui::Visuals) -> egui::Color32 {
        bar_color()
    }

    fn resize_stroke(&self, ui: &Ui, resize_id: egui::Id, state: egui::HighlightState) -> Stroke {
        ui.resize_line_stroke(resize_id, state, Stroke::new(1.0, theme::line()))
    }

    fn drag_preview_color(&self, _visuals: &egui::Visuals) -> egui::Color32 {
        theme::accent().gamma_multiply(0.15)
    }
}

/// The catalog as a menu, the panels already there checked, those without data in the flight
/// disabled. Returns the one chosen.
pub fn catalog_menu(
    ui: &mut Ui,
    present: &[Pane],
    flight: Option<&FlightLog>,
    catalog: Option<&[Pane]>,
) -> Option<Pane> {
    let mut chosen = None;
    ui.set_width(220.0);
    // Taller than a small window: it scrolls
    let max_height = (ui.ctx().content_rect().height() - 120.0).max(200.0);
    egui::ScrollArea::vertical()
        .max_height(max_height)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing = egui::Vec2::new(0.0, 2.0);
            for (index, (group, panes)) in offered(catalog).into_iter().enumerate() {
                if index > 0 {
                    ui.add_space(4.0);
                }
                widgets::menu_heading(ui, group);
                for pane in panes {
                    let checked = present.contains(&pane);
                    let enabled = pane.has_data(flight);
                    let row = ui.add_enabled_ui(enabled, |ui| {
                        widgets::menu_row(ui, Some(pane.icon()), pane.title(), None, checked)
                    });
                    let row = row.inner.on_disabled_hover_text(NO_DATA);
                    if row.clicked() {
                        chosen = Some(pane);
                    }
                }
            }
        });
    if chosen.is_some() {
        ui.close();
    }
    chosen
}

/// The groups of the catalog with the panels the host offers, all of them without
fn offered(catalog: Option<&[Pane]>) -> Vec<(&'static str, Vec<Pane>)> {
    CATALOG
        .iter()
        .map(|(group, panes)| {
            let panes = panes
                .iter()
                .copied()
                .filter(|pane| catalog.is_none_or(|catalog| catalog.contains(pane)))
                .collect::<Vec<_>>();
            (*group, panes)
        })
        .filter(|(_, panes)| !panes.is_empty())
        .collect()
}

/// Why a panel of the catalog is disabled
const NO_DATA: &str = "No data in this flight";

/// The catalog as a grid of cards, for an empty layout. Returns the panel chosen.
pub fn catalog_grid(
    ui: &mut Ui,
    flight: Option<&FlightLog>,
    catalog: Option<&[Pane]>,
) -> Option<Pane> {
    let mut chosen = None;
    let rect = ui.available_rect_before_wrap();
    let card = egui::Vec2::new(132.0, 92.0);
    let gap = 10.0;
    let all: Vec<Pane> = offered(catalog)
        .into_iter()
        .flat_map(|(_, panes)| panes)
        .collect();
    if all.is_empty() {
        return None;
    }
    let columns = (((rect.width() - 48.0 + gap) / (card.x + gap)).floor() as usize)
        .clamp(1, 5)
        .min(all.len());
    let rows = all.len().div_ceil(columns);
    let width = columns as f32 * (card.x + gap) - gap;
    let height = 56.0 + rows as f32 * (card.y + gap) - gap;
    let top = (rect.center().y - height / 2.0).max(rect.top() + 24.0);
    let painter = ui.painter();
    painter.text(
        egui::pos2(rect.center().x, top + 10.0),
        egui::Align2::CENTER_CENTER,
        "This layout is empty",
        theme::semibold(16.0),
        theme::ink(),
    );
    painter.text(
        egui::pos2(rect.center().x, top + 32.0),
        egui::Align2::CENTER_CENTER,
        "Choose a panel to add.",
        theme::body(13.0),
        theme::ink_3(),
    );
    let left = rect.center().x - width / 2.0;
    for (index, pane) in all.into_iter().enumerate() {
        let (row, column) = (index / columns, index % columns);
        let min = egui::pos2(
            left + column as f32 * (card.x + gap),
            top + 56.0 + row as f32 * (card.y + gap),
        );
        let cell = egui::Rect::from_min_size(min, card);
        let enabled = pane.has_data(flight);
        let card = widgets::card(ui, cell, pane.icon(), pane.title(), enabled);
        if card.on_disabled_hover_text(NO_DATA).clicked() {
            chosen = Some(pane);
        }
    }
    ui.allocate_rect(rect, egui::Sense::hover());
    chosen
}
