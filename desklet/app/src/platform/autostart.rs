//! Start at login: what each system's entry says. Pure functions (tested everywhere); the file and registry access is
//! in the system's module.

#![cfg_attr(not(test), allow(dead_code))] // each build uses one system's part

use std::io;
use std::path::{Path, PathBuf};

use super::APP_ID;

/// The running program, as an autostart entry should name it. On Linux a binary replaced while running (by
/// `install.sh`) reads back as `path (deleted)`. Inside an AppImage the program is at a mount point that is gone after
/// it quits, so the AppImage file is named instead.
pub fn exe_path() -> io::Result<String> {
    let exe = std::env::current_exe()?;
    let var = |name| std::env::var_os(name).map(PathBuf::from);
    let exe = appimage(&exe, var("APPIMAGE"), var("APPDIR")).unwrap_or(exe);
    let s = exe
        .into_os_string()
        .into_string()
        .map_err(|_| io::Error::other("the program's path is not Unicode"))?;
    Ok(s.strip_suffix(" (deleted)").map(str::to_owned).unwrap_or(s))
}

/// The AppImage file this program runs from. `APPIMAGE` is inherited by everything an AppImage starts (a terminal, a
/// launcher), so it counts only when the program itself is inside that AppImage's `APPDIR`.
fn appimage(exe: &Path, image: Option<PathBuf>, appdir: Option<PathBuf>) -> Option<PathBuf> {
    let (image, appdir) = (image?, appdir?);
    (image.is_absolute() && appdir.is_absolute() && exe.starts_with(&appdir)).then_some(image)
}

/// Why a macOS program path will not be there at the next login: Gatekeeper runs a quarantined app from a random
/// read-only copy ("translocation"), and a disk image is gone once ejected. `read_only` is about the volume holding it.
pub fn unstable_location(exe: &str, read_only: bool) -> Option<&'static str> {
    if exe.contains("/AppTranslocation/") {
        Some("macOS is running it from a temporary copy")
    } else if exe.starts_with("/Volumes/") && read_only {
        Some("it is running from the disk image")
    } else {
        None
    }
}

/// `Exec=` value for a program path, per the Desktop Entry spec: quoted when it holds a reserved character (inside the
/// quotes `"`, `` ` ``, `$` and `\` take a backslash, and every backslash is then doubled for the string value), and a
/// literal `%` written `%%`.
pub fn desktop_exec(exe: &str) -> String {
    const RESERVED: &str = " \t\n\"'\\><~|&;$*?#()`";
    let exe = exe.replace('%', "%%");
    if !exe.chars().any(|c| RESERVED.contains(c)) {
        return exe;
    }
    let mut quoted = String::from("\"");
    for c in exe.chars() {
        match c {
            '"' | '`' | '$' => {
                quoted.push_str("\\\\");
                quoted.push(c);
            }
            '\\' => quoted.push_str("\\\\\\\\"),
            '\n' => quoted.push_str("\\n"),
            _ => quoted.push(c),
        }
    }
    quoted.push('"');
    quoted
}

/// The program an entry's `Exec=` names, as [`desktop_exec`] (or `install.sh`, or a person) wrote it.
pub fn desktop_entry_target(text: &str) -> Option<String> {
    let value = text.lines().find_map(|line| {
        let (key, value) = line.split_once('=')?;
        (key.trim() == "Exec").then(|| value.trim())
    })?;
    // first the escapes of any string value, then those of a quoted argument
    let mut string = String::new();
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        match (c, c == '\\') {
            (_, false) => string.push(c),
            _ => match chars.next() {
                Some('s') => string.push(' '),
                Some('n') => string.push('\n'),
                Some('t') => string.push('\t'),
                Some('r') => string.push('\r'),
                Some(other) => string.push(other),
                None => {}
            },
        }
    }
    let program = match string.strip_prefix('"') {
        Some(quoted) => {
            let mut program = String::new();
            let mut chars = quoted.chars();
            loop {
                match chars.next()? {
                    '"' => break program,
                    '\\' => program.push(chars.next()?),
                    c => program.push(c),
                }
            }
        }
        None => string.split_whitespace().next()?.to_string(),
    };
    Some(program.replace("%%", "%"))
}

/// `~/.config/autostart/xmas-tree.desktop`: the same text `install.sh` writes.
pub fn desktop_entry(exe: &str) -> String {
    format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=Christmas tree\n\
         Comment=Animated glyph Christmas tree on the desktop\n\
         Exec={}\n\
         Terminal=false\n\
         NoDisplay=true\n\
         X-GNOME-Autostart-enabled=true\n",
        desktop_exec(exe)
    )
}

/// An existing autostart entry can still be switched off (the session's Startup Applications does that).
pub fn desktop_entry_enabled(text: &str) -> bool {
    !text.lines().any(|line| {
        let Some((key, value)) = line.split_once('=') else {
            return false;
        };
        matches!(
            (key.trim(), value.trim()),
            ("Hidden", "true") | ("X-GNOME-Autostart-enabled", "false")
        )
    })
}

/// `~/Library/LaunchAgents/<APP_ID>.plist`.
pub fn launch_agent_plist(exe: &str) -> String {
    let exe = exe.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <plist version=\"1.0\">\n\
         <dict>\n\
         \t<key>Label</key>\n\
         \t<string>{APP_ID}</string>\n\
         \t<key>ProgramArguments</key>\n\
         \t<array>\n\
         \t\t<string>{exe}</string>\n\
         \t</array>\n\
         \t<key>RunAtLoad</key>\n\
         \t<true/>\n\
         \t<key>ProcessType</key>\n\
         \t<string>Interactive</string>\n\
         </dict>\n\
         </plist>\n"
    )
}

/// The `HKCU\...\Run` value: the path in quotes (a Windows path cannot hold a quote).
pub fn run_command(exe: &str) -> String {
    format!("\"{exe}\"")
}

/// The program a `Run` value names is there (the portable zip may have been moved since it was written).
pub fn run_target_exists(value: &str) -> bool {
    Path::new(value.trim_end_matches('\0').trim_matches('"')).is_file()
}

/// The program a LaunchAgent written by [`launch_agent_plist`] starts.
pub fn plist_target(plist: &str) -> Option<String> {
    let args = plist.split_once("<array>")?.1;
    let exe = args.split_once("<string>")?.1.split_once("</string>")?.0;
    Some(exe.replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&"))
}

/// Task Manager and Settings leave the Run value and mark it in `Explorer\StartupApproved\Run`: an odd first byte
/// means disabled.
pub fn startup_disabled(approved: &[u8]) -> bool {
    approved.first().is_some_and(|b| b & 1 == 1)
}

/// Write an entry file whole (the directory is created).
pub fn write_entry(path: &Path, text: &str) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, path)
}

/// Remove an entry file; one that is not there is fine.
pub fn remove_entry(path: &Path) -> io::Result<()> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn an_appimage_is_named_only_for_a_program_inside_it() {
        let (image, dir) = (PathBuf::from("/h/x.AppImage"), PathBuf::from("/tmp/.mount_x"));
        let inside = Path::new("/tmp/.mount_x/usr/bin/xmas-tree");
        assert_eq!(
            appimage(inside, Some(image.clone()), Some(dir.clone())),
            Some(image.clone())
        );
        // another AppImage started this program
        assert_eq!(
            appimage(Path::new("/usr/bin/xmas-tree"), Some(image.clone()), Some(dir)),
            None
        );
        assert_eq!(appimage(inside, Some(image.clone()), None), None);
        assert_eq!(appimage(inside, Some(image), Some(PathBuf::new())), None);
    }

    #[test]
    fn a_disk_image_or_translocated_path_is_refused() {
        let app = "Xmas Tree.app/Contents/MacOS/xmas-tree";
        assert!(unstable_location(&format!("/Volumes/Xmas Tree/{app}"), true).is_some());
        assert!(unstable_location(&format!("/private/var/folders/a/T/AppTranslocation/1-2/d/{app}"), true).is_some());
        // an app installed on a second, writable disk stays put
        assert_eq!(unstable_location(&format!("/Volumes/Data/{app}"), false), None);
        assert_eq!(unstable_location(&format!("/Applications/{app}"), false), None);
    }

    #[test]
    fn exec_is_quoted_only_when_it_has_to_be() {
        assert_eq!(desktop_exec("/usr/bin/xmas-tree"), "/usr/bin/xmas-tree");
        assert_eq!(desktop_exec("/a b/xmas-tree"), "\"/a b/xmas-tree\"");
        assert_eq!(desktop_exec("/100%/x"), "/100%%/x");
        assert_eq!(desktop_exec("/a$b/x"), r#""/a\\$b/x""#);
        assert_eq!(desktop_exec(r#"/a"b/x"#), r#""/a\\"b/x""#);
        assert_eq!(desktop_exec(r"/a\b/x"), r#""/a\\\\b/x""#);
    }

    #[test]
    fn the_entrys_program_is_read_back() {
        for exe in [
            "/usr/bin/xmas-tree",
            "/a b/Xmas Tree.AppImage",
            "/100%/x",
            "/a$b/x",
            r#"/a"b/x"#,
            r"/a\b/x",
            "/a`b\nc/x",
        ] {
            assert_eq!(
                desktop_entry_target(&desktop_entry(exe)).as_deref(),
                Some(exe),
                "{exe:?}"
            );
        }
        assert_eq!(
            desktop_entry_target("Exec=xmas-tree --x\n").as_deref(),
            Some("xmas-tree")
        );
        assert_eq!(desktop_entry_target("Exec=\"unterminated\n"), None);
        assert_eq!(desktop_entry_target("Name=x\n"), None);
    }

    #[test]
    fn desktop_entry_is_what_install_sh_writes() {
        let script = include_str!("../../../install.sh");
        let exe = "/opt/some where/bin/xmas-tree";
        let written: String = script
            .lines()
            .skip_while(|l| !l.ends_with("<<DESKTOP"))
            .skip(1)
            .take_while(|l| *l != "DESKTOP")
            .map(|l| format!("{}\n", l.replace("$exec_path", &format!("\"{exe}\""))))
            .collect();
        assert_eq!(desktop_entry(exe), written);
    }

    #[test]
    fn a_switched_off_entry_is_off() {
        let on = desktop_entry("/x");
        assert!(desktop_entry_enabled(&on));
        assert!(!desktop_entry_enabled(&format!("{on}Hidden=true\n")));
        assert!(!desktop_entry_enabled(&on.replace("enabled=true", "enabled=false")));
    }

    #[test]
    fn plist_escapes_the_path_and_runs_at_load() {
        let p = launch_agent_plist("/Apps/a&b <c>/xmas-tree");
        assert!(p.contains("<string>/Apps/a&amp;b &lt;c&gt;/xmas-tree</string>"));
        assert!(p.contains("<key>RunAtLoad</key>\n\t<true/>"));
        assert!(p.contains(&format!("<string>{APP_ID}</string>")));
    }

    #[test]
    fn an_entry_names_its_program() {
        let exe = "/Apps/a&b <c>/xmas-tree";
        assert_eq!(plist_target(&launch_agent_plist(exe)).as_deref(), Some(exe));
        assert_eq!(plist_target("<plist/>"), None);
        let here = std::env::current_exe().unwrap();
        let value = format!("{}\0", run_command(here.to_str().unwrap()));
        assert!(run_target_exists(&value));
        assert!(!run_target_exists(&run_command("/no/such/xmas-tree")));
    }

    #[test]
    fn run_key_command_is_quoted() {
        assert_eq!(
            run_command(r"C:\Program Files\x\xmas-tree.exe"),
            r#""C:\Program Files\x\xmas-tree.exe""#
        );
    }

    #[test]
    fn startup_approved_flags() {
        assert!(!startup_disabled(&[]));
        assert!(!startup_disabled(&[2, 0, 0, 0]));
        assert!(!startup_disabled(&[6, 0, 0, 0]));
        assert!(startup_disabled(&[3, 0, 0, 0]));
    }

    #[test]
    fn entry_files_are_written_and_removed() {
        let dir = std::env::temp_dir().join(format!("xmas-tree-autostart-test-{}", std::process::id()));
        let path = dir.join("autostart").join("xmas-tree.desktop");
        write_entry(&path, "one").unwrap();
        write_entry(&path, "two").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "two");
        remove_entry(&path).unwrap();
        assert!(!path.exists());
        remove_entry(&path).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
