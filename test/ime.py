"""A keyboard used on the test emulator only. It types once, in Baude only, through Android's real input connection."""
import contextlib, os, pathlib, subprocess, tempfile

MANIFEST = """<manifest xmlns:android="http://schemas.android.com/apk/res/android" package="test.keys">
<uses-sdk android:minSdkVersion="29" android:targetSdkVersion="35"/>
<application android:label="Test keyboard"><service android:name=".Keys" android:permission="android.permission.BIND_INPUT_METHOD" android:exported="true">
<intent-filter><action android:name="android.view.InputMethod"/></intent-filter>
<meta-data android:name="android.view.im" android:resource="@xml/keys"/>
</service></application></manifest>"""

KEYS = """package test.keys;

public class Keys extends android.inputmethodservice.InputMethodService {
    private boolean sent;

    public android.view.View onCreateInputView() {
        android.widget.TextView keys = new android.widget.TextView(this);
        keys.setText("Test keyboard");
        keys.setMinimumHeight(200);
        return keys;
    }

    public void onStartInputView(android.view.inputmethod.EditorInfo info, boolean restarting) {
        super.onStartInputView(info, restarting);
        if (sent || !"baude.blood".equals(info.packageName)) return;
        sent = true;
        android.view.inputmethod.InputConnection c = getCurrentInputConnection();
        c.setComposingText("te", 1);
        c.setComposingText("teh", 1);
        c.commitText("the ", 1);
        c.setComposingText("lamp", 1);
        c.finishComposingText();
        c.commitText(" is lit 🪔 ", 1);
        c.commitText("I can see the clock.", 1);
    }
}"""


def build(sdk, at):
    java = pathlib.Path(os.environ.get("JAVA_HOME", "/opt/homebrew/opt/openjdk@17/libexec/openjdk.jdk/Contents/Home"))
    tools, jar = sdk / "build-tools/35.0.0", sdk / "platforms/android-35/android.jar"
    def run(*cmd):
        subprocess.run(cmd, check=True, cwd=at, env={**os.environ, "JAVA_HOME": str(java)}, stdout=subprocess.DEVNULL)
    (at / "res/xml").mkdir(parents=True)
    (at / "res/xml/keys.xml").write_text('<input-method xmlns:android="http://schemas.android.com/apk/res/android"/>')
    (at / "AndroidManifest.xml").write_text(MANIFEST)
    (at / "Keys.java").write_text(KEYS)
    run(tools / "aapt2", "compile", "--dir", "res", "-o", "res.zip")
    run(tools / "aapt2", "link", "-I", jar, "--manifest", "AndroidManifest.xml", "-o", "keys.apk", "res.zip")
    run(java / "bin/javac", "--release", "17", "-cp", jar, "Keys.java")
    run(tools / "d8", "--min-api", "29", "--lib", jar, "Keys.class")
    run("zip", "-q", "keys.apk", "classes.dex")
    run(java / "bin/keytool", "-genkeypair", "-alias", "keys", "-keystore", "keys.jks", "-storepass", "testing", "-keypass", "testing", "-dname", "CN=Keys", "-keyalg", "RSA", "-validity", "1")
    run(tools / "apksigner", "sign", "--ks", "keys.jks", "--ks-pass", "pass:testing", "keys.apk")


@contextlib.contextmanager
def keyboard(p, sdk):
    with tempfile.TemporaryDirectory() as folder:
        at = pathlib.Path(folder)
        build(sdk, at)
        old = p.sh("settings get secure default_input_method").strip()
        result = p.adb("install", str(at / "keys.apk"))
        if b"Success" not in result:
            raise RuntimeError(result)
        try:
            p.sh("ime enable test.keys/.Keys; ime set test.keys/.Keys")
            yield "the lamp is lit 🪔 I can see the clock."
        finally:
            p.sh(f"ime set {old}")
            p.adb("uninstall", "test.keys")
