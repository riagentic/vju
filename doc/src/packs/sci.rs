//! The `sci` pack's formats: one registry line each, like the core
//! table's (`registry.rs`). An extension has one owner in the whole
//! registry; a format with none is named by its content alone.
//!
//! Two families live here: `Geo` (maps and geodata) and `Sci` (biology,
//! chemistry, astronomy, medicine). The lines keep the order of the
//! readers' modules (`readers/src/geo_*.rs`, then the sciences').

use crate::registry::{Family, Format, f};

pub const FORMATS: &[Format] = &[
    // ---- maps: tracks, shapes and features written as text ----
    f("gpx", Family::Geo, "application/gpx+xml", "GPX track", &["gpx"]).kind_of("xml").sharing(&["xml"]),
    f("kml", Family::Geo, "application/vnd.google-earth.kml+xml", "KML map", &["kml"]).kind_of("xml").sharing(&["xml"]),
    f("kmz", Family::Geo, "application/vnd.google-earth.kmz", "KMZ map", &["kmz"]).kind_of("zip").sharing(&["zip"]),
    f("geojson", Family::Geo, "application/geo+json", "GeoJSON", &["geojson", "geojsonl", "geojsons"])
        .kind_of("json")
        .sharing(&["json"]),
    f("topojson", Family::Geo, "application/json", "TopoJSON", &["topojson"]).kind_of("json").sharing(&["json"]),
    f("gml", Family::Geo, "application/gml+xml", "GML features", &["gml"]).kind_of("xml").sharing(&["xml"]),
    f("osm", Family::Geo, "application/vnd.openstreetmap.data+xml", "OpenStreetMap XML", &["osm"])
        .kind_of("xml")
        .sharing(&["xml"]),
    f("tcx", Family::Geo, "application/vnd.garmin.tcx+xml", "Garmin TCX activity", &["tcx"])
        .kind_of("xml")
        .sharing(&["xml"]),
    f("wkt", Family::Geo, "text/plain", "WKT geometry", &["wkt"]).text().sharing(&["txt"]),
    f("igc", Family::Geo, "application/vnd.fai.igc", "IGC flight log", &["igc"]).text(),
    f("nmea", Family::Geo, "application/vnd.nmea.nmea", "NMEA log", &["nmea"]).text().sharing(&["txt", "log"]),
    f("ozi", Family::Geo, "text/plain", "OziExplorer track or waypoints", &["wpt"]).text().sharing(&["plt"]),
    // ---- maps: binary shapes, tracks, tiles and point clouds ----
    f("shp", Family::Geo, "application/x-esri-shape", "Shapefile", &["shp", "shx"]),
    f("fit", Family::Geo, "application/vnd.ant.fit", "Garmin FIT activity", &["fit"]),
    f("wkb", Family::Geo, "application/octet-stream", "WKB geometry", &["wkb"]).text(),
    f("osmpbf", Family::Geo, "application/vnd.openstreetmap.data+pbf", "OpenStreetMap PBF", &["pbf"]),
    f("pmtiles", Family::Geo, "application/vnd.pmtiles", "PMTiles archive", &["pmtiles"]),
    f("las", Family::Geo, "application/vnd.las", "LAS point cloud", &["las", "laz"]),
    // ---- maps: elevation grids and what places a picture on the earth ----
    f("hgt", Family::Geo, "application/octet-stream", "SRTM elevation", &["hgt"]),
    f("asciigrid", Family::Geo, "text/plain", "ESRI ASCII grid", &[]).text().sharing(&["asc"]),
    f("surfer", Family::Geo, "application/octet-stream", "Surfer grid", &["grd"]).text(),
    f("prj", Family::Geo, "text/plain", "Coordinate system", &["prj"]).text(),
    f("worldfile", Family::Geo, "text/plain", "World file", &["tfw", "pgw", "jgw", "gfw", "bpw"])
        .text()
        .sharing(&["wld"]),
    // ---- biology ----
    f(
        "fasta",
        Family::Sci,
        "text/x-fasta",
        "FASTA sequences",
        &["fasta", "fa", "fna", "faa", "ffn", "frn", "fas", "a2m", "a3m"],
    )
    .text()
    .sharing(&["txt", "gz"]),
    f("fastq", Family::Sci, "text/x-fastq", "FASTQ reads", &["fastq", "fq"]).text().sharing(&["txt", "gz"]),
    f("fai", Family::Sci, "text/plain", "FASTA index", &["fai"]).text(),
    f("twobit", Family::Sci, "application/x-2bit", "2bit genome", &["2bit"]),
    f("genbank", Family::Sci, "text/x-genbank", "GenBank record", &["gbk", "genbank", "gbff", "gpff"])
        .text()
        .sharing(&["gb", "txt", "gz"]),
    f("embl", Family::Sci, "text/x-embl", "EMBL record", &["embl"]).text().sharing(&["txt", "dat"]),
    f("sam", Family::Sci, "text/x-sam", "SAM alignments", &["sam"]).text().sharing(&["txt"]),
    f("bam", Family::Sci, "application/x-bam", "BAM alignments", &["bam"]),
    f("vcfv", Family::Sci, "text/x-vcf", "VCF variants", &[]).text().sharing(&["vcf", "gz"]),
    f("bed", Family::Sci, "text/x-bed", "BED intervals", &["bed", "bedgraph", "bdg"]).text().sharing(&["txt", "gz"]),
    f("gff", Family::Sci, "text/x-gff3", "GFF features", &["gff", "gff3"]).text().sharing(&["txt", "gz"]),
    f("gtf", Family::Sci, "text/x-gtf", "GTF features", &["gtf"]).text().sharing(&["txt", "gz"]),
    f("newick", Family::Sci, "text/x-newick", "Newick tree", &["nwk", "newick", "tre", "tree"])
        .text()
        .sharing(&["txt"]),
    f("pdb", Family::Sci, "chemical/x-pdb", "PDB structure", &["pdb", "ent"]).text().sharing(&["txt", "gz"]),
    f("mmcif", Family::Sci, "chemical/x-mmcif", "mmCIF structure", &["mmcif", "mcif"]).text().sharing(&["cif", "gz"]),
    // ---- chemistry ----
    f("mol", Family::Sci, "chemical/x-mdl-molfile", "MDL Molfile", &["mol"]).text().sharing(&["txt"]),
    f("sdf", Family::Sci, "chemical/x-mdl-sdfile", "SDF structures", &["sdf", "sd"]).text().sharing(&["txt"]),
    f("mol2", Family::Sci, "chemical/x-mol2", "Tripos MOL2", &["mol2"]).text(),
    f("xyz", Family::Sci, "chemical/x-xyz", "XYZ molecule", &["xyz"]).text().sharing(&["txt"]),
    f("cml", Family::Sci, "chemical/x-cml", "Chemical Markup Language", &["cml"]).kind_of("xml").sharing(&["xml"]),
    f("smiles", Family::Sci, "chemical/x-daylight-smiles", "SMILES list", &["smiles"]).text().sharing(&["smi", "txt"]),
    f("inchi", Family::Sci, "chemical/x-inchi", "InChI identifiers", &["inchi"]).text().sharing(&["txt"]),
    f("pqr", Family::Sci, "chemical/x-pqr", "PQR structure", &["pqr"]).text(),
    f("gro", Family::Sci, "chemical/x-gromacs", "GROMACS structure", &["gro"]).text(),
    f("cif", Family::Sci, "chemical/x-cif", "CIF crystal structure", &["cif"]).text().sharing(&["txt"]),
    f("jcamp", Family::Sci, "chemical/x-jcamp-dx", "JCAMP-DX spectrum", &["jdx", "dx", "jcamp", "jcm"])
        .text()
        .sharing(&["txt"]),
    f("mgf", Family::Sci, "text/plain", "Mascot peak list", &["mgf"]).text().sharing(&["txt"]),
    // ---- medicine ----
    f("dcm", Family::Sci, "application/dicom", "DICOM image", &["dcm", "dicom"]),
    f("nifti", Family::Sci, "application/x-nifti", "NIfTI volume", &["nii"]).sharing(&["hdr", "gz"]),
    f("analyze", Family::Sci, "application/x-analyze", "Analyze 7.5 volume", &[]).sharing(&["hdr"]),
    f("nrrd", Family::Sci, "application/x-nrrd", "NRRD volume", &["nrrd", "nhdr"]),
    f("metaimage", Family::Sci, "application/x-metaimage", "MetaImage volume", &["mha", "mhd"]),
    f("edf", Family::Sci, "application/x-edf", "EDF biosignal recording", &["edf"]),
    f("bdf", Family::Sci, "application/x-bdf", "BDF biosignal recording", &["bdf"]),
    // ---- astronomy and physics ----
    f("fits", Family::Sci, "application/fits", "FITS data", &["fits", "fts"]).sharing(&["fit", "gz"]),
    f("votable", Family::Sci, "application/x-votable+xml", "VOTable", &["vot", "votable"])
        .kind_of("xml")
        .sharing(&["xml"]),
    f("root", Family::Sci, "application/x-root", "ROOT file", &["root"]),
    f("tle", Family::Sci, "text/plain", "Orbital elements (TLE)", &["tle"]).text().sharing(&["txt"]),
];

/// Whole file names that are a format of this pack: lowercase,
/// `(name, format id)`.
pub const NAMES: &[(&str, &str)] = &[];
