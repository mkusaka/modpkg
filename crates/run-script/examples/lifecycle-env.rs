//! Compare lifecycle environment construction without executing any script.
use modpkg_run_script::{RunOptions, make_spawn_args, package_envs};
use serde_json::Value;
use std::{collections::BTreeMap, io};

fn main() {
    let input: Value = serde_json::from_reader(io::stdin().lock()).unwrap();
    let numbers = package_envs(&input);
    let cwd = std::env::current_dir().unwrap();
    let mut paths = Vec::new();
    for env in input["paths"].as_array().unwrap() {
        let mut options = RunOptions::new(&cwd, "test");
        options.env = serde_json::from_value(env.clone()).unwrap();
        let command = make_spawn_args(&options, &Value::Null, "test").unwrap();
        let entries = command
            .get_envs()
            .filter_map(|(name, value)| {
                let name = name.to_str()?;
                name.eq_ignore_ascii_case("path")
                    .then(|| (name.to_owned(), value.unwrap().to_str().unwrap().to_owned()))
            })
            .collect::<BTreeMap<_, _>>();
        paths.push(entries);
    }
    serde_json::to_writer(io::stdout().lock(), &(numbers, paths)).unwrap();
}
