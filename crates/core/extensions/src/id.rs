//! `publisher.name`.
use std::{
    fmt,
    hash::{Hash, Hasher},
};

/// An extension's identity. It is safe as a file name and inside an address, and two that differ
/// only in case are the same one, as in VS Code.
#[derive(Debug, Clone)]
pub struct ExtensionId {
    publisher: String,
    name: String,
}

/// Longer than any in the stores, and short enough for a file name with a version behind it.
const LONGEST: usize = 100;

impl ExtensionId {
    pub fn new(publisher: &str, name: &str) -> Option<ExtensionId> {
        // The publisher has no dot, so the first dot of the whole ends it.
        let fine = |s: &str, dot: bool| {
            s.len() <= LONGEST
                && s.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
                && s.chars()
                    .all(|c| c.is_ascii_alphanumeric() || "-_".contains(c) || (dot && c == '.'))
        };
        (fine(publisher, false) && fine(name, true)).then(|| ExtensionId {
            publisher: publisher.into(),
            name: name.into(),
        })
    }

    pub fn parse(text: &str) -> Option<ExtensionId> {
        let (publisher, name) = text.trim().split_once('.')?;
        ExtensionId::new(publisher, name)
    }

    pub fn publisher(&self) -> &str {
        &self.publisher
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// In lower case: what two of the same have in common.
    pub fn key(&self) -> String {
        self.to_string().to_ascii_lowercase()
    }

    /// Part of VS Code itself, such as `vscode.git`: never in a store.
    pub fn is_builtin(&self) -> bool {
        self.publisher.eq_ignore_ascii_case("vscode")
    }
}

impl fmt::Display for ExtensionId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}", self.publisher, self.name)
    }
}

impl PartialEq for ExtensionId {
    fn eq(&self, other: &Self) -> bool {
        self.publisher.eq_ignore_ascii_case(&other.publisher)
            && self.name.eq_ignore_ascii_case(&other.name)
    }
}
impl Eq for ExtensionId {}

impl Hash for ExtensionId {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.key().hash(state);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_that_could_leave_their_folder_or_address_are_no_names() {
        for bad in [
            "", "x", ".x", "x.", "a/b.c", "a.b/c", "...", "a...", "a./b", "a.b?c", "a.b c", "-a.b",
            "a.b\n.c", "a.é", "a.b%2f",
        ] {
            assert!(ExtensionId::parse(bad).is_none(), "{bad:?}");
        }
        assert!(ExtensionId::parse(&format!("a.{}", "b".repeat(101))).is_none());
        for good in ["esbenp.prettier-vscode", "ms_x.A-1", "a.b.c"] {
            assert_eq!(ExtensionId::parse(good).unwrap().to_string(), good);
        }
    }

    #[test]
    fn case_does_not_tell_two_apart() {
        let (a, b) = (
            ExtensionId::parse("Foo.Bar").unwrap(),
            ExtensionId::parse("foo.bar").unwrap(),
        );
        assert_eq!(a, b);
        assert_eq!(std::collections::HashSet::from([a, b]).len(), 1);
    }
}
