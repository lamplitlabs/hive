//! Puts the helper's sources inside the crate: `helper/Sources/*.swift` and
//! `helper/Info.plist` become string constants in
//! `$OUT_DIR/helper_sources.rs`, which `src/helper.rs` includes, and
//! `helper/AppIcon.icns` is copied beside it for `include_bytes!`. `hive`
//! builds the helper from these on the owner's machine, so a `hive` binary
//! needs no checkout beside it.
//!
//! The crate folder is read from the environment when this runs, never baked
//! in with `env!`: the target folder is shared between checkouts.

use std::env;
use std::fmt::Write as _;
use std::fs;
use std::path::PathBuf;

/// A source's name goes on the compiler's command line, so it holds nothing
/// a shell or an option parser reads: letters, digits, `_`, `-`, `.`, and
/// it does not start with `-` or `.`.
fn plain_name(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
}

fn main() {
    let crate_dir = PathBuf::from(
        env::var_os("CARGO_MANIFEST_DIR").expect("cargo sets CARGO_MANIFEST_DIR for build scripts"),
    );
    let out_dir =
        PathBuf::from(env::var_os("OUT_DIR").expect("cargo sets OUT_DIR for build scripts"));
    let helper = crate_dir.join("helper");
    let sources = helper.join("Sources");

    // Relative to the package, so the fingerprint names no checkout.
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=helper/Sources");
    println!("cargo:rerun-if-changed=helper/Info.plist");
    println!("cargo:rerun-if-changed=helper/AppIcon.icns");

    let mut names: Vec<String> = fs::read_dir(&sources)
        .unwrap_or_else(|e| panic!("reading {}: {e}", sources.display()))
        .filter_map(|entry| {
            let entry = entry.expect("reading the helper's sources");
            let name = entry.file_name().into_string().unwrap_or_else(|name| {
                panic!("a helper source has a name that is not UTF-8: {name:?}")
            });
            (name.ends_with(".swift") && entry.path().is_file()).then_some(name)
        })
        .collect();
    // Bytewise, as `LC_ALL=C ls` in helper/build.sh: the order the compiler
    // gets the files in is part of what makes two builds the same.
    names.sort_unstable();
    assert!(
        !names.is_empty(),
        "no .swift file in {}: the helper has no sources",
        sources.display()
    );

    let mut out = String::from(
        "// Written by build.rs from helper/Sources/*.swift and helper/Info.plist.\n\n\
         /// The helper's Swift sources: file name and text, sorted by name bytewise.\n\
         pub const SOURCES: &[(&str, &str)] = &[\n",
    );
    for name in &names {
        assert!(
            plain_name(name),
            "helper source {name:?}: a name takes letters, digits, `_`, `-` and `.` only, and starts with a letter, a digit or `_`"
        );
        println!("cargo:rerun-if-changed=helper/Sources/{name}");
        let path = sources.join(name);
        let text = fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("reading {} as UTF-8 text: {e}", path.display()));
        writeln!(out, "    ({name:?}, {text:?}),").expect("writing to a string");
    }
    out.push_str("];\n\n");

    let plist_path = helper.join("Info.plist");
    let plist = fs::read_to_string(&plist_path)
        .unwrap_or_else(|e| panic!("reading {} as UTF-8 text: {e}", plist_path.display()));
    writeln!(
        out,
        "/// The helper's `Contents/Info.plist`.\npub const INFO_PLIST: &str = {plist:?};"
    )
    .expect("writing to a string");

    // The app's icon (helper/icon.sh makes it from Hive's own). It is part
    // of what is signed, so it is carried as the bytes that were committed.
    let icon_path = helper.join("AppIcon.icns");
    let icon =
        fs::read(&icon_path).unwrap_or_else(|e| panic!("reading {}: {e}", icon_path.display()));
    assert!(
        icon.starts_with(b"icns"),
        "{} is not an icon file: run helper/icon.sh",
        icon_path.display()
    );
    let icon_target = out_dir.join("AppIcon.icns");
    fs::write(&icon_target, icon)
        .unwrap_or_else(|e| panic!("writing {}: {e}", icon_target.display()));

    let target = out_dir.join("helper_sources.rs");
    fs::write(&target, out).unwrap_or_else(|e| panic!("writing {}: {e}", target.display()));
}
