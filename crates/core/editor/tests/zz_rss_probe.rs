use nv_editor::{Editor, EditorOptions};
use nv_syntax::LanguageRegistry;
use nv_text::Buffer;

fn rss_kb() -> i64 {
    let out = std::process::Command::new("ps")
        .args(["-o", "rss=", "-p", &std::process::id().to_string()])
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).trim().parse().unwrap()
}

fn text(bytes: usize) -> String {
    let line = "    let value_0123 = compute(alpha, beta).unwrap_or_default(); // note\n";
    line.repeat(bytes / line.len())
}

fn settle(eds: &mut [&mut Editor]) -> f32 {
    let t = std::time::Instant::now();
    loop {
        let mut busy = false;
        for e in eds.iter_mut() {
            e.poll_syntax();
            e.highlights(0..100);
            busy |= e.syntax_parsing();
        }
        if !busy || t.elapsed().as_secs() > 120 {
            return t.elapsed().as_secs_f32();
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

fn run(bytes: usize, split: bool, label: &str) {
    let lang = LanguageRegistry::builtin().by_id("rust");
    let s = text(bytes);
    let buf = Buffer::new(&s);
    drop(s);
    let before = rss_kb();
    let mut ed = Editor::new(buf, lang, EditorOptions::default());
    let mut other = split.then(|| ed.sibling());
    let secs = match &mut other {
        Some(o) => settle(&mut [&mut ed, o]),
        None => settle(&mut [&mut ed]),
    };
    println!(
        "RSS {label}: delta={}KB parse_secs={secs:.1} highlights={}",
        rss_kb() - before,
        ed.highlights(0..200).len()
    );
}

#[test]
fn p_6mib() {
    run(6 * 1024 * 1024, false, "6 MiB");
}
#[test]
fn p_15_one() {
    run(1_500_000, false, "1.5 MB one view");
}
#[test]
fn p_15_split() {
    run(1_500_000, true, "1.5 MB split");
}
