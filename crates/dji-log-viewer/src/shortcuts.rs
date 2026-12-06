//! The shortcuts of the viewer, and how tooltips name them: with ⌘ on macOS and Ctrl elsewhere

/// Adds an empty layout
pub const NEW_LAYOUT: egui::KeyboardShortcut =
    egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, egui::Key::T);

/// A tooltip with its shortcut: "Settings (⌘,)" on macOS, "Settings (Ctrl+,)" elsewhere, keys
/// by their symbol. egui's `format_shortcut` would write `Ctrl+Comma`.
pub fn shortcut_tip(ctx: &egui::Context, text: &str, shortcut: &egui::KeyboardShortcut) -> String {
    format!("{text} ({})", shortcut_keys(ctx, shortcut))
}

/// A shortcut's keys, in the way of the system: "⌘O" on macOS, "Ctrl+O" elsewhere
pub fn shortcut_keys(ctx: &egui::Context, shortcut: &egui::KeyboardShortcut) -> String {
    let is_mac = ctx.os().is_mac();
    let names = if is_mac {
        egui::ModifierNames::SYMBOLS
    } else {
        egui::ModifierNames {
            is_short: true,
            ..egui::ModifierNames::NAMES
        }
    };
    shortcut.format(&names, is_mac)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tooltips_name_shortcuts_in_the_way_of_the_system() {
        let comma = egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, egui::Key::Comma);
        let ctx = egui::Context::default();
        ctx.set_os(egui::os::OperatingSystem::Mac);
        assert_eq!(shortcut_tip(&ctx, "Settings", &comma), "Settings (⌘,)");
        ctx.set_os(egui::os::OperatingSystem::Windows);
        assert_eq!(shortcut_tip(&ctx, "Settings", &comma), "Settings (Ctrl+,)");
        assert_eq!(
            shortcut_tip(&ctx, "Add a layout", &NEW_LAYOUT),
            "Add a layout (Ctrl+T)"
        );
    }
}
