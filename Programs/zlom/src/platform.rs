//! Wspólna deklaracja obsługiwanych platform (kanoniczna kopia:
//! Programs/common/platform.rs; programy trzymają identyczną kopię
//! w src/platform.rs — patrz Programs/common/README.md).
//!
//! Platformy zadeklarowane przez Armaniego:
//! android arm/arm64, android aarch64, android termux,
//! Linux x86_64, Linux amd64, Linux i386.

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Platform {
    AndroidArm,
    AndroidArm64,
    TermuxArm,
    TermuxAarch64,
    LinuxX86_64,
    LinuxI386,
}

#[allow(dead_code)] // wspolne API platformy, kopia modulu w kazdym programie
impl Platform {
    pub fn all() -> [Platform; 6] {
        [
            Platform::AndroidArm,
            Platform::AndroidArm64,
            Platform::TermuxArm,
            Platform::TermuxAarch64,
            Platform::LinuxX86_64,
            Platform::LinuxI386,
        ]
    }
    /// Nazwa kanoniczna.
    pub fn name(self) -> &'static str {
        match self {
            Platform::AndroidArm => "android-arm",
            Platform::AndroidArm64 => "android-arm64",
            Platform::TermuxArm => "termux-arm",
            Platform::TermuxAarch64 => "termux-aarch64",
            Platform::LinuxX86_64 => "linux-x86_64",
            Platform::LinuxI386 => "linux-i386",
        }
    }
    /// Triple Rusta dla `cola build --target` / cargo.
    pub fn rust_triple(self) -> &'static str {
        match self {
            Platform::AndroidArm | Platform::TermuxArm => "armv7-linux-androideabi",
            Platform::AndroidArm64 | Platform::TermuxAarch64 => "aarch64-linux-android",
            Platform::LinuxX86_64 => "x86_64-unknown-linux-gnu",
            Platform::LinuxI386 => "i686-unknown-linux-gnu",
        }
    }
    /// Parsowanie nazwy lub aliasu (arm64=aarch64, amd64=x86_64, i386=i686).
    pub fn parse(s: &str) -> Option<Platform> {
        let n = s.trim().to_ascii_lowercase().replace([' ', '_'], "-");
        Some(match n.as_str() {
            "android-arm" | "android-armv7" | "arm-android" => Platform::AndroidArm,
            "android-arm64" | "android-aarch64" | "arm64-android" | "aarch64-android" => {
                Platform::AndroidArm64
            }
            "termux-arm" | "android-termux-arm" | "termux-armv7" => Platform::TermuxArm,
            "termux"
            | "termux-aarch64"
            | "termux-arm64"
            | "android-termux"
            | "android-termux-aarch64" => Platform::TermuxAarch64,
            "linux-x86-64" | "linux-amd64" | "amd64" | "x86-64-linux" => Platform::LinuxX86_64,
            "linux-i386" | "linux-i686" | "i386" | "i686-linux" => Platform::LinuxI386,
            _ => return None,
        })
    }
    /// Czy pakiet/moduł dla `self` działa na platformie `host`.
    /// Termux to Android: moduł android-* działa w Termuxie tej samej
    /// architektury; odwrotnie nie (binarka termuxowa linkuje się
    /// z prefixem Termuxa). amd64=x86_64 i i386=i686 to ta sama platforma.
    pub fn runs_on(self, host: Platform) -> bool {
        self == host
            || matches!(
                (self, host),
                (Platform::AndroidArm, Platform::TermuxArm)
                    | (Platform::AndroidArm64, Platform::TermuxAarch64)
            )
    }
    /// Wykrycie platformy hosta (cfg + środowisko Termuxa).
    pub fn detect() -> Option<Platform> {
        let termux = std::env::var_os("TERMUX_VERSION").is_some()
            || std::env::var("PREFIX")
                .map(|p| p.contains("com.termux"))
                .unwrap_or(false);
        match (std::env::consts::OS, std::env::consts::ARCH) {
            ("android", "aarch64") if termux => Some(Platform::TermuxAarch64),
            ("android", "aarch64") => Some(Platform::AndroidArm64),
            ("android", "arm") if termux => Some(Platform::TermuxArm),
            ("android", "arm") => Some(Platform::AndroidArm),
            ("linux", "x86_64") => Some(Platform::LinuxX86_64),
            ("linux", "x86") => Some(Platform::LinuxI386),
            _ => None,
        }
    }
}

impl std::fmt::Display for Platform {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn aliases() {
        assert_eq!(
            Platform::parse("android aarch64"),
            Some(Platform::AndroidArm64)
        );
        assert_eq!(
            Platform::parse("android-arm64"),
            Some(Platform::AndroidArm64)
        );
        assert_eq!(Platform::parse("Linux amd64"), Some(Platform::LinuxX86_64));
        assert_eq!(Platform::parse("linux-x86_64"), Some(Platform::LinuxX86_64));
        assert_eq!(Platform::parse("linux-i686"), Some(Platform::LinuxI386));
        assert_eq!(
            Platform::parse("android termux"),
            Some(Platform::TermuxAarch64)
        );
        assert_eq!(Platform::parse("termux-arm"), Some(Platform::TermuxArm));
        assert_eq!(Platform::parse("windows-x86_64"), None);
    }
    #[test]
    fn triples_and_compat() {
        assert_eq!(
            Platform::TermuxAarch64.rust_triple(),
            "aarch64-linux-android"
        );
        assert_eq!(Platform::LinuxI386.rust_triple(), "i686-unknown-linux-gnu");
        assert!(Platform::AndroidArm64.runs_on(Platform::TermuxAarch64));
        assert!(!Platform::TermuxAarch64.runs_on(Platform::AndroidArm64));
        assert!(!Platform::LinuxX86_64.runs_on(Platform::LinuxI386));
        for p in Platform::all() {
            assert_eq!(Platform::parse(p.name()), Some(p));
        }
    }
}
