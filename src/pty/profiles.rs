//! Terminal profiles: the shells a user can pick for new tabs and panes.

use crate::config::ShellCommand;
use std::path::Path;

/// One entry of the profile dropdown. `command == None` means "system default".
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ShellProfile {
    pub name: String,
    pub command: Option<ShellCommand>,
}

/// Builds the profile list shown in the settings window.
///
/// The first entry is always the system default. If `current` is a custom shell
/// that detection did not find, it is appended so the selection is not lost.
pub(crate) fn shell_profiles(default_label: &str, current: Option<&ShellCommand>) -> Vec<ShellProfile> {
    let mut profiles = vec![ShellProfile {
        name: default_label.to_string(),
        command: None,
    }];
    profiles.extend(detect_shells().into_iter().map(|(name, command)| ShellProfile {
        name,
        command: Some(command),
    }));
    if let Some(current) = current
        && !profiles.iter().any(|p| p.command.as_ref() == Some(current))
    {
        profiles.push(ShellProfile {
            name: display_name(&current.program),
            command: Some(current.clone()),
        });
    }
    profiles
}

/// Index of `current` in `profiles`, or 0 (system default) if it is not listed.
pub(crate) fn profile_index(profiles: &[ShellProfile], current: Option<&ShellCommand>) -> usize {
    profiles
        .iter()
        .position(|p| p.command.as_ref() == current)
        .unwrap_or(0)
}

/// The shell command stored for the profile at `index` (`None` = system default).
pub(crate) fn profile_command(profiles: &[ShellProfile], index: usize) -> Option<ShellCommand> {
    profiles.get(index).and_then(|p| p.command.clone())
}

/// Display names of all profiles, in order, for dropdown widgets.
pub(crate) fn profile_names(profiles: &[ShellProfile]) -> Vec<&str> {
    profiles.iter().map(|p| p.name.as_str()).collect()
}

fn display_name(program: &str) -> String {
    Path::new(program)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(program)
        .to_string()
}

#[cfg(windows)]
fn detect_shells() -> Vec<(String, ShellCommand)> {
    let mut shells = Vec::new();
    if let Some(cmd) = find_in_path("cmd.exe") {
        shells.push(("Command Prompt".to_string(), ShellCommand::new(cmd)));
    }
    if let Some(ps) = find_in_path("powershell.exe") {
        shells.push(("Windows PowerShell".to_string(), ShellCommand::new(ps)));
    }
    if let Some(pwsh) = find_in_path("pwsh.exe") {
        shells.push(("PowerShell 7".to_string(), ShellCommand::new(pwsh)));
    }
    if let Some(bash) = find_git_bash() {
        shells.push((
            "Git Bash".to_string(),
            ShellCommand {
                program: bash,
                args: vec!["--login".to_string(), "-i".to_string()],
            },
        ));
    }
    if let Some(wsl) = find_in_path("wsl.exe") {
        shells.push(("WSL".to_string(), ShellCommand::new(wsl)));
    }
    shells
}

#[cfg(windows)]
fn find_in_path(exe: &str) -> Option<String> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|dir| dir.join(exe))
        .find(|candidate| candidate.is_file())
        .map(|p| p.to_string_lossy().into_owned())
}

#[cfg(windows)]
fn find_git_bash() -> Option<String> {
    ["ProgramFiles", "ProgramW6432", "LOCALAPPDATA"]
        .iter()
        .filter_map(std::env::var_os)
        .flat_map(|base| {
            let base = std::path::PathBuf::from(base);
            [
                base.join("Git").join("bin").join("bash.exe"),
                base.join("Programs").join("Git").join("bin").join("bash.exe"),
            ]
        })
        .find(|candidate| candidate.is_file())
        .map(|p| p.to_string_lossy().into_owned())
}

#[cfg(unix)]
fn detect_shells() -> Vec<(String, ShellCommand)> {
    let Ok(content) = std::fs::read_to_string("/etc/shells") else {
        return Vec::new();
    };
    parse_etc_shells(&content)
        .into_iter()
        .filter(|program| Path::new(program).is_file())
        .map(|program| (display_name(&program), ShellCommand::new(program)))
        .collect()
}

/// Parses `/etc/shells`: one path per line, `#` comments. Keeps the first path
/// for each shell name, so `/bin/bash` and `/usr/bin/bash` show up only once.
#[cfg(any(unix, test))]
fn parse_etc_shells(content: &str) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    content
        .lines()
        .map(str::trim)
        .filter(|line| line.starts_with('/'))
        .filter(|line| seen.insert(display_name(line)))
        .map(str::to_string)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_profile_is_system_default() {
        let profiles = shell_profiles("Default", None);
        assert_eq!(profiles[0].name, "Default");
        assert_eq!(profiles[0].command, None);
        assert_eq!(profile_index(&profiles, None), 0);
    }

    #[test]
    fn unknown_current_shell_is_appended_and_selected() {
        let custom = ShellCommand::new("/opt/custom/myshell");
        let profiles = shell_profiles("Default", Some(&custom));
        let index = profile_index(&profiles, Some(&custom));
        assert_eq!(profiles[index].name, "myshell");
        assert_eq!(profile_command(&profiles, index), Some(custom));
    }

    #[test]
    fn out_of_range_index_means_default() {
        let profiles = shell_profiles("Default", None);
        assert_eq!(profile_command(&profiles, 999), None);
    }

    #[test]
    fn parse_etc_shells_skips_comments_and_duplicates() {
        let content = "# comment\n/bin/sh\n/bin/bash\n/usr/bin/bash\n\n/usr/bin/zsh\n";
        assert_eq!(parse_etc_shells(content), vec!["/bin/sh", "/bin/bash", "/usr/bin/zsh"]);
    }
}
