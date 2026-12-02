// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Compiles `lists/*.txt` into adblock-rust's binary format at build time,
//! so Zurfer never parses ~190,000 filter rules at startup. The result and
//! the scriptlets are deflate-compressed: the exe gets ~4x smaller, and it
//! carries no plain-text malware domains for antivirus heuristics to flag.

use std::{env, fs, path::Path};

use adblock::Engine;
use adblock::lists::{FilterSet, ParseOptions};
use adblock::resources::PermissionMask;

fn main() {
    // Common Controls v6: modern control styles and the address-bar hint
    // text. Embedded by the linker, no resource compiler needed.
    if env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
        println!(
            "cargo:rustc-link-arg-bins=/MANIFESTDEPENDENCY:type='win32'              name='Microsoft.Windows.Common-Controls' version='6.0.0.0'              processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'"
        );
    }
    println!("cargo:rerun-if-changed=lists");
    let mut lists: Vec<_> = fs::read_dir("lists")
        .expect("lists/ folder")
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "txt"))
        .collect();
    lists.sort();

    let mut set = FilterSet::new(false);
    for path in &lists {
        // uBlock Origin's own lists may use its "trusted" scriptlets.
        let trusted = path
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("ubo-");
        let opts = ParseOptions {
            permissions: PermissionMask::from_bits(trusted as u8),
            ..Default::default()
        };
        set.add_filter_list(fs::read_to_string(path).expect("read list"), opts);
    }
    let out = env::var("OUT_DIR").unwrap();
    let pack = |name: &str, data: &[u8]| {
        let packed = miniz_oxide::deflate::compress_to_vec(data, 9);
        fs::write(Path::new(&out).join(name), packed).expect("write packed data");
    };
    pack(
        "filters.dat.z",
        &Engine::new_with_filter_set(set).serialize(),
    );
    pack(
        "scriptlets.json.z",
        &fs::read("lists/ubo-scriptlets.json").expect("scriptlets"),
    );
}
