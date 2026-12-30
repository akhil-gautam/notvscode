use nv_perf::baseline::{Baselines, Run, compare, update};
use nv_perf::collect::{from_criterion, from_probe};
use nv_perf::fixture::{
    FIXTURE_VERSION, ensure_million_lines, ensure_one_gb, prune_old_versions, write_lines,
};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const USAGE: &str = "usage: perf-gate <subcommand> [options]\nsubcommands:\n  check --baselines <file> --run <file> [--targets]\n  update --baselines <file> --run <file> [--only a,b]\n  merge --out <file> <run.json>...\n  fixtures --dir <dir> [--small] [--prune]\n  collect --criterion <dir> [--probe <dir>] --out <file>";

struct CliError(String);

type CliResult<T> = Result<T, CliError>;

fn arg_value(flag: &str, v: Option<&String>) -> CliResult<PathBuf> {
    v.map(PathBuf::from)
        .ok_or_else(|| CliError(format!("missing value for {flag}")))
}

fn write_text_atomic(path: &Path, text: &str) -> io::Result<()> {
    let tmp = path.with_extension(format!("json.{}.tmp", std::process::id()));
    fs::write(&tmp, text)?;
    fs::rename(&tmp, path)
}

fn read_baselines(path: &Path) -> CliResult<Baselines> {
    let text =
        fs::read_to_string(path).map_err(|e| CliError(format!("read {}: {e}", path.display())))?;
    Baselines::parse(&text).map_err(|e| CliError(format!("parse {}: {e}", path.display())))
}

fn read_run(path: &Path) -> CliResult<Run> {
    let text =
        fs::read_to_string(path).map_err(|e| CliError(format!("read {}: {e}", path.display())))?;
    Run::parse(&text).map_err(|e| CliError(format!("parse {}: {e}", path.display())))
}

fn cmd_check(args: &[String]) -> CliResult<u8> {
    let mut baselines = None;
    let mut run = None;
    let mut targets = false;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--baselines" => {
                baselines = Some(arg_value("--baselines", args.get(i + 1))?);
                i += 2;
            }
            "--run" => {
                run = Some(arg_value("--run", args.get(i + 1))?);
                i += 2;
            }
            "--targets" => {
                targets = true;
                i += 1;
            }
            other => return Err(CliError(format!("unknown argument `{other}`"))),
        }
    }
    let base_path = baselines.ok_or_else(|| CliError("--baselines is required".into()))?;
    let run_path = run.ok_or_else(|| CliError("--run is required".into()))?;
    let base = read_baselines(&base_path)?;
    let run = read_run(&run_path)?;
    let report = compare(&base, &run, targets);
    print!("{}", report.render());
    Ok(if report.failed() { 1 } else { 0 })
}

fn cmd_update(args: &[String]) -> CliResult<u8> {
    let mut baselines = None;
    let mut run = None;
    let mut only: Option<Vec<String>> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--baselines" => {
                baselines = Some(arg_value("--baselines", args.get(i + 1))?);
                i += 2;
            }
            "--run" => {
                run = Some(arg_value("--run", args.get(i + 1))?);
                i += 2;
            }
            "--only" => {
                let val = args
                    .get(i + 1)
                    .ok_or_else(|| CliError("missing value for --only".into()))?;
                only = Some(
                    val.split(',')
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                        .collect(),
                );
                i += 2;
            }
            other => return Err(CliError(format!("unknown argument `{other}`"))),
        }
    }
    let base_path = baselines.ok_or_else(|| CliError("--baselines is required".into()))?;
    let run_path = run.ok_or_else(|| CliError("--run is required".into()))?;
    let mut base = read_baselines(&base_path)?;
    let run = read_run(&run_path)?;
    let changed = match update(&mut base, &run, only.as_deref()) {
        Ok(changed) => changed,
        Err(e) => {
            eprintln!("perf-gate: {e}");
            return Ok(2);
        }
    };
    write_text_atomic(&base_path, &base.to_json())
        .map_err(|e| CliError(format!("write {}: {e}", base_path.display())))?;
    for name in changed {
        println!("{name}");
    }
    Ok(0)
}

fn cmd_merge(args: &[String]) -> CliResult<u8> {
    let mut out = None;
    let mut inputs = Vec::new();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--out" => {
                out = Some(arg_value("--out", args.get(i + 1))?);
                i += 2;
            }
            other if other.starts_with("--") => {
                return Err(CliError(format!("unknown argument `{other}`")));
            }
            _ => {
                inputs.push(PathBuf::from(&args[i]));
                i += 1;
            }
        }
    }
    let out_path = out.ok_or_else(|| CliError("--out is required".into()))?;
    if inputs.is_empty() {
        return Err(CliError("merge needs at least one run file".into()));
    }
    let mut merged = Run::default();
    for p in &inputs {
        merged.merge(read_run(p)?);
    }
    write_text_atomic(&out_path, &merged.to_json())
        .map_err(|e| CliError(format!("write {}: {e}", out_path.display())))?;
    Ok(0)
}

fn cmd_fixtures(args: &[String]) -> CliResult<u8> {
    let mut dir = None;
    let mut small = false;
    let mut prune = false;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--dir" => {
                dir = Some(arg_value("--dir", args.get(i + 1))?);
                i += 2;
            }
            "--small" => {
                small = true;
                i += 1;
            }
            "--prune" => {
                prune = true;
                i += 1;
            }
            other => return Err(CliError(format!("unknown argument `{other}`"))),
        }
    }
    let dir = dir.ok_or_else(|| CliError("--dir is required".into()))?;
    fs::create_dir_all(&dir).map_err(|e| CliError(format!("create {}: {e}", dir.display())))?;
    if prune {
        prune_old_versions(&dir).map_err(|e| CliError(format!("prune {}: {e}", dir.display())))?;
    }

    let million_name = format!("million-lines-v{FIXTURE_VERSION}.rs");
    let gb_name = format!("one-gb-v{FIXTURE_VERSION}.rs");
    let hundred_k_name = format!("lines-100000-v{FIXTURE_VERSION}.rs");

    let paths = if small {
        let p1 = dir.join(&million_name);
        let p2 = dir.join(&gb_name);
        let p3 = dir.join(&hundred_k_name);
        write_lines(&p1, 1_000, 1)
            .and_then(|_| write_lines(&p2, 1_000, 2))
            .and_then(|_| write_lines(&p3, 1_000, 7))
            .map(|_| (p1, p2, p3))
    } else {
        ensure_million_lines(&dir)
            .and_then(|p1| {
                ensure_one_gb(&dir).map(|p2| {
                    let p3 = dir.join(&hundred_k_name);
                    (p1, p2, p3)
                })
            })
            .and_then(|(p1, p2, p3)| write_lines(&p3, 100_000, 7).map(|_| (p1, p2, p3)))
    };
    let (p1, p2, p3) = paths.map_err(|e| CliError(format!("fixtures: {e}")))?;
    println!("{}", p1.display());
    println!("{}", p2.display());
    println!("{}", p3.display());
    Ok(0)
}

fn cmd_collect(args: &[String]) -> CliResult<u8> {
    let mut criterion = None;
    let mut probe = None;
    let mut out = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--criterion" => {
                criterion = Some(arg_value("--criterion", args.get(i + 1))?);
                i += 2;
            }
            "--probe" => {
                probe = Some(arg_value("--probe", args.get(i + 1))?);
                i += 2;
            }
            "--out" => {
                out = Some(arg_value("--out", args.get(i + 1))?);
                i += 2;
            }
            other => return Err(CliError(format!("unknown argument `{other}`"))),
        }
    }
    let criterion = criterion.ok_or_else(|| CliError("--criterion is required".into()))?;
    let out = out.ok_or_else(|| CliError("--out is required".into()))?;
    let mut run =
        from_criterion(&criterion).map_err(|e| CliError(format!("collect criterion: {e}")))?;
    if let Some(probe_dir) = probe {
        let probe_run =
            from_probe(&probe_dir).map_err(|e| CliError(format!("collect probe: {e}")))?;
        run.merge(probe_run);
    }
    write_text_atomic(&out, &run.to_json())
        .map_err(|e| CliError(format!("write {}: {e}", out.display())))?;
    Ok(0)
}

fn run() -> CliResult<u8> {
    let mut args = std::env::args().skip(1);
    let Some(sub) = args.next() else {
        return Err(CliError(USAGE.into()));
    };
    let rest: Vec<String> = args.collect();
    match sub.as_str() {
        "check" => cmd_check(&rest),
        "update" => cmd_update(&rest),
        "merge" => cmd_merge(&rest),
        "fixtures" => cmd_fixtures(&rest),
        "collect" => cmd_collect(&rest),
        other => Err(CliError(format!("unknown subcommand `{other}`\n{USAGE}"))),
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(code) => ExitCode::from(code),
        Err(err) => {
            eprintln!("perf-gate: {}\n{USAGE}", err.0);
            ExitCode::from(2)
        }
    }
}
