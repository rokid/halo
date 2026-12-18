#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|arg| arg == "--ws-worker") {
        rokid_halo_lib::run_ws_worker();
        return;
    }
    rokid_halo_lib::run();
}
