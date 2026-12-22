//! Windows: put the app's icon into the `.exe`. Explorer shows it, and GTK takes the icon of its windows from the
//! program's first icon resource (`RegisterGdkClass` in `gdkwindow-win32.c`), which otherwise is GTK's cube.
//!
//! The icon file is turned into a `.res` file here, which the MSVC linker takes as it is, so no resource compiler and
//! no crate is needed. Nothing happens for other systems.

use std::path::PathBuf;

const ICON: &str = "../../packaging/icons/xmas-tree.ico";
const RT_ICON: u16 = 3;
const RT_GROUP_ICON: u16 = 14;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed={ICON}");
    let target = |name| std::env::var(name).unwrap_or_default();
    if target("CARGO_CFG_TARGET_OS") != "windows" || target("CARGO_CFG_TARGET_ENV") != "msvc" {
        return;
    }
    let ico = std::fs::read(ICON).expect("the icon");
    let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR")).join("icon.res");
    std::fs::write(&out, res(&ico)).expect("write the resource");
    println!("cargo:rustc-link-arg-bins={}", out.display());
}

/// A `.res` file with the images of `ico` and the group that lists them.
fn res(ico: &[u8]) -> Vec<u8> {
    let word = |at: usize| u16::from_le_bytes([ico[at], ico[at + 1]]);
    let long = |at: usize| u32::from_le_bytes([ico[at], ico[at + 1], ico[at + 2], ico[at + 3]]) as usize;
    let count = word(4);
    let mut out = Vec::new();
    // the empty resource a 32-bit .res file starts with
    entry(&mut out, 0, 0, 0, &[]);
    // the group's header is the icon file's
    let mut group = ico[..6].to_vec();
    for i in 0..count {
        let at = 6 + 16 * usize::from(i);
        let (size, offset) = (long(at + 8), long(at + 12));
        let id = i + 1;
        entry(&mut out, RT_ICON, id, 0x1010, &ico[offset..offset + size]);
        // as in the file, with the resource's id where the offset was
        group.extend_from_slice(&ico[at..at + 12]);
        group.extend_from_slice(&id.to_le_bytes());
    }
    entry(&mut out, RT_GROUP_ICON, 1, 0x1030, &group);
    out
}

/// One resource: sizes, numbered type and name, flags and language (US English), then the data to a 4-byte boundary.
fn entry(out: &mut Vec<u8>, kind: u16, name: u16, flags: u16, data: &[u8]) {
    let language: u16 = if kind == 0 { 0 } else { 0x409 };
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out.extend_from_slice(&32u32.to_le_bytes());
    for word in [0xffff, kind, 0xffff, name, 0, 0, flags, language, 0, 0, 0, 0] {
        out.extend_from_slice(&word.to_le_bytes());
    }
    out.extend_from_slice(data);
    out.resize(out.len().next_multiple_of(4), 0);
}
