use nv_chat::attachment::{
    AddResult, Attachment, AttachmentSet, MAX_ATTACHMENTS, MAX_IMAGE_BYTES, MAX_TOTAL_IMAGE_BYTES,
};
use std::path::PathBuf;

fn file(p: &str) -> Attachment {
    Attachment::File { path: p.into() }
}

fn selection(p: &str, start: u32, end: u32) -> Attachment {
    Attachment::lines(p.into(), start, end)
}

fn image(name: &str, data: Vec<u8>) -> Attachment {
    Attachment::Image {
        name: name.into(),
        mime: "image/png".into(),
        data,
    }
}

#[test]
fn label_and_aria_use_the_bundle_strings() {
    let f = file("/w/src/a.rs");
    assert_eq!(f.label(), "a.rs");
    // `{0}` is `${basename} ${dirname}` (pre-audit T13-02).
    assert_eq!(f.aria(), "Attached file, a.rs /w/src");
    assert_eq!(
        f.aria_with_delete_hint(),
        "Attached file, a.rs /w/src (Delete)"
    );
    let s = selection("/w/src/a.rs", 12, 20);
    assert_eq!(s.label(), "a.rs:12-20");
    assert_eq!(s.aria(), "Attached file, a.rs /w/src, line 12 to line 20");
    assert_eq!(selection("/w/src/a.rs", 12, 12).label(), "a.rs:12");
    let all = Attachment::Problems {
        path: None,
        lines: vec![],
    };
    assert_eq!(all.label(), "All Problems");
    let one = Attachment::Problems {
        path: Some("/w/src/a.rs".into()),
        lines: vec![],
    };
    assert_eq!(one.label(), "Problems in a.rs");
    let img = image("Pasted Image", vec![1]);
    assert_eq!(img.label(), "Pasted Image");
    assert_eq!(img.aria(), "Attached image, Pasted Image");
}

#[test]
fn add_dedupes_by_key() {
    let mut set = AttachmentSet::default();
    assert_eq!(set.add(file("/w/a.rs")), AddResult::Added);
    assert_eq!(set.add(file("/w/a.rs")), AddResult::Duplicate);
    assert_eq!(set.add(selection("/w/a.rs", 1, 2)), AddResult::Added);
    assert_eq!(set.add(selection("/w/a.rs", 3, 4)), AddResult::Added);
    assert_eq!(set.add(selection("/w/a.rs", 1, 2)), AddResult::Duplicate);
    assert_eq!(set.len(), 3);
    // Two parts of one line are two attachments.
    let part = |from, to| Attachment::Selection {
        path: "/w/a.rs".into(),
        start_line: 5,
        end_line: 5,
        start: nv_chat::attachment::TextPos::new(4, from),
        end: nv_chat::attachment::TextPos::new(4, to),
    };
    assert_eq!(set.add(part(0, 3)), AddResult::Added);
    assert_eq!(set.add(part(4, 7)), AddResult::Added);
    assert_eq!(set.add(part(1, 3)), AddResult::Added);
    assert_eq!(set.add(part(0, 3)), AddResult::Duplicate);
}

#[test]
fn images_dedupe_by_content_not_name() {
    let mut set = AttachmentSet::default();
    assert_eq!(set.add(image("Pasted Image", vec![1, 2])), AddResult::Added);
    // A different picture under the same name is a second attachment (pre-audit T13-04).
    assert_eq!(set.add(image("Pasted Image", vec![3, 4])), AddResult::Added);
    assert_eq!(set.add(image("Other", vec![1, 2])), AddResult::Duplicate);
}

#[test]
fn pasted_images_are_numbered() {
    let mut set = AttachmentSet::default();
    assert_eq!(set.pasted_image_name(), "Pasted Image");
    set.add(image(&set.pasted_image_name(), vec![1]));
    assert_eq!(set.pasted_image_name(), "Pasted Image 2");
    set.add(image(&set.pasted_image_name(), vec![2]));
    assert_eq!(set.pasted_image_name(), "Pasted Image 3");
}

#[test]
fn add_stops_at_the_cap() {
    let mut set = AttachmentSet::default();
    for i in 0..MAX_ATTACHMENTS {
        assert_eq!(set.add(file(&format!("/w/{i}.rs"))), AddResult::Added);
    }
    assert_eq!(set.add(file("/w/one-more.rs")), AddResult::Full);
    assert_eq!(set.len(), 32);
}

#[test]
fn an_image_over_the_cap_is_refused_when_attached() {
    let mut set = AttachmentSet::default();
    let r = set.add(image("big.png", vec![0; MAX_IMAGE_BYTES + 1]));
    assert_eq!(
        r,
        AddResult::TooLarge("The image big.png is too large to be attached.".into())
    );
    assert!(set.is_empty());
    assert_eq!(
        set.add(image("ok.png", vec![0; MAX_IMAGE_BYTES])),
        AddResult::Added
    );
}

#[test]
fn images_share_a_total_budget() {
    let mut set = AttachmentSet::default();
    let per = MAX_IMAGE_BYTES;
    let fit = MAX_TOTAL_IMAGE_BYTES / per;
    for i in 0..fit {
        assert_eq!(
            set.add(image(&format!("{i}.png"), vec![i as u8; per])),
            AddResult::Added
        );
    }
    assert_eq!(
        set.add(image("last.png", vec![0xff; 1])),
        AddResult::OverBudget("Image not sent due to limit: last.png".into())
    );
    // Files still attach.
    assert_eq!(set.add(file("/w/a.rs")), AddResult::Added);
}

#[test]
fn remove_and_take() {
    let mut set = AttachmentSet::default();
    set.add(file("/w/a.rs"));
    set.add(file("/w/b.rs"));
    assert_eq!(set.remove(0), Some(file("/w/a.rs")));
    assert_eq!(set.remove(5), None);
    assert_eq!(set.take(), vec![file("/w/b.rs")]);
    assert!(set.is_empty());
}

#[test]
fn has_files_counts_files_and_ranges_only() {
    let mut set = AttachmentSet::default();
    set.add(image("x.png", vec![1]));
    set.add(Attachment::Problems {
        path: None,
        lines: vec![],
    });
    // A folder is VS Code's `directory` kind, not `file` (pre-audit T13-05).
    set.add(Attachment::Folder {
        path: PathBuf::from("/w/src"),
    });
    assert!(!set.has_files());
    set.add(selection("/w/a.rs", 1, 1));
    assert!(set.has_files());
    let mut files = AttachmentSet::default();
    files.add(file("/w/a.rs"));
    assert!(files.has_files());
}

#[test]
fn problems_are_capped_when_attached() {
    let mut set = AttachmentSet::default();
    let lines: Vec<String> = (0..500)
        .map(|i| format!("src/f{i}.rs {i}:1 error: something went wrong"))
        .collect();
    assert_eq!(
        set.add(Attachment::Problems { path: None, lines }),
        AddResult::Added
    );
    let Attachment::Problems { lines, .. } = &set.items()[0] else {
        panic!("not problems");
    };
    assert!(
        lines.len() <= 200,
        "problems were not capped: {} lines",
        lines.len()
    );
}
