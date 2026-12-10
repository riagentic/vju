//! The CAD util: draws a DXF/STL/OBJ, names a DWG/3DS.
fn main() -> std::process::ExitCode {
    view_readers::run(view_readers::cad::read)
}
