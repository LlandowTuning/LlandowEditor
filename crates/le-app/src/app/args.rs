use std::path::{Path, PathBuf};

pub(crate) struct Args {
    pub(crate) path: Option<String>,
    /// Further project folders to open after the first path, in command-line order.
    pub(crate) additional_projects: Vec<PathBuf>,
    pub(crate) size_mib: usize,
    pub(crate) vsync: bool,
    pub(crate) bench: Option<String>,
    pub(crate) ungated: bool,
    /// Options an extension declared, as (flag, value), for the extensions to read.
    pub(crate) extension_options: Vec<(String, String)>,
    pub(crate) new_project: Option<String>,
    pub(crate) size_given: bool,
}

/// A project to open or create once any extension's cover has gone.
pub(crate) enum ProjectTarget {
    Open(PathBuf),
    Create {
        root: PathBuf,
        bin: PathBuf,
    },
    /// A project saved as one file (`.ltpack`), to check, import and open.
    Pack(PathBuf),
}

pub(crate) fn is_project(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("ltproj"))
}

/// Read the command line (without the program name). `declared` are the
/// options the extensions asked for; any other `--option` is an error.
pub(crate) fn parse_args(argv: impl IntoIterator<Item = String>, declared: &[&str]) -> Result<Args, String> {
    let mut args = Args {
        path: None,
        additional_projects: Vec::new(),
        size_mib: 8,
        vsync: true,
        bench: None,
        ungated: false,
        extension_options: Vec::new(),
        new_project: None,
        size_given: false,
    };
    let mut it = argv.into_iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--no-vsync" => args.vsync = false,
            "--bench" | "--ungated" if !cfg!(feature = "dev-tools") => {
                return Err(format!("{a} is a development option and is not part of this build"));
            }
            "--bench" => args.bench = Some(it.next().ok_or("--bench needs an output path")?),
            "--ungated" => args.ungated = true,
            "--new-project" => args.new_project = Some(it.next().ok_or("--new-project needs a folder name ending .ltproj")?),
            "--size-mib" => {
                args.size_given = true;
                let v = it.next().ok_or("--size-mib needs a number")?;
                args.size_mib = v.parse().map_err(|_| format!("bad --size-mib value: {v}"))?;
                if !(1..=64).contains(&args.size_mib) {
                    return Err("--size-mib must be 1..=64".into());
                }
            }
            flag if declared.contains(&flag) => {
                let value = it.next().ok_or_else(|| format!("{flag} needs a value"))?;
                args.extension_options.retain(|(f, _)| f != flag);
                args.extension_options.push((flag.to_string(), value));
            }
            flag if flag.starts_with("--") => return Err(format!("unknown option: {flag}")),
            _ if args.path.is_none() => args.path = Some(a),
            _ => args.additional_projects.push(a.into()),
        }
    }
    let paths = || args.path.iter().map(Path::new).chain(args.additional_projects.iter().map(PathBuf::as_path));
    if paths().any(crate::is_plugin_package) {
        return Err("Open LlandowEditor and install the .ltplugin file through Plugins.".into());
    }
    if !args.additional_projects.is_empty() {
        if args.new_project.is_some() || args.bench.is_some() || args.size_given {
            return Err("Opening multiple projects cannot be combined with --new-project, --bench or --size-mib".into());
        }
        if !paths().all(is_project) {
            return Err("Open one binary file at a time. To open several projects together, select only .ltproj folders.".into());
        }
    }
    Ok(args)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(argv: &[&str]) -> Result<Args, String> {
        parse_args(argv.iter().map(|s| s.to_string()), &["--example"])
    }

    #[test]
    fn multiple_projects_keep_their_order_around_options() {
        let args = parse(&["First car.ltproj", "--example", "value", "Second.LTPROJ", "--no-vsync", "third.ltproj"]).unwrap();
        assert_eq!(args.path.as_deref(), Some("First car.ltproj"));
        assert_eq!(args.additional_projects, [PathBuf::from("Second.LTPROJ"), PathBuf::from("third.ltproj")]);
        assert_eq!(args.extension_options, [("--example".to_owned(), "value".to_owned())]);
        assert!(!args.vsync);
    }

    #[test]
    fn multiple_paths_reject_raw_files_and_conflicting_start_modes() {
        for argv in [
            &["first.bin", "second.ltproj"][..],
            &["first.ltproj", "second.bin"],
            &["first.bin", "second.bin"],
            &["first.ltproj", "second.ltproj", "--new-project", "created.ltproj"],
            &["--bench", "out.json", "first.ltproj", "second.ltproj"],
            &["first.ltproj", "--size-mib", "8", "second.ltproj"],
        ] {
            assert!(parse(argv).is_err(), "accepted {argv:?}");
        }
    }

    #[test]
    fn single_binary_import_still_uses_the_first_path() {
        let args = parse(&["ecu.bin", "--new-project", "car.ltproj"]).unwrap();
        assert_eq!(args.path.as_deref(), Some("ecu.bin"));
        assert_eq!(args.new_project.as_deref(), Some("car.ltproj"));
        assert!(args.additional_projects.is_empty());
    }
}
