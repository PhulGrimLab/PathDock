//! 실행 파일에 아이콘, 버전 정보, 매니페스트를 넣는다.
//! 배포(release) 빌드는 C#판처럼 관리자 권한을 요구하고, 디버그 빌드는 일반 권한으로 실행한다.
use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    // 함께 링크한 DLL은 System32에서만 찾는다(실행 파일 옆에 놓인 DLL을 관리자 권한으로 읽지 않도록).
    println!("cargo:rustc-link-arg-bins=/DEPENDENTLOADFLAG:0x800");
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let root = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let icon = root.join("..").join("src").join("PathDock.App").join("Assets").join("PathDock.ico");
    println!("cargo:rerun-if-changed={}", icon.display());
    let level = if std::env::var("PROFILE").as_deref() == Ok("release") { "requireAdministrator" } else { "asInvoker" };
    let manifest = format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<assembly manifestVersion="1.0" xmlns="urn:schemas-microsoft-com:asm.v1">
  <assemblyIdentity version="1.0.0.0" name="PathDock.Rust"/>
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3">
    <security><requestedPrivileges><requestedExecutionLevel level="{level}" uiAccess="false"/></requestedPrivileges></security>
  </trustInfo>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1">
    <application><supportedOS Id="{{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}}"/></application>
  </compatibility>
  <application xmlns="urn:schemas-microsoft-com:asm.v3">
    <windowsSettings>
      <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness>
      <longPathAware xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">true</longPathAware>
    </windowsSettings>
  </application>
  <dependency>
    <dependentAssembly>
      <assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0" processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*"/>
    </dependentAssembly>
  </dependency>
</assembly>
"#
    );
    let manifest_path = out.join("app.manifest");
    std::fs::write(&manifest_path, manifest).unwrap();
    let escape = |p: &std::path::Path| p.display().to_string().replace('\\', "\\\\");
    let rc = format!(
        "#pragma code_page(65001)\n1 ICON \"{}\"\n1 24 \"{}\"\n1 VERSIONINFO\nFILEVERSION 1,0,0,0\nPRODUCTVERSION 1,0,0,0\nBEGIN\n\
         BLOCK \"StringFileInfo\"\nBEGIN\nBLOCK \"040904b0\"\nBEGIN\nVALUE \"ProductName\", \"PathDock Rust\"\n\
         VALUE \"FileDescription\", \"PathDock Rust\"\nVALUE \"CompanyName\", \"PhulgrimLab\"\nVALUE \"FileVersion\", \"1.0.0.0\"\n\
         VALUE \"ProductVersion\", \"1.0.0\"\nEND\nEND\nBLOCK \"VarFileInfo\"\nBEGIN\nVALUE \"Translation\", 0x0409, 1200\nEND\nEND\n",
        escape(&icon),
        escape(&manifest_path)
    );
    let rc_path = out.join("app.rc");
    std::fs::write(&rc_path, rc).unwrap();
    embed_resource::compile(&rc_path, embed_resource::NONE).manifest_required().unwrap();
}
