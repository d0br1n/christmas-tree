//! Start at login: what each system's entry says. Pure functions (tested everywhere); the file and registry access is
//! in the system's module.

#![cfg_attr(not(test), allow(dead_code))] // each build uses one system's part

use std::io;
use std::path::{Path, PathBuf};

use super::APP_ID;

/// The running program, as an autostart entry should name it. On Linux a binary replaced while running (by
/// `install.sh`) reads back as `path (deleted)`.
pub fn exe_path() -> io::Result<String> {
    let exe = std::env::current_exe()?;
    let s = exe
        .into_os_string()
        .into_string()
        .map_err(|_| io::Error::other("the program's path is not Unicode"))?;
    Ok(s.strip_suffix(" (deleted)").map(str::to_owned).unwrap_or(s))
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
