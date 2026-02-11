//! Multi-call binary implementing dpkg maintainer scripts (postinst,
//! prerm, postrm) as compiled Rust. Dispatches on argv\[0\].
//!
//! dpkg stores these independently in /var/lib/dpkg/info/, so even
//! the postrm survives package removal.

fn main() {
    let argv0 = std::env::args()
        .next()
        .unwrap_or_else(|| String::from("maintainer_scripts"));

    let name = std::path::Path::new(&argv0)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("maintainer_scripts");

    match name {
        "postinst" | "prerm" | "postrm" => {
            eprintln!("maintainer_scripts: {} not yet implemented", name);
            std::process::exit(1);
        }
        _ => {
            eprintln!(
                "maintainer_scripts: unknown script '{}'. \
                 Expected postinst, prerm, or postrm.",
                name
            );
            std::process::exit(1);
        }
    }
}
