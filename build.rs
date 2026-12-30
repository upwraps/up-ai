// Gives the Windows .exe up's ai's pink spark icon and name (shown in Explorer and the taskbar).
fn main() {
  println!("cargo:rerun-if-changed=assets/brand/up-ai.ico");
  #[cfg(windows)]
  {
    let mut res = winresource::WindowsResource::new();
    res.set_icon("assets/brand/up-ai.ico");
    res.set("ProductName", "up's ai");
    res.set("FileDescription", "up's ai");
    res.set("LegalCopyright", "AGPL-3.0. Based on V1 Client by PointOfPressure.");
    if let Err(e) = res.compile() {
      println!("cargo:warning=couldn't set the app icon: {e}");
    }
  }
}
