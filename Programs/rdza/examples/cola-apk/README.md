# Przykład COLA APK

Budowanie APK przez COLA (jeden backend, działa jak dawna OdRdza,
nazywa się COLA, deskryptor Cola.rdza):

cola apk check --dir examples/cola-apk
cola apk build --dir examples/cola-apk
cola apk install --dir examples/cola-apk
cola chimera --dir examples/cola-apk

Wymaga: `cargo install cargo-apk`, Android SDK i NDK
(`ANDROID_SDK_ROOT`, `ANDROID_NDK_ROOT`), adb do instalacji.
