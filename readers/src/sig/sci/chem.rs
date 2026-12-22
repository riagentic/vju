//! How the formats of `chem.rs` and `chem_data.rs` are told from their
//! content.

use super::Hit;

/// By signature: none of these has one.
pub fn magic(_head: &[u8]) -> Option<Hit> {
    None
}

/// An XML document, by its root element's local name (`text` is the
/// document's first 64 KB).
pub fn xml(root: &str, text: &str) -> Option<Hit> {
    let cml = text.contains("xml-cml.org");
    match root {
        "cml" => Some(("cml", "a CML document")),
        "CDXML" => Some(("cdxml", "a CDXML root element")),
        "molecule" | "list" if cml => Some(("cml", "a CML document")),
        _ => None,
    }
}

/// A JSON document's first 64 KB.
pub fn json(text: &str) -> Option<Hit> {
    // Indigo KET: a root of nodes that refer to molecules.
    (text.contains("\"root\"")
        && text.contains("\"nodes\"")
        && (text.contains("\"$ref\"") || text.contains("\"molecule\"")))
    .then_some(("ket", "a KET root of nodes"))
}

/// A ZIP, by its members' names.
pub fn zip(_names: &[&str]) -> Option<Hit> {
    None
}

/// An XYZ atom line: an element (or its number), then three coordinates.
fn xyz_atom(line: &str) -> bool {
    let mut w = line.split_whitespace();
    let Some(el) = w.next() else { return false };
    let element = crate::chem::element(&crate::chem::symbol(el)).is_some();
    element && w.clone().count() >= 3 && w.take(3).all(|v| v.parse::<f64>().is_ok())
}

/// Plain text (its first 64 KB, leading white space trimmed). `true`
/// marks a weak lead, one a named text format outranks.
pub fn text(text: &str) -> Option<(Hit, bool)> {
    let mut lines = text.lines();
    let first = lines.next()?.trim_end();
    if first.starts_with("$RXN") {
        return Some((("rxn", "its $RXN line"), false));
    }
    if first.starts_with('{') && text.get(..text.len().min(200)).is_some_and(|t| t.contains("s_m_m2io_version")) {
        return Some((("mae", "a Maestro version block"), false));
    }
    // A Molfile's fourth line counts its atoms and bonds and names its
    // version (the three lines before it may be empty, and trimmed away).
    if text.lines().take(4).any(|l| (l.ends_with("V2000") || l.ends_with("V3000")) && crate::chem::counts(l).is_some())
    {
        return Some(if text.contains("\n$$$$") {
            (("sdf", "Molfiles ended by $$$$"), false)
        } else {
            (("mol", "a Molfile's counts line"), false)
        });
    }
    if text.lines().take(40).any(|l| l.trim_end() == "@<TRIPOS>MOLECULE") {
        return Some((("mol2", "a Tripos molecule record"), false));
    }
    if first.starts_with("##TITLE=") {
        return Some((("jcamp", "a JCAMP-DX title record"), false));
    }
    if first.starts_with("InChI=1") {
        return Some((("inchi", "an InChI identifier"), false));
    }
    if text.lines().take(60).any(|l| l.trim() == "BEGIN IONS") {
        return Some((("mgf", "a Mascot peak list's BEGIN IONS"), false));
    }
    // CIF: a data block whose items describe a crystal (dotted mmCIF
    // items are the biologists').
    if text.lines().find(|l| !l.trim().is_empty() && !l.starts_with('#')).is_some_and(|l| l.starts_with("data_"))
        && (text.contains("\n_cell_length_a") || text.contains("\n_atom_site_") || text.contains("\n_chemical_"))
        && !text.contains("\n_atom_site.")
    {
        return Some((("cif", "a CIF data block"), false));
    }
    // XYZ: a count, a comment line, then that many atoms.
    if first.trim().parse::<u32>().is_ok_and(|n| n > 0) {
        let atoms: Vec<&str> = text.lines().skip(2).take(3).collect();
        if !atoms.is_empty()
            && atoms.iter().all(|l| {
                // Whole numbers alone are another list (a disc's tracks).
                xyz_atom(l)
                    && (l.trim_start().starts_with(|c: char| c.is_ascii_alphabetic())
                        || l.split_whitespace().nth(1).is_some_and(|x| x.contains('.')))
            })
        {
            return Some((("xyz", "an atom count, then atoms with coordinates"), false));
        }
    }
    // SMILES: every line opens with a string that parses as one, and
    // most of them use what words never do (a bond, a branch, a ring).
    let rows: Vec<&str> =
        text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')).take(24).collect();
    let strings: Vec<&str> = rows.iter().map(|l| l.split_whitespace().next().unwrap_or("")).collect();
    // One line alone must look like nothing else: a double bond and a branch.
    let alone = |s: &str| s.len() >= 8 && s.contains('=') && s.contains('(');
    if (strings.len() >= 2 || strings.first().is_some_and(|s| alone(s)))
        && strings.iter().all(|s| crate::chem::smiles_atoms(s).is_some())
        && strings.iter().filter(|s| s.contains(['=', '#', '(', '[']) || s.bytes().any(|c| c.is_ascii_digit())).count()
            * 2
            >= strings.len()
    {
        return Some((("smiles", "lines that parse as SMILES"), false));
    }
    None
}
