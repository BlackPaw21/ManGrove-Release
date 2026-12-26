fn main() {
    let mut r = winresource::WindowsResource::new();
    r.set_icon("icon.ico").set("ProductName", "Mangrove").set("FileDescription", "Mangrove, a mod manager for GTA VI");
    r.compile().expect("the icon and version details");
}
