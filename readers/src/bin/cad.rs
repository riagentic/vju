//! The CAD util: draws a DXF/STL/OBJ, names a DWG/3DS.
fn main() -> std::process::ExitCode {
    vju_readers::run(vju_readers::cad::read)
}
