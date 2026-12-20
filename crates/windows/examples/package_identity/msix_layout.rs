//! Stage the fixture payload before the hosted worker signs and installs it.

use std::io::{self, Write};
#[cfg(windows)]
use std::path::Path;

const LOGO_SIZES: [u32; 3] = [44, 50, 150];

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
    use std::{
        fs::{self, File},
        io::BufWriter,
    };

    let package = Package::new(suffix)?;
    fs::create_dir(layout)?;
    fs::copy(executable, layout.join("package_identity.exe"))?;
    for size in LOGO_SIZES {
        let file = File::create(layout.join(format!("Logo{size}.png")))?;
        let mut output = BufWriter::new(file);
        write_logo(&mut output, size).map_err(io::Error::other)?;
        output.flush()?;
    }
    fs::write(layout.join("AppxManifest.xml"), package.manifest())?;
    Ok(package)
}

fn write_logo(output: impl Write, size: u32) -> Result<(), png::EncodingError> {
    let mut png = png::Encoder::new(output, size, size);
    png.set_color(png::ColorType::Rgba);
    png.set_depth(png::BitDepth::Eight);
    let mut png = png.write_header()?;
    png.write_image_data(&vec![0; (4 * size * size) as usize])?;
    png.finish()
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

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
    fn logos_have_the_requested_dimensions_and_transparent_pixels() {
        for size in LOGO_SIZES {
            let mut bytes = Vec::new();
            write_logo(&mut bytes, size).unwrap();
            let mut png = png::Decoder::new(Cursor::new(bytes)).read_info().unwrap();
            let mut pixels = vec![0xff; png.output_buffer_size().unwrap()];
            let frame = png.next_frame(&mut pixels).unwrap();
            assert_eq!((frame.width, frame.height), (size, size));
            assert_eq!(frame.color_type, png::ColorType::Rgba);
            assert!(pixels.iter().all(|&pixel| pixel == 0));
        }
    }
}
