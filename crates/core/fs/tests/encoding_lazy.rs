//! Alone in its own test binary: the single-byte tables are process-wide, so a count of the
//! loaded ones is only meaningful when no other test runs beside it.
use nv_fs::encoding::{decode, encode, loaded_sbcs_tables};

#[test]
fn single_byte_tables_load_lazily_one_per_encoding_on_first_use() {
    assert_eq!(loaded_sbcs_tables(), 0, "nothing is parsed at start");
    decode(b"abc", "windows1252").unwrap();
    decode(b"abc", "shiftjis").unwrap();
    decode(b"abc", "utf8").unwrap();
    assert_eq!(
        loaded_sbcs_tables(),
        0,
        "encoding_rs encodings parse no table"
    );
    decode(b"abc", "cp437").unwrap();
    assert_eq!(loaded_sbcs_tables(), 1);
    decode(b"xyz", "cp437").unwrap();
    encode("abc", "cp437").unwrap();
    assert_eq!(
        loaded_sbcs_tables(),
        1,
        "the table is shared, not parsed again"
    );
    decode(b"abc", "koi8t").unwrap();
    assert_eq!(loaded_sbcs_tables(), 2);
}
