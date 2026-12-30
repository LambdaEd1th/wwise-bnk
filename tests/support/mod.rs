//! Explicitly requested local corpora must never pass without reading fixtures.
use std::{
    env, fs,
    path::{Path, PathBuf},
};

pub fn fixtures(var: &str, extensions: &[&str]) -> Vec<PathBuf> {
    fn collect(path: &Path, extensions: &[&str], paths: &mut Vec<PathBuf>) {
        let entries = fs::read_dir(path).unwrap_or_else(|err| panic!("{}: {err}", path.display()));
        for entry in entries {
            let entry = entry.unwrap();
            let kind = entry.file_type().unwrap();
            let path = entry.path();
            if kind.is_dir() && entry.file_name() != "target" {
                collect(&path, extensions, paths);
            } else if kind.is_file()
                && path.extension().is_some_and(|ext| {
                    extensions
                        .iter()
                        .any(|wanted| ext.eq_ignore_ascii_case(wanted))
                })
            {
                paths.push(path);
            }
        }
    }

    let root =
        env::var_os(var).unwrap_or_else(|| panic!("set {var} to the local fixture directory"));
    let mut paths = Vec::new();
    collect(Path::new(&root), extensions, &mut paths);
    assert!(!paths.is_empty(), "no fixtures found in {var}");
    paths.sort();
    paths
}
