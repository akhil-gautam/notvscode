//! `nv-fake-agent [--script turns.json]`: the scripted ACP agent over stdio. Without a script
//! (or `NV_FAKE_AGENT_SCRIPT`) it plays [`nv_fake_agent::demo_script`].
use nv_fake_agent::{ProcessHost, Script, demo_script, serve};
use std::{path::PathBuf, sync::Arc};

fn main() {
    let mut args = std::env::args().skip(1);
    let mut path = std::env::var_os("NV_FAKE_AGENT_SCRIPT").map(PathBuf::from);
    while let Some(arg) = args.next() {
        if arg == "--script" {
            path = args.next().map(PathBuf::from);
        }
    }
    let script = match path {
        Some(p) => match std::fs::read_to_string(&p)
            .map_err(|e| e.to_string())
            .and_then(|s| serde_json::from_str::<Script>(&s).map_err(|e| e.to_string()))
        {
            Ok(s) => s,
            Err(e) => {
                eprintln!("nv-fake-agent: cannot load {}: {e}", p.display());
                std::process::exit(2);
            }
        },
        None => demo_script(),
    };
    serve(
        script,
        std::io::stdin(),
        std::io::stdout(),
        Arc::new(ProcessHost),
    );
}
