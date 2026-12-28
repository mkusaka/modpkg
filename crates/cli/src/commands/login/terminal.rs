//! Legacy npm-profile prompts. No password arguments or redirected input.
use super::{Config, Url, web_login};
use std::io::{self, IsTerminal, Write};

fn prompt(label: &str, hidden: bool) -> Result<String, String> {
    let input = io::stdin();
    if !input.is_terminal() || !io::stderr().is_terminal() {
        return Err("ELOGIN: authentication requires an interactive terminal".into());
    }
    let _guard = hidden
        .then(|| echo::disable(&input))
        .transpose()
        .map_err(|_| "ELOGIN: cannot disable terminal echo")?;
    let mut output = io::stderr().lock();
    write!(output, "{label}")
        .and_then(|_| output.flush())
        .map_err(|_| "ELOGIN: terminal unavailable")?;
    let mut line = String::new();
    let result = input.read_line(&mut line);
    if hidden {
        let _ = writeln!(output);
    }
    result.map_err(|_| "ELOGIN: terminal read failed")?;
    let len = line.trim_end_matches(['\r', '\n']).len();
    line.truncate(len);
    if line.is_empty() || line.len() > 4096 || line.chars().any(char::is_control) {
        return Err("ELOGIN: invalid terminal input".into());
    }
    Ok(line)
}

pub(crate) fn secret(label: &str) -> Result<String, String> {
    prompt(label, true)
}

pub(super) fn authenticate(config: &Config, registry: &Url) -> Result<String, String> {
    if config.offline() {
        return Err("ENOTCACHED: login requires network access".into());
    }
    eprintln!("Log in to {}", registry.origin().ascii_serialization());
    let username = prompt("Username: ", false)?;
    let password = prompt("Password: ", true)?;
    let date = chrono::DateTime::<chrono::Utc>::from(std::time::SystemTime::now())
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    web_login::legacy(registry, config, username.trim(), &password, &date)
}

#[cfg(unix)]
mod echo {
    use rustix::termios::{LocalModes, OptionalActions, Termios, tcgetattr, tcsetattr};
    use std::io::{self, Stdin};

    pub(super) struct Restore<'a>(&'a Stdin, Termios);

    impl Drop for Restore<'_> {
        fn drop(&mut self) {
            let _ = tcsetattr(self.0, OptionalActions::Now, &self.1);
        }
    }

    pub(super) fn disable(input: &Stdin) -> io::Result<Restore<'_>> {
        let original = tcgetattr(input)?;
        let mut mode = original.clone();
        mode.local_modes
            .remove(LocalModes::ECHO | LocalModes::ECHONL | LocalModes::ISIG);
        tcsetattr(input, OptionalActions::Flush, &mode)?;
        Ok(Restore(input, original))
    }
}

#[cfg(windows)]
mod echo {
    use std::io::{self, Stdin};
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::System::Console::{
        ENABLE_ECHO_INPUT, ENABLE_PROCESSED_INPUT, GetConsoleMode, SetConsoleMode,
    };

    pub(super) struct Restore<'a>(&'a Stdin, u32);

    impl Drop for Restore<'_> {
        fn drop(&mut self) {
            // SAFETY: the borrowed console input handle outlives this guard.
            unsafe { SetConsoleMode(self.0.as_raw_handle(), self.1) };
        }
    }

    pub(super) fn disable(input: &Stdin) -> io::Result<Restore<'_>> {
        let mut mode = 0;
        let handle = input.as_raw_handle();
        // SAFETY: the input is borrowed and the output points to a live u32.
        if unsafe { GetConsoleMode(handle, &mut mode) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let hidden = mode & !(ENABLE_ECHO_INPUT | ENABLE_PROCESSED_INPUT);
        // SAFETY: the same handle remains valid until restoration.
        if unsafe { SetConsoleMode(handle, hidden) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Restore(input, mode))
    }
}
