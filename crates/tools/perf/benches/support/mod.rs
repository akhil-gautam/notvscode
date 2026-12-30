use nv_editor::{Editor, EditorOptions, MATCHES_LIMIT};
use nv_editor_view::plan::{
    LINE_DECORATIONS_WIDTH, Metrics, MonoMeasure, ViewState, build_plan, visible_rows,
};
use nv_perf::fixture::{Rng, source_line, wide_root_array};
use nv_syntax::{LanguageRegistry, MAX_PARSE_BYTES, SyntaxState};
use nv_text::{Bias, Buffer, ChangeSet, Rope, SelRange, Selections, UndoGroup};
use std::ops::Range;
use std::time::Duration;

const VIEWPORT_ROWS: usize = 100;
const PARSE_WAIT: std::time::Duration = Duration::from_secs(60);

pub fn rust_lines_text(lines: usize, seed: u64) -> String {
    let mut rng = Rng::new(seed);
    let mut out = String::with_capacity(lines * 64);
    for _ in 0..lines {
        out.push_str(&source_line(&mut rng));
        out.push('\n');
    }
    out
}

pub fn rust_capped_text(target_bytes: usize, seed: u64) -> String {
    let mut rng = Rng::new(seed);
    let mut out = String::with_capacity(target_bytes + 256);
    while out.len() < target_bytes {
        out.push_str(&source_line(&mut rng));
        out.push('\n');
    }
    out
}

pub fn wide_root_text() -> String {
    let mut items = 30_000u64;
    loop {
        let text = wide_root_array(items);
        if text.len() < MAX_PARSE_BYTES - 65_536 {
            assert!(text.len() < MAX_PARSE_BYTES);
            return text;
        }
        items = items.saturating_mul(9) / 10;
        assert!(items > 1_000, "could not size wide root array under cap");
    }
}

pub struct SyntaxBench {
    syntax: SyntaxState,
    rope: Rope,
    view: Range<usize>,
}

impl SyntaxBench {
    pub fn step(&mut self) -> usize {
        let at = self.view.start + (self.view.end - self.view.start) / 2;
        let at = self.rope.clip(at, Bias::Left);
        let len_before = self.rope.len_bytes();
        let cs = ChangeSet::from_edits(len_before, &[(at..at, "x")]);
        cs.apply(&mut self.rope).expect("apply syntax bench insert");
        self.syntax.edit(&cs, &self.rope);
        if self.syntax.parses_in_background() {
            assert!(
                self.syntax.wait_idle(PARSE_WAIT),
                "background syntax parse timed out"
            );
        }
        let highlights = self.syntax.highlights(self.view.clone());
        assert!(
            !highlights.is_empty(),
            "viewport highlights empty after edit"
        );
        highlights.len()
    }
}

pub fn setup_syntax_bench(
    language_id: &str,
    text: String,
    background: Option<bool>,
) -> SyntaxBench {
    let rope = Rope::from_str(&text);
    assert!(
        rope.len_bytes() < MAX_PARSE_BYTES,
        "syntax fixture {} bytes exceeds MAX_PARSE_BYTES {MAX_PARSE_BYTES}",
        rope.len_bytes()
    );
    let language = LanguageRegistry::builtin_language(language_id)
        .unwrap_or_else(|| panic!("unknown builtin language {language_id}"));
    let mut syntax = SyntaxState::new(language, &rope);
    assert!(
        syntax.disabled().is_none(),
        "syntax disabled for fixture ({language_id})"
    );
    if let Some(expected_background) = background {
        assert_eq!(
            syntax.parses_in_background(),
            expected_background,
            "fixture background-parse mode mismatch for {} bytes",
            rope.len_bytes()
        );
    }
    if syntax.parses_in_background() {
        assert!(syntax.wait_idle(PARSE_WAIT), "initial parse timed out");
    }
    let warm = syntax.highlights(0..rope.len_bytes());
    assert!(!warm.is_empty(), "warmed highlights must not be empty");

    let total_lines = rope.len_lines();
    let start_line = (total_lines / 2).saturating_sub(VIEWPORT_ROWS / 2);
    let end_line = (start_line + VIEWPORT_ROWS).min(total_lines);
    let start = rope.line_to_byte(start_line);
    let end = rope.line_to_byte(end_line).min(rope.len_bytes());
    assert!(end > start, "viewport range must be non-empty");
    let view_highlights = syntax.highlights(start..end);
    assert!(
        !view_highlights.is_empty(),
        "viewport highlights in setup must not be empty"
    );
    assert!(syntax.disabled().is_none(), "syntax disabled after warm-up");

    SyntaxBench {
        syntax,
        rope,
        view: start..end,
    }
}

pub fn insert_chars(rope: &mut Rope, count: usize) -> usize {
    let mut rng = Rng::new(0xB0FF_0001);
    for _ in 0..count {
        let raw = rng.below(rope.len_bytes() as u64 + 1) as usize;
        let at = rope.clip(raw, Bias::Left);
        rope.insert(at, "x").expect("insert at clipped boundary");
    }
    count
}

pub fn insert_buffer_edits(buffer: &mut Buffer, count: usize) -> usize {
    let mut rng = Rng::new(0xE177_0002);
    let sel = Selections::from_ranges(vec![SelRange::cursor(0)], 0);
    for _ in 0..count {
        let raw = rng.below(buffer.rope().len_bytes() as u64 + 1) as usize;
        let at = buffer.rope().clip(raw, Bias::Left);
        buffer
            .edit(&[(at..at, "x")], &sel, UndoGroup::Break)
            .expect("Buffer::edit insert");
    }
    count
}

pub struct PlanBench {
    ed: Editor,
    m: Metrics,
    rows: Range<u32>,
    planned: usize,
}

impl PlanBench {
    pub fn planned_rows(&self) -> usize {
        self.planned
    }

    pub fn step(&mut self) -> usize {
        let lines = self.ed.display_lines(self.rows.clone());
        assert_eq!(lines.len(), VIEWPORT_ROWS);
        let plan = build_plan(
            &self.ed,
            &lines,
            &self.m,
            &MonoMeasure(7.2),
            &ViewState::default(),
        );
        plan.rows.len()
    }
}

pub fn setup_plan_bench(lines: usize) -> PlanBench {
    let text = rust_lines_text(lines, 5);
    let mut ed = Editor::new(
        Buffer::from_rope(Rope::from_str(&text)),
        LanguageRegistry::builtin_language("rust"),
        EditorOptions::default(),
    );
    let m = Metrics {
        line_height: 18.0,
        digit_width: 7.2,
        width: 1200.0,
        height: 1800.0,
        cursor_width: 2.0,
        minimap_width: 0.0,
        minimap_left: false,
        folding: true,
        glyph_margin: true,
        line_numbers: true,
        line_decorations: LINE_DECORATIONS_WIDTH,
    };
    let total = ed.display_row_count();
    ed.set_scroll_row((total / 2).saturating_sub(VIEWPORT_ROWS as u32 / 2) as f32);
    let visible = visible_rows(ed.scroll_row(), &m, total);
    let first = visible
        .start
        .min(total.saturating_sub(VIEWPORT_ROWS as u32));
    let rows = first..(first + VIEWPORT_ROWS as u32).min(total);
    assert_eq!(rows.end - rows.start, VIEWPORT_ROWS as u32);
    let display_lines = ed.display_lines(rows.clone());
    assert_eq!(display_lines.len(), VIEWPORT_ROWS);
    let plan = build_plan(
        &ed,
        &display_lines,
        &m,
        &MonoMeasure(7.2),
        &ViewState::default(),
    );
    assert_eq!(
        plan.rows.len(),
        VIEWPORT_ROWS,
        "plan must lay out exactly 100 rows"
    );
    PlanBench {
        ed,
        m,
        rows,
        planned: plan.rows.len(),
    }
}

pub fn setup_find_bench(text: String, query: &str) -> Editor {
    let mut ed = Editor::new(
        Buffer::from_rope(Rope::from_str(&text)),
        None,
        EditorOptions::default(),
    );
    ed.set_find_search(query);
    assert_eq!(
        ed.find_matches().len(),
        MATCHES_LIMIT,
        "find setup must reach MATCHES_LIMIT ({MATCHES_LIMIT})"
    );
    ed
}

pub fn find_once(ed: &mut Editor, query: &str) -> usize {
    ed.set_find_search("");
    assert!(ed.find_matches().is_empty(), "cleared search must be empty");
    ed.set_find_search(query);
    let count = ed.find_matches().len();
    assert_eq!(
        count, MATCHES_LIMIT,
        "find iteration must reach MATCHES_LIMIT"
    );
    count
}
