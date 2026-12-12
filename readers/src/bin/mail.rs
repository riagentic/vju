//! The mail util: mail.
fn main() -> std::process::ExitCode {
    view_readers::run(view_readers::mail::read)
}
