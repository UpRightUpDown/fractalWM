use fractalwm::release::{newer, setup};

const TAG: &str = "https://github.com/UpRightUpDown/fractalWM/releases/tag/";

#[test]
fn only_a_newer_version_of_fractalwm_is_an_update() {
    let from = |tag: &str| newer(&format!("{TAG}{tag}"), "1.9.0");
    assert_eq!(from("v1.10.0").as_deref(), Some("1.10.0"));
    assert_eq!(from("v2.0.0").as_deref(), Some("2.0.0"));
    for tag in [
        "v1.9.0",
        "v1.8.9",
        "v1.10",
        "1.10.0",
        "v1.10.0-beta",
        "v1.10.0.1",
        "v1.10.0/../x",
        "v01.10.0",
        "v+2.0.0",
        "v2..0",
        "",
    ] {
        assert_eq!(from(tag), None, "{tag}");
    }
    let elsewhere = "https://github.com/Someone/fractalWM/releases/tag/v2.0.0";
    assert_eq!(newer(elsewhere, "1.9.0"), None);
    assert_eq!(
        newer(
            "http://github.com/UpRightUpDown/fractalWM/releases/tag/v2.0.0",
            "1.9.0"
        ),
        None
    );
}

#[test]
fn the_installer_has_the_name_that_an_update_asks_for() {
    let script = include_str!("../installer/fractalwm.iss");
    let mut lines = script.lines();
    let name = lines.find_map(|line| line.strip_prefix("OutputBaseFilename="));
    let name = name.expect("the script names its file");
    assert_eq!(format!("{name}.exe"), setup("{#Version}"));
}
