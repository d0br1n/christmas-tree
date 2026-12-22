//! Where the save file goes on each system. Pure functions of the environment, so every rule is tested everywhere.

use std::ffi::OsString;
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(not(test), allow(dead_code))] // each build uses one of them
pub enum Os {
    Linux,
    Windows,
    Mac,
}

/// The directory that holds `tree.json`:
///
/// - `$XDG_CONFIG_HOME/xmas-tree` on every system when that is set to an absolute path (scratch copies and tests);
/// - Linux: `~/.config/xmas-tree`;
/// - Windows: `%APPDATA%\xmas-tree`;
/// - macOS: `~/Library/Application Support/xmas-tree`.
pub fn config_dir(os: Os, var: impl Fn(&str) -> Option<OsString>) -> PathBuf {
    let path = |name: &str| var(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    let base = path("XDG_CONFIG_HOME")
        .filter(|p| p.is_absolute())
        .or_else(|| match os {
            Os::Linux => path("HOME").map(|h| h.join(".config")),
            Os::Windows => path("APPDATA").or_else(|| path("USERPROFILE").map(|h| h.join("AppData").join("Roaming"))),
            Os::Mac => path("HOME").map(|h| h.join("Library").join("Application Support")),
        });
    let fallback = if os == Os::Linux { ".config" } else { "." };
    base.unwrap_or_else(|| PathBuf::from(fallback)).join("xmas-tree")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env<'a>(pairs: &'a [(&'a str, PathBuf)]) -> impl Fn(&str) -> Option<OsString> + 'a {
        move |name| {
            pairs
                .iter()
                .find(|(k, _)| *k == name)
                .map(|(_, v)| v.clone().into_os_string())
        }
    }

    #[test]
    fn each_system_has_its_own_directory() {
        let home = std::env::temp_dir().join("home");
        let data = std::env::temp_dir().join("roaming");
        let vars = [("HOME", home.clone()), ("APPDATA", data.clone())];
        assert_eq!(
            config_dir(Os::Linux, env(&vars)),
            home.join(".config").join("xmas-tree")
        );
        assert_eq!(config_dir(Os::Windows, env(&vars)), data.join("xmas-tree"));
        assert_eq!(
            config_dir(Os::Mac, env(&vars)),
            home.join("Library").join("Application Support").join("xmas-tree")
        );
    }

    #[test]
    fn an_absolute_xdg_config_home_wins_everywhere_a_relative_one_nowhere() {
        let xdg = std::env::temp_dir().join("xdg");
        let home = std::env::temp_dir().join("home");
        for os in [Os::Linux, Os::Windows, Os::Mac] {
            let vars = [("XDG_CONFIG_HOME", xdg.clone()), ("HOME", home.clone())];
            assert_eq!(config_dir(os, env(&vars)), xdg.join("xmas-tree"), "{os:?}");
            let relative = [("XDG_CONFIG_HOME", PathBuf::from("rel")), ("HOME", home.clone())];
            assert_ne!(
                config_dir(os, env(&relative)),
                PathBuf::from("rel").join("xmas-tree"),
                "{os:?}"
            );
        }
    }

    #[test]
    fn missing_variables_fall_back() {
        let profile = std::env::temp_dir().join("profile");
        let vars = [("USERPROFILE", profile.clone())];
        assert_eq!(
            config_dir(Os::Windows, env(&vars)),
            profile.join("AppData").join("Roaming").join("xmas-tree")
        );
        assert_eq!(
            config_dir(Os::Linux, env(&[])),
            PathBuf::from(".config").join("xmas-tree")
        );
        assert_eq!(config_dir(Os::Mac, env(&[])), PathBuf::from(".").join("xmas-tree"));
    }
}
