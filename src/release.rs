//! Which versions there are, and what they are called on GitHub.

pub const HOST: &str = "github.com";
const PROJECT: &str = "/UpRightUpDown/fractalWM";

/// GitHub answers this with the address of the newest release.
pub fn latest() -> String {
    format!("{PROJECT}/releases/latest")
}

/// The version that such an address is about, when it is newer than `now`.
pub fn newer(address: &str, now: &str) -> Option<String> {
    let version = address.strip_prefix(&format!("https://{HOST}{PROJECT}/releases/tag/v"))?;
    (numbers(version)? > numbers(now)?).then(|| version.into())
}

/// Three plain numbers, so nothing else can get into the name of a file or an address.
fn numbers(version: &str) -> Option<[u16; 3]> {
    let mut parts = version.split('.');
    let mut next = || {
        let part = parts.next()?;
        let is_plain =
            part.bytes().all(|b| b.is_ascii_digit()) && (part == "0" || !part.starts_with('0'));
        part.parse().ok().filter(|_| is_plain)
    };
    let found = [next()?, next()?, next()?];
    parts.next().is_none().then_some(found)
}

pub fn setup(version: &str) -> String {
    format!("fractalWM-{version}-setup.exe")
}

/// Where its installer is.
pub fn download(version: &str) -> String {
    format!("{PROJECT}/releases/download/v{version}/{}", setup(version))
}
