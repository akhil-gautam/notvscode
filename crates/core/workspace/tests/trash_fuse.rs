//! The Trash fuse (P7-TRASH-FUSE): with `NV_TEST_NO_REAL_TRASH=1` (forced for every test by
//! `.cargo/config.toml`) `move_to_trash` never reaches the real Trash.
use nv_workspace::{
    OpError, move_to_trash,
    trash_fuse::{NO_REAL_TRASH_VAR, fake_trash_dir, fake_trash_location, trash_fuse_armed},
};
use std::path::Path;

#[test]
fn the_trash_fuse_is_armed_for_tests() {
    assert_eq!(
        std::env::var(NO_REAL_TRASH_VAR).as_deref(),
        Ok("1"),
        "`.cargo/config.toml` [env] sets it for every test"
    );
    assert!(trash_fuse_armed());
}

#[test]
fn a_temp_dir_file_and_folder_go_to_the_fake_trash() {
    let d = tempfile::tempdir().unwrap();
    // The folder as the OS gives it (`/var/...`), not by real path: either spelling finds it.
    let ws = d.path().to_path_buf();
    let f = ws.join("a.txt");
    std::fs::write(&f, "a").unwrap();
    std::fs::create_dir_all(ws.join("docs")).unwrap();
    std::fs::write(ws.join("docs/guide.md"), "g").unwrap();
    move_to_trash(&f, &ws).unwrap();
    move_to_trash(&ws.join("docs"), &ws).unwrap();
    assert!(!f.exists() && !ws.join("docs").exists());
    let at = fake_trash_location(&f).expect("a.txt diverted");
    assert!(at.starts_with(fake_trash_dir()), "{at:?}");
    assert_eq!(std::fs::read_to_string(&at).unwrap(), "a");
    let real = ws.canonicalize().unwrap();
    let docs = fake_trash_location(&real.join("docs")).expect("docs/ diverted");
    assert_eq!(std::fs::read_to_string(docs.join("guide.md")).unwrap(), "g");
}

#[test]
fn a_path_outside_the_temp_dir_is_refused_and_left_alone() {
    // This crate's own folder: never under the temp dir. Nothing is created or moved.
    let ws = Path::new(env!("CARGO_MANIFEST_DIR"));
    let file = ws.join("Cargo.toml");
    let err = move_to_trash(&file, ws).unwrap_err();
    assert!(
        matches!(&err, OpError::Trash { message, .. } if message.contains(NO_REAL_TRASH_VAR)),
        "{err:?}"
    );
    assert!(file.exists());
    assert!(fake_trash_location(&file).is_none());
}

#[test]
fn fuse_is_armed_even_without_the_cargo_env_var() {
    assert!(trash_fuse_armed());
}
