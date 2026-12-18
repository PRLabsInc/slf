use std::process::Command;

fn main() {
    println!("cargo:rerun-if-env-changed=SLF_BUILD");
    println!("cargo:rustc-env=SLF_BUILD={}", std::env::var("SLF_BUILD").unwrap_or_else(|_| "dev".into()));
    let says = |program: &str, args: &[&str]| {
        Command::new(program).args(args).output().ok().filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).filter(|o| !o.is_empty())
    };
    println!("cargo:rerun-if-changed=.git/HEAD");
    println!("cargo:rerun-if-changed=.git/refs/heads");
    println!("cargo:rerun-if-changed=packaging/release.pub");
    println!("cargo:rustc-env=SLF_COMMIT={}", says("git", &["rev-parse", "--short", "HEAD"]).unwrap_or_else(|| "not recorded".into()));
    println!("cargo:rustc-env=SLF_BUILT={}", says("date", &["+%b %-d, %Y at %-I:%M %p"]).unwrap_or_else(|| "not recorded".into()));
}
