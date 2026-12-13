//! Build script that embeds the custom application icon as Win32 icon ID `1`
//! so `gpui_platform_windows` and Windows Explorer display `assets/app.ico`.
//!
//! `gpui`'s `windows-manifest` feature already embeds an `asInvoker` + `PerMonitorV2`
//! application manifest (`RT_MANIFEST` ID 1), so this script intentionally avoids
//! emitting a duplicate manifest resource.

fn main() {
    #[cfg(target_os = "windows")]
    {
        println!("cargo:rerun-if-changed=assets/app.ico");
        let mut res = winresource::WindowsResource::new();
        res.set_icon_with_id("assets/app.ico", "1");
        if let Err(err) = res.compile() {
            println!("cargo:warning=winresource skipped: {err}");
        }
    }
}
