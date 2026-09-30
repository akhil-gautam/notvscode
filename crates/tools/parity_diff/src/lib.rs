//! Compare a notvscode screenshot with VS Code's reference screenshot, region by region.
//!
//! Both images are PNGs of the same window size at the same scale (the references are
//! 1440x900 pt at 2x). Regions are in points ([`nv_shell::layout::PARITY_REGIONS`]); a pixel
//! mismatches when any RGB channel differs by more than the tolerance.
use anyhow::{Context as _, Result, bail};
use std::{fs::File, io::BufWriter, path::Path};

/// An 8-bit RGBA image.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl Image {
    pub fn new(width: u32, height: u32, fill: [u8; 4]) -> Image {
        Image {
            width,
            height,
            rgba: fill.repeat((width * height) as usize),
        }
    }

    pub fn pixel(&self, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * self.width + x) * 4) as usize;
        [
            self.rgba[i],
            self.rgba[i + 1],
            self.rgba[i + 2],
            self.rgba[i + 3],
        ]
    }

    pub fn set_pixel(&mut self, x: u32, y: u32, p: [u8; 4]) {
        let i = ((y * self.width + x) * 4) as usize;
        self.rgba[i..i + 4].copy_from_slice(&p);
    }

    /// Reads any 8/16-bit gray, RGB, RGBA or palette PNG as RGBA8.
    pub fn load(path: &Path) -> Result<Image> {
        let file = File::open(path).with_context(|| format!("open {}", path.display()))?;
        let mut decoder = png::Decoder::new(std::io::BufReader::new(file));
        decoder.set_transformations(png::Transformations::normalize_to_color8());
        let mut reader = decoder.read_info()?;
        let mut buf = vec![0; reader.output_buffer_size().context("image too large")?];
        let info = reader.next_frame(&mut buf)?;
        let px = (info.width * info.height) as usize;
        let rgba = match info.color_type {
            png::ColorType::Rgba => buf[..px * 4].to_vec(),
            png::ColorType::Rgb => buf[..px * 3]
                .chunks(3)
                .flat_map(|c| [c[0], c[1], c[2], 255])
                .collect(),
            png::ColorType::GrayscaleAlpha => buf[..px * 2]
                .chunks(2)
                .flat_map(|c| [c[0], c[0], c[0], c[1]])
                .collect(),
            png::ColorType::Grayscale => buf[..px].iter().flat_map(|&g| [g, g, g, 255]).collect(),
            png::ColorType::Indexed => bail!("palette PNG was not expanded"),
        };
        Ok(Image {
            width: info.width,
            height: info.height,
            rgba,
        })
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        let file = File::create(path).with_context(|| format!("create {}", path.display()))?;
        let mut encoder = png::Encoder::new(BufWriter::new(file), self.width, self.height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.write_header()?.write_image_data(&self.rgba)?;
        Ok(())
    }
}

/// How one region compares.
#[derive(Clone, Debug, PartialEq)]
pub struct RegionDiff {
    pub name: String,
    /// Pixels compared; never 0 (an empty region is an error).
    pub total: usize,
    pub mismatched: usize,
    /// Largest channel difference seen in the region.
    pub max_delta: u8,
}

impl RegionDiff {
    pub fn ratio(&self) -> f64 {
        self.mismatched as f64 / self.total as f64
    }
}

/// When a region fails.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Thresholds {
    /// Largest per-channel difference that still matches. Dark 2026's surfaces are 7 steps
    /// apart (#121314 shell, #191a1b cards, #202122 tab strip), so this must stay below 7.
    pub tolerance: u8,
    /// Largest mismatching fraction of a whole region.
    pub max_ratio: f64,
    /// Largest mismatching fraction of one [`EDGE_BAND`] along a region's edge. A missing,
    /// extra or wrongly coloured 1pt border fills its band, whatever the region's size.
    pub max_edge_ratio: f64,
}

impl Default for Thresholds {
    fn default() -> Self {
        Thresholds {
            tolerance: 2,
            max_ratio: 0.02,
            max_edge_ratio: 0.2,
        }
    }
}

/// Width in points of the bands compared separately along each region edge.
pub const EDGE_BAND: f32 = 2.;

/// A region, its four edge bands and whether it passes [`Thresholds`].
#[derive(Clone, Debug, PartialEq)]
pub struct RegionReport {
    pub whole: RegionDiff,
    /// Top, bottom, left, right.
    pub edges: [RegionDiff; 4],
    pub failed: bool,
}

/// The four [`EDGE_BAND`]-wide bands just inside `[x, y, w, h]`: top, bottom, left, right.
pub fn edge_bands(region: [f32; 4]) -> [(&'static str, [f32; 4]); 4] {
    let [x, y, w, h] = region;
    let b = EDGE_BAND.min(w).min(h);
    [
        ("top", [x, y, w, b]),
        ("bottom", [x, y + h - b, w, b]),
        ("left", [x, y, b, h]),
        ("right", [x + w - b, y, b, h]),
    ]
}

/// Compare every region and its edge bands.
pub fn compare(
    reference: &Image,
    actual: &Image,
    regions: &[(&str, [f32; 4])],
    scale: f32,
    t: Thresholds,
) -> Result<Vec<RegionReport>> {
    regions
        .iter()
        .map(|(name, region)| {
            let whole = diff_region(reference, actual, name, *region, scale, t.tolerance)?;
            let mut edges = Vec::with_capacity(4);
            for (edge, band) in edge_bands(*region) {
                let label = format!("{name} {edge}");
                edges.push(diff_region(
                    reference,
                    actual,
                    &label,
                    band,
                    scale,
                    t.tolerance,
                )?);
            }
            let edges: [RegionDiff; 4] = edges.try_into().expect("four edges");
            let failed =
                whole.ratio() > t.max_ratio || edges.iter().any(|e| e.ratio() > t.max_edge_ratio);
            Ok(RegionReport {
                whole,
                edges,
                failed,
            })
        })
        .collect()
}

fn delta(a: [u8; 4], b: [u8; 4]) -> u8 {
    (0..3).map(|i| a[i].abs_diff(b[i])).max().unwrap_or(0)
}

/// Compare `region` (`[x, y, w, h]` in points, clipped to the image) at `scale` pixels per
/// point. The images must be the same size, and the region must cover at least one pixel.
pub fn diff_region(
    reference: &Image,
    actual: &Image,
    name: &str,
    region: [f32; 4],
    scale: f32,
    tolerance: u8,
) -> Result<RegionDiff> {
    if (reference.width, reference.height) != (actual.width, actual.height) {
        bail!(
            "size mismatch: reference {}x{}, actual {}x{}",
            reference.width,
            reference.height,
            actual.width,
            actual.height
        );
    }
    let [x, y, w, h] = region.map(|v| (v * scale).round().max(0.) as u32);
    let (x1, y1) = ((x + w).min(reference.width), (y + h).min(reference.height));
    let mut d = RegionDiff {
        name: name.to_string(),
        total: 0,
        mismatched: 0,
        max_delta: 0,
    };
    for py in y.min(y1)..y1 {
        for px in x.min(x1)..x1 {
            let dl = delta(reference.pixel(px, py), actual.pixel(px, py));
            d.total += 1;
            d.max_delta = d.max_delta.max(dl);
            if dl > tolerance {
                d.mismatched += 1;
            }
        }
    }
    if d.total == 0 {
        bail!("region {name} {region:?} covers no pixels");
    }
    Ok(d)
}

/// A picture of the differences: mismatching pixels red, the rest the reference at a
/// quarter brightness.
pub fn diff_image(reference: &Image, actual: &Image, tolerance: u8) -> Result<Image> {
    if (reference.width, reference.height) != (actual.width, actual.height) {
        bail!("size mismatch");
    }
    let mut out = Image::new(reference.width, reference.height, [0, 0, 0, 255]);
    for y in 0..reference.height {
        for x in 0..reference.width {
            let (r, a) = (reference.pixel(x, y), actual.pixel(x, y));
            let p = if delta(r, a) > tolerance {
                [255, 0, 0, 255]
            } else {
                [r[0] / 4, r[1] / 4, r[2] / 4, 255]
            };
            out.set_pixel(x, y, p);
        }
    }
    Ok(out)
}
