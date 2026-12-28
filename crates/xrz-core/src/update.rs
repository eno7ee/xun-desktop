use std::cmp::Ordering;
use std::fmt;

pub const KERNEL_REPO: &str = "eno7ee/xun";

pub const MIN_SUPPORTED_KERNEL: (u32, u32, u32) = (0, 4, 0);

const TAG_PREFIX: &str = "v";

pub const ASSET_PREFIX: &str = "xun";

const CHECKSUM_SUFFIX: &str = ".sha256";

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Version {
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
    pub pre: Option<String>,
}

impl Version {
    pub fn parse(text: &str) -> Result<Self, VersionError> {
        let input = text.trim();
        let invalid = || VersionError::Shape {
            input: input.to_owned(),
        };
        if input.is_empty() || input.contains('+') {
            return Err(invalid());
        }
        let (core, pre) = match input.split_once('-') {
            Some((core, pre)) => (core, Some(pre)),
            None => (input, None),
        };
        let mut parts = core.split('.');
        let (Some(major), Some(minor), Some(patch), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return Err(invalid());
        };
        let pre = match pre {
            Some(pre) => {
                if pre.is_empty()
                    || !pre
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
                {
                    return Err(VersionError::Pre {
                        input: input.to_owned(),
                    });
                }
                Some(pre.to_owned())
            }
            None => None,
        };
        Ok(Self {
            major: number(major, input)?,
            minor: number(minor, input)?,
            patch: number(patch, input)?,
            pre,
        })
    }

    pub fn from_cli_output(output: &str) -> Result<Self, VersionError> {
        output
            .lines()
            .find_map(|line| {
                let (name, version) = line.trim().split_once(' ')?;
                if name != ASSET_PREFIX {
                    return None;
                }
                Self::parse(version).ok()
            })
            .ok_or_else(|| VersionError::Shape {
                input: output.trim().to_owned(),
            })
    }

    pub fn is_prerelease(&self) -> bool {
        self.pre.is_some()
    }
}

fn number(part: &str, input: &str) -> Result<u32, VersionError> {
    if part.is_empty() || !part.chars().all(|c| c.is_ascii_digit()) {
        return Err(VersionError::Shape {
            input: input.to_owned(),
        });
    }
    part.parse::<u32>().map_err(|_| VersionError::Shape {
        input: input.to_owned(),
    })
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)?;
        if let Some(pre) = &self.pre {
            write!(f, "-{pre}")?;
        }
        Ok(())
    }
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> Ordering {
        (self.major, self.minor, self.patch)
            .cmp(&(other.major, other.minor, other.patch))
            .then_with(|| match (&self.pre, &other.pre) {
                (None, None) => Ordering::Equal,
                (None, Some(_)) => Ordering::Greater,
                (Some(_), None) => Ordering::Less,
                (Some(a), Some(b)) => a.split('.').map(pre_key).cmp(b.split('.').map(pre_key)),
            })
    }
}

fn pre_key(part: &str) -> (bool, usize, &str, &str) {
    if !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()) {
        let digits = part.trim_start_matches('0');
        (false, digits.len(), digits, part)
    } else {
        (true, 0, part, part)
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KernelVersionError {
    TooOld { found: Version, minimum: Version },
}

impl fmt::Display for KernelVersionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooOld { found, minimum } => {
                write!(
                    f,
                    "kernel {found} is older than minimum supported {minimum}"
                )
            }
        }
    }
}

impl std::error::Error for KernelVersionError {}

pub fn minimum_kernel_version() -> Version {
    Version {
        major: MIN_SUPPORTED_KERNEL.0,
        minor: MIN_SUPPORTED_KERNEL.1,
        patch: MIN_SUPPORTED_KERNEL.2,
        pre: None,
    }
}

pub fn check_kernel_version(version: &Version) -> Result<(), KernelVersionError> {
    let minimum = minimum_kernel_version();
    if *version < minimum {
        return Err(KernelVersionError::TooOld {
            found: version.clone(),
            minimum,
        });
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VersionError {
    Shape { input: String },
    Pre { input: String },
}

impl fmt::Display for VersionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Shape { input } => {
                write!(
                    f,
                    "not a version of the form major.minor.patch[-pre]: {input:?}"
                )
            }
            Self::Pre { input } => write!(f, "invalid version suffix in {input:?}"),
        }
    }
}

impl std::error::Error for VersionError {}

pub fn parse_tag(tag: &str) -> Result<Version, TagError> {
    let Some(rest) = tag.trim().strip_prefix(TAG_PREFIX) else {
        return Err(TagError::Prefix {
            tag: tag.to_owned(),
        });
    };
    Version::parse(rest).map_err(|source| TagError::Version {
        tag: tag.to_owned(),
        source,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TagError {
    Prefix { tag: String },
    Version { tag: String, source: VersionError },
}

impl fmt::Display for TagError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Prefix { tag } => {
                write!(
                    f,
                    "not a kernel release tag (expected {TAG_PREFIX}<version>): {tag:?}"
                )
            }
            Self::Version { tag, source } => write!(f, "bad kernel release tag {tag:?}: {source}"),
        }
    }
}

impl std::error::Error for TagError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Os {
    Windows,
    Macos,
    Linux,
}

impl Os {
    pub fn token(self) -> &'static str {
        match self {
            Self::Windows => "windows",
            Self::Macos => "macos",
            Self::Linux => "linux",
        }
    }

    pub fn from_token(token: &str) -> Option<Self> {
        match token {
            "windows" => Some(Self::Windows),
            "macos" => Some(Self::Macos),
            "linux" => Some(Self::Linux),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Arch {
    X86_64,
    Aarch64,
}

impl Arch {
    pub fn token(self) -> &'static str {
        match self {
            Self::X86_64 => "x86_64",
            Self::Aarch64 => "aarch64",
        }
    }

    pub fn from_token(token: &str) -> Option<Self> {
        match token {
            "x86_64" => Some(Self::X86_64),
            "aarch64" => Some(Self::Aarch64),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Platform {
    pub os: Os,
    pub arch: Arch,
}

impl Platform {
    pub fn new(os: Os, arch: Arch) -> Self {
        Self { os, arch }
    }

    pub fn host() -> Option<Self> {
        Self::from_tokens(std::env::consts::OS, std::env::consts::ARCH)
    }

    fn from_tokens(os: &str, arch: &str) -> Option<Self> {
        Some(Self::new(Os::from_token(os)?, Arch::from_token(arch)?))
    }

    pub fn binary_name(&self) -> &'static str {
        match self.os {
            Os::Windows => "xun.exe",
            Os::Macos | Os::Linux => "xun",
        }
    }

    pub fn asset_name(&self, version: &Version) -> String {
        let mut name = format!(
            "{ASSET_PREFIX}-{version}-{}-{}",
            self.os.token(),
            self.arch.token()
        );
        if self.os == Os::Windows {
            name.push_str(".exe");
        }
        name
    }
}

pub fn checksum_name(asset: &str) -> String {
    format!("{asset}{CHECKSUM_SUFFIX}")
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Sha256([u8; 32]);

impl Sha256 {
    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    pub fn from_hex(text: &str) -> Result<Self, ChecksumError> {
        let text = text.trim();
        if text.len() != 64 {
            return Err(ChecksumError::Hex {
                found: text.to_owned(),
            });
        }
        let mut out = [0u8; 32];
        let (pairs, _rest) = text.as_bytes().as_chunks::<2>();
        for (slot, pair) in out.iter_mut().zip(pairs) {
            let pair = std::str::from_utf8(pair).map_err(|_| ChecksumError::Hex {
                found: text.to_owned(),
            })?;
            *slot = u8::from_str_radix(pair, 16).map_err(|_| ChecksumError::Hex {
                found: text.to_owned(),
            })?;
        }
        Ok(Self(out))
    }

    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    pub fn to_hex(&self) -> String {
        let mut out = String::with_capacity(64);
        for byte in self.0 {
            out.push_str(&format!("{byte:02x}"));
        }
        out
    }
}

impl fmt::Debug for Sha256 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_hex())
    }
}

pub fn parse_checksum(text: &str, expected_asset: &str) -> Result<Sha256, ChecksumError> {
    let line = text
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .ok_or(ChecksumError::Empty)?;
    let mut words = line.split_whitespace();
    let hex = words.next().ok_or(ChecksumError::Empty)?;
    let digest = Sha256::from_hex(hex)?;
    if let Some(found) = words.next() {
        let found = found.trim_start_matches('*');
        if found != expected_asset {
            return Err(ChecksumError::Filename {
                expected: expected_asset.to_owned(),
                found: found.to_owned(),
            });
        }
    }
    Ok(digest)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChecksumError {
    Empty,
    Hex { found: String },
    Filename { expected: String, found: String },
}

impl fmt::Display for ChecksumError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => write!(f, "checksum file is empty"),
            Self::Hex { found } => write!(f, "not a 64-digit hex sha256: {found:?}"),
            Self::Filename { expected, found } => {
                write!(f, "checksum file names {found:?}, expected {expected:?}")
            }
        }
    }
}

impl std::error::Error for ChecksumError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LatestRelease {
    pub tag: String,
    pub assets: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    UpToDate {
        latest: Version,
    },
    Available {
        latest: Version,
        asset: String,
        checksum: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DecisionError {
    Tag(TagError),
    MissingAsset {
        latest: Version,
        expected: String,
        available: Vec<String>,
    },
    MissingChecksum {
        asset: String,
        expected: String,
        available: Vec<String>,
    },
}

impl fmt::Display for DecisionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Tag(source) => source.fmt(f),
            Self::MissingAsset {
                latest,
                expected,
                available,
            } => write!(
                f,
                "release {} has no asset {expected:?} (assets: {})",
                latest,
                available.join(", ")
            ),
            Self::MissingChecksum {
                asset,
                expected,
                available,
            } => write!(
                f,
                "release for {asset:?} has no checksum {expected:?} (assets: {})",
                available.join(", ")
            ),
        }
    }
}

impl std::error::Error for DecisionError {}

impl LatestRelease {
    pub fn decide(
        &self,
        current: Option<&Version>,
        platform: Platform,
    ) -> Result<Decision, DecisionError> {
        let latest = parse_tag(&self.tag).map_err(DecisionError::Tag)?;
        if current.is_some_and(|current| *current >= latest) {
            return Ok(Decision::UpToDate { latest });
        }
        let asset = platform.asset_name(&latest);
        if !self.assets.contains(&asset) {
            return Err(DecisionError::MissingAsset {
                latest,
                expected: asset,
                available: self.assets.clone(),
            });
        }
        let checksum = checksum_name(&asset);
        if !self.assets.contains(&checksum) {
            return Err(DecisionError::MissingChecksum {
                asset,
                expected: checksum,
                available: self.assets.clone(),
            });
        }
        Ok(Decision::Available {
            latest,
            asset,
            checksum,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn version(text: &str) -> Version {
        Version::parse(text).unwrap_or_else(|e| panic!("parse {text:?}: {e}"))
    }

    #[test]
    fn versions_round_trip_through_display() {
        for text in ["0.1.0", "10.20.30", "0.1.0-rc.1", "1.2.3-beta-2"] {
            assert_eq!(version(text).to_string(), text);
        }
        assert_eq!(version(" 0.1.0 ").to_string(), "0.1.0");
        assert!(version("0.1.0-rc.1").is_prerelease());
        assert!(!version("0.1.0").is_prerelease());
    }

    #[test]
    fn malformed_versions_are_rejected() {
        for text in [
            "",
            "0.1",
            "0.1.0.1",
            "v0.1.0",
            "0.1.x",
            "0.1.0-",
            "0.1.0+build.5",
            "1.0.0-???",
        ] {
            assert!(
                Version::parse(text).is_err(),
                "{text:?} should not parse as a version"
            );
        }
        assert!(matches!(
            Version::parse("0.1.0-"),
            Err(VersionError::Pre { .. })
        ));
        assert!(matches!(
            Version::parse("v0.1.0"),
            Err(VersionError::Shape { .. })
        ));
    }

    #[test]
    fn versions_order_by_number_then_suffix() {
        assert!(version("0.1.0") < version("0.2.0"));
        assert!(version("0.9.9") < version("1.0.0"));
        assert!(version("0.1.0-rc.1") < version("0.1.0"));
        assert!(version("0.1.0-alpha") < version("0.1.0-beta"));
        assert!(version("0.1.0-10") > version("0.1.0-2"));
        assert!(version("0.2.0-preview.10") > version("0.2.0-preview.2"));
        assert!(version("0.2.0-rc.2") > version("0.2.0-preview.10"));
        assert!(version("0.2.0") > version("0.2.0-rc.100"));
    }

    #[test]
    fn pinned_kernel_is_a_supported_stable_release() {
        let pinned = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../KERNEL_VERSION"));
        let pinned = version(pinned.trim());
        assert!(pinned.pre.is_none());
        assert_eq!(check_kernel_version(&pinned), Ok(()));
    }

    #[test]
    fn kernel_version_check_rejects_older_releases_and_accepts_minimum_and_newer() {
        assert_eq!(check_kernel_version(&version("0.4.0")), Ok(()));
        assert_eq!(check_kernel_version(&version("0.4.1")), Ok(()));
        assert_eq!(check_kernel_version(&version("0.5.0")), Ok(()));
        assert_eq!(check_kernel_version(&version("1.0.0")), Ok(()));
        assert!(matches!(
            check_kernel_version(&version("0.3.9")),
            Err(KernelVersionError::TooOld { .. })
        ));
        assert!(matches!(
            check_kernel_version(&version("0.4.0-rc.1")),
            Err(KernelVersionError::TooOld { .. })
        ));
    }

    #[test]
    fn cli_output_yields_the_version() {
        assert_eq!(
            Version::from_cli_output("xun 0.1.0\n").unwrap(),
            version("0.1.0")
        );
        assert_eq!(
            Version::from_cli_output("build: dev\nxun 0.1.0-rc.1\n").unwrap(),
            version("0.1.0-rc.1")
        );
        assert!(Version::from_cli_output("xray-rs 0.3.0").is_err());
        assert!(Version::from_cli_output("xun dev").is_err());
        assert!(Version::from_cli_output("").is_err());
    }

    #[test]
    fn kernel_tags_round_trip() {
        assert_eq!(parse_tag("v0.1.0").unwrap(), version("0.1.0"));
        assert!(matches!(
            parse_tag("kernel-v0.1.0"),
            Err(TagError::Prefix { .. })
        ));
        assert!(matches!(parse_tag("vx"), Err(TagError::Version { .. })));
    }

    #[test]
    fn asset_names_follow_the_release_contract() {
        let v = version("0.1.0");
        assert_eq!(
            Platform::new(Os::Windows, Arch::X86_64).asset_name(&v),
            "xun-0.1.0-windows-x86_64.exe"
        );
        assert_eq!(
            Platform::new(Os::Macos, Arch::Aarch64).asset_name(&v),
            "xun-0.1.0-macos-aarch64"
        );
        assert_eq!(
            Platform::new(Os::Linux, Arch::X86_64).asset_name(&v),
            "xun-0.1.0-linux-x86_64"
        );
        assert_eq!(
            Platform::new(Os::Windows, Arch::X86_64).binary_name(),
            "xun.exe"
        );
        assert_eq!(Platform::new(Os::Linux, Arch::Aarch64).binary_name(), "xun");
        assert_eq!(
            checksum_name("xun-0.1.0-linux-x86_64"),
            "xun-0.1.0-linux-x86_64.sha256"
        );
    }

    #[test]
    fn host_platform_is_a_known_combination() {
        assert!(
            Platform::host().is_some(),
            "host {} {} has no asset platform",
            std::env::consts::OS,
            std::env::consts::ARCH
        );
    }

    #[test]
    fn checksum_accepts_common_shapes() {
        let hex = "90a000ed5cc516ca2b639a1d054cf1ead8bd4889ce7ff880d1dbf9bcc5b5a409";
        let asset = "xun-0.1.0-windows-x86_64.exe";
        for text in [
            format!("{hex}  {asset}"),
            format!("{hex} {asset}"),
            format!("{hex} *{asset}"),
            format!("{hex}  {asset}\r\n"),
            format!("{}\n", hex.to_uppercase()),
            format!("\n\n{hex}  {asset}\n\n"),
        ] {
            assert_eq!(
                parse_checksum(&text, asset).unwrap(),
                Sha256::from_hex(hex).unwrap(),
                "{text:?}"
            );
        }
        assert_eq!(Sha256::from_hex(hex).unwrap().to_hex(), hex);
    }

    #[test]
    fn checksum_rejects_bad_content() {
        assert!(matches!(
            parse_checksum("   \n", "xun-0.1.0-linux-x86_64"),
            Err(ChecksumError::Empty)
        ));
        assert!(matches!(
            parse_checksum("abc  xun", "xun"),
            Err(ChecksumError::Hex { .. })
        ));
        let hex = "27e660396183637964de37bfc81aad2db04468326a2ed64716a4ab9a161f0784";
        assert!(matches!(
            parse_checksum(
                &format!("{hex}  xun-0.1.0-macos-aarch64"),
                "xun-0.1.0-linux-x86_64"
            ),
            Err(ChecksumError::Filename { .. })
        ));
    }

    fn latest(tag: &str, assets: &[&str]) -> LatestRelease {
        LatestRelease {
            tag: tag.to_owned(),
            assets: assets.iter().map(|name| (*name).to_owned()).collect(),
        }
    }

    const LINUX: Platform = Platform {
        os: Os::Linux,
        arch: Arch::X86_64,
    };

    #[test]
    fn newer_release_with_both_assets_is_available() {
        let release = latest(
            "v0.2.0",
            &[
                "xun-0.2.0-linux-x86_64",
                "xun-0.2.0-linux-x86_64.sha256",
                "xun-0.2.0-windows-x86_64.exe",
            ],
        );
        let current = version("0.1.0");
        assert_eq!(
            release.decide(Some(&current), LINUX).unwrap(),
            Decision::Available {
                latest: version("0.2.0"),
                asset: "xun-0.2.0-linux-x86_64".to_owned(),
                checksum: "xun-0.2.0-linux-x86_64.sha256".to_owned(),
            }
        );
        assert!(matches!(
            release.decide(None, LINUX).unwrap(),
            Decision::Available { .. }
        ));
        let prerelease = latest(
            "v0.2.0-rc.1",
            &[
                "xun-0.2.0-rc.1-linux-x86_64",
                "xun-0.2.0-rc.1-linux-x86_64.sha256",
            ],
        );
        assert!(matches!(
            prerelease.decide(Some(&current), LINUX).unwrap(),
            Decision::Available { .. }
        ));
    }

    #[test]
    fn same_or_older_release_is_up_to_date() {
        let current = version("0.2.0");
        for tag in ["v0.2.0", "v0.1.9"] {
            let release = latest(tag, &[]);
            assert_eq!(
                release.decide(Some(&current), LINUX).unwrap(),
                Decision::UpToDate {
                    latest: parse_tag(tag).unwrap()
                },
                "{tag}"
            );
        }
        let current = version("0.2.0");
        let release = latest("v0.2.0-rc.1", &[]);
        assert!(matches!(
            release.decide(Some(&current), LINUX).unwrap(),
            Decision::UpToDate { .. }
        ));
    }

    #[test]
    fn incomplete_or_foreign_releases_are_errors() {
        let current = version("0.1.0");
        let no_asset = latest("v0.2.0", &["xun-0.2.0-windows-x86_64.exe"]);
        let error = no_asset.decide(Some(&current), LINUX).unwrap_err();
        assert_eq!(
            error,
            DecisionError::MissingAsset {
                latest: version("0.2.0"),
                expected: "xun-0.2.0-linux-x86_64".to_owned(),
                available: vec!["xun-0.2.0-windows-x86_64.exe".to_owned()],
            }
        );

        let no_checksum = latest("v0.2.0", &["xun-0.2.0-linux-x86_64"]);
        let error = no_checksum.decide(Some(&current), LINUX).unwrap_err();
        assert!(matches!(
            error,
            DecisionError::MissingChecksum { expected, .. }
                if expected == "xun-0.2.0-linux-x86_64.sha256"
        ));

        let wrong_tag = latest("kernel-v0.2.0", &[]);
        assert!(matches!(
            wrong_tag.decide(Some(&current), LINUX).unwrap_err(),
            DecisionError::Tag(TagError::Prefix { .. })
        ));
    }
}
