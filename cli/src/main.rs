//! `blinkengraphs`: the command line. What it does is blinkengraphs-rs's `cli` (ADR 0055).

use std::process::ExitCode;

fn main() -> ExitCode {
    let words: Vec<String> = std::env::args().skip(1).collect();
    ExitCode::from(cli::run(&words))
}

#[cfg(test)]
mod tests {
    /// `.cargo/config.toml` names both for the shared crates (ADR 0053).
    #[test]
    fn the_shared_crates_take_this_app_s_version_and_overrides() {
        assert!(model::VERSION.starts_with(env!("CARGO_PKG_VERSION")));
        let mode = config::Config::default().appearance.mode;
        assert_eq!(mode, config::Mode::Dark);
    }
}
