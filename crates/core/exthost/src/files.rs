//! `vscode.workspace.fs` for files on disk (`MainThreadFileSystem`). Blocking: answer away from
//! the window's thread.
use crate::{dto::file_of, message::Arg, message::Reply};
use serde_json::{Value, json};
use std::{
    fs::{self, Metadata},
    io::{self, ErrorKind},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

/// The largest file handed over in one answer; the connection takes no more.
const LARGEST: u64 = 200 * 1024 * 1024;

/// An error as extensions tell them apart: a `FileSystemError` with its code in the name.
fn failed(code: &str, message: String) -> Reply {
    Reply::Error(Some(json!({
        "$isError": true, "name": format!("{code} (FileSystemError)"), "message": message, "stack": "",
    })))
}

fn io_failed(path: &Path, e: &io::Error) -> Reply {
    let code = match e.kind() {
        ErrorKind::NotFound => "EntryNotFound",
        ErrorKind::AlreadyExists => "EntryExists",
        ErrorKind::NotADirectory => "EntryNotADirectory",
        ErrorKind::IsADirectory => "EntryIsADirectory",
        ErrorKind::PermissionDenied => "NoPermissions",
        ErrorKind::FileTooLarge => "EntryTooLarge",
        _ => "Unknown",
    };
    failed(code, format!("{}: {e}", path.display()))
}

fn millis(t: io::Result<SystemTime>) -> u64 {
    let since = t.ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok());
    since.map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(0))
}

/// `FileType`: 1 a file, 2 a folder, and 64 more for a link to one.
fn kind(path: &Path, own: &Metadata) -> u32 {
    let of = |m: &Metadata| match (m.is_file(), m.is_dir()) {
        (true, _) => 1,
        (_, true) => 2,
        _ => 0,
    };
    if own.is_symlink() {
        64 | fs::metadata(path).map_or(0, |m| of(&m))
    } else {
        of(own)
    }
}

fn stat(path: &Path) -> io::Result<Value> {
    let own = fs::symlink_metadata(path)?;
    // A link tells of what it leads to, as far as that is there.
    let m = fs::metadata(path).unwrap_or_else(|_| own.clone());
    Ok(json!({
        "type": kind(path, &own), "size": m.len(),
        "ctime": millis(m.created()), "mtime": millis(m.modified()),
    }))
}

fn list(path: &Path) -> io::Result<Value> {
    let mut all = Vec::new();
    for entry in fs::read_dir(path)? {
        let entry = entry?;
        let Ok(own) = entry.metadata() else {
            continue;
        };
        all.push(json!([
            entry.file_name().to_string_lossy(),
            kind(&entry.path(), &own)
        ]));
    }
    Ok(Value::Array(all))
}

fn read(path: &Path) -> io::Result<Vec<u8>> {
    let m = fs::metadata(path)?;
    if m.is_dir() {
        return Err(ErrorKind::IsADirectory.into());
    }
    if m.len() > LARGEST {
        return Err(ErrorKind::FileTooLarge.into());
    }
    fs::read(path)
}

fn write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, bytes)
}

fn remove(path: &Path, recursive: bool) -> io::Result<()> {
    if !fs::symlink_metadata(path)?.is_dir() {
        fs::remove_file(path)
    } else if recursive {
        fs::remove_dir_all(path)
    } else {
        fs::remove_dir(path)
    }
}

/// Makes room for `to`: what is there goes if `overwrite`, and its folder is made.
fn make_room(from: &Path, to: &Path, overwrite: bool) -> io::Result<()> {
    fs::symlink_metadata(from)?;
    if to.starts_with(from) || from.starts_with(to) {
        return Err(io::Error::other("one is inside the other"));
    }
    if fs::symlink_metadata(to).is_ok() {
        if !overwrite {
            return Err(ErrorKind::AlreadyExists.into());
        }
        remove(to, true)?;
    }
    to.parent().map_or(Ok(()), fs::create_dir_all)
}

fn copy(from: &Path, to: &Path) -> io::Result<()> {
    let m = fs::symlink_metadata(from)?;
    if m.is_symlink() {
        return std::os::unix::fs::symlink(fs::read_link(from)?, to);
    }
    if !m.is_dir() {
        return fs::copy(from, to).map(drop);
    }
    fs::create_dir(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        copy(&entry.path(), &to.join(entry.file_name()))?;
    }
    Ok(())
}

/// The answer to `method`, if it is one of these. Deleting to the trash is not: only the app
/// knows how.
pub fn answer(method: &str, args: &[Arg]) -> Option<Reply> {
    let json = |n: usize| match args.get(n) {
        Some(Arg::Json(v)) => v.clone(),
        _ => Value::Null,
    };
    let file = |n: usize| -> Result<PathBuf, Reply> {
        let uri = json(n);
        let why = || format!("No file system provider found for resource '{uri}'");
        file_of(&uri).ok_or_else(|| failed("Unavailable", why()))
    };
    let path = match method {
        "$stat" | "$readdir" | "$readFile" | "$writeFile" | "$rename" | "$copy" | "$mkdir" => {
            file(0)
        }
        "$delete" if json(1)["useTrash"] != true => file(0),
        _ => return None,
    };
    let path = match path {
        Ok(path) => path,
        Err(reply) => return Some(reply),
    };
    let done = |()| Reply::Empty;
    let result = match method {
        "$stat" => stat(&path).map(Reply::Json),
        "$readdir" => list(&path).map(Reply::Json),
        "$readFile" => read(&path).map(Reply::Bytes),
        "$writeFile" => match args.get(1) {
            Some(Arg::Bytes(bytes)) => write(&path, bytes).map(done),
            _ => Err(ErrorKind::InvalidInput.into()),
        },
        "$mkdir" => fs::create_dir_all(&path).map(done),
        "$delete" => remove(&path, json(1)["recursive"] == true).map(done),
        _ => {
            let to = match file(1) {
                Ok(to) => to,
                Err(reply) => return Some(reply),
            };
            let room = make_room(&path, &to, json(2)["overwrite"] == true);
            let go = room.and_then(|()| {
                if method == "$copy" {
                    copy(&path, &to)
                } else {
                    fs::rename(&path, &to)
                }
            });
            go.map(done)
        }
    };
    Some(result.unwrap_or_else(|e| io_failed(&path, &e)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dto::file_uri;

    fn ask(method: &str, args: Vec<Arg>) -> Reply {
        answer(method, &args).unwrap()
    }

    fn uri(p: &Path) -> Arg {
        Arg::Json(file_uri(p))
    }

    /// What kind of error an extension sees.
    fn code(reply: &Reply) -> String {
        match reply {
            Reply::Error(Some(e)) => e["name"]
                .as_str()
                .unwrap()
                .replace(" (FileSystemError)", ""),
            other => format!("{other:?}"),
        }
    }

    #[test]
    fn files_are_read_written_moved_and_removed() {
        let dir = tempfile::tempdir().unwrap();
        let at = |p: &str| dir.path().join(p);
        let a = at("new/deep/a.txt");
        ask("$writeFile", vec![uri(&a), Arg::Bytes(b"one".to_vec())]);
        let Reply::Bytes(bytes) = ask("$readFile", vec![uri(&a)]) else {
            panic!("no bytes");
        };
        assert_eq!(bytes, b"one");
        let Reply::Json(s) = ask("$stat", vec![uri(&a)]) else {
            panic!("no stat");
        };
        assert_eq!((&s["type"], &s["size"]), (&json!(1), &json!(3)));
        assert!(s["mtime"].as_u64().unwrap() > 1_600_000_000_000);

        std::os::unix::fs::symlink(at("new"), at("link")).unwrap();
        let Reply::Json(all) = ask("$readdir", vec![uri(dir.path())]) else {
            panic!("no list");
        };
        let mut all = all.as_array().unwrap().clone();
        all.sort_by_key(Value::to_string);
        assert_eq!(all, [json!(["link", 66]), json!(["new", 2])]);

        let keep = || Arg::Json(json!({"overwrite": false}));
        let over = || Arg::Json(json!({"overwrite": true}));
        ask("$copy", vec![uri(&at("new")), uri(&at("two")), keep()]);
        assert_eq!(fs::read(at("two/deep/a.txt")).unwrap(), b"one");
        fs::write(at("b.txt"), "two").unwrap();
        let twice = |o: Arg| ask("$rename", vec![uri(&at("b.txt")), uri(&a), o]);
        assert_eq!(code(&twice(keep())), "EntryExists");
        twice(over());
        assert_eq!(fs::read(&a).unwrap(), b"two");
        assert!(!at("b.txt").exists());

        let gone = |r: bool| {
            let how = Arg::Json(json!({"recursive": r, "useTrash": false}));
            ask("$delete", vec![uri(&at("two")), how])
        };
        assert!(matches!(gone(false), Reply::Error(_)), "it is not empty");
        gone(true);
        assert!(!at("two").exists());
        ask("$delete", vec![uri(&at("link"))]);
        assert!(!at("link").exists() && a.exists(), "the link alone goes");
    }

    #[test]
    fn what_fails_says_how() {
        let dir = tempfile::tempdir().unwrap();
        let here = || uri(dir.path());
        assert_eq!(
            code(&ask("$stat", vec![uri(&dir.path().join("x"))])),
            "EntryNotFound"
        );
        assert_eq!(code(&ask("$readFile", vec![here()])), "EntryIsADirectory");
        let other = Arg::Json(json!({"scheme": "git", "path": "/x"}));
        assert_eq!(code(&ask("$stat", vec![other])), "Unavailable");
        assert_eq!(code(&ask("$stat", vec![])), "Unavailable");
        // A folder moved over its own parent would take itself away.
        let sub = dir.path().join("sub");
        fs::create_dir(&sub).unwrap();
        let over = || Arg::Json(json!({"overwrite": true}));
        for (from, to) in [(uri(&sub), here()), (here(), uri(&sub)), (here(), here())] {
            assert!(matches!(
                ask("$rename", vec![from, to, over()]),
                Reply::Error(_)
            ));
        }
        assert!(sub.exists());
        let trash = Arg::Json(json!({"useTrash": true}));
        assert!(
            answer("$delete", &[here(), trash]).is_none(),
            "the app's own"
        );
        assert!(answer("$setEntry", &[]).is_none());
    }
}
