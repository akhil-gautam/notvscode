#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rgba {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Rgba {
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self {
            r: r as f32 / 255.0,
            g: g as f32 / 255.0,
            b: b as f32 / 255.0,
            a: 1.0,
        }
    }

    /// `#rgb`, `#rgba`, `#rrggbb`, `#rrggbbaa` (case-insensitive). Anything else → None.
    pub fn parse(s: &str) -> Option<Self> {
        let hex = s.strip_prefix('#')?;
        let nib = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
        let b = hex.as_bytes();
        let (r, g, bl, a) = match b.len() {
            3 | 4 => {
                let v: Vec<u8> = b.iter().map(|&c| nib(c)).collect::<Option<_>>()?;
                (
                    v[0] * 17,
                    v[1] * 17,
                    v[2] * 17,
                    if b.len() == 4 { v[3] * 17 } else { 255 },
                )
            }
            6 | 8 => {
                let byte = |i: usize| Some(nib(b[i])? * 16 + nib(b[i + 1])?);
                (
                    byte(0)?,
                    byte(2)?,
                    byte(4)?,
                    if b.len() == 8 { byte(6)? } else { 255 },
                )
            }
            _ => return None,
        };
        Some(Self {
            r: r as f32 / 255.0,
            g: g as f32 / 255.0,
            b: bl as f32 / 255.0,
            a: a as f32 / 255.0,
        })
    }

    /// `#rrggbb`, or `#rrggbbaa` when not opaque (lowercase), as VS Code's `Color.toString`.
    /// Alpha is rounded to 3 decimals first, like VS Code's `RGBA`.
    pub fn to_hex(&self) -> String {
        let ch = |v: f32| (v as f64 * 255.0).round().clamp(0.0, 255.0) as u8;
        let a3 = ((self.a as f64).clamp(0.0, 1.0) * 1000.0 + 0.5).floor() / 1000.0;
        let rgb = format!("#{:02x}{:02x}{:02x}", ch(self.r), ch(self.g), ch(self.b));
        if a3 == 1.0 {
            rgb
        } else {
            format!("{rgb}{:02x}", (a3 * 255.0 + 0.5).floor() as u8)
        }
    }
}
