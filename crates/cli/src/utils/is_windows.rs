//! Shell selection for completion on Windows and MSYS2.
fn is_git_bash_msystem(system: Option<&str>) -> bool {
    matches!(
        system,
        Some("MINGW32" | "MINGW64" | "UCRT64" | "CLANG32" | "CLANG64" | "CLANGARM64")
    )
}

pub fn is_windows_shell(windows: bool, system: Option<&str>, term: Option<&str>) -> bool {
    windows && !is_git_bash_msystem(system) && term != Some("cygwin")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn git_bash_msystems() {
        for name in [
            "MINGW64",
            "MINGW32",
            "UCRT64",
            "CLANG64",
            "CLANG32",
            "CLANGARM64",
        ] {
            assert!(is_git_bash_msystem(Some(name)));
        }
        for other in [Some("MSYS"), Some("nogmingw"), None, Some("")] {
            assert!(!is_git_bash_msystem(other));
        }
    }

    #[test]
    fn windows_shell_selection() {
        assert!(!is_windows_shell(false, None, None));
        assert!(is_windows_shell(true, None, None));
        for system in ["MINGW64", "UCRT64", "CLANG64"] {
            assert!(!is_windows_shell(true, Some(system), None));
        }
        assert!(!is_windows_shell(true, None, Some("cygwin")));
        assert!(is_windows_shell(true, Some("nogmingw"), None));
    }
}
