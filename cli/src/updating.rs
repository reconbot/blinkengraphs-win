//! `blinkengraphs update`: check GitHub, ask, then download, check and install (ADR 0028).

use std::io::{BufRead, IsTerminal, Write};

pub fn run(check_only: bool, yes: bool, prerelease: bool) -> Result<(), String> {
    if update::managed() {
        return Err(update::MANAGED.into());
    }
    let config = config::Config::read(&config::dir().join("config.toml"));
    let prereleases = prerelease || config.updates.prereleases;
    let offer = update::win::check(model::VERSION, prereleases)?;
    // The tray's next look at the cache then agrees, unless this run widened the search.
    if !prerelease || config.updates.prereleases {
        let _ = update::Checked {
            at: model::now(),
            offer: offer.clone(),
            error: None,
        }
        .save();
    }
    let Some(o) = offer else {
        println!(
            "blinkengraphs {} is the newest{}.",
            model::VERSION,
            if prereleases {
                ", prereleases included"
            } else {
                " release"
            }
        );
        return Ok(());
    };
    println!(
        "blinkengraphs {} is available{} (this is {}).\nRelease notes: {}",
        o.version,
        if o.prerelease { " as a prerelease" } else { "" },
        model::VERSION,
        o.page
    );
    if check_only {
        return Ok(());
    }
    let scope = update::win::scope().ok_or_else(|| {
        format!(
            "this copy isn't installed by the MSI, so it can't update itself; download it from {}",
            o.page
        )
    })?;
    if !yes {
        if !std::io::stdin().is_terminal() {
            return Err("not installing without asking; pass --yes".into());
        }
        print!("Install it? [y/N] ");
        let _ = std::io::stdout().flush();
        let mut answer = String::new();
        let _ = std::io::stdin().lock().read_line(&mut answer);
        if !matches!(answer.trim(), "y" | "Y" | "yes" | "Yes") {
            println!("Not installed.");
            return Ok(());
        }
    }
    println!("Downloading {}…", o.msi);
    let tty = std::io::stdout().is_terminal();
    let msi = update::win::download(&o, &mut |step| {
        if let (true, update::Step::Downloading { got, size }) = (tty, step) {
            print!("\r{} of {}", update::mb(got), update::mb(size));
            let _ = std::io::stdout().flush();
        }
        true
    });
    if tty {
        println!();
    }
    let msi = msi?;
    println!("Checked: its SHA-256, its signature by this program's publisher, and its version.");
    let pid = update::win::install(&msi, scope)?.pid;
    println!(
        "Windows Installer is installing it (pid {pid}); its window shows progress. A running tray closes and starts again. `blinkengraphs version` shows the result."
    );
    Ok(())
}
