//! The game util: games and emulation.
fn main() -> std::process::ExitCode {
    view_readers::run(view_readers::game::read)
}
