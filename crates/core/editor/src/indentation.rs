//! VS Code's `guessIndentation` (`indentationGuesser.ts`): the tab size and whether to
//! insert spaces, guessed from how the first 10,000 lines are indented. Used when
//! `editor.detectIndentation` is on.
use nv_text::Rope;

/// Lines looked at (VS Code looks at most at the first 10k lines).
const MAX_LINES: usize = 10_000;
/// Tab sizes tried, even ones first (VS Code `ALLOWED_TAB_SIZE_GUESSES`).
const TAB_SIZE_GUESSES: [usize; 7] = [2, 4, 6, 8, 3, 5, 7];
const MAX_TAB_SIZE_GUESS: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GuessedIndentation {
    pub tab_size: u32,
    pub insert_spaces: bool,
}

/// How the indentation of `b` differs from that of `a` (VS Code `spacesDiff`).
#[derive(Default)]
struct SpacesDiff {
    spaces: usize,
    looks_like_alignment: bool,
}

fn spaces_diff(a: &str, a_indent: usize, b: &str, b_indent: usize) -> SpacesDiff {
    let mut result = SpacesDiff::default();
    let (ab, bb) = (a.as_bytes(), b.as_bytes());
    // The indentation is ASCII, so bytes are UTF-16 code units up to either indent.
    let mut i = 0;
    while i < a_indent && i < b_indent && ab[i] == bb[i] {
        i += 1;
    }
    let count = |bytes: &[u8]| {
        let spaces = bytes.iter().filter(|&&c| c == b' ').count();
        (spaces, bytes.len() - spaces)
    };
    let (a_spaces, a_tabs) = count(&ab[i..a_indent]);
    let (b_spaces, b_tabs) = count(&bb[i..b_indent]);
    if (a_spaces > 0 && a_tabs > 0) || (b_spaces > 0 && b_tabs > 0) {
        return result;
    }
    let tabs_diff = a_tabs.abs_diff(b_tabs);
    let spaces_diff = a_spaces.abs_diff(b_spaces);
    if tabs_diff == 0 {
        // Folks align code; alignment is no hint about the indentation.
        result.spaces = spaces_diff;
        if spaces_diff > 0 && b_spaces >= 1 {
            let a16: Vec<u16> = a.encode_utf16().collect();
            let b16: Vec<u16> = b.encode_utf16().collect();
            if b_spaces - 1 < a16.len()
                && b_spaces < b16.len()
                && b16[b_spaces] != u16::from(b' ')
                && a16[b_spaces - 1] == u16::from(b' ')
                && a16.last() == Some(&u16::from(b','))
            {
                // const a = b + c,
                //       d = b + c;
                result.looks_like_alignment = true;
            }
        }
        return result;
    }
    if spaces_diff % tabs_diff == 0 {
        result.spaces = spaces_diff / tabs_diff;
    }
    result
}

/// VS Code `guessIndentation` over `rope`, with the settings' values as the defaults.
pub fn guess_indentation(
    rope: &Rope,
    default_tab_size: u32,
    default_insert_spaces: bool,
) -> GuessedIndentation {
    let lines = rope.len_lines().min(MAX_LINES);
    let (mut with_tabs, mut with_spaces) = (0usize, 0usize);
    let mut previous = String::new();
    let mut previous_indent = 0;
    let mut diff_count = [0usize; MAX_TAB_SIZE_GUESS + 1];
    for row in 0..lines {
        let line = rope.line_text(row);
        let (mut spaces, mut tabs) = (0, 0);
        let Some(indent) = line.bytes().position(|c| match c {
            b'\t' => {
                tabs += 1;
                false
            }
            b' ' => {
                spaces += 1;
                false
            }
            _ => true,
        }) else {
            // Empty or only whitespace.
            continue;
        };
        if tabs > 0 {
            with_tabs += 1;
        } else if spaces > 1 {
            with_spaces += 1;
        }
        let diff = spaces_diff(&previous, previous_indent, &line, indent);
        if diff.looks_like_alignment
            && !(default_insert_spaces && default_tab_size as usize == diff.spaces)
        {
            continue;
        }
        if diff.spaces <= MAX_TAB_SIZE_GUESS {
            diff_count[diff.spaces] += 1;
        }
        previous = line.into_owned();
        previous_indent = indent;
    }
    let insert_spaces = if with_tabs == with_spaces {
        default_insert_spaces
    } else {
        with_tabs < with_spaces
    };
    let mut tab_size = default_tab_size;
    // The tab size is guessed only when inserting spaces.
    if insert_spaces {
        let mut score = 0;
        for guess in TAB_SIZE_GUESSES {
            if diff_count[guess] > score {
                score = diff_count[guess];
                tab_size = guess as u32;
            }
        }
        // A tab size of 2 wins over a guessed 4 when it is at least half as common.
        if tab_size == 4
            && diff_count[4] > 0
            && diff_count[2] > 0
            && diff_count[2] * 2 >= diff_count[4]
        {
            tab_size = 2;
        }
    }
    GuessedIndentation {
        tab_size,
        insert_spaces,
    }
}
