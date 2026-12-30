//! Przykładowa biblioteka pod APK budowane przez `cola apk build`
//! (cargo-apk). Prawdziwa aplikacja Androida potrzebuje punktu wejścia
//! android-activity/ndk-glue; tu tylko szkielet projektu.
pub fn nazwa() -> &'static str {
    "cola-apk-przyklad"
}
