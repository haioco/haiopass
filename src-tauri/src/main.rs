#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // The privileged TUN helper installs its own subscriber (with the
    // `tun=debug` directive and stderr output); initialising a global one here
    // first made its `try_init` fail and silenced all TUN debug logging.
    let is_tun_helper = std::env::args().nth(1).as_deref()
        == Some(haio_bypass_lib::tun::HELPER_ARG);
    if !is_tun_helper {
        tracing_subscriber::fmt()
            .with_env_filter(
                tracing_subscriber::EnvFilter::try_from_default_env()
                    .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
            )
            .init();
    }

    haio_bypass_lib::run()
}
