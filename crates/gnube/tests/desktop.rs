//! The launcher: once installed, Gnube shows up in the app grid with its own
//! icon, and its windows group under that launcher.

use std::path::PathBuf;

use gnube::APP_ID;

fn data(path: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../data").join(path)
}

fn desktop_entry() -> Vec<(String, String)> {
    let path = data(&format!("{APP_ID}.desktop"));
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let mut lines = text.lines();
    assert_eq!(lines.next(), Some("[Desktop Entry]"));
    lines
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|l| {
            let (k, v) = l.split_once('=').unwrap_or_else(|| panic!("not key=value: {l}"));
            (k.to_owned(), v.to_owned())
        })
        .collect()
}

fn key(entry: &[(String, String)], name: &str) -> String {
    entry.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone()).unwrap_or_else(|| panic!("no {name}="))
}

#[test]
fn desktop_file_launches_gnube_with_its_own_icon() {
    let entry = desktop_entry();
    assert_eq!(key(&entry, "Type"), "Application");
    assert_eq!(key(&entry, "Name"), "Gnube");
    assert_eq!(key(&entry, "Exec"), "gnube");
    assert_eq!(key(&entry, "Icon"), APP_ID);
    assert_eq!(key(&entry, "Terminal"), "false");
    assert!(key(&entry, "Categories").contains("AudioVideo;"));
}

#[test]
fn app_icon_is_a_scalable_svg_named_after_the_app_id() {
    let path = data(&format!("icons/{APP_ID}.svg"));
    let svg = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    assert!(svg.trim_start().starts_with("<svg"));
    assert!(svg.contains("viewBox=\"0 0 128 128\""));
}

#[test]
fn binary_name_matches_the_desktop_exec() {
    assert_eq!(env!("CARGO_PKG_NAME"), key(&desktop_entry(), "Exec"));
}
