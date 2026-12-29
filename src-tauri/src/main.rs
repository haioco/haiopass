#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // Logging is initialized inside `run()`: the privileged TUN helper must
    // install its own debug filter before any other subscriber claims the
    // global slot, otherwise helper debug logs are silently dropped.
    haio_bypass_lib::run()
}
