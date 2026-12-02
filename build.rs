// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Compiles `lists/*.txt` into adblock-rust's binary format at build time,
//! so Zurfer never parses ~190,000 filter rules at startup. The result and
//! the scriptlets are deflate-compressed: the exe gets ~4x smaller, and it
//! carries no plain-text malware domains for antivirus heuristics to flag.
//!
//! It also draws the app icon (no image files in the repo) and embeds it
//! with version info as a Windows resource.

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
            "cargo:rustc-link-arg-bins=/MANIFESTDEPENDENCY:type='win32' \
             name='Microsoft.Windows.Common-Controls' version='6.0.0.0' \
             processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'"
        );
    }
    println!("cargo:rerun-if-changed=lists");
    println!("cargo:rerun-if-changed=build.rs");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_icon_and_version();
    }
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

/// Writes zurfer.ico and a resource script with version info, and has
/// embed-resource compile and link them.
fn embed_icon_and_version() {
    let out = Path::new(&env::var("OUT_DIR").unwrap()).to_path_buf();
    let sizes = [16u32, 20, 24, 32, 40, 48, 64, 256];
    let pngs: Vec<Vec<u8>> = sizes.iter().map(|&s| png(s, &icon(s))).collect();
    let mut ico = vec![0, 0, 1, 0, sizes.len() as u8, 0];
    let mut offset = 6 + 16 * sizes.len() as u32;
    for (s, data) in sizes.iter().zip(&pngs) {
        let dim = if *s >= 256 { 0 } else { *s as u8 };
        ico.extend([dim, dim, 0, 0, 1, 0, 32, 0]);
        ico.extend((data.len() as u32).to_le_bytes());
        ico.extend(offset.to_le_bytes());
        offset += data.len() as u32;
    }
    pngs.iter().for_each(|d| ico.extend(d));
    fs::write(out.join("zurfer.ico"), ico).expect("write icon");

    let v = env::var("CARGO_PKG_VERSION").unwrap();
    let nums: Vec<&str> = v.split(['.', '-']).take(3).collect();
    let comma = format!("{},0", nums.join(","));
    let rc = [
        "1 ICON \"zurfer.ico\"".to_string(),
        "1 VERSIONINFO".into(),
        format!("FILEVERSION {comma}"),
        format!("PRODUCTVERSION {comma}"),
        "BEGIN".into(),
        "BLOCK \"StringFileInfo\"".into(),
        "BEGIN".into(),
        "BLOCK \"040904B0\"".into(),
        "BEGIN".into(),
        "VALUE \"FileDescription\", \"Zurfer\"".into(),
        "VALUE \"ProductName\", \"Zurfer\"".into(),
        format!("VALUE \"FileVersion\", \"{v}\""),
        format!("VALUE \"ProductVersion\", \"{v}\""),
        "VALUE \"LegalCopyright\", \"MPL-2.0\"".into(),
        "END".into(),
        "END".into(),
        "BLOCK \"VarFileInfo\"".into(),
        "BEGIN".into(),
        "VALUE \"Translation\", 0x409, 1200".into(),
        "END".into(),
        "END".into(),
    ]
    .join("\n");
    let rc_path = out.join("zurfer.rc");
    fs::write(&rc_path, rc).expect("write resource script");
    embed_resource::compile(&rc_path, embed_resource::NONE)
        .manifest_optional()
        .expect("compile resources");
}

/// The icon: a teal rounded square with a dark "Z", 4x4 supersampled.
fn icon(size: u32) -> Vec<u8> {
    let (teal, ink) = ([45u8, 212, 191], [13u8, 14, 17]);
    let t = 0.15; // stroke width, as a fraction of the size
    let mut rgba = Vec::with_capacity((size * size * 4) as usize);
    for py in 0..size {
        for px in 0..size {
            let (mut cover, mut ink_cover) = (0.0f32, 0.0f32);
            for sy in 0..4 {
                for sx in 0..4 {
                    let x = (px as f32 + (sx as f32 + 0.5) / 4.0) / size as f32;
                    let y = (py as f32 + (sy as f32 + 0.5) / 4.0) / size as f32;
                    if !in_rounded_square(x, y, 0.23) {
                        continue;
                    }
                    cover += 1.0;
                    let bar = (0.26..=0.74).contains(&x)
                        && ((0.24..=0.24 + t).contains(&y) || (0.76 - t..=0.76).contains(&y));
                    // Clipped to the Z's box, so the stroke ends are flat.
                    let diagonal = (0.26..=0.74).contains(&x)
                        && (0.24..=0.76).contains(&y)
                        && segment_distance(x, y, (0.74, 0.24 + t), (0.26, 0.76 - t)) < t * 0.6;
                    if bar || diagonal {
                        ink_cover += 1.0;
                    }
                }
            }
            let mix = |i: usize| {
                if cover == 0.0 {
                    0
                } else {
                    let k = ink_cover / cover;
                    (teal[i] as f32 * (1.0 - k) + ink[i] as f32 * k) as u8
                }
            };
            rgba.extend([mix(0), mix(1), mix(2), (cover / 16.0 * 255.0) as u8]);
        }
    }
    rgba
}

fn in_rounded_square(x: f32, y: f32, r: f32) -> bool {
    let dx = (r - x).max(x - (1.0 - r)).max(0.0);
    let dy = (r - y).max(y - (1.0 - r)).max(0.0);
    (0.0..=1.0).contains(&x) && (0.0..=1.0).contains(&y) && dx * dx + dy * dy <= r * r
}

fn segment_distance(x: f32, y: f32, a: (f32, f32), b: (f32, f32)) -> f32 {
    let (vx, vy) = (b.0 - a.0, b.1 - a.1);
    let k = (((x - a.0) * vx + (y - a.1) * vy) / (vx * vx + vy * vy)).clamp(0.0, 1.0);
    ((x - a.0 - k * vx).powi(2) + (y - a.1 - k * vy).powi(2)).sqrt()
}

/// Minimal PNG encoder (RGBA, no filtering), enough for icon entries.
fn png(size: u32, rgba: &[u8]) -> Vec<u8> {
    fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
        out.extend((data.len() as u32).to_be_bytes());
        let start = out.len();
        out.extend(kind);
        out.extend(data);
        let crc = crc32(&out[start..]);
        out.extend(crc.to_be_bytes());
    }
    let mut raw = Vec::with_capacity(rgba.len() + size as usize);
    for row in rgba.chunks(size as usize * 4) {
        raw.push(0);
        raw.extend(row);
    }
    let mut ihdr = Vec::new();
    ihdr.extend(size.to_be_bytes());
    ihdr.extend(size.to_be_bytes());
    ihdr.extend([8, 6, 0, 0, 0]);
    let mut out = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    chunk(&mut out, b"IHDR", &ihdr);
    chunk(
        &mut out,
        b"IDAT",
        &miniz_oxide::deflate::compress_to_vec_zlib(&raw, 9),
    );
    chunk(&mut out, b"IEND", &[]);
    out
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}
