# dji-log-viewer

The flight log viewer as a widget that an app embeds: the panels, the layouts, the timeline and the theme, drawn with egui.

It opens no window and no file, keeps no key and saves nothing. Its host gives it a session and options (`Viewer::new`), draws its parts where it wants them (`layout_bar`, `panels`, `timeline`, `toasts`), runs the work its commands start (`take_started`), and stores what must last. The standalone app, `apps/viewer`, is its first host.

A host must use the same egui version as this crate, with wgpu as egui's renderer: the map draws with it (`install_map_renderer`).
