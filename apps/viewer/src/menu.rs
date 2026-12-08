//! The app's menu in the system's menu bar, on macOS: the app's own menu (about, settings, hide,
//! quit), File (open, export) and the system's Window menu. Its items send what they ask for to
//! the app, which reads it each frame; their shortcuts are the menu's.

use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;

use flight_export::Format as Export;
use muda::accelerator::{Accelerator, Code, Modifiers};
use muda::{Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};

/// What an item of the menu asks for
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    About,
    Settings,
    Open,
    Export(Export),
    Quit,
}

impl Command {
    fn id(self) -> String {
        match self {
            Command::About => "about".into(),
            Command::Settings => "settings".into(),
            Command::Open => "open".into(),
            Command::Export(format) => format!("export:{}", format.title()),
            Command::Quit => "quit".into(),
        }
    }

    fn from_id(id: &str) -> Option<Command> {
        let all = [
            Command::About,
            Command::Settings,
            Command::Open,
            Command::Quit,
        ]
        .into_iter()
        .chain(Export::ALL.map(Command::Export));
        all.into_iter().find(|command| command.id() == id)
    }
}

pub struct NativeMenu {
    /// Kept alive: the menu bar shows it while it is
    _menu: Menu,
    /// Only while a flight is open
    export: Submenu,
    exporting: bool,
    commands: Receiver<Command>,
}

impl NativeMenu {
    /// Puts the menu in the menu bar; a click repaints the app, which reads it in its next frame
    pub fn install(ctx: &egui::Context) -> Option<NativeMenu> {
        let item = |command: Command, text: &str, key: Option<Code>| {
            let accelerator = key.map(|key| Accelerator::new(Modifiers::META, key));
            MenuItem::with_id(command.id(), text, true, accelerator)
        };
        let separator = PredefinedMenuItem::separator;
        let name = crate::TITLE;
        let app = Submenu::with_items(
            name,
            true,
            &[
                &item(Command::About, &format!("About {name}"), None),
                &separator(),
                &item(Command::Settings, "Settings…", Some(Code::Comma)),
                &separator(),
                &PredefinedMenuItem::services(None),
                &separator(),
                &PredefinedMenuItem::hide(None),
                &PredefinedMenuItem::hide_others(None),
                &PredefinedMenuItem::show_all(None),
                &separator(),
                &item(Command::Quit, &format!("Quit {name}"), Some(Code::KeyQ)),
            ],
        )
        .ok()?;
        let export = Submenu::new("Export", false);
        for format in Export::ALL {
            export
                .append(&item(Command::Export(format), format.title(), None))
                .ok()?;
        }
        let file = Submenu::with_items(
            "File",
            true,
            &[
                &item(Command::Open, "Open…", Some(Code::KeyO)),
                &export,
                &separator(),
                &PredefinedMenuItem::close_window(None),
            ],
        )
        .ok()?;
        let window = Submenu::with_items(
            "Window",
            true,
            &[
                &PredefinedMenuItem::minimize(None),
                &PredefinedMenuItem::maximize(None),
                &PredefinedMenuItem::fullscreen(None),
                &separator(),
                &PredefinedMenuItem::bring_all_to_front(None),
            ],
        )
        .ok()?;
        let menu = Menu::with_items(&[&app, &file, &window]).ok()?;
        menu.init_for_nsapp();
        window.set_as_windows_menu_for_nsapp();

        let (sender, commands) = channel();
        let ctx = ctx.clone();
        MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
            if let Some(command) = Command::from_id(event.id.as_ref()) {
                let _ = sender.send(command);
                ctx.request_repaint();
            }
        })));
        Some(NativeMenu {
            _menu: menu,
            export,
            exporting: false,
            commands,
        })
    }

    /// What the menu asked for since the last frame
    pub fn commands(&self) -> Vec<Command> {
        self.commands.try_iter().collect()
    }

    /// Export only while there is a flight to export
    pub fn set_exporting(&mut self, exporting: bool) {
        if self.exporting != exporting {
            self.exporting = exporting;
            self.export.set_enabled(exporting);
        }
    }
}
