//! La cámara «Reflex Webcam» de Windows 11: la crea mientras la app está abierta y le pasa las imágenes a la DLL
//! (`windows-camera/`), que es quien habla con Zoom, Discord y los demás.

use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};

use anyhow::{Context as _, Result, bail};
use windows::Win32::Foundation::{CloseHandle, HANDLE, HLOCAL, LocalFree};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::Security::Authorization::ConvertSidToStringSidW;
use windows::Win32::Security::{GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::System::Memory::*;
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows::core::{GUID, HSTRING, PWSTR};

use crate::logs::log;
use crate::shared::{self, CAMERA_NAME, Format, Memory};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum CameraState {
    Starting,
    On,
    /// La DLL no está puesta: hay que activarla.
    Missing,
    /// Está puesta, pero Windows no la ha creado. Con su error.
    Failed(u32),
}

pub struct Camera {
    pub state: Arc<Mutex<CameraState>>,
    /// Cerrarlo la quita.
    _alive: Sender<()>,
}

impl Camera {
    /// Como si ya estuviera puesta, sin tocar la de Windows.
    #[cfg(test)]
    pub fn pretend() -> Self {
        Self { state: Arc::new(Mutex::new(CameraState::On)), _alive: std::sync::mpsc::channel().0 }
    }

    pub fn start(wake: crate::cable::Wake) -> Self {
        let state = Arc::new(Mutex::new(CameraState::Starting));
        let (alive, until) = std::sync::mpsc::channel::<()>();
        let mine = state.clone();
        std::thread::Builder::new()
            .name("camara".into())
            .spawn(move || {
                let tell = |s: CameraState| {
                    *mine.lock().unwrap() = s;
                    wake();
                };
                if crate::install::installed() == crate::install::Installed::No {
                    log("La cámara virtual no está registrada");
                    return tell(CameraState::Missing);
                }
                // SAFETY: COM y Media Foundation se abren y se cierran en este hilo, y la cámara no sale de él.
                unsafe {
                    let com = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
                    match create() {
                        Ok(camera) => {
                            log("Cámara virtual en marcha");
                            tell(CameraState::On);
                            let _ = until.recv(); // hasta que se suelte `Camera`
                            let _ = camera.Remove();
                            let _ = camera.Shutdown();
                        }
                        Err(e) => {
                            log(format!("No se pudo crear la cámara virtual: {e:#}"));
                            tell(CameraState::Failed(e.downcast_ref::<windows::core::Error>().map_or(0x8000_4005, |e| e.code().0 as u32)));
                        }
                    }
                    let _ = MFShutdown();
                    if com {
                        CoUninitialize();
                    }
                }
            })
            .expect("no se pudo crear el hilo de la cámara");
        Self { state, _alive: alive }
    }
}

unsafe fn create() -> Result<IMFVirtualCamera> {
    unsafe {
        MFStartup(MF_VERSION, MFSTARTUP_FULL)?;
        let class = HSTRING::from(format!("{{{:?}}}", GUID::from_u128(shared::CLSID)));
        let camera = MFCreateVirtualCamera(
            MFVirtualCameraType_SoftwareCameraSource,
            MFVirtualCameraLifetime_Session,
            MFVirtualCameraAccess_CurrentUser,
            &HSTRING::from(CAMERA_NAME),
            &class,
            None,
        )?;
        camera.SetString(&GUID::from_u128(shared::OWNER), &HSTRING::from(own_sid()?))?;
        if let Err(e) = camera.Start(None) {
            let _ = camera.Remove();
            bail!(e);
        }
        Ok(camera)
    }
}

/// Quién es el usuario, para que la DLL cree una memoria solo suya.
pub fn own_sid() -> Result<String> {
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token)?;
        let mut room = [0u64; 32];
        let mut length = 0;
        let read = GetTokenInformation(token, TokenUser, Some(room.as_mut_ptr().cast()), size_of_val(&room) as u32, &mut length);
        let _ = CloseHandle(token);
        read?;
        let mut text = PWSTR::null();
        ConvertSidToStringSidW((*room.as_ptr().cast::<TOKEN_USER>()).User.Sid, &mut text)?;
        let sid = text.to_string().context("SID ilegible")?;
        LocalFree(Some(HLOCAL(text.0.cast())));
        Ok(sid)
    }
}

/// La hora que comparten la app y la DLL.
fn now() -> u64 {
    unsafe { GetTickCount64() }
}

/// La memoria de la DLL. Existe desde que un programa abre la cámara por primera vez.
pub struct Screen {
    view: MEMORY_MAPPED_VIEW_ADDRESS,
    memory: Memory,
}

// SAFETY: la vista es del proceso, no de un hilo.
unsafe impl Send for Screen {}

impl Screen {
    pub fn open(sid: &str) -> Option<Self> {
        unsafe {
            let access = FILE_MAP_READ | FILE_MAP_WRITE;
            let handle = OpenFileMappingW(access.0, false, &HSTRING::from(shared::name(sid))).ok()?;
            let view = MapViewOfFile(handle, access, 0, 0, shared::SIZE);
            let _ = CloseHandle(handle); // la vista la mantiene viva
            (!view.Value.is_null()).then(|| Self { view, memory: Memory::new(view.Value.cast()) })
        }
    }

    pub fn watching(&self) -> Option<Format> {
        self.memory.watching(now())
    }

    pub fn write(&self, draw: impl FnOnce(Format, &mut [u8], &mut [u8])) {
        self.memory.write(now(), draw);
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        unsafe {
            let _ = UnmapViewOfFile(self.view);
        }
    }
}
