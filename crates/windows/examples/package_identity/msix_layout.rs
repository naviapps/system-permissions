//! Stage the fixture payload before the hosted worker signs and installs it.

use std::io;
#[cfg(windows)]
use std::path::Path;

const LOGOS: [(&str, &[u8]); 3] = [
    ("Logo44.png", include_bytes!("assets/Logo44.png")),
    ("Logo50.png", include_bytes!("assets/Logo50.png")),
    ("Logo150.png", include_bytes!("assets/Logo150.png")),
];

pub(super) struct Package {
    pub identity: String,
    pub publisher: String,
    pub alias: String,
}

impl Package {
    fn new(suffix: &str) -> io::Result<Self> {
        if suffix.len() != 12
            || !suffix
                .bytes()
                .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Expected 12 lowercase hexadecimal digits",
            ));
        }
        let identity = format!("NaviApps.SystemPermissions.Test.{suffix}");
        Ok(Self {
            publisher: format!("CN={identity}"),
            identity,
            alias: format!("system-permissions-{suffix}.exe"),
        })
    }

    fn manifest(&self) -> String {
        format!(
            include_str!("AppxManifest.xml"),
            identity = self.identity,
            publisher = self.publisher,
            alias = self.alias,
        )
    }
}

#[cfg(windows)]
pub(super) fn stage(layout: &Path, suffix: &str, executable: &Path) -> io::Result<Package> {
    use std::fs;

    let package = Package::new(suffix)?;
    fs::create_dir(layout)?;
    fs::copy(executable, layout.join("package_identity.exe"))?;
    for (name, bytes) in LOGOS {
        fs::write(layout.join(name), bytes)?;
    }
    fs::write(layout.join("AppxManifest.xml"), package.manifest())?;
    Ok(package)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_contains_the_properties_of_the_same_fixture_identity() {
        let package = Package::new("0123456789ab").unwrap();
        let manifest = package.manifest();
        assert!(manifest.contains(&format!("Name=\"{}\"", package.identity)));
        assert!(manifest.contains(&format!("Publisher=\"{}\"", package.publisher)));
        assert!(manifest.contains(&format!("Alias=\"{}\"", package.alias)));
        assert!(manifest.contains("ProcessorArchitecture=\"x64\""));
        assert!(manifest.contains("Executable=\"package_identity.exe\""));
        assert!(manifest.contains("<DeviceCapability Name=\"webcam\"/>"));
        assert!(Package::new("0123456789A!").is_err());
    }

    #[test]
    fn bundled_logos_match_manifest_references() {
        let manifest = Package::new("0123456789ab").unwrap().manifest();
        assert_eq!(manifest.matches(".png").count(), LOGOS.len());
        for (name, _) in LOGOS {
            assert!(
                manifest.contains(name),
                "missing manifest reference to {name}"
            );
        }
    }
}
