//! Prints every command id of the menu table, one per line, so each can be checked against
//! VS Code's bundle:
//! `cargo run -q -p nv_shell --example list_menu_ids | while read id; do grep -c "\"$id\"" ...; done`
fn main() {
    for id in nv_shell::menu_table::all_command_ids() {
        println!("{id}");
    }
}
