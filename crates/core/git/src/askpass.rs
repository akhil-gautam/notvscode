//! Git never prompts on a terminal nobody can answer. VS Code's git extension (`class Askpass`)
//! sets `GIT_ASKPASS`, `SSH_ASKPASS` and `SSH_ASKPASS_REQUIRE` in the environment of every git
//! process; without its IPC input box they name `askpass-empty.sh` / `ssh-askpass-empty.sh`
//! (`#!/bin/sh` and `echo ''`, 17 bytes) and `SSH_ASKPASS_REQUIRE` is `force`. The editor for a
//! merge or rebase is `git-editor-empty.sh` (`#!/bin/sh\n`) as `GIT_EDITOR`, so `git pull`
//! creating a merge commit does not wait for an editor that has no terminal. Only the "empty"
//! arm is taken here. `SSH_AUTH_SOCK` and `credential.helper` are left alone: the ssh agent and
//! the user's keychain helper still answer before any askpass is consulted.
use std::{
    ffi::OsString,
    fs, io,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    sync::{
        OnceLock,
        atomic::{AtomicBool, Ordering},
    },
};

/// Bumped when a script changes.
pub const DIR_NAME: &str = "askpass-v1";
/// `askpass-empty.sh` and `ssh-askpass-empty.sh`.
pub const ASKPASS: &str = "#!/bin/sh\necho ''";
/// `git-editor-empty.sh`.
pub const EDITOR: &str = "#!/bin/sh\n";

const ASKPASS_FILE: &str = "askpass-empty.sh";
const SSH_ASKPASS_FILE: &str = "ssh-askpass-empty.sh";
const EDITOR_FILE: &str = "git-editor-empty.sh";

#[derive(Clone, Debug)]
pub struct Askpass {
    dir: PathBuf,
}

impl Askpass {
    /// Write the three scripts (mode 0o755) in `<base>/askpass-v1/`, each through a temp file
    /// and `rename`, skipping a file whose content and mode are already right.
    pub fn install(base: &Path) -> io::Result<Askpass> {
        let dir = base.join(DIR_NAME);
        fs::create_dir_all(&dir)?;
        write_script(&dir, ASKPASS_FILE, ASKPASS)?;
        write_script(&dir, SSH_ASKPASS_FILE, ASKPASS)?;
        write_script(&dir, EDITOR_FILE, EDITOR)?;
        Ok(Askpass { dir })
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// `GIT_ASKPASS`, `SSH_ASKPASS`, `SSH_ASKPASS_REQUIRE=force`, `GIT_EDITOR` (the path
    /// quoted, as VS Code does).
    pub fn env(&self) -> Vec<(&'static str, OsString)> {
        let mut editor = OsString::from("\"");
        editor.push(self.dir.join(EDITOR_FILE));
        editor.push("\"");
        vec![
            ("GIT_ASKPASS", self.dir.join(ASKPASS_FILE).into()),
            ("SSH_ASKPASS", self.dir.join(SSH_ASKPASS_FILE).into()),
            ("SSH_ASKPASS_REQUIRE", "force".into()),
            ("GIT_EDITOR", editor),
        ]
    }
}

fn write_script(dir: &Path, name: &str, content: &str) -> io::Result<()> {
    let path = dir.join(name);
    let right_mode = fs::metadata(&path)
        .map(|m| m.permissions().mode() & 0o777 == 0o755)
        .unwrap_or(false);
    if right_mode && fs::read(&path).is_ok_and(|b| b == content.as_bytes()) {
        return Ok(());
    }
    let tmp = dir.join(format!(".{name}.tmp-{}", std::process::id()));
    fs::write(&tmp, content)?;
    let renamed = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o755))
        .and_then(|()| fs::rename(&tmp, &path));
    if renamed.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    renamed
}

static INSTALLED: OnceLock<Askpass> = OnceLock::new();
/// `git.useIntegratedAskPass` and `git.useEditorAsCommitInput`: both default to on.
static ASKPASS_ON: AtomicBool = AtomicBool::new(true);
static EDITOR_ON: AtomicBool = AtomicBool::new(true);

/// Apply each half of [`env`] only while its setting is on (the extension's `getEnv`s return
/// nothing when it is off, so the user's own askpass or editor stays). Process-wide, like
/// [`set`]; the settings code calls it whenever the settings change.
pub fn set_enabled(askpass: bool, editor: bool) {
    ASKPASS_ON.store(askpass, Ordering::Relaxed);
    EDITOR_ON.store(editor, Ordering::Relaxed);
}

/// Set the process-wide installed scripts. Idempotent: the first call wins.
pub fn set(askpass: Askpass) {
    let _ = INSTALLED.set(askpass);
}

/// The environment `command()` adds: [`Askpass::env`] when [`set`] was called, else the
/// fallback `GIT_ASKPASS=true`, `SSH_ASKPASS=true`, `SSH_ASKPASS_REQUIRE=force`,
/// `GIT_EDITOR=true` (`true` prints nothing and exits 0, which git reads as an empty answer
/// or an accepted message).
pub fn env() -> Vec<(&'static str, OsString)> {
    let mut vars = installed_env();
    let (askpass, editor) = (
        ASKPASS_ON.load(Ordering::Relaxed),
        EDITOR_ON.load(Ordering::Relaxed),
    );
    vars.retain(|(key, _)| {
        if *key == "GIT_EDITOR" {
            editor
        } else {
            askpass
        }
    });
    vars
}

fn installed_env() -> Vec<(&'static str, OsString)> {
    match INSTALLED.get() {
        Some(a) => a.env(),
        None => vec![
            ("GIT_ASKPASS", "true".into()),
            ("SSH_ASKPASS", "true".into()),
            ("SSH_ASKPASS_REQUIRE", "force".into()),
            ("GIT_EDITOR", "true".into()),
        ],
    }
}
