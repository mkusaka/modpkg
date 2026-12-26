// Cases from test/index.js (ISC, see LICENSE).
use modpkg_validate_npm_package_name::{validate, validate_input, Input, Validation};

#[test]
fn validate_npm_package_name() {
    assert_eq!(
        validate_input(Input::Name("validate-npm-package-name")),
        Validation {
            valid_for_new_packages: true,
            valid_for_old_packages: true,
            warnings: vec![],
            errors: vec![]
        }
    );
    assert_eq!(
        validate_input(Input::Name("some-package")),
        Validation {
            valid_for_new_packages: true,
            valid_for_old_packages: true,
            warnings: vec![],
            errors: vec![]
        }
    );
    assert_eq!(
        validate_input(Input::Name("example.com")),
        Validation {
            valid_for_new_packages: true,
            valid_for_old_packages: true,
            warnings: vec![],
            errors: vec![]
        }
    );
    assert_eq!(
        validate_input(Input::Name("under_score")),
        Validation {
            valid_for_new_packages: true,
            valid_for_old_packages: true,
            warnings: vec![],
            errors: vec![]
        }
    );
    assert_eq!(
        validate_input(Input::Name("period.js")),
        Validation {
            valid_for_new_packages: true,
            valid_for_old_packages: true,
            warnings: vec![],
            errors: vec![]
        }
    );
    assert_eq!(
        validate_input(Input::Name("123numeric")),
        Validation {
            valid_for_new_packages: true,
            valid_for_old_packages: true,
            warnings: vec![],
            errors: vec![]
        }
    );
    assert_eq!(
        validate_input(Input::Name("crazy!")),
        Validation {
            valid_for_new_packages: false,
            valid_for_old_packages: true,
            warnings: vec!["name can no longer contain special characters (\"~'!()*\")".into()],
            errors: vec![]
        }
    );
    assert_eq!(
        validate_input(Input::Name("@npm/thingy")),
        Validation {
            valid_for_new_packages: true,
            valid_for_old_packages: true,
            warnings: vec![],
            errors: vec![]
        }
    );
    assert_eq!(
        validate_input(Input::Name("@npm-zors/money!time.js")),
        Validation {
            valid_for_new_packages: false,
            valid_for_old_packages: true,
            warnings: vec!["name can no longer contain special characters (\"~'!()*\")".into()],
            errors: vec![]
        }
    );
    assert_eq!(
        validate_input(Input::Name("@user/node_modules")),
        Validation {
            valid_for_new_packages: true,
            valid_for_old_packages: true,
            warnings: vec![],
            errors: vec![]
        }
    );
    assert_eq!(
        validate_input(Input::Name("@user/-package")),
        Validation {
            valid_for_new_packages: true,
            valid_for_old_packages: true,
            warnings: vec![],
            errors: vec![]
        }
    );
    assert_eq!(
        validate_input(Input::Name("@user/_package")),
        Validation {
            valid_for_new_packages: true,
            valid_for_old_packages: true,
            warnings: vec![],
            errors: vec![]
        }
    );
    assert_eq!(
        validate_input(Input::Name("@user/http")),
        Validation {
            valid_for_new_packages: true,
            valid_for_old_packages: true,
            warnings: vec![],
            errors: vec![]
        }
    );
    assert_eq!(
        validate_input(Input::Null),
        Validation {
            valid_for_new_packages: false,
            valid_for_old_packages: false,
            warnings: vec![],
            errors: vec!["name cannot be null".into()]
        }
    );
    assert_eq!(
        validate_input(Input::Undefined),
        Validation {
            valid_for_new_packages: false,
            valid_for_old_packages: false,
            warnings: vec![],
            errors: vec!["name cannot be undefined".into()]
        }
    );
    assert_eq!(
        validate_input(Input::NonString),
        Validation {
            valid_for_new_packages: false,
            valid_for_old_packages: false,
            warnings: vec![],
            errors: vec!["name must be a string".into()]
        }
    );
    assert_eq!(
        validate_input(Input::Name("")),
        Validation {
            valid_for_new_packages: false,
            valid_for_old_packages: false,
            warnings: vec![],
            errors: vec!["name length must be greater than zero".into()]
        }
    );
    assert_eq!(
        validate_input(Input::Name(".start-with-period")),
        Validation {
            valid_for_new_packages: false,
            valid_for_old_packages: false,
            warnings: vec![],
            errors: vec!["name cannot start with a period".into()]
        }
    );
    assert_eq!(
        validate_input(Input::Name("@npm/.")),
        Validation {
            valid_for_new_packages: false,
            valid_for_old_packages: false,
            warnings: vec![],
            errors: vec!["name cannot start with a period".into()]
        }
    );
    assert_eq!(
        validate_input(Input::Name("@npm/..")),
        Validation {
            valid_for_new_packages: false,
            valid_for_old_packages: false,
            warnings: vec![],
            errors: vec!["name cannot start with a period".into()]
        }
    );
    assert_eq!(
        validate_input(Input::Name("@npm/.package")),
        Validation {
            valid_for_new_packages: false,
            valid_for_old_packages: false,
            warnings: vec![],
            errors: vec!["name cannot start with a period".into()]
        }
    );
    assert_eq!(
        validate_input(Input::Name("_start-with-underscore")),
        Validation {
            valid_for_new_packages: false,
            valid_for_old_packages: false,
            warnings: vec![],
            errors: vec!["name cannot start with an underscore".into()]
        }
    );
    assert_eq!(
        validate_input(Input::Name("-start-with-hyphen")),
        Validation {
            valid_for_new_packages: false,
            valid_for_old_packages: false,
            warnings: vec![],
            errors: vec!["name cannot start with a hyphen".into()]
        }
    );
    assert_eq!(
        validate_input(Input::Name("--start-with-double-hyphen")),
        Validation {
            valid_for_new_packages: false,
            valid_for_old_packages: false,
            warnings: vec![],
            errors: vec!["name cannot start with a hyphen".into()]
        }
    );
    assert_eq!(
        validate_input(Input::Name("contain:colons")),
        Validation {
            valid_for_new_packages: false,
            valid_for_old_packages: false,
            warnings: vec![],
            errors: vec!["name can only contain URL-friendly characters".into()]
        }
    );
    assert_eq!(
        validate_input(Input::Name(" leading-space")),
        Validation {
            valid_for_new_packages: false,
            valid_for_old_packages: false,
            warnings: vec![],
            errors: vec![
                "name cannot contain leading or trailing spaces".into(),
                "name can only contain URL-friendly characters".into()
            ]
        }
    );
    assert_eq!(
        validate_input(Input::Name("trailing-space ")),
        Validation {
            valid_for_new_packages: false,
            valid_for_old_packages: false,
            warnings: vec![],
            errors: vec![
                "name cannot contain leading or trailing spaces".into(),
                "name can only contain URL-friendly characters".into()
            ]
        }
    );
    assert_eq!(
        validate_input(Input::Name("s/l/a/s/h/e/s")),
        Validation {
            valid_for_new_packages: false,
            valid_for_old_packages: false,
            warnings: vec![],
            errors: vec!["name can only contain URL-friendly characters".into()]
        }
    );
    assert_eq!(
        validate_input(Input::Name("node_modules")),
        Validation {
            valid_for_new_packages: false,
            valid_for_old_packages: false,
            warnings: vec![],
            errors: vec!["node_modules is not a valid package name".into()]
        }
    );
    assert_eq!(
        validate_input(Input::Name("favicon.ico")),
        Validation {
            valid_for_new_packages: false,
            valid_for_old_packages: false,
            warnings: vec![],
            errors: vec!["favicon.ico is not a valid package name".into()]
        }
    );
    assert_eq!(
        validate_input(Input::Name("http")),
        Validation {
            valid_for_new_packages: false,
            valid_for_old_packages: true,
            warnings: vec!["http is a core module name".into()],
            errors: vec![]
        }
    );
    assert_eq!(
        validate_input(Input::Name("process")),
        Validation {
            valid_for_new_packages: false,
            valid_for_old_packages: true,
            warnings: vec!["process is a core module name".into()],
            errors: vec![]
        }
    );
    assert_eq!(validate_input(Input::Name("ifyouwanttogetthesumoftwonumberswherethosetwonumbersarechosenbyfindingthelargestoftwooutofthreenumbersandsquaringthemwhichismultiplyingthembyitselfthenyoushouldinputthreenumbersintothisfunctionanditwilldothatforyou-")), Validation {valid_for_new_packages:false, valid_for_old_packages:true,warnings:vec!["name can no longer contain more than 214 characters".into()],errors:vec![]});
    assert_eq!(validate_input(Input::Name("ifyouwanttogetthesumoftwonumberswherethosetwonumbersarechosenbyfindingthelargestoftwooutofthreenumbersandsquaringthemwhichismultiplyingthembyitselfthenyoushouldinputthreenumbersintothisfunctionanditwilldothatforyou")), Validation {valid_for_new_packages:true, valid_for_old_packages:true,warnings:vec![],errors:vec![]});
    assert_eq!(
        validate_input(Input::Name("CAPITAL-LETTERS")),
        Validation {
            valid_for_new_packages: false,
            valid_for_old_packages: true,
            warnings: vec!["name can no longer contain capital letters".into()],
            errors: vec![]
        }
    );
}

#[test]
fn node_builtins() {
    let node = std::process::Command::new("node")
        .args(["-p", "require('node:module').builtinModules.join('\\n')"])
        .output()
        .expect("Node.js is required for upstream builtins coverage");
    assert!(node.status.success());
    for builtin in String::from_utf8(node.stdout).unwrap().lines() {
        if !builtin.starts_with('_') && !builtin.contains(['/', ':']) {
            assert_eq!(
                validate(builtin),
                Validation {
                    valid_for_new_packages: false,
                    valid_for_old_packages: true,
                    warnings: vec![format!("{builtin} is a core module name")],
                    errors: vec![],
                }
            );
        }
    }
}
