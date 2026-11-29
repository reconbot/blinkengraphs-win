// The commit a Hello names, from CI's checkout; empty for local builds.
fn main() {
    println!("cargo:rerun-if-env-changed=GITHUB_SHA");
    let sha = std::env::var("GITHUB_SHA").unwrap_or_default();
    println!(
        "cargo:rustc-env=BLINKENGRAPHS_BUILD={}",
        &sha[..sha.len().min(7)]
    );
}
