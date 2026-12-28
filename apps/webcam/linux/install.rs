//! Poner y quitar la cámara en Ubuntu. El módulo `v4l2loopback` es de Ubuntu: aquí solo se carga con nuestro nombre y se
//! deja apuntado para que esté en cada arranque. Si el sistema no lo trae, se instala su paquete, también de Ubuntu.
//!
//! Hace falta permiso una vez. La app abre otra copia de sí misma con `pkexec`: la contraseña la pide el escritorio en su
//! ventana y la app no la ve. Esa copia hace lo justo y se cierra. La ventana nunca corre como administrador.

use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use crate::i18n::{t, tf};
use crate::logs::log;
use crate::shared::CAMERA_NAME;

pub const REGISTER: &str = "--registrar-camara";
pub const REMOVE: &str = "--quitar-camara";
pub const UNINSTALL: &str = "--desinstalar";

// Con qué se cierra la copia con permiso. También los usa la app para lo que falla en ella.
/// El módulo no está ni se puede instalar en este sistema.
pub const NO_MODULE: u32 = 10;
/// Arranque seguro: el módulo no está firmado por Ubuntu (suele ser el de DKMS).
pub const REJECTED: u32 = 11;
/// Otro programa ya usa el módulo a su manera (OBS, por ejemplo).
pub const OTHER: u32 = 12;
/// No se ha podido descargar o instalar el paquete.
pub const DOWNLOAD: u32 = 13;
/// El módulo es de un kernel que todavía no está en marcha.
pub const RESTART: u32 = 14;
/// El módulo no se ha cargado, por otra cosa.
pub const LOAD: u32 = 15;
/// No se han podido escribir los archivos.
pub const FILES: u32 = 16;
/// Al quitarla: algún programa la está usando.
pub const IN_USE: u32 = 17;
/// Otro programa está mandando imágenes a nuestra cámara.
pub const TAKEN: u32 = 18;
/// Está, pero no se deja abrir.
pub const OPEN: u32 = 19;
/// No hay quien pida la contraseña, o el sistema no deja.
pub const NO_PROMPT: u32 = 20;
/// Otro programa ha dejado sus propias opciones para el módulo en un archivo.
pub const CONFIGURED: u32 = 21;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Installed {
    No,
    /// Aquí no pasa: el módulo lo actualiza Ubuntu.
    Old,
    Yes,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Fail {
    /// Se ha cerrado la ventana de la contraseña.
    Cancelled,
    Code(u32),
}

/// En Windows cambia con cada versión de la cámara. Aquí no hay versiones.
pub fn dll_name() -> &'static str {
    "v4l2loopback"
}

pub fn installed() -> Installed {
    if crate::camera::find().is_some() { Installed::Yes } else { Installed::No }
}

/// Se activó alguna vez y no se ha quitado, esté o no ahora.
pub fn configured() -> bool {
    Path::new("/").join(OPTIONS).is_file()
}

/// Se activó, pero el kernel de ahora no trae el módulo: ha dejado de verse tras actualizar Ubuntu.
pub fn lost_with_kernel() -> bool {
    let pc = Pc::real();
    configured() && !pc.has_module(&pc.kernel())
}

/// Para el error copiado: «Ubuntu 24.04.3 LTS, 6.17.0-14-generic».
pub fn system() -> String {
    let about = std::fs::read_to_string("/etc/os-release").unwrap_or_default();
    format!("{}, {}", field(&about, "PRETTY_NAME").unwrap_or("Linux"), Pc::real().kernel())
}

fn field<'a>(about: &'a str, name: &str) -> Option<&'a str> {
    about.lines().find_map(|l| l.strip_prefix(name)?.strip_prefix('=')).map(|v| v.trim_matches('"'))
}

/// Qué ha pasado y qué hacer, para la pantalla del error. Sin nada, vale el texto general.
pub fn explain(code: u32) -> Option<String> {
    let text = match code {
        CONFIGURED => {
            let file = Pc::real().others_options().map(|p| format!(" ({})", p.display())).unwrap_or_default();
            return Some(tf!(
                "Otro programa ya ha configurado una cámara virtual en este PC{file}. Quita esa configuración y prueba otra vez.",
                "Another program has already set up a virtual camera on this PC{file}. Remove that setup and try again."
            ));
        }
        NO_MODULE => t(
            "Este sistema no trae la pieza que hace falta (v4l2loopback) y no se ha encontrado para instalarla. Reflex Webcam funciona en Ubuntu 24.04 o posterior.",
            "This system does not include the piece it needs (v4l2loopback) and it could not be found to install. Reflex Webcam works on Ubuntu 24.04 or later.",
        ),
        REJECTED => t(
            "El arranque seguro de este PC ha bloqueado el módulo v4l2loopback, porque no es el que firma Ubuntu. Quita el paquete v4l2loopback-dkms y prueba otra vez.",
            "Secure Boot on this PC blocked the v4l2loopback module, because it is not the one signed by Ubuntu. Remove the v4l2loopback-dkms package and try again.",
        ),
        OTHER => t(
            "Otro programa, como OBS, ya usa una cámara virtual. Ciérralo, reinicia el PC y activa esta antes de abrirlo.",
            "Another program, such as OBS, is already using a virtual camera. Close it, restart the PC and turn this one on before opening it.",
        ),
        DOWNLOAD => t(
            "No se ha podido instalar la pieza que falta. Comprueba la conexión a internet, y que Ubuntu no esté instalando otra cosa, y prueba otra vez.",
            "The missing piece could not be installed. Check your internet connection, and that Ubuntu is not installing something else, and try again.",
        ),
        TAKEN => t("Otro programa está mandando su imagen a esta cámara. Ciérralo y prueba otra vez.", "Another program is sending its picture to this camera. Close it and try again."),
        NO_PROMPT => t(
            "Ubuntu no ha podido pedir la contraseña. Hace falta la de un administrador de este PC.",
            "Ubuntu could not ask for the password. It needs the one of an administrator of this PC.",
        ),
        _ => return None,
    };
    Some(text.into())
}

/// Lo primero que dice la copia con permiso: así se sabe que ya se ha dado.
const ACCEPTED: &str = "permiso";

/// Abre otra copia con permiso y espera a que acabe. `accepted` se llama en cuanto se da el permiso.
pub fn elevated(order: &str, _window: isize, accepted: impl FnOnce()) -> std::result::Result<(), Fail> {
    let exe = std::env::current_exe().map_err(|_| Fail::Code(NO_PROMPT))?;
    let child = Command::new("pkexec").arg("--disable-internal-agent").arg(exe).arg(order).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn();
    let mut child = child.map_err(|e| {
        log(format!("pkexec: {e}"));
        Fail::Code(NO_PROMPT)
    })?;
    // Aparte: si nadie lo lee y se llena, la otra copia se queda parada.
    let mut errors = child.stderr.take().expect("con stderr");
    let errors = std::thread::spawn(move || {
        let mut text = String::new();
        let _ = errors.read_to_string(&mut text);
        text
    });
    let mut line = String::new();
    let _ = BufReader::new(child.stdout.take().expect("con stdout")).read_line(&mut line);
    let given = line.trim() == ACCEPTED;
    if given {
        accepted();
    }
    let ended = child.wait().ok().and_then(|s| s.code());
    let errors = errors.join().unwrap_or_default();
    let mut lines: Vec<&str> = errors.lines().filter(|l| !l.trim().is_empty()).collect();
    lines.dedup(); // al quitarla se insiste varias veces
    if !lines.is_empty() {
        log(format!("Copia con permiso: {}", lines.join("\n")));
    }
    outcome(given, ended)
}

/// `pkexec` acaba con 126 si se cierra la ventana y con 127 si no ha podido preguntar o no lo permite.
fn outcome(given: bool, ended: Option<i32>) -> std::result::Result<(), Fail> {
    match ended {
        Some(0) if given => Ok(()),
        Some(n) if given => Err(Fail::Code(n as u32)),
        None if given => Err(Fail::Code(LOAD)),
        Some(126) => Err(Fail::Cancelled),
        _ => Err(Fail::Code(NO_PROMPT)),
    }
}

/// Lo que hace la copia con permiso. Devuelve con qué código se cierra: 0 si ha ido bien.
pub fn run(order: &str) -> Option<u32> {
    let work = match order {
        REGISTER => register,
        REMOVE => remove,
        _ => return None,
    };
    println!("{ACCEPTED}");
    Some(work(&Pc::real()).err().unwrap_or(0))
}

/// Opciones del módulo y que se cargue al arrancar. Relativas a la raíz, para probarlas en otra carpeta.
const OPTIONS: &str = "etc/modprobe.d/reflex-webcam.conf";
const AT_BOOT: &str = "etc/modules-load.d/reflex-webcam.conf";

fn options() -> String {
    format!("# Reflex Webcam. Se quita desde sus ajustes.\noptions v4l2loopback devices=1 exclusive_caps=1 card_label=\"{CAMERA_NAME}\"\n")
}

struct Ran {
    ok: bool,
    errors: String,
}

type Run = Box<dyn Fn(&str, &[&str]) -> Ran>;

/// El sistema, o uno de mentira en las pruebas.
struct Pc {
    root: PathBuf,
    run: Run,
    pause: Duration,
}

impl Pc {
    fn real() -> Self {
        Self { root: "/".into(), run: Box::new(run_program), pause: Duration::from_millis(200) }
    }

    /// Lo intenta hasta tres segundos.
    fn soon(&self, done: impl Fn() -> bool) -> bool {
        (0..15).any(|i| {
            if i > 0 {
                std::thread::sleep(self.pause);
            }
            done()
        })
    }

    fn at(&self, path: &str) -> PathBuf {
        self.root.join(path)
    }

    fn read(&self, path: &str) -> String {
        std::fs::read_to_string(self.at(path)).unwrap_or_default()
    }

    fn kernel(&self) -> String {
        self.read("proc/sys/kernel/osrelease").trim().into()
    }

    /// La lista de módulos de ese kernel nombra el nuestro.
    fn has_module(&self, kernel: &str) -> bool {
        self.read(&format!("lib/modules/{kernel}/modules.dep")).lines().any(|l| l.split(':').next().is_some_and(|p| p.contains("/v4l2loopback.ko")))
    }

    fn other_kernel_has_it(&self) -> bool {
        let now = self.kernel();
        std::fs::read_dir(self.at("lib/modules")).is_ok_and(|all| all.flatten().filter_map(|k| k.file_name().into_string().ok()).any(|k| k != now && self.has_module(&k)))
    }

    fn loaded(&self) -> bool {
        self.at("sys/module/v4l2loopback").is_dir()
    }

    /// Los nombres de las cámaras virtuales que hay.
    fn cameras(&self) -> Vec<String> {
        let dir = self.at("sys/devices/virtual/video4linux");
        let Ok(all) = std::fs::read_dir(dir) else { return Vec::new() };
        all.flatten().filter_map(|d| std::fs::read_to_string(d.path().join("name")).ok()).map(|n| n.trim().to_string()).collect()
    }

    /// Otro programa tiene sus propias opciones para el módulo: con dos no se sabe cuáles valen.
    fn others_options(&self) -> Option<PathBuf> {
        ["etc/modprobe.d", "usr/lib/modprobe.d", "run/modprobe.d"].iter().filter_map(|d| std::fs::read_dir(self.at(d)).ok()).flatten().flatten().map(|f| f.path()).filter(|p| *p != self.at(OPTIONS)).find(|p| {
            let text = std::fs::read_to_string(p).unwrap_or_default();
            text.lines().any(|l| l.split_whitespace().take(2).eq(["options", "v4l2loopback"]))
        })
    }

    fn write(&self) -> std::io::Result<()> {
        for (path, text) in [(OPTIONS, options()), (AT_BOOT, "v4l2loopback\n".into())] {
            let path = self.at(path);
            std::fs::create_dir_all(path.parent().expect("con carpeta"))?;
            std::fs::write(path, text)?;
        }
        Ok(())
    }

    fn clear(&self) -> std::io::Result<()> {
        for path in [OPTIONS, AT_BOOT] {
            match std::fs::remove_file(self.at(path)) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
                _ => {}
            }
        }
        Ok(())
    }
}

fn register(pc: &Pc) -> std::result::Result<(), u32> {
    if pc.others_options().is_some() {
        return Err(CONFIGURED);
    }
    if !pc.has_module(&pc.kernel()) {
        fetch(pc)?;
    }
    let fresh = !pc.at(OPTIONS).exists();
    let done = pc.write().map_err(|_| FILES).and_then(|()| load(pc));
    // Nada a medias: si no estaba, se queda como estaba.
    if done.is_err() && fresh {
        let _ = pc.clear();
    }
    done
}

fn load(pc: &Pc) -> std::result::Result<(), u32> {
    let ours = || pc.cameras().iter().any(|n| n == CAMERA_NAME);
    if ours() {
        return Ok(());
    }
    if pc.loaded() && (!pc.cameras().is_empty() || !(pc.run)("/usr/sbin/modprobe", &["-r", "v4l2loopback"]).ok) {
        return Err(OTHER); // quitarlo dejaría a ese otro programa sin su cámara
    }
    let ran = (pc.run)("/usr/sbin/modprobe", &["v4l2loopback"]);
    if !ran.ok {
        return Err(if ["Key was rejected", "Required key not available", "Operation not permitted"].iter().any(|e| ran.errors.contains(e)) { REJECTED } else { LOAD });
    }
    if pc.soon(ours) { Ok(()) } else { Err(LOAD) }
}

/// El paquete de Ubuntu con el módulo para el kernel que se usa y los que vengan. El de DKMS no: lo bloquea el arranque
/// seguro.
fn package(about: &str) -> Option<String> {
    if field(about, "ID") != Some("ubuntu") {
        return None;
    }
    let version = field(about, "VERSION_ID")?;
    Some(if version == "24.04" { "linux-modules-v4l2loopback-generic-hwe-24.04".into() } else { "linux-modules-v4l2loopback-generic".into() })
}

fn fetch(pc: &Pc) -> std::result::Result<(), u32> {
    let package = package(&pc.read("etc/os-release")).ok_or(NO_MODULE)?;
    let install = || (pc.run)("/usr/bin/apt-get", &["install", "-y", "--no-install-recommends", "--no-remove", "-o", "DPkg::Lock::Timeout=60", &package]);
    let mut ran = install();
    if !ran.ok {
        // La lista de paquetes puede ser antigua.
        (pc.run)("/usr/bin/apt-get", &["update"]);
        ran = install();
    }
    match () {
        () if pc.has_module(&pc.kernel()) => Ok(()),
        () if ran.ok && pc.other_kernel_has_it() => {
            // Con todo apuntado, al reiniciar ya estará.
            pc.write().map_err(|_| FILES)?;
            Err(RESTART)
        }
        () if ran.ok || ran.errors.contains("Unable to locate package") => Err(NO_MODULE),
        () => Err(DOWNLOAD),
    }
}

fn remove(pc: &Pc) -> std::result::Result<(), u32> {
    let cameras = pc.cameras();
    let (ours, alone) = (cameras.iter().any(|n| n == CAMERA_NAME), cameras.iter().all(|n| n == CAMERA_NAME));
    // Primero el módulo: si está en uso, todo sigue como estaba. La app acaba de soltarla, por eso se insiste un poco.
    if ours && alone && !pc.soon(|| (pc.run)("/usr/sbin/modprobe", &["-r", "v4l2loopback"]).ok) {
        return Err(IN_USE);
    }
    pc.clear().map_err(|_| FILES)?;
    // Con la de otro programa al lado no se toca el módulo: la nuestra se va al reiniciar.
    if ours && !alone { Err(RESTART) } else { Ok(()) }
}

/// Con la ruta entera y sin nada del entorno del usuario. Los errores, en inglés, para poder reconocerlos.
fn run_program(program: &str, args: &[&str]) -> Ran {
    let out = Command::new(program)
        .args(args)
        .env_clear()
        .envs([("PATH", "/usr/sbin:/usr/bin:/sbin:/bin"), ("LC_ALL", "C"), ("DEBIAN_FRONTEND", "noninteractive"), ("NEEDRESTART_SUSPEND", "1")])
        .stdin(Stdio::null())
        .output();
    let ran = match out {
        Ok(out) => Ran { ok: out.status.success(), errors: String::from_utf8_lossy(&out.stderr).into_owned() },
        Err(e) => Ran { ok: false, errors: e.to_string() },
    };
    if !ran.ok {
        eprintln!("{program} {}: {}", args.join(" "), ran.errors.trim()); // lo apunta la app en su registro
    }
    ran
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;

    const KERNEL: &str = "6.17.0-14-generic";
    const DEP: &str = "kernel/drivers/media/v4l2loopback/v4l2loopback.ko.zst: kernel/drivers/media/v4l2-core/videodev.ko.zst\n";

    /// Un Ubuntu de mentira en una carpeta. `answer` hace lo que haría cada programa.
    struct Fake {
        pc: Pc,
        ran: Rc<RefCell<Vec<String>>>,
    }

    impl Fake {
        fn new(name: &str, module: bool, answer: impl Fn(&Path, &str) -> Ran + 'static) -> Self {
            let root = std::env::temp_dir().join(format!("reflex-webcam-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            put(&root, "proc/sys/kernel/osrelease", &format!("{KERNEL}\n"));
            put(&root, "etc/os-release", "PRETTY_NAME=\"Ubuntu 24.04.3 LTS\"\nID=ubuntu\nVERSION_ID=\"24.04\"\n");
            put(&root, &format!("lib/modules/{KERNEL}/modules.dep"), if module { DEP } else { "kernel/otro.ko:\n" });
            let ran = Rc::new(RefCell::new(Vec::new()));
            let (list, at) = (ran.clone(), root.clone());
            let run: Run = Box::new(move |program, args| {
                let line = format!("{} {}", program.rsplit('/').next().unwrap(), args.join(" "));
                list.borrow_mut().push(line.clone());
                answer(&at, &line)
            });
            Self { pc: Pc { root, run, pause: Duration::ZERO }, ran }
        }

        fn configured(&self) -> bool {
            self.pc.at(OPTIONS).exists() && self.pc.at(AT_BOOT).exists()
        }
    }

    impl Drop for Fake {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.pc.root);
        }
    }

    fn put(root: &Path, path: &str, text: &str) {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn camera(root: &Path, n: u32, name: &str) {
        std::fs::create_dir_all(root.join("sys/module/v4l2loopback")).unwrap();
        put(root, &format!("sys/devices/virtual/video4linux/video{n}/name"), &format!("{name}\n"));
    }

    fn ok() -> Ran {
        Ran { ok: true, errors: String::new() }
    }

    fn fails(e: &str) -> Ran {
        Ran { ok: false, errors: e.into() }
    }

    /// Un `modprobe` que funciona: pone la cámara y la quita.
    fn works(root: &Path, line: &str) -> Ran {
        match line {
            "modprobe v4l2loopback" => camera(root, 0, CAMERA_NAME),
            "modprobe -r v4l2loopback" => {
                let _ = std::fs::remove_dir_all(root.join("sys"));
            }
            _ => return fails("no esperado"),
        }
        ok()
    }

    #[test]
    fn on_and_off_leaves_nothing() {
        let f = Fake::new("normal", true, works);
        assert_eq!(register(&f.pc), Ok(()));
        assert!(f.configured());
        assert!(f.pc.read(OPTIONS).contains("options v4l2loopback devices=1 exclusive_caps=1 card_label=\"Reflex Webcam\"\n"));
        // Otra vez no hace nada más.
        assert_eq!(register(&f.pc), Ok(()));
        assert_eq!(*f.ran.borrow(), ["modprobe v4l2loopback"]);
        assert_eq!(remove(&f.pc), Ok(()));
        assert!(!f.pc.at(OPTIONS).exists() && !f.pc.at(AT_BOOT).exists() && !f.pc.loaded());
        assert_eq!(remove(&f.pc), Ok(()));
    }

    #[test]
    fn secure_boot_and_other_failures() {
        let f = Fake::new("firma", true, |_, _| fails("modprobe: ERROR: could not insert 'v4l2loopback': Key was rejected by service"));
        assert_eq!(register(&f.pc), Err(REJECTED));
        assert!(!f.pc.at(OPTIONS).exists() && !f.pc.at(AT_BOOT).exists());
        let f = Fake::new("carga", true, |_, _| fails("Invalid argument"));
        assert_eq!(register(&f.pc), Err(LOAD));
        // Se carga, pero la cámara no aparece.
        let f = Fake::new("vacia", true, |_, _| ok());
        assert_eq!(register(&f.pc), Err(LOAD));
    }

    #[test]
    fn a_new_kernel_gets_its_package() {
        let f = Fake::new("paquete", false, |root, line| {
            if line.starts_with("apt-get install") {
                put(root, &format!("lib/modules/{KERNEL}/modules.dep"), DEP);
                return ok();
            }
            works(root, line)
        });
        assert_eq!(register(&f.pc), Ok(()));
        assert!(f.ran.borrow()[0].ends_with(" linux-modules-v4l2loopback-generic-hwe-24.04") && f.ran.borrow()[0].contains("--no-remove"));

        // El paquete es para un kernel más nuevo que el que está en marcha: queda apuntado para después de reiniciar.
        let f = Fake::new("reiniciar", false, |root, _| {
            put(root, "lib/modules/7.0.0-42-generic/modules.dep", DEP);
            ok()
        });
        assert_eq!(register(&f.pc), Err(RESTART));
        assert!(f.configured());

        let f = Fake::new("sin-red", false, |_, _| fails("Could not resolve 'archive.ubuntu.com'"));
        assert_eq!(register(&f.pc), Err(DOWNLOAD));
        assert_eq!(f.ran.borrow().len(), 3); // instalar, actualizar la lista, instalar
        assert!(!f.configured());

        let f = Fake::new("no-existe", false, |_, _| fails("E: Unable to locate package"));
        assert_eq!(register(&f.pc), Err(NO_MODULE));
        let f = Fake::new("otro-linux", false, |_, _| ok());
        put(&f.pc.root, "etc/os-release", "ID=fedora\nVERSION_ID=43\n");
        assert_eq!(register(&f.pc), Err(NO_MODULE));
        assert!(f.ran.borrow().is_empty());
    }

    #[test]
    fn other_programs_keep_their_camera() {
        let f = Fake::new("obs", true, |_, _| panic!("no se toca nada"));
        camera(&f.pc.root, 0, "OBS Virtual Camera");
        assert_eq!(register(&f.pc), Err(OTHER));
        assert!(!f.pc.at(OPTIONS).exists());
        // Las dos a la vez: al quitar la nuestra no se descarga el módulo.
        camera(&f.pc.root, 1, CAMERA_NAME);
        f.pc.write().unwrap();
        assert_eq!(remove(&f.pc), Err(RESTART));
        assert!(!f.pc.at(OPTIONS).exists());

        let f = Fake::new("opciones", true, |_, _| panic!("no se toca nada"));
        put(&f.pc.root, "etc/modprobe.d/obs.conf", "# nota\noptions  v4l2loopback devices=2\n");
        assert_eq!(register(&f.pc), Err(CONFIGURED));
        assert_eq!(f.pc.others_options(), Some(f.pc.at("etc/modprobe.d/obs.conf")));
    }

    #[test]
    fn in_use_stays_as_it_was() {
        let f = Fake::new("en-uso", true, |_, _| fails("Module v4l2loopback is in use."));
        camera(&f.pc.root, 0, CAMERA_NAME);
        f.pc.write().unwrap();
        assert_eq!(remove(&f.pc), Err(IN_USE));
        assert!(f.configured());
    }

    #[test]
    fn how_the_prompt_ended() {
        assert_eq!(outcome(true, Some(0)), Ok(()));
        assert_eq!(outcome(true, Some(11)), Err(Fail::Code(REJECTED)));
        assert_eq!(outcome(false, Some(126)), Err(Fail::Cancelled));
        assert_eq!(outcome(false, Some(127)), Err(Fail::Code(NO_PROMPT)));
        assert_eq!(outcome(false, Some(0)), Err(Fail::Code(NO_PROMPT)));
        assert_eq!(run("--otra-cosa"), None);
    }

    #[test]
    fn which_package() {
        assert_eq!(package("ID=ubuntu\nVERSION_ID=\"26.04\"").as_deref(), Some("linux-modules-v4l2loopback-generic"));
        assert_eq!(package("ID=debian\nVERSION_ID=\"13\""), None);
    }
}
