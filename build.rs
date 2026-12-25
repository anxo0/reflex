//! En Windows incrusta el icono y los datos de cada app en su .exe: Reflex
//! (ReflexMirror.exe) y Reflex Desk (ReflexDesk.exe) llevan cada una los suyos.
fn main() {
    println!("cargo:rerun-if-changed=assets/reflex.ico");
    println!("cargo:rerun-if-changed=assets/desk.ico");
    println!("cargo:rerun-if-changed=assets/desk.manifest");
    #[cfg(windows)]
    {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/reflex.ico");
        res.set("ProductName", "Reflex Mirror");
        res.set("FileDescription", "Reflex Mirror: duplica y controla tu móvil en el PC");
        res.set("CompanyName", "Reflex Project");
        res.set("LegalCopyright", "Copyright (C) 2026 anxo0. GPL-3.0-or-later");
        if let Err(e) = res.compile_for("ReflexMirror") {
            println!("cargo:warning=No se pudo incrustar el icono de Reflex: {e}");
        }

        // Los Windows N no traen Media Foundation: si el .exe la pidiera al abrirse, no se
        // abriría. Se carga al usarla, y antes se mira si está (`mf_h264::available`).
        if std::env::var("CARGO_CFG_TARGET_ENV").is_ok_and(|e| e == "msvc") {
            println!("cargo:rustc-link-arg-bin=ReflexDesk=/DELAYLOAD:mfplat.dll");
            println!("cargo:rustc-link-arg-bin=ReflexDesk=delayimp.lib");
        }

        let mut desk = winresource::WindowsResource::new();
        // El icono de Reflex girado (`assets/desk-icon.svg`).
        desk.set_icon("assets/desk.ico");
        desk.set("ProductName", "Reflex Desk");
        desk.set("FileDescription", "Reflex Desk: escritorio remoto libre y sin límite de tiempo");
        desk.set("CompanyName", "Reflex Project");
        desk.set("LegalCopyright", "Copyright (C) 2026 anxo0. GPL-3.0-or-later");
        desk.set_manifest_file("assets/desk.manifest");
        if let Err(e) = desk.compile_for("ReflexDesk") {
            println!("cargo:warning=No se pudo incrustar el icono de Reflex Desk: {e}");
        }
    }
}
