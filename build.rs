//! En Windows incrusta el icono y los datos de cada app en su .exe: Reflex
//! (ReflexMirror.exe), Reflex Desk (ReflexDesk.exe) y Reflex Webcam (ReflexWebcam.exe) llevan cada una los suyos.
fn main() {
    println!("cargo:rerun-if-changed=assets/reflex.ico");
    println!("cargo:rerun-if-changed=assets/desk.ico");
    println!("cargo:rerun-if-changed=assets/desk.manifest");
    println!("cargo:rerun-if-changed=assets/webcam/webcam.ico");
    println!("cargo:rerun-if-changed=assets/webcam/webcam.manifest");
    webcam_dll();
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
            for app in ["ReflexDesk", "ReflexWebcam"] {
                println!("cargo:rustc-link-arg-bin={app}=/DELAYLOAD:mfplat.dll");
                println!("cargo:rustc-link-arg-bin={app}=delayimp.lib");
            }
            // Reflex Webcam se abre a sí misma como administrador: que Windows busque sus DLL solo en System32 y no
            // en la carpeta de descargas, donde cualquiera podría haber dejado una.
            println!("cargo:rustc-link-arg-bin=ReflexWebcam=/DEPENDENTLOADFLAG:0x800");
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

        let mut webcam = winresource::WindowsResource::new();
        webcam.set_icon("assets/webcam/webcam.ico");
        webcam.set("ProductName", "Reflex Webcam");
        webcam.set("FileDescription", "Reflex Webcam: tu móvil como cámara del PC");
        webcam.set("CompanyName", "Reflex Project");
        webcam.set("LegalCopyright", "Copyright (C) 2026 anxo0. GPL-3.0-or-later");
        webcam.set_manifest_file("assets/webcam/webcam.manifest");
        if let Err(e) = webcam.compile_for("ReflexWebcam") {
            println!("cargo:warning=No se pudo incrustar el icono de Reflex Webcam: {e}");
        }
    }
}

/// La DLL de la cámara va dentro de ReflexWebcam.exe. Se compila aparte y antes (`cargo build --release` en
/// apps/webcam/windows-camera/). Si no está, la app se compila igual, pero no puede activar la cámara.
fn webcam_dll() {
    let built = std::path::Path::new("apps/webcam/windows-camera/target/release/reflex_webcam_camera.dll");
    let watched = if built.is_file() { built } else { std::path::Path::new("apps/webcam/windows-camera") };
    println!("cargo:rerun-if-changed={}", watched.display());
    println!("cargo:rustc-env=REFLEX_WEBCAM_CAMERA={}", webcam_dll_code());
    let out = std::path::Path::new(&std::env::var_os("OUT_DIR").expect("OUT_DIR")).join("camara.dll");
    std::fs::write(out, std::fs::read(built).unwrap_or_default()).expect("no se pudo dejar la DLL de la cámara");
}

/// Un número que solo cambia con el código de la DLL. El binario sale distinto en cada compilación, y si se mirase él,
/// cada versión de la app volvería a pedir permiso para cambiar una cámara que es la misma.
fn webcam_dll_code() -> String {
    let base = std::path::Path::new("apps/webcam/windows-camera");
    let mut files = vec![base.join("Cargo.toml"), base.join("Cargo.lock"), base.join(".cargo/config.toml")];
    files.extend(std::fs::read_dir(base.join("src")).expect("falta la DLL de la cámara").map(|f| f.unwrap().path()));
    files.sort();
    let mut sum: u32 = 0x811C_9DC5; // FNV-1a
    for file in files {
        println!("cargo:rerun-if-changed={}", file.display());
        // Git puede cambiar los finales de línea de un PC a otro.
        for b in std::fs::read(&file).unwrap_or_default().into_iter().filter(|b| *b != b'\r') {
            sum = (sum ^ u32::from(b)).wrapping_mul(0x0100_0193);
        }
    }
    format!("{sum:08x}")
}
