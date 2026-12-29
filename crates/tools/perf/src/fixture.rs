use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};

pub const FIXTURE_VERSION: u32 = 1;
pub const MIN_REMAINING_FREE_BYTES: u64 = 20 * 1024 * 1024 * 1024;
pub const ONE_GIB: u64 = 1_073_741_824;

const XORSCHIFT_FALLBACK_SEED: u64 = 0x9E37_79B9_7F4A_7C15;
const XORSCHIFT_MULT: u64 = 0x2545_F491_4F6C_DD1D;

pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(if seed == 0 {
            XORSCHIFT_FALLBACK_SEED
        } else {
            seed
        })
    }
    #[allow(clippy::should_implement_trait)]
    pub fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(XORSCHIFT_MULT)
    }
    pub fn below(&mut self, n: u64) -> u64 {
        if n == 0 { 0 } else { self.next() % n }
    }
}

pub fn source_line(rng: &mut Rng) -> String {
    let n = rng.below(10_000);
    let m = rng.below(10_000);
    match rng.below(8) {
        0 => format!("pub fn compute_{n}(value: usize) -> usize {{ value.wrapping_add({m}) }}"),
        1 => format!("let label_{n} = \"item-{m}\";"),
        2 => format!("if index_{n} < {m} {{ return Some(\"alpha\"); }} else {{ None }}"),
        3 => format!("fn length_of_{n}(items: &[u32]) -> usize {{ items.len() + {m} }}"),
        4 => format!("use std::collections::BTreeMap; // entry {n} of {m}"),
        5 => format!("pub struct Entry_{n} {{ pub id: u64, pub name: &'static str }} // {m}"),
        6 => format!("assert_eq!(lookup({n}), Some(\"value-{m}\"));"),
        _ => format!("let total_{n} = count + {m}; // update tick {n}"),
    }
}

fn atomic_write(
    path: &Path,
    write_body: impl FnOnce(&mut BufWriter<File>) -> io::Result<u64>,
) -> io::Result<u64> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let file_name = path.file_name().unwrap_or_default().to_string_lossy();
    let tmp = path.with_file_name(format!(".{file_name}.{}.tmp", std::process::id()));
    let result = (|| {
        let file = File::create(&tmp)?;
        let mut writer = BufWriter::new(file);
        let written = write_body(&mut writer)?;
        writer.flush()?;
        drop(writer);
        fs::rename(&tmp, path)?;
        Ok(written)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

fn atomic_write_text(path: &Path, text: &str) -> io::Result<()> {
    atomic_write(path, |w| {
        w.write_all(text.as_bytes())?;
        Ok(text.len() as u64)
    })?;
    Ok(())
}

pub fn write_lines(path: &Path, lines: u64, seed: u64) -> io::Result<u64> {
    atomic_write(path, |w| {
        let mut rng = Rng::new(seed);
        let mut written = 0u64;
        for _ in 0..lines {
            let line = source_line(&mut rng);
            w.write_all(line.as_bytes())?;
            w.write_all(b"\n")?;
            written += line.len() as u64 + 1;
        }
        Ok(written)
    })
}

pub fn write_bytes(path: &Path, bytes: u64, seed: u64) -> io::Result<u64> {
    atomic_write(path, |w| {
        let mut rng = Rng::new(seed);
        let mut written = 0u64;
        while written < bytes {
            let line = source_line(&mut rng);
            w.write_all(line.as_bytes())?;
            w.write_all(b"\n")?;
            written += line.len() as u64 + 1;
        }
        Ok(written)
    })
}

pub fn wide_root_array(items: u64) -> String {
    let mut out = String::from("[\n");
    for i in 0..items {
        out.push_str(&format!(
            "{{\"id\":{i},\"name\":\"item-{i}\",\"tags\":[\"a\",\"b\"]}}"
        ));
        if i + 1 < items {
            out.push(',');
        }
        out.push('\n');
    }
    out.push_str("]\n");
    out
}

pub fn cache_dir() -> Option<PathBuf> {
    std::env::var_os("NV_PERF_CACHE")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

fn cached_path(dir: &Path, name: &str) -> PathBuf {
    dir.join(format!("{name}-v{FIXTURE_VERSION}.rs"))
}

fn marker_path(dir: &Path, name: &str) -> PathBuf {
    dir.join(format!("{name}.len"))
}

pub fn ensure_lines_cached(dir: &Path, name: &str, lines: u64, seed: u64) -> io::Result<PathBuf> {
    fs::create_dir_all(dir)?;
    let path = cached_path(dir, name);
    if let (Ok(marker), Ok(meta)) = (
        fs::read_to_string(marker_path(dir, name)),
        fs::metadata(&path),
    ) && let Ok(recorded) = marker.trim().parse::<u64>()
        && recorded == meta.len()
        && meta.len() > 0
    {
        return Ok(path);
    }
    let written = write_lines(&path, lines, seed)?;
    atomic_write_text(&marker_path(dir, name), &format!("{written}\n"))?;
    Ok(path)
}

pub fn ensure_million_lines(dir: &Path) -> io::Result<PathBuf> {
    ensure_lines_cached(dir, "million-lines", 1_000_000, 1)
}

pub fn check_free_space(free_bytes: u64, write_bytes: u64) -> io::Result<()> {
    let remaining = free_bytes.saturating_sub(write_bytes);
    if remaining < MIN_REMAINING_FREE_BYTES {
        return Err(io::Error::other(format!(
            "refusing to write {write_bytes} bytes: only {remaining} bytes of free space would remain (need at least {MIN_REMAINING_FREE_BYTES} free space bytes after the write)"
        )));
    }
    Ok(())
}

#[cfg(unix)]
pub fn available_space(dir: &Path) -> io::Result<u64> {
    use std::os::unix::ffi::OsStrExt;
    let c_path = std::ffi::CString::new(dir.as_os_str().as_bytes()).map_err(|e| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("bad directory path: {e}"),
        )
    })?;
    let mut stat: libc::statvfs = unsafe { std::mem::zeroed() };
    let rc = unsafe { libc::statvfs(c_path.as_ptr(), &mut stat) };
    if rc != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok((stat.f_bavail as u64).saturating_mul(stat.f_frsize as u64))
}

#[cfg(not(unix))]
pub fn available_space(_dir: &Path) -> io::Result<u64> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "available_space is only implemented on unix",
    ))
}

pub fn ensure_one_gb(dir: &Path) -> io::Result<PathBuf> {
    ensure_one_gb_with_free(dir, ONE_GIB, None)
}

pub fn ensure_one_gb_with_free(
    dir: &Path,
    target_bytes: u64,
    free_bytes: Option<u64>,
) -> io::Result<PathBuf> {
    fs::create_dir_all(dir)?;
    let path = cached_path(dir, "one-gb");
    if let (Ok(marker), Ok(meta)) = (
        fs::read_to_string(marker_path(dir, "one-gb")),
        fs::metadata(&path),
    ) && let Ok(recorded) = marker.trim().parse::<u64>()
        && recorded == meta.len()
        && meta.len() >= target_bytes
    {
        return Ok(path);
    }
    let free = match free_bytes {
        Some(f) => f,
        None => available_space(dir)?,
    };
    check_free_space(free, target_bytes)?;
    let path = cached_path(dir, "one-gb");
    let written = write_bytes(&path, target_bytes, 43)?;
    atomic_write_text(&marker_path(dir, "one-gb"), &format!("{written}\n"))?;
    Ok(path)
}

pub fn prune_old_versions(dir: &Path) -> io::Result<Vec<PathBuf>> {
    let mut removed = Vec::new();
    if !dir.exists() {
        return Ok(removed);
    }
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let name: OsString = entry.file_name();
        let Some(name_str) = name.to_str() else {
            continue;
        };
        let Some(stem) = name_str.strip_suffix(".rs") else {
            continue;
        };
        let Some((_, version_str)) = stem.rsplit_once("-v") else {
            continue;
        };
        if version_str.is_empty() || !version_str.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        if version_str.parse::<u32>().ok() != Some(FIXTURE_VERSION) {
            fs::remove_file(entry.path())?;
            removed.push(entry.path());
        }
    }
    removed.sort();
    Ok(removed)
}
