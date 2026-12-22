// The launcher: the app is the library, so `ax dev` can hot-patch all of it.
// A release build on Windows is a window app: no console opens with it.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
use aio_shell::Start;
use aio_shell::desktop::{Item, Tray};

/// The tray keeps the window ready: closing it (or Esc) hides it, so the
/// next `vju <file>` shows at once. Quit is the tray's own last item.
static MENU: [Item; 1] = [Item::run("Open…", app::open_dialog)];

fn main() -> std::process::ExitCode {
    if let Some(code) = app::as_util() {
        return code;
    }
    match window() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("Error: {e:?}");
            std::process::ExitCode::FAILURE
        }
    }
}

fn window() -> std::io::Result<()> {
    let cfg = aio::config!();
    let Start::Run(dirs) = aio_shell::start(&cfg, aio::app_version!())? else { return Ok(()) };
    _ = app::SOURCE.set(aio::Source::for_app(&cfg, &dirs)?);
    aio_shell::run(
        app::App,
        aio_shell::Window {
            width: 900,
            height: 640,
            tray: Some(Tray { close_to_tray: true, menu: &MENU, ..Default::default() }),
            ..aio_shell::Window::of(&cfg)
        },
        &dirs,
    )
}
