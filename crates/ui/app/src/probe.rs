use gpui::{App, WindowHandle};
use nv_shell::workbench::Workbench;
use serde::Serialize;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scenario {
    ColdStart,
    Typing,
    Scroll,
    Paint,
    Open1Gb,
    Idle,
}

impl Scenario {
    pub fn parse(s: &str) -> Option<Scenario> {
        Some(match s {
            "cold-start" => Scenario::ColdStart,
            "typing" => Scenario::Typing,
            "scroll" => Scenario::Scroll,
            "paint" => Scenario::Paint,
            "open-1gb" => Scenario::Open1Gb,
            "idle" => Scenario::Idle,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Scenario::ColdStart => "cold-start",
            Scenario::Typing => "typing",
            Scenario::Scroll => "scroll",
            Scenario::Paint => "paint",
            Scenario::Open1Gb => "open-1gb",
            Scenario::Idle => "idle",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stats {
    pub n: usize,
    pub p50: f64,
    pub p95: f64,
    pub p99: f64,
    pub max: f64,
}

impl Stats {
    pub fn of(samples: &[f64]) -> Stats {
        let mut v: Vec<f64> = samples.iter().copied().filter(|x| x.is_finite()).collect();
        v.sort_by(f64::total_cmp);
        if v.is_empty() {
            return Stats {
                n: 0,
                p50: 0.0,
                p95: 0.0,
                p99: 0.0,
                max: 0.0,
            };
        }
        let n = v.len();
        let rank = |q: f64| ((q * n as f64).ceil() as usize).clamp(1, n) - 1;
        Stats {
            n,
            p50: v[rank(0.50)],
            p95: v[rank(0.95)],
            p99: v[rank(0.99)],
            max: v[n - 1],
        }
    }
}

pub fn dropped_frames(intervals_ms: &[f64], refresh_hz: f64) -> usize {
    if !refresh_hz.is_finite() || refresh_hz <= 0.0 {
        return 0;
    }
    let limit = 1.5 * 1000.0 / refresh_hz;
    intervals_ms.iter().filter(|&&ms| ms > limit).count()
}

pub fn detect_hz(intervals_ms: &[f64]) -> Option<f64> {
    let mut v: Vec<f64> = intervals_ms
        .iter()
        .copied()
        .filter(|x| x.is_finite())
        .collect();
    if v.is_empty() {
        return None;
    }
    v.sort_by(f64::total_cmp);
    let n = v.len();
    let median = if n % 2 == 1 {
        v[n / 2]
    } else {
        (v[n / 2 - 1] + v[n / 2]) / 2.0
    };
    if median.is_finite() && median > 0.0 {
        Some(1000.0 / median)
    } else {
        None
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Report {
    pub scenario: String,
    pub metrics: BTreeMap<String, (f64, String)>,
    pub error: Option<String>,
}

impl Report {
    pub fn to_json(&self) -> String {
        #[derive(Serialize)]
        struct MetricJson<'a> {
            value: f64,
            unit: &'a str,
        }
        #[derive(Serialize)]
        struct ReportJson<'a> {
            scenario: &'a str,
            metrics: BTreeMap<&'a str, MetricJson<'a>>,
            #[serde(skip_serializing_if = "Option::is_none")]
            error: Option<&'a str>,
        }
        let metrics = self
            .metrics
            .iter()
            .map(|(name, (value, unit))| {
                (
                    name.as_str(),
                    MetricJson {
                        value: *value,
                        unit: unit.as_str(),
                    },
                )
            })
            .collect();
        serde_json::to_string(&ReportJson {
            scenario: &self.scenario,
            metrics,
            error: self.error.as_deref(),
        })
        .expect("probe report serializes")
    }
}

pub fn now_unix_ms() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64() * 1000.0)
        .unwrap_or(0.0)
}

pub fn scroll_verdict(measured_hz: f64, wanted_hz: f64) -> Result<(), String> {
    if !measured_hz.is_finite() || measured_hz < 0.8 * wanted_hz {
        return Err(format!(
            "display refreshes at ~{measured_hz:.0} Hz, {wanted_hz:.0} Hz needed"
        ));
    }
    Ok(())
}

#[cfg(target_os = "macos")]
pub fn process_start_unix_ms() -> Option<f64> {
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of::<libc::proc_bsdinfo>() as libc::c_int;
    // SAFETY: `info` points to `size` writable bytes of a `proc_bsdinfo`, which is the buffer
    // `PROC_PIDTBSDINFO` writes.
    let written = unsafe {
        libc::proc_pidinfo(
            libc::getpid(),
            libc::PROC_PIDTBSDINFO,
            0,
            (&mut info as *mut libc::proc_bsdinfo).cast::<libc::c_void>(),
            size,
        )
    };
    if written <= 0 || info.pbi_start_tvsec == 0 {
        return None;
    }
    Some(info.pbi_start_tvsec as f64 * 1000.0 + info.pbi_start_tvusec as f64 / 1000.0)
}

#[cfg(not(target_os = "macos"))]
pub fn process_start_unix_ms() -> Option<f64> {
    None
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StartupPlan {
    pub active: bool,
    pub skip_instance: bool,
    pub skip_shell_env: bool,
    pub skip_askpass: bool,
    pub skip_session: bool,
    pub skip_backup_prune: bool,
    pub skip_trust_prune: bool,
    pub stub_agents: bool,
}

pub fn startup_plan(probe_env: Option<&str>, feature_enabled: bool) -> StartupPlan {
    let active = feature_enabled && probe_env.is_some();
    StartupPlan {
        active,
        skip_instance: active,
        skip_shell_env: active,
        skip_askpass: active,
        skip_session: active,
        skip_backup_prune: active,
        skip_trust_prune: active,
        stub_agents: active,
    }
}

fn same_path(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(x), Ok(y)) => x == y,
        _ => false,
    }
}

pub fn probe_home_refusal(home: Option<&Path>, passwd_home: Option<&Path>) -> Result<(), String> {
    let Some(home) = home.filter(|p| !p.as_os_str().is_empty()) else {
        return Err("probe requires a non-empty isolated HOME".to_string());
    };
    if let Some(real) = passwd_home.filter(|p| !p.as_os_str().is_empty())
        && same_path(home, real)
    {
        return Err(format!("probe refuses real user HOME {}", home.display()));
    }
    Ok(())
}

pub fn typing_samples_verdict(recorded: usize, expected: usize) -> Result<(), String> {
    if expected == 0 || recorded.saturating_mul(10) < expected.saturating_mul(9) {
        Err("latency not recorded".to_string())
    } else {
        Ok(())
    }
}

pub fn paint_rows_verdict(laid_out: usize) -> Result<(), String> {
    if laid_out < 100 {
        Err(format!("fewer than 100 rows laid out: {laid_out}"))
    } else {
        Ok(())
    }
}

pub fn stub_warning_text(probe_env: Option<&str>) -> Option<String> {
    probe_env.map(|v| {
        format!("notvscode: ignoring NOTVSCODE_PROBE={v} in a build without the `probe` feature")
    })
}

pub fn startup_refusal_report(probe_env: Option<&str>, message: &str) -> Report {
    let name = probe_env
        .map(|s| {
            Scenario::parse(s)
                .map(|sc| sc.name().to_string())
                .unwrap_or_else(|| s.to_string())
        })
        .unwrap_or_else(|| "probe".to_string());
    Report {
        scenario: name.to_string(),
        metrics: BTreeMap::new(),
        error: Some(message.to_string()),
    }
}

pub fn write_report_file(path: &Path, report: &Report) -> std::io::Result<()> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, report.to_json())
}

pub fn passwd_home_dir() -> Option<PathBuf> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        // SAFETY: `getpwuid` returns a static passwd entry owned by libc; we read it before
        // any other passwd call and copy the bytes out. We only call `getpwuid` here.
        unsafe {
            let pw = libc::getpwuid(libc::getuid());
            if pw.is_null() || (*pw).pw_dir.is_null() {
                return None;
            }
            let bytes = std::ffi::CStr::from_ptr((*pw).pw_dir).to_bytes();
            Some(PathBuf::from(std::ffi::OsStr::from_bytes(bytes)))
        }
    }
    #[cfg(not(unix))]
    {
        None
    }
}

pub fn empty_agents_global() -> nv_shell::chat::AgentHostGlobal {
    nv_shell::chat::AgentHostGlobal {
        agents: Some(Default::default()),
        store: None,
        cwd: None,
        ..nv_shell::chat::AgentHostGlobal::installed()
    }
}

#[cfg(not(feature = "probe"))]
pub fn start_if_requested(_window: &WindowHandle<Workbench>, _cx: &mut App) {
    if let Some(message) = stub_warning_text(std::env::var("NOTVSCODE_PROBE").ok().as_deref()) {
        eprintln!("{message}");
        tracing::warn!("{message}");
    }
}

#[cfg(feature = "probe")]
pub fn start_if_requested(window: &WindowHandle<Workbench>, cx: &mut App) {
    runtime::start(window, cx);
}

#[cfg(feature = "probe")]
mod runtime {
    use super::{
        Report, Scenario, Stats, detect_hz, now_unix_ms, paint_rows_verdict, probe_home_refusal,
        process_start_unix_ms, scroll_verdict, typing_samples_verdict, write_report_file,
    };
    use gpui::{App, Keystroke, Window, WindowHandle};
    use nv_shell::panel::PanelView;
    use nv_shell::workbench::Workbench;
    use std::cell::RefCell;
    use std::collections::BTreeMap;
    use std::path::{Path, PathBuf};
    use std::rc::Rc;
    use std::time::{Duration, Instant};

    const TYPING_KEYS: usize = 2_000;
    const SYNTAX_FILE_LIMIT: u64 = 2 * 1024 * 1024;
    const SCROLL_DURATION_SECS: u64 = 10;
    const PAINT_FRAMES: usize = 600;
    const IDLE_READY_SECS: u64 = 10;
    const IDLE_READY_DEADLINE_SECS: u64 = 50;
    const DEFAULT_IDLE_HOLD_SECS: u64 = 60;

    #[derive(Clone)]
    struct Ctx {
        window: WindowHandle<Workbench>,
        out: PathBuf,
        scenario: Scenario,
        file: Option<PathBuf>,
        large_file: Option<PathBuf>,
        hz: f64,
        ready: Option<PathBuf>,
    }

    fn finish(out: &Path, report: Report) -> ! {
        let code = if report.error.is_some() { 3 } else { 0 };
        if let Err(e) = write_report_file(out, &report) {
            eprintln!("notvscode probe: cannot write {}: {e}", out.display());
            std::process::exit(3);
        }
        std::process::exit(code)
    }

    fn fail(ctx: &Ctx, message: impl Into<String>) -> ! {
        finish(
            &ctx.out,
            Report {
                scenario: ctx.scenario.name().to_string(),
                metrics: BTreeMap::new(),
                error: Some(message.into()),
            },
        );
    }

    fn env_path(key: &str) -> Option<PathBuf> {
        std::env::var_os(key)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    }

    pub(super) fn start(window: &WindowHandle<Workbench>, cx: &mut App) {
        let Some(raw) = std::env::var_os("NOTVSCODE_PROBE") else {
            return;
        };
        let raw_str = raw.to_string_lossy().into_owned();
        let Some(out) = env_path("NOTVSCODE_PROBE_OUT") else {
            eprintln!("notvscode probe: NOTVSCODE_PROBE_OUT is not set");
            std::process::exit(3);
        };
        let home = std::env::var_os("HOME").map(PathBuf::from);
        if let Err(msg) =
            probe_home_refusal(home.as_deref(), crate::probe::passwd_home_dir().as_deref())
        {
            finish(
                &out,
                Report {
                    scenario: raw_str.clone(),
                    metrics: BTreeMap::new(),
                    error: Some(msg),
                },
            );
        }
        let Some(scenario) = Scenario::parse(&raw_str) else {
            finish(
                &out,
                Report {
                    scenario: raw_str.clone(),
                    metrics: BTreeMap::new(),
                    error: Some(format!("unknown probe scenario `{raw_str}`")),
                },
            );
        };
        let hz = std::env::var("NOTVSCODE_PROBE_HZ")
            .ok()
            .and_then(|s| s.parse::<f64>().ok())
            .filter(|v| v.is_finite() && *v > 0.0)
            .unwrap_or(120.0);
        let ctx = Ctx {
            window: *window,
            out,
            scenario,
            file: env_path("NOTVSCODE_PROBE_FILE"),
            large_file: env_path("NOTVSCODE_PROBE_LARGE_FILE"),
            hz,
            ready: env_path("NOTVSCODE_PROBE_READY"),
        };
        match scenario {
            Scenario::ColdStart => {
                schedule_deadline(cx, &ctx, 25);
                start_cold_start(&ctx, cx);
            }
            Scenario::Typing => {
                schedule_deadline(cx, &ctx, 100);
                start_typing(&ctx, cx);
            }
            Scenario::Scroll => {
                schedule_deadline(cx, &ctx, 45);
                start_scroll(&ctx, cx);
            }
            Scenario::Paint => {
                schedule_deadline(cx, &ctx, 60);
                start_paint(&ctx, cx);
            }
            Scenario::Open1Gb => {
                schedule_deadline(cx, &ctx, 160);
                start_open_1gb(&ctx, cx);
            }
            Scenario::Idle => start_idle(&ctx, cx),
        }
    }

    fn schedule_deadline(cx: &App, ctx: &Ctx, secs: u64) {
        let out = ctx.out.clone();
        let name = ctx.scenario.name().to_string();
        let task = cx.spawn(async move |cx| {
            cx.background_executor()
                .timer(Duration::from_secs(secs))
                .await;
            finish(
                &out,
                Report {
                    scenario: name,
                    metrics: BTreeMap::new(),
                    error: Some(format!("probe deadline exceeded after {secs}s")),
                },
            );
        });
        task.detach();
    }

    fn path_matches(got: Option<&Path>, want: &Path) -> bool {
        let Some(got) = got else {
            return false;
        };
        if got == want {
            return true;
        }
        match (std::fs::canonicalize(got), std::fs::canonicalize(want)) {
            (Ok(a), Ok(b)) => a == b,
            _ => false,
        }
    }

    fn active_doc_info(
        wb: &Workbench,
        cx: &App,
        path: Option<&Path>,
    ) -> Option<(bool, usize, bool)> {
        let doc = wb.active_document()?;
        if let Some(want) = path
            && !path_matches(doc.path.as_deref(), want)
        {
            return None;
        }
        let has_editor = wb.active_view().is_some();
        let len = doc.primary_view().read(cx).editor().rope().len_bytes();
        Some((doc.loading, len, has_editor))
    }

    fn start_cold_start(ctx: &Ctx, cx: &mut App) {
        let ctx1 = ctx.clone();
        let first = ctx.window.update(cx, |_, window, _| {
            window.on_next_frame(move |window, cx| {
                let res = ctx1.window.update(cx, |wb, w, cx| {
                    let ready = active_doc_info(wb, cx, None)
                        .is_some_and(|(loading, _, view)| !loading && view);
                    if !ready {
                        wb.new_untitled(w, cx);
                    }
                    wb.focus_active_editor(w, cx);
                });
                if res.is_err() {
                    fail(&ctx1, "window closed before cold-start frame 1");
                }
                let ctx2 = ctx1.clone();
                window.on_next_frame(move |_window, cx| {
                    cx.defer(move |cx| {
                        let key = match Keystroke::parse("x") {
                            Ok(k) => k,
                            Err(_) => {
                                fail(&ctx2, "not editable");
                            }
                        };
                        let before = ctx2
                            .window
                            .update(cx, |wb, _, cx| active_doc_info(wb, cx, None))
                            .ok()
                            .flatten()
                            .map(|(_, len, _)| len);
                        let dispatched = ctx2
                            .window
                            .update(cx, |_, w, cx| w.dispatch_keystroke(key, cx));
                        let after = ctx2
                            .window
                            .update(cx, |wb, _, cx| active_doc_info(wb, cx, None))
                            .ok()
                            .flatten()
                            .map(|(_, len, _)| len);
                        if !matches!(dispatched, Ok(true))
                            || before.is_none()
                            || after.is_none()
                            || after <= before
                        {
                            fail(&ctx2, "not editable");
                        }
                        let Some(start) = process_start_unix_ms() else {
                            fail(&ctx2, "process start time unavailable");
                        };
                        let cold_ms = now_unix_ms() - start;
                        if !cold_ms.is_finite() || cold_ms < 0.0 {
                            fail(&ctx2, "negative or invalid cold_start_ms");
                        }
                        let mut metrics = BTreeMap::new();
                        metrics.insert("cold_start_ms".to_string(), (cold_ms, "ms".to_string()));
                        finish(
                            &ctx2.out,
                            Report {
                                scenario: ctx2.scenario.name().to_string(),
                                metrics,
                                error: None,
                            },
                        );
                    });
                });
            });
        });
        if first.is_err() {
            fail(ctx, "window closed before cold-start scheduling");
        }
    }

    struct TypingShared {
        phases: Vec<(PathBuf, bool)>,
        phase_idx: usize,
        opened: bool,
        prepared: bool,
        key_idx: usize,
        before_len: usize,
        before_mid_draw: u64,
        samples: Vec<f64>,
        results: BTreeMap<String, (f64, String)>,
        keys: Vec<Keystroke>,
    }

    fn start_typing(ctx: &Ctx, cx: &mut App) {
        let Some(small) = ctx.file.clone() else {
            fail(ctx, "typing requires NOTVSCODE_PROBE_FILE");
        };
        let small_size = std::fs::metadata(&small)
            .map(|m| m.len())
            .unwrap_or(u64::MAX);
        if small_size >= SYNTAX_FILE_LIMIT {
            fail(
                ctx,
                format!("typing syntax fixture must be under 2 MiB (got {small_size} bytes)"),
            );
        }
        let mut phases = vec![(small, true)];
        if let Some(large) = ctx.large_file.clone() {
            phases.push((large, false));
        }
        let mut keys = Vec::new();
        for k in ["a", "s", "d", "f"] {
            match Keystroke::parse(k) {
                Ok(key) => keys.push(key),
                Err(_) => {
                    fail(ctx, "cannot parse typing keystroke");
                }
            }
        }
        let state = Rc::new(RefCell::new(TypingShared {
            phases,
            phase_idx: 0,
            opened: false,
            prepared: false,
            key_idx: 0,
            before_len: 0,
            before_mid_draw: 0,
            samples: Vec::new(),
            results: BTreeMap::new(),
            keys,
        }));
        let ctx2 = ctx.clone();
        if ctx
            .window
            .update(cx, |_, w, _| {
                w.on_next_frame(move |window, cx| typing_step(&ctx2, state, window, cx))
            })
            .is_err()
        {
            fail(ctx, "window closed before scheduling");
        }
    }

    fn schedule_typing(ctx: &Ctx, st: Rc<RefCell<TypingShared>>, window: &Window) {
        let ctx2 = ctx.clone();
        window.on_next_frame(move |window, cx| typing_step(&ctx2, st, window, cx));
    }

    fn typing_step(ctx: &Ctx, st: Rc<RefCell<TypingShared>>, window: &mut Window, cx: &mut App) {
        let (phase_idx, opened, prepared, key_idx, path, gated) = {
            let s = st.borrow();
            let (p, g) = s.phases[s.phase_idx].clone();
            (s.phase_idx, s.opened, s.prepared, s.key_idx, p, g)
        };
        if !opened {
            if ctx
                .window
                .update(cx, |wb, w, cx| wb.open_path(path.clone(), w, cx))
                .is_err()
            {
                fail(ctx, "window closed during typing open");
            }
            st.borrow_mut().opened = true;
            schedule_typing(ctx, st, window);
            return;
        }

        let info = match ctx
            .window
            .update(cx, |wb, _, cx| active_doc_info(wb, cx, Some(&path)))
        {
            Ok(v) => v,
            Err(_) => {
                fail(ctx, "window closed during typing");
            }
        };
        let Some((loading, len_now, has_view)) = info else {
            schedule_typing(ctx, st, window);
            return;
        };
        if loading || !has_view {
            schedule_typing(ctx, st, window);
            return;
        }

        if !prepared {
            let prepared_res = ctx.window.update(cx, |wb, w, cx| {
                wb.focus_active_editor(w, cx);
                let Some(view) = wb.active_view() else {
                    return (0usize, false);
                };
                view.update(cx, |v, view_cx| {
                    v.update_editor(view_cx, |ed| {
                        let rope = ed.rope();
                        let lines = rope.len_lines().max(1);
                        let at = rope.line_to_byte(lines / 2);
                        ed.select_and_reveal(at..at);
                        ed.reveal_offset_center(at);
                        let len = rope.len_bytes();
                        let syntax_ok =
                            ed.syntax().map(|s| s.disabled().is_none()).unwrap_or(false);
                        (len, syntax_ok)
                    })
                })
            });
            let Ok((before_len, syntax_ok)) = prepared_res else {
                fail(ctx, "window closed while preparing typing editor");
            };
            if gated && !syntax_ok {
                fail(ctx, "syntax not enabled for small typing fixture");
            }
            let before_mid_draw = window.input_latency_snapshot().mid_draw_events_dropped;
            {
                let mut s = st.borrow_mut();
                s.before_len = before_len;
                s.before_mid_draw = before_mid_draw;
                s.prepared = true;
            }
            schedule_typing(ctx, st, window);
            return;
        }

        if key_idx >= TYPING_KEYS {
            let after_mid_draw = window.input_latency_snapshot().mid_draw_events_dropped;
            let s = st.borrow();
            if let Err(msg) = typing_samples_verdict(s.samples.len(), TYPING_KEYS) {
                drop(s);
                fail(ctx, msg);
            }
            let inserted = len_now.saturating_sub(s.before_len);
            let p99 = Stats::of(&s.samples).p99;
            let dropped = after_mid_draw.saturating_sub(s.before_mid_draw);
            let last_phase = phase_idx + 1 >= s.phases.len();
            drop(s);

            let mut s = st.borrow_mut();
            if inserted < TYPING_KEYS / 2 {
                drop(s);
                fail(ctx, "text insertion missing during typing measurement");
            }
            if gated {
                s.results
                    .insert("keystroke_p99_ms".to_string(), (p99, "ms".to_string()));
                s.results.insert(
                    "typing_mid_draw_dropped".to_string(),
                    (dropped as f64, "count".to_string()),
                );
            } else {
                s.results
                    .insert("keystroke_100k_p99_ms".to_string(), (p99, "ms".to_string()));
            }
            if last_phase {
                let metrics = std::mem::take(&mut s.results);
                drop(s);
                finish(
                    &ctx.out,
                    Report {
                        scenario: ctx.scenario.name().to_string(),
                        metrics,
                        error: None,
                    },
                );
            }
            s.phase_idx += 1;
            s.opened = false;
            s.prepared = false;
            s.key_idx = 0;
            s.samples.clear();
            drop(s);
            schedule_typing(ctx, st, window);
            return;
        }

        let key = {
            let s = st.borrow();
            s.keys[s.key_idx % s.keys.len()].clone()
        };
        let t0 = Instant::now();
        if ctx
            .window
            .update(cx, |_, w, cx| w.dispatch_keystroke(key, cx))
            .is_err()
        {
            fail(ctx, "window closed while dispatching typing keystroke");
        }
        let st_inner = st.clone();
        let ctx_inner = ctx.clone();
        window.on_next_frame(move |window, cx| {
            let ms = t0.elapsed().as_secs_f64() * 1000.0;
            {
                let mut s = st_inner.borrow_mut();
                s.samples.push(ms);
                s.key_idx += 1;
            }
            typing_step(&ctx_inner, st_inner, window, cx);
        });
    }

    struct ScrollShared {
        opened: bool,
        start: Option<Instant>,
        last_cb: Option<Instant>,
        intervals: Vec<f64>,
    }

    fn start_scroll(ctx: &Ctx, cx: &mut App) {
        if ctx.file.is_none() {
            fail(ctx, "scroll requires NOTVSCODE_PROBE_FILE");
        }
        let state = Rc::new(RefCell::new(ScrollShared {
            opened: false,
            start: None,
            last_cb: None,
            intervals: Vec::new(),
        }));
        let ctx2 = ctx.clone();
        if ctx
            .window
            .update(cx, |_, w, _| {
                w.on_next_frame(move |window, cx| scroll_step(&ctx2, state, window, cx))
            })
            .is_err()
        {
            fail(ctx, "window closed before scheduling");
        }
    }

    fn scroll_step(ctx: &Ctx, st: Rc<RefCell<ScrollShared>>, window: &mut Window, cx: &mut App) {
        let opened = st.borrow().opened;
        let path = ctx.file.clone().unwrap_or_default();
        if !opened {
            if ctx
                .window
                .update(cx, |wb, w, cx| wb.open_path(path, w, cx))
                .is_err()
            {
                fail(ctx, "window closed during scroll open");
            }
            st.borrow_mut().opened = true;
            let st2 = st.clone();
            let ctx2 = ctx.clone();
            window.on_next_frame(move |window, cx| scroll_step(&ctx2, st2, window, cx));
            return;
        }

        let loaded = ctx
            .window
            .update(cx, |wb, _, cx| active_doc_info(wb, cx, Some(&path)))
            .ok()
            .flatten()
            .is_some_and(|(loading, len, _)| !loading && len > 0);
        if !loaded {
            window.request_animation_frame();
            let st2 = st.clone();
            let ctx2 = ctx.clone();
            window.on_next_frame(move |window, cx| scroll_step(&ctx2, st2, window, cx));
            return;
        }

        let now = Instant::now();
        let elapsed_ms = {
            let mut s = st.borrow_mut();
            let start = *s.start.get_or_insert(now);
            if let Some(prev) = s.last_cb.replace(now)
                && s.intervals.len() < 120
            {
                s.intervals
                    .push(now.duration_since(prev).as_secs_f64() * 1000.0);
            }
            now.duration_since(start).as_secs_f64() * 1000.0
        };

        if elapsed_ms < SCROLL_DURATION_SECS as f64 * 1000.0 {
            let scrolled = ctx.window.update(cx, |wb, _, cx| {
                wb.active_view().map(|view| {
                    view.update(cx, |v, view_cx| {
                        v.update_editor(view_cx, |ed| {
                            let next = ed.scroll_row() + 3.0;
                            ed.set_scroll_row(next);
                        });
                        true
                    })
                })
            });
            if !matches!(scrolled, Ok(Some(true))) {
                fail(ctx, "no editor view to scroll");
            }
            window.request_animation_frame();
            window.refresh();
            let st2 = st.clone();
            let ctx2 = ctx.clone();
            window.on_next_frame(move |window, cx| scroll_step(&ctx2, st2, window, cx));
            return;
        }

        let snap = window.frame_duration_snapshot();
        if snap.present_interval_histogram.is_empty() || snap.draw_duration_histogram.is_empty() {
            fail(ctx, "no scroll frame samples recorded");
        }
        let intervals = st.borrow().intervals.clone();
        let measured_hz = detect_hz(&intervals).unwrap_or(0.0);
        if let Err(msg) = scroll_verdict(measured_hz, ctx.hz) {
            fail(ctx, msg);
        }
        let threshold_ns = (1.5 * 1e9 / ctx.hz).max(1.0) as u64;
        let dropped = snap
            .present_interval_histogram
            .count_between(threshold_ns, u64::MAX);
        let draw_p99_ms = snap.draw_duration_histogram.value_at_quantile(0.99) as f64 / 1e6;
        let mut metrics = BTreeMap::new();
        metrics.insert(
            "scroll_1m_dropped_frames".to_string(),
            (dropped as f64, "count".to_string()),
        );
        metrics.insert(
            "scroll_1m_draw_p99_ms".to_string(),
            (draw_p99_ms, "ms".to_string()),
        );
        finish(
            &ctx.out,
            Report {
                scenario: ctx.scenario.name().to_string(),
                metrics,
                error: None,
            },
        );
    }

    struct PaintShared {
        opened: bool,
        prepared: bool,
        frames: usize,
    }

    fn start_paint(ctx: &Ctx, cx: &mut App) {
        if ctx.file.is_none() {
            fail(ctx, "paint requires NOTVSCODE_PROBE_FILE");
        }
        let state = Rc::new(RefCell::new(PaintShared {
            opened: false,
            prepared: false,
            frames: 0,
        }));
        let ctx2 = ctx.clone();
        if ctx
            .window
            .update(cx, |_, w, _| {
                w.on_next_frame(move |window, cx| paint_step(&ctx2, state, window, cx))
            })
            .is_err()
        {
            fail(ctx, "window closed before scheduling");
        }
    }

    fn paint_step(ctx: &Ctx, st: Rc<RefCell<PaintShared>>, window: &mut Window, cx: &mut App) {
        let (opened, prepared, frames) = {
            let s = st.borrow();
            (s.opened, s.prepared, s.frames)
        };
        let path = ctx.file.clone().unwrap_or_default();
        if !opened {
            if ctx
                .window
                .update(cx, |wb, w, cx| wb.open_path(path, w, cx))
                .is_err()
            {
                fail(ctx, "window closed during paint open");
            }
            st.borrow_mut().opened = true;
            let st2 = st.clone();
            let ctx2 = ctx.clone();
            window.on_next_frame(move |window, cx| paint_step(&ctx2, st2, window, cx));
            return;
        }

        let loaded = ctx
            .window
            .update(cx, |wb, _, cx| active_doc_info(wb, cx, Some(&path)))
            .ok()
            .flatten()
            .is_some_and(|(loading, _, _)| !loading);
        if !loaded {
            let st2 = st.clone();
            let ctx2 = ctx.clone();
            window.on_next_frame(move |window, cx| paint_step(&ctx2, st2, window, cx));
            return;
        }

        if !prepared {
            let ok = ctx.window.update(cx, |wb, w, cx| {
                wb.focus_active_editor(w, cx);
                if let Some(view) = wb.active_view() {
                    view.update(cx, |v, view_cx| {
                        v.update_editor(view_cx, |ed| {
                            let lines = ed.rope().len_lines();
                            let target = lines.saturating_div(2).saturating_sub(50) as f32;
                            ed.set_scroll_row(target.max(0.0));
                        });
                    });
                    true
                } else {
                    false
                }
            });
            if !matches!(ok, Ok(true)) {
                fail(ctx, "no editor view for paint");
            }
            st.borrow_mut().prepared = true;
            let st2 = st.clone();
            let ctx2 = ctx.clone();
            window.on_next_frame(move |window, cx| paint_step(&ctx2, st2, window, cx));
            return;
        }

        if frames < PAINT_FRAMES {
            let _ = ctx.window.update(cx, |_, w, cx| {
                cx.notify();
                w.refresh();
            });
            st.borrow_mut().frames += 1;
            let st2 = st.clone();
            let ctx2 = ctx.clone();
            window.on_next_frame(move |window, cx| paint_step(&ctx2, st2, window, cx));
            return;
        }

        let laid_out = ctx
            .window
            .update(cx, |wb, _, cx| {
                wb.active_view()
                    .map(|view| {
                        view.read(cx)
                            .visible_ranges()
                            .iter()
                            .map(|r| (r.end - r.start) as usize)
                            .sum::<usize>()
                    })
                    .unwrap_or(0)
            })
            .unwrap_or(0);
        if let Err(msg) = paint_rows_verdict(laid_out) {
            fail(ctx, msg);
        }
        let snap = window.frame_duration_snapshot();
        if snap.draw_duration_histogram.is_empty() {
            fail(ctx, "no draw duration samples for paint");
        }
        let p99_ms = snap.draw_duration_histogram.value_at_quantile(0.99) as f64 / 1e6;
        let mut metrics = BTreeMap::new();
        metrics.insert(
            "paint_100_rows_p99_ms".to_string(),
            (p99_ms, "ms".to_string()),
        );
        finish(
            &ctx.out,
            Report {
                scenario: ctx.scenario.name().to_string(),
                metrics,
                error: None,
            },
        );
    }

    struct OpenShared {
        opened: bool,
        start: Option<Instant>,
        first_ms: Option<f64>,
        first_pending: bool,
        full_ms: Option<f64>,
    }

    fn start_open_1gb(ctx: &Ctx, cx: &mut App) {
        if ctx.file.is_none() {
            fail(ctx, "open-1gb requires NOTVSCODE_PROBE_FILE");
        }
        let state = Rc::new(RefCell::new(OpenShared {
            opened: false,
            start: None,
            first_ms: None,
            first_pending: false,
            full_ms: None,
        }));
        let ctx2 = ctx.clone();
        if ctx
            .window
            .update(cx, |_, w, _| {
                w.on_next_frame(move |window, cx| open_1gb_step(&ctx2, state, window, cx))
            })
            .is_err()
        {
            fail(ctx, "window closed before scheduling");
        }
    }

    fn open_1gb_step(ctx: &Ctx, st: Rc<RefCell<OpenShared>>, window: &mut Window, cx: &mut App) {
        let opened = st.borrow().opened;
        let path = ctx.file.clone().unwrap_or_default();
        if !opened {
            let t0 = Instant::now();
            if ctx
                .window
                .update(cx, |wb, w, cx| wb.open_path(path, w, cx))
                .is_err()
            {
                fail(ctx, "window closed while opening 1 GB file");
            }
            {
                let mut s = st.borrow_mut();
                s.opened = true;
                s.start = Some(t0);
            }
            let st2 = st.clone();
            let ctx2 = ctx.clone();
            window.on_next_frame(move |window, cx| open_1gb_step(&ctx2, st2, window, cx));
            return;
        }

        let info = ctx.window.update(cx, |wb, w, cx| {
            let doc = wb.active_document()?;
            if !path_matches(doc.path.as_deref(), &path) {
                return None;
            }
            if doc.large_file_prompt.is_some() {
                let id = doc.id;
                wb.open_large_file_anyway(id, w, cx);
                return Some((true, true, false, false));
            }
            let loading = doc.loading;
            let has_text = doc.primary_view().read(cx).editor().rope().len_bytes() > 0;
            Some((false, loading, has_text, false))
        });
        let Ok(Some((_, loading, has_text, _))) = info else {
            window.request_animation_frame();
            let st2 = st.clone();
            let ctx2 = ctx.clone();
            window.on_next_frame(move |window, cx| open_1gb_step(&ctx2, st2, window, cx));
            return;
        };

        {
            let mut s = st.borrow_mut();
            if s.start.is_none() {
                s.start = Some(Instant::now());
            }
            let start = s.start.unwrap_or_else(Instant::now);
            if has_text && s.first_ms.is_none() && !s.first_pending {
                s.first_pending = true;
                let st_inner = st.clone();
                window.on_next_frame(move |_window, _cx| {
                    let mut s = st_inner.borrow_mut();
                    if s.first_ms.is_none() {
                        s.first_ms = Some(start.elapsed().as_secs_f64() * 1000.0);
                    }
                    s.first_pending = false;
                });
            }
            if has_text && !loading && s.full_ms.is_none() {
                s.full_ms = Some(start.elapsed().as_secs_f64() * 1000.0);
            }
        }

        let done = {
            let s = st.borrow();
            s.first_ms.is_some() && s.full_ms.is_some()
        };
        if done {
            let s = st.borrow();
            let first = s.first_ms.unwrap_or_default();
            let full = s.full_ms.unwrap_or_default();
            drop(s);
            if !(first.is_finite() && first >= 0.0 && full.is_finite() && full >= 0.0) {
                fail(ctx, "invalid open-1gb timings");
            }
            let mut metrics = BTreeMap::new();
            metrics.insert(
                "open_1gb_first_window_ms".to_string(),
                (first, "ms".to_string()),
            );
            metrics.insert("open_1gb_full_ms".to_string(), (full, "ms".to_string()));
            finish(
                &ctx.out,
                Report {
                    scenario: ctx.scenario.name().to_string(),
                    metrics,
                    error: None,
                },
            );
        }

        window.request_animation_frame();
        let st2 = st.clone();
        let ctx2 = ctx.clone();
        window.on_next_frame(move |window, cx| open_1gb_step(&ctx2, st2, window, cx));
    }

    fn start_idle(ctx: &Ctx, cx: &mut App) {
        let Some(target) = ctx.file.clone() else {
            fail(ctx, "idle requires NOTVSCODE_PROBE_FILE (fixture folder)");
        };
        let files = idle_files(&target);
        let Some(ready) = ctx.ready.clone() else {
            fail(ctx, "idle requires NOTVSCODE_PROBE_READY");
        };
        let open_res = ctx.window.update(cx, |wb, w, cx| {
            if target.is_dir() {
                wb.open_paths(files, false, w, cx);
            } else {
                wb.open_path(target.clone(), w, cx);
            }
            if !wb.panel_visible {
                wb.toggle_panel_view(PanelView::Terminal, w, cx);
            }
            wb.set_aux_visible(true, w, cx);
        });
        if open_res.is_err() {
            fail(ctx, "window closed while starting idle");
        }

        let hold_secs = std::env::var("NOTVSCODE_PROBE_IDLE_HOLD_SECS")
            .ok()
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(DEFAULT_IDLE_HOLD_SECS);
        let ready_made = Rc::new(RefCell::new(false));
        let out = ctx.out.clone();
        let ready_for_task = ready.clone();
        let made_for_ready = ready_made.clone();
        let task = cx.spawn(async move |cx| {
            cx.background_executor()
                .timer(Duration::from_secs(IDLE_READY_SECS))
                .await;
            if let Err(e) = std::fs::write(&ready_for_task, b"ready\n") {
                finish(
                    &out,
                    Report {
                        scenario: "idle".to_string(),
                        metrics: BTreeMap::new(),
                        error: Some(format!("cannot write probe ready file: {e}")),
                    },
                );
            }
            *made_for_ready.borrow_mut() = true;
            cx.background_executor()
                .timer(Duration::from_secs(hold_secs))
                .await;
            std::process::exit(0);
        });
        task.detach();

        let out_guard = ctx.out.clone();
        let guard = cx.spawn(async move |cx| {
            cx.background_executor()
                .timer(Duration::from_secs(IDLE_READY_DEADLINE_SECS))
                .await;
            if !*ready_made.borrow() {
                finish(
                    &out_guard,
                    Report {
                        scenario: "idle".to_string(),
                        metrics: BTreeMap::new(),
                        error: Some("idle scenario did not become ready".to_string()),
                    },
                );
            }
        });
        guard.detach();
    }

    fn idle_files(target: &Path) -> Vec<PathBuf> {
        if !target.is_dir() {
            return vec![target.to_path_buf()];
        }
        let mut files: Vec<PathBuf> = std::fs::read_dir(target)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_file())
            .collect();
        files.sort();
        files.truncate(5);
        files
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use nv_perf::baseline::Baselines;
    use nv_perf::collect::{CollectError, from_probe};

    fn report(scenario: &str) -> Report {
        Report {
            scenario: scenario.to_string(),
            metrics: BTreeMap::new(),
            error: None,
        }
    }

    #[test]
    fn scenario_names_roundtrip() {
        for (text, scenario) in [
            ("cold-start", Scenario::ColdStart),
            ("typing", Scenario::Typing),
            ("scroll", Scenario::Scroll),
            ("paint", Scenario::Paint),
            ("open-1gb", Scenario::Open1Gb),
            ("idle", Scenario::Idle),
        ] {
            assert_eq!(Scenario::parse(text), Some(scenario));
            assert_eq!(scenario.name(), text);
        }
    }

    #[test]
    fn unknown_scenario_is_none() {
        assert_eq!(Scenario::parse(""), None);
        assert_eq!(Scenario::parse("benchmark"), None);
        assert_eq!(Scenario::parse("Typing"), None);
    }

    #[test]
    fn stats_use_nearest_rank() {
        let samples: Vec<f64> = (1..=100).map(f64::from).collect();
        let s = Stats::of(&samples);
        assert_eq!(s.n, 100);
        assert_eq!(s.p50, 50.0);
        assert_eq!(s.p95, 95.0);
        assert_eq!(s.p99, 99.0);
        assert_eq!(s.max, 100.0);

        let one = Stats::of(&[7.5]);
        assert_eq!(
            (one.n, one.p50, one.p95, one.p99, one.max),
            (1, 7.5, 7.5, 7.5, 7.5)
        );

        let empty = Stats::of(&[]);
        assert_eq!(empty.n, 0);
        assert_eq!(
            (empty.p50, empty.p95, empty.p99, empty.max),
            (0.0, 0.0, 0.0, 0.0)
        );
    }

    #[test]
    fn stats_ignore_nan() {
        let s = Stats::of(&[1.0, f64::NAN, 3.0, f64::INFINITY]);
        assert_eq!(s.n, 2);
        assert_eq!(s.p50, 1.0);
        assert_eq!(s.max, 3.0);
    }

    #[test]
    fn dropped_frames_counts_intervals_over_one_and_a_half_periods() {
        assert_eq!(dropped_frames(&[8.3, 8.4, 12.6, 16.7, 8.3], 120.0), 2);
        assert_eq!(dropped_frames(&[12.5], 120.0), 0, "strictly longer only");
        assert_eq!(dropped_frames(&[], 120.0), 0);
    }

    #[test]
    fn dropped_frames_at_60hz() {
        assert_eq!(dropped_frames(&[16.6, 16.7, 25.0, 25.5, 33.4], 60.0), 2);
    }

    #[test]
    fn detect_hz_uses_the_median() {
        let mut v = vec![8.3; 100];
        v.extend([40.0; 3]);
        let hz = detect_hz(&v).unwrap();
        assert!((hz - 120.48).abs() < 0.1, "{hz}");
        assert!((detect_hz(&[16.7; 10]).unwrap() - 59.88).abs() < 0.1);
        assert_eq!(detect_hz(&[]), None);
        assert_eq!(detect_hz(&[0.0, -2.0]), None);
    }

    #[test]
    fn scroll_on_a_slow_display_reports_an_error_not_metrics() {
        assert_eq!(
            scroll_verdict(59.9, 120.0).unwrap_err(),
            "display refreshes at ~60 Hz, 120 Hz needed"
        );
        assert!(scroll_verdict(119.0, 120.0).is_ok());
        assert!(scroll_verdict(95.0, 120.0).is_err());
        assert!(scroll_verdict(100.0, 120.0).is_ok());
        assert!(scroll_verdict(0.0, 120.0).is_err());
    }

    #[test]
    fn report_json_shape() {
        let mut r = report("typing");
        r.metrics
            .insert("keystroke_p99_ms".to_string(), (6.2, "ms".to_string()));
        assert_eq!(
            r.to_json(),
            r#"{"scenario":"typing","metrics":{"keystroke_p99_ms":{"value":6.2,"unit":"ms"}}}"#
        );

        let err = Report {
            scenario: "scroll".to_string(),
            metrics: BTreeMap::new(),
            error: Some("no display".to_string()),
        };
        assert_eq!(
            err.to_json(),
            r#"{"scenario":"scroll","metrics":{},"error":"no display"}"#
        );
    }

    #[test]
    fn report_roundtrips_through_nv_perf_collect() {
        let tmp = tempfile::tempdir().unwrap();
        let mut r = report("typing");
        r.metrics
            .insert("keystroke_p99_ms".to_string(), (6.2, "ms".to_string()));
        std::fs::write(tmp.path().join("typing.json"), r.to_json()).unwrap();
        let run = from_probe(tmp.path()).unwrap();
        assert_eq!(run.metrics["keystroke_p99_ms"], (6.2, "ms".to_string()));

        std::fs::remove_file(tmp.path().join("typing.json")).unwrap();
        let e = Report {
            scenario: "scroll".into(),
            metrics: BTreeMap::new(),
            error: Some("no display".into()),
        };
        std::fs::write(tmp.path().join("scroll.json"), e.to_json()).unwrap();
        match from_probe(tmp.path()) {
            Err(CollectError::Probe(s, m)) => {
                assert_eq!(s, "scroll");
                assert_eq!(m, "no display");
            }
            other => panic!("expected probe error, got {other:?}"),
        }
    }

    #[test]
    fn process_start_is_before_now_and_within_a_day() {
        let start = process_start_unix_ms().expect("process start time");
        let now = super::now_unix_ms();
        assert!(start > 0.0, "start must be positive: {start}");
        assert!(
            now - start > 0.0 && now - start < 86_400_000.0,
            "now={now} start={start}"
        );
    }

    #[test]
    fn probe_metric_names_match_baselines() {
        let raw = include_str!("../../../../perf/baselines.json");
        let base = Baselines::parse(raw).unwrap();
        for name in [
            "cold_start_ms",
            "keystroke_p99_ms",
            "typing_mid_draw_dropped",
            "keystroke_100k_p99_ms",
            "scroll_1m_dropped_frames",
            "scroll_1m_draw_p99_ms",
            "paint_100_rows_p99_ms",
            "open_1gb_first_window_ms",
            "open_1gb_full_ms",
            "idle_rss_mb",
        ] {
            assert!(
                base.metrics.contains_key(name),
                "{name} missing in baselines"
            );
        }
    }

    #[test]
    fn startup_isolation_flags_follow_feature_and_env() {
        let off = startup_plan(Some("typing"), false);
        assert!(!off.active && !off.skip_instance && !off.stub_agents);
        let none = startup_plan(None, true);
        assert!(!none.active && !none.skip_session && !none.skip_askpass);
        let on = startup_plan(Some("typing"), true);
        assert!(on.active && on.skip_instance && on.skip_shell_env && on.skip_askpass);
        assert!(on.skip_session && on.skip_backup_prune && on.skip_trust_prune && on.stub_agents);
        let unknown = startup_plan(Some("bogus"), true);
        assert!(
            unknown.active && unknown.skip_instance,
            "unknown probe scenario still isolated"
        );
    }

    #[test]
    fn home_refusal_compares_against_getpwuid_home() {
        let real = Path::new("/Users/someone");
        assert!(probe_home_refusal(Some(real), Some(real)).is_err());
        assert!(probe_home_refusal(Some(Path::new("/Users/someone/")), Some(real)).is_err());
        assert!(probe_home_refusal(None, Some(real)).is_err());
        assert!(probe_home_refusal(Some(Path::new("")), Some(real)).is_err());
        assert!(probe_home_refusal(Some(Path::new("/tmp/perf-home.x")), Some(real)).is_ok());
        assert!(probe_home_refusal(Some(Path::new("/Users/someone2")), Some(real)).is_ok());
    }

    #[test]
    fn typing_and_paint_threshold_verdicts() {
        assert!(typing_samples_verdict(1800, 2000).is_ok());
        assert_eq!(
            typing_samples_verdict(1799, 2000).unwrap_err(),
            "latency not recorded"
        );
        assert!(paint_rows_verdict(100).is_ok());
        assert!(paint_rows_verdict(99).is_err());
    }

    #[test]
    fn without_the_feature_the_stub_only_warns() {
        assert!(stub_warning_text(None).is_none());
        let warning = stub_warning_text(Some("typing")).expect("warning text");
        assert!(
            warning.contains("NOTVSCODE_PROBE") && warning.contains("typing"),
            "{warning}"
        );
        let plan = startup_plan(Some("typing"), false);
        assert!(!plan.active && !plan.skip_instance && !plan.skip_shell_env);
    }

    #[test]
    fn startup_refusal_report_has_error_and_no_metrics() {
        let r = startup_refusal_report(Some("typing"), "bad HOME");
        assert_eq!(r.scenario, "typing");
        assert_eq!(r.error.as_deref(), Some("bad HOME"));
        assert!(r.metrics.is_empty());
        assert_eq!(
            r.to_json(),
            r#"{"scenario":"typing","metrics":{},"error":"bad HOME"}"#
        );
    }
}
