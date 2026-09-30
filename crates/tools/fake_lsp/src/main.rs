//! `nv-fake-lsp [options]`: the fake language server over stdio (see the library docs).
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let options = nv_fake_lsp::Options::from_args(&args);
    let stdin = std::io::stdin().lock();
    let stdout = std::io::stdout().lock();
    let code = nv_fake_lsp::serve(stdin, stdout, std::io::stderr(), &options);
    std::process::exit(code);
}
