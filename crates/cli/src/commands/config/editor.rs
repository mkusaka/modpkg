//! npm config edit. Preserve literal values, placeholders and user comments.
use super::{Config, Source, private_value};
use std::{
    env, fs,
    io::{ErrorKind, Write},
    process::Command,
};
const HEADER: &str = "; mod: configuration options shown below with default values";
const END: &str = "; mod: end of default values";

pub(super) fn edit(cfg: &Config, source: Source) -> Result<(), String> {
    edit_with(
        cfg,
        source,
        |_| {},
        |command| command.status().map(|status| status.code().unwrap_or(1)),
    )
}

fn edit_with(
    cfg: &Config,
    source: Source,
    mut input: impl FnMut(&str),
    run: impl FnOnce(&mut Command) -> std::io::Result<i32>,
) -> Result<(), String> {
    let file = cfg.path(source).ok_or("Missing config file path")?;
    let editor = matches!(
        cfg.source("editor"),
        Some(Source::Cli | Source::Environment)
    )
    .then(|| cfg.get("editor"))
    .flatten()
    .map(str::to_owned)
    .or_else(|| env::var("VISUAL").ok())
    .or_else(|| env::var("EDITOR").ok())
    .unwrap_or_else(|| {
        if cfg!(windows) {
            "notepad".into()
        } else {
            "vi".into()
        }
    });
    if editor.is_empty() || editor.chars().any(char::is_control) {
        return Err("Invalid editor".into());
    }
    // npm config edit splits editor flags on whitespace. Never send the
    // arguments through a shell or split an existing executable path.
    let path = std::path::Path::new(&editor);
    let mut command = if path.is_absolute() && path.is_file() {
        Command::new(&editor)
    } else {
        let mut parts = editor.split_whitespace();
        let mut command = Command::new(parts.next().ok_or("Invalid editor")?);
        command.args(parts);
        command
    };
    let old = match file.symlink_metadata() {
        Ok(m) if m.is_file() => fs::read_to_string(file).map_err(|e| e.to_string())?,
        Ok(_) => return Err("expected a regular npmrc file".into()),
        Err(e) if e.kind() == ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e.to_string()),
    };
    let newline = if old.contains("\r\n") { "\r\n" } else { "\n" };
    let mut text = old;
    // Only replace our own complete comment block at the end of the file.
    if let Some((content, tail)) = text.rsplit_once(HEADER)
        && (content.is_empty() || content.ends_with('\n'))
        && tail.trim_end().ends_with(END)
        && tail
            .lines()
            .all(|line| line.is_empty() || line.starts_with("; "))
    {
        text = content.to_owned();
    }
    if !text.is_empty() && !text.ends_with('\n') {
        text.push_str(newline);
    }
    text.push_str(HEADER);
    text.push_str(newline);
    let mut layers = Config::default().display_layers();
    if let Some(values) = layers.remove(&Source::Default) {
        for (key, value) in values {
            if !private_value(&key, &value) {
                text.push_str(&format!("; {key}={value}{newline}"));
            }
        }
    }
    text.push_str(END);
    text.push_str(newline);
    let dir = file.parent().ok_or("Invalid config location")?;
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir).map_err(|e| e.to_string())?;
    tmp.write_all(text.as_bytes()).map_err(|e| e.to_string())?;
    tmp.as_file().sync_all().map_err(|e| e.to_string())?;
    tmp.persist(file).map_err(|e| e.error.to_string())?;
    input("start");
    let result = run(command.arg(file));
    input("end");
    let code = result.map_err(|e| e.to_string())?;
    if code != 0 {
        return Err(format!("editor process exited with code: {code}"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[test]
    fn editor_flags_are_literal_arguments_before_the_config_path() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home with spaces");
        let env = [("HOME".into(), home.display().to_string())].into();
        let cli = [("editor".into(), "code  --wait ; *".into())].into();
        let cfg = Config::load_from(dir.path(), &env, &cli, None).unwrap();
        let err = edit_with(
            &cfg,
            Source::User,
            |_| {},
            |command| {
                assert_eq!(command.get_program(), "code");
                let mut args = command.get_args();
                for arg in ["--wait", ";", "*"] {
                    assert_eq!(args.next().unwrap(), arg);
                }
                assert!(args.eq([home.join(".npmrc").as_os_str()]));
                Ok(7)
            },
        )
        .unwrap_err();
        assert_eq!(err, "editor process exited with code: 7");
    }

    #[test]
    fn edit_user_config() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        fs::create_dir(&home).unwrap();
        let file = home.join(".npmrc");
        fs::write(&file, "foo=bar\nbar=baz").unwrap();
        let env = [("HOME".into(), home.display().to_string())].into();
        let cli = [("editor".into(), "vim".into())].into();
        let cfg = Config::load_from(dir.path(), &env, &cli, None).unwrap();
        let order = RefCell::new(Vec::new());
        edit_with(
            &cfg,
            Source::User,
            |event| order.borrow_mut().push(event.to_owned()),
            |command| {
                assert_eq!(command.get_program(), "vim");
                assert!(command.get_args().eq([file.as_os_str()]));
                order.borrow_mut().push("editor".into());
                Ok(0)
            },
        )
        .unwrap();
        assert_eq!(order.into_inner(), ["start", "editor", "end"]);
        let text = fs::read_to_string(file).unwrap();
        assert!(text.contains("foo=bar\nbar=baz"));
        assert!(text.contains("shown below with default values"));
    }
}
