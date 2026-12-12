//! Medicine: DICOM, NIfTI, Analyze, NRRD and MetaImage volumes drawn
//! as pictures, EDF and BDF biosignals drawn as traces. What names a
//! patient is never shown.
//!
//! A volume is drawn by its three middle slices — axial, coronal,
//! sagittal — side by side in one grey picture ([`Grid::slices`]):
//! only the voxels a picture needs are ever decoded.

use crate::plot::{self, num, rd};
use crate::schema::{Body, Doc};
use crate::sci::Src;

/// The formats this module reads.
pub(crate) const IDS: &[&str] = &["dcm", "nifti", "analyze", "nrrd", "metaimage", "edf", "bdf"];

/// The view of a file of format `id`.
pub(crate) fn view(id: &str, doc: Doc, src: &Src) -> Doc {
    match id {
        "dcm" => crate::medical_dicom::dicom(doc, src),
        "nifti" | "analyze" => crate::medical_vol::nifti(doc, src),
        "nrrd" => crate::medical_vol::nrrd(doc, src),
        "metaimage" => crate::medical_vol::metaimage(doc, src),
        _ => crate::medical_edf::edf(doc, src),
    }
}

/// How one voxel's value is stored.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Sample {
    U8,
    I8,
    U16,
    I16,
    U32,
    I32,
    U64,
    I64,
    F32,
    F64,
}

impl Sample {
    pub fn bytes(self) -> usize {
        match self {
            Sample::U8 | Sample::I8 => 1,
            Sample::U16 | Sample::I16 => 2,
            Sample::U32 | Sample::I32 | Sample::F32 => 4,
            Sample::U64 | Sample::I64 | Sample::F64 => 8,
        }
    }

    /// The value at byte `at`, `None` past the end.
    pub fn at(self, b: &[u8], at: usize, le: bool) -> Option<f64> {
        Some(match self {
            Sample::U8 => f64::from(rd::u8(b, at)?),
            Sample::I8 => f64::from(rd::u8(b, at)? as i8),
            Sample::U16 => f64::from(rd::u16(b, at, le)?),
            Sample::I16 => f64::from(rd::i16(b, at, le)?),
            Sample::U32 => f64::from(rd::u32(b, at, le)?),
            Sample::I32 => f64::from(rd::i32(b, at, le)?),
            Sample::U64 => rd::u64(b, at, le)? as f64,
            Sample::I64 => rd::i64(b, at, le)? as f64,
            Sample::F32 => f64::from(rd::f32(b, at, le)?),
            Sample::F64 => rd::f64(b, at, le)?,
        })
    }
}

/// A volume as its file stores it: x fastest, then y, then z.
pub(crate) struct Grid<'a> {
    /// Voxels along x, y and z (a plain picture has one along z).
    pub dims: [usize; 3],
    /// A voxel's size along each: what keeps a slice's shape true.
    pub spacing: [f64; 3],
    pub data: &'a [u8],
    pub sample: Sample,
    pub le: bool,
    /// Values per voxel; the first is the one drawn.
    pub channels: usize,
    /// A stored value `v` means `v × slope + intercept`.
    pub scale: (f64, f64),
    /// y grows toward the top of the picture (anterior up), not down.
    pub y_up: bool,
}

/// The longest side one slice is drawn at.
const SLICE_SIDE: f64 = 512.0;
/// The gap between two slices, in pixels.
const GAP: usize = 6;

impl Grid<'_> {
    /// The value of voxel `(x, y, z)`; NaN where the data does not reach.
    pub fn value(&self, x: usize, y: usize, z: usize) -> f64 {
        let [nx, ny, _] = self.dims;
        let at = z
            .checked_mul(ny)
            .and_then(|v| v.checked_add(y))
            .and_then(|v| v.checked_mul(nx))
            .and_then(|v| v.checked_add(x))
            .and_then(|v| v.checked_mul(self.channels.max(1)))
            .and_then(|v| v.checked_mul(self.sample.bytes()));
        match at.and_then(|at| self.sample.at(self.data, at, self.le)) {
            Some(v) => v * self.scale.0 + self.scale.1,
            None => f64::NAN,
        }
    }

    /// The middle slices as one grey picture, stretched between the 1st
    /// and 99th percentiles of what they hold: the picture and the two
    /// values it was cut at. `None` when no voxel in them is finite.
    pub fn slices(&self) -> Option<(Body, f64, f64)> {
        let [nx, ny, nz] = self.dims;
        if nx == 0 || ny == 0 || nz == 0 {
            return None;
        }
        let sp = self.spacing.map(|s| if s.is_finite() && s > 0.0 { s } else { 1.0 });
        let mid = [nx / 2, ny / 2, nz / 2];
        // (axis across, axis down, whether the down axis is drawn bottom-up)
        let panels: &[(usize, usize, bool)] =
            if nz == 1 { &[(0, 1, self.y_up)] } else { &[(0, 1, self.y_up), (0, 2, true), (1, 2, true)] };
        let extent = |a: usize| self.dims[a] as f64 * sp[a];
        let longest = panels.iter().flat_map(|p| [extent(p.0), extent(p.1)]).fold(0.0, f64::max);
        let unit = sp.iter().copied().fold(f64::INFINITY, f64::min);
        // Pixels per unit of length: a voxel is a pixel when that fits.
        let k = (1.0 / unit).min(SLICE_SIDE / longest);
        let size = |a: usize| ((extent(a) * k).round() as usize).clamp(1, SLICE_SIDE as usize);
        let sizes: Vec<(usize, usize)> = panels.iter().map(|p| (size(p.0), size(p.1))).collect();
        let width = sizes.iter().map(|s| s.0).sum::<usize>() + GAP * (sizes.len() - 1);
        let height = sizes.iter().map(|s| s.1).max()?;
        let mut values = vec![f64::NAN; width * height];
        let mut left = 0;
        for ((across, down, up), (w, h)) in panels.iter().zip(&sizes) {
            let top = (height - h) / 2;
            for py in 0..*h {
                for px in 0..*w {
                    let mut at = mid;
                    // The voxel under pixel `p` of `of`, along an axis of `n`.
                    let under =
                        |p: usize, of: usize, n: usize| ((p as u128 * n as u128 / of as u128) as usize).min(n - 1);
                    at[*across] = under(px, *w, self.dims[*across]);
                    at[*down] = under(if *up { h - 1 - py } else { py }, *h, self.dims[*down]);
                    values[(top + py) * width + left + px] = self.value(at[0], at[1], at[2]);
                }
            }
            left += w + GAP;
        }
        let (lo, hi) = plot::percentiles(&values, 0.01, 0.99)?;
        Some((plot::png_body(width, height, plot::grey(&values, lo, hi), 1)?, lo, hi))
    }

    /// `doc` with the slices as its body and what they are as a fact; a
    /// volume whose data is out of reach says so.
    pub fn draw(&self, doc: Doc) -> Doc {
        let [nx, ny, nz] = self.dims;
        match self.slices() {
            Some((body, lo, hi)) => {
                let what = if nz == 1 {
                    "the picture".to_string()
                } else {
                    format!("the middle slices: axial (z {}), coronal (y {}), sagittal (x {})", nz / 2, ny / 2, nx / 2)
                };
                doc.meta("shown", format!("{what} · black {} to white {} (1st to 99th percentile)", num(lo), num(hi)))
                    .body(body)
            }
            None => doc.note("its voxel data is not in reach: only the header is shown").body(Body::None),
        }
    }
}

/// `256 × 256 × 180`.
pub(crate) fn times(dims: &[usize]) -> String {
    dims.iter().map(usize::to_string).collect::<Vec<_>>().join(" × ")
}

/// The file named `name` beside `src`, when `name` is a bare file name:
/// a header never opens a path that leaves its folder.
pub(crate) fn beside(src: &Src, name: &str) -> Option<(Vec<u8>, bool)> {
    let bare = !name.is_empty() && name != "." && name != ".." && !name.contains(['/', '\\', '\0']);
    let path = src.path.with_file_name(name);
    (bare && path.is_file()).then(|| crate::sci::head(&path, crate::sci::LOAD_CAP).ok()).flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_grid_draws_its_middle_slices_in_their_true_shape() {
        // 8 × 4 × 2 voxels of 1 × 1 × 3: axial 8×4, coronal 8×6, sagittal 4×6.
        let data: Vec<u8> = (0..64).collect();
        let g = Grid {
            dims: [8, 4, 2],
            spacing: [1.0, 1.0, 3.0],
            data: &data,
            sample: Sample::U8,
            le: true,
            channels: 1,
            scale: (2.0, 1.0),
            y_up: false,
        };
        assert_eq!(g.value(1, 0, 0), 3.0);
        assert_eq!(g.value(7, 3, 1), 127.0);
        assert!(g.value(0, 0, 2).is_nan() && g.value(usize::MAX, usize::MAX, usize::MAX).is_nan());
        let (Body::Image { width, height, .. }, lo, hi) = g.slices().unwrap() else { panic!() };
        assert_eq!((width, height), (8 + 6 + 8 + 6 + 4, 6));
        assert!(lo >= 1.0 && hi <= 127.0 && lo < hi);
        let flat = Grid { dims: [8, 4, 1], ..g };
        let (Body::Image { width, height, .. }, ..) = flat.slices().unwrap() else { panic!() };
        assert_eq!((width, height), (8, 4));
    }

    #[test]
    fn a_grid_with_no_data_or_absurd_dims_holds() {
        let g = Grid {
            dims: [usize::MAX, usize::MAX, usize::MAX],
            spacing: [f64::NAN, 0.0, -1.0],
            data: &[1, 2, 3],
            sample: Sample::I16,
            le: true,
            channels: usize::MAX,
            scale: (1.0, 0.0),
            y_up: true,
        };
        assert!(g.slices().is_none());
        let doc = g.draw(Doc::default());
        assert!(matches!(doc.body, Body::None) && doc.notes[0].contains("not in reach"));
        assert!(Grid { dims: [0, 1, 1], ..g }.slices().is_none());
    }

    #[test]
    fn a_data_file_is_opened_only_beside_its_header() {
        let f = crate::scratch::file("scan.mhd", b"h");
        std::fs::write(f.with_file_name("scan.raw"), b"voxels").unwrap();
        let src = Src::of(&f, b"h");
        assert_eq!(beside(&src, "scan.raw").map(|d| d.0).as_deref(), Some(&b"voxels"[..]));
        for bad in ["", "..", "../scan.raw", "/etc/hostname", "a\\b", "missing.raw"] {
            assert!(beside(&src, bad).is_none(), "{bad}");
        }
    }
}
