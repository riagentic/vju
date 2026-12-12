//! The `cad` pack's formats: one registry line each, like the core
//! table's (`registry.rs`). An extension has one owner in the whole
//! registry; a format with none is named by its content alone.
//!
//! One part per reader module, in the order `readers/src/cad.rs` asks
//! them.

#[allow(unused_imports)]
use crate::registry::{Family, Format, f};

pub const FORMATS: &[Format] = &[
    //
    // ---- drawing: 2D CAD and exchange files (readers/src/drawing.rs) ----
    //
    f("hpgl", Family::Cad, "application/vnd.hp-hpgl", "HP-GL plot", &["hpgl", "hpg", "plt", "hgl"]).text(),
    f("ifc", Family::Cad, "application/x-step", "IFC building model", &["ifc"]),
    //
    // ---- mesh: models and scenes (readers/src/mesh.rs) ----
    //
    f("off", Family::Cad, "model/x-off", "OFF mesh", &["off", "coff", "noff"]),
    f("mtl", Family::Cad, "model/mtl", "Wavefront material library", &["mtl"]),
    f("gltf", Family::Cad, "model/gltf+json", "glTF model", &["gltf"]).kind_of("json"),
    f("dae", Family::Cad, "model/vnd.collada+xml", "COLLADA scene", &["dae"]).kind_of("xml"),
    f("x3d", Family::Cad, "model/x3d+xml", "X3D scene", &["x3d"]).kind_of("xml"),
    f("vrml", Family::Cad, "model/vrml", "VRML world", &["wrl", "vrml", "x3dv"]),
    f("amf3d", Family::Cad, "application/x-amf", "AMF model", &[]).sharing(&["amf"]),
    //
    // ---- cloud: voxels, point clouds, motion and scene descriptions (readers/src/cloud.rs) ----
    //
    // `.pcd` is a Kodak Photo CD by name: a cloud is told by its header.
    f("pcdcloud", Family::Cad, "application/x-pcd", "Point Cloud Library cloud", &[]).sharing(&["pcd"]),
    f("bvh", Family::Cad, "application/x-bvh", "BVH motion capture", &["bvh"]).text(),
    f("vox", Family::Cad, "model/x-vox", "MagicaVoxel model", &["vox"]),
    //
    // ---- native: CAD applications' own files (readers/src/native.rs) ----
    //
    //
    // ---- cnc: toolpaths, print slices and stitch patterns (readers/src/cnc.rs) ----
    //
    //
    // ---- eda: electronics design (readers/src/eda.rs) ----
    //
    f("fcstd", Family::Cad, "application/x-extension-fcstd", "FreeCAD document", &["fcstd"]).kind_of("zip"),
    f("sldprt", Family::Cad, "application/sldworks", "SolidWorks document", &["sldprt", "sldasm", "slddrw"])
        .kind_of("doc"),
    f("dst", Family::Cad, "application/x-tajima-dst", "Tajima embroidery", &["dst"]),
    f("pes", Family::Cad, "application/x-brother-pes", "Brother embroidery", &["pes", "pec"]),
    f(
        "gerber",
        Family::Cad,
        "application/vnd.gerber",
        "Gerber layer",
        &["ger", "gtl", "gbl", "gto", "gbo", "gts", "gtp", "gbp", "gko", "gm1", "pho"],
    )
    // `.gbr` is a GIMP brush by name, `.gbs` a Game Boy tune: a layer under
    // either is told by its content.
    .sharing(&["gbr", "gbs"]),
    f("kicadpcb", Family::Cad, "application/x-kicad-pcb", "KiCad board", &["kicad_pcb"]),
    f("kicadmod", Family::Cad, "application/x-kicad-footprint", "KiCad footprint", &["kicad_mod"]),
    f("gds", Family::Cad, "application/x-gdsii", "GDSII layout", &["gds", "gds2", "gdsii", "sf"]),
    f("excellon", Family::Cad, "application/x-excellon", "Excellon drill file", &["drl", "xln", "drd"]),
];

/// Whole file names that are a format of this pack: lowercase,
/// `(name, format id)`.
pub const NAMES: &[(&str, &str)] = &[];
