//! Gives the program its icon, its version, and the current look of Windows' message boxes.

const MANIFEST: &str = r#"<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <dependency>
    <dependentAssembly>
      <assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0"
        processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*"/>
    </dependentAssembly>
  </dependency>
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3">
    <security>
      <requestedPrivileges>
        <requestedExecutionLevel level="asInvoker" uiAccess="false"/>
      </requestedPrivileges>
    </security>
  </trustInfo>
</assembly>"#;

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rerun-if-changed=installer/icon.ico");
    // Take every DLL from Windows' own folder, and none that lies next to the program.
    println!("cargo::rustc-link-arg-bins=/DEPENDENTLOADFLAG:0x800");
    winresource::WindowsResource::new()
        .set("ProductName", "fractalWM")
        .set("FileDescription", "fractalWM")
        .set_icon("installer/icon.ico")
        .set_manifest(MANIFEST)
        .compile()
        .expect("the Windows SDK's resource compiler should be installed");
}
