//! La DLL entera, sin registrarla: una punta escribe imágenes como la app y la otra las lee como Zoom, con el lector de
//! Media Foundation. Cada imagen lleva dibujada la hora en que se escribió.
#![cfg(windows)]

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{Duration, Instant};

use reflex_webcam_camera::shared::{self, FORMATS, Format, Memory};
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::Security::Authorization::ConvertSidToStringSidW;
use windows::Win32::Security::{GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, IClassFactory};
use windows::Win32::System::Memory::*;
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows::core::{GUID, HSTRING, Interface, PWSTR};

fn now() -> u64 {
    unsafe { GetTickCount64() }
}

fn sid() -> String {
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).unwrap();
        let (mut room, mut n) = ([0u64; 32], 0);
        GetTokenInformation(token, TokenUser, Some(room.as_mut_ptr().cast()), 256, &mut n).unwrap();
        let _ = CloseHandle(token);
        let mut text = PWSTR::null();
        ConvertSidToStringSidW((*room.as_ptr().cast::<TOKEN_USER>()).User.Sid, &mut text).unwrap();
        text.to_string().unwrap()
    }
}

/// La hora en 32 cuadros blancos o negros de 16 px.
fn draw(f: Format, y: &mut [u8], uv: &mut [u8]) {
    y.fill(120);
    uv.fill(128);
    let time = now() as u32;
    for row in y.chunks_exact_mut(f.w as usize).take(16) {
        for (i, block) in row.chunks_exact_mut(16).take(32).enumerate() {
            block.fill(if time >> i & 1 == 1 { 235 } else { 16 });
        }
    }
}

fn source(owner: &str) -> IMFMediaSource {
    unsafe {
        let mut out = std::ptr::null_mut();
        reflex_webcam_camera::DllGetClassObject(&GUID::from_u128(shared::CLSID), &IClassFactory::IID, &mut out).ok().unwrap();
        let activate: IMFActivate = IClassFactory::from_raw(out).CreateInstance(None).unwrap();
        activate.SetString(&GUID::from_u128(shared::OWNER), &HSTRING::from(owner)).unwrap();
        activate.ActivateObject().unwrap()
    }
}

fn reader(source: &IMFMediaSource, f: Format) -> IMFSourceReader {
    let video = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
    unsafe {
        let reader = MFCreateSourceReaderFromMediaSource(source, None).unwrap();
        let kind = (0..)
            .map(|i| reader.GetNativeMediaType(video, i).expect("falta el formato"))
            .find(|t| {
                t.GetUINT64(&MF_MT_FRAME_SIZE).unwrap() == u64::from(f.w) << 32 | u64::from(f.h)
                    && t.GetUINT64(&MF_MT_FRAME_RATE).unwrap() == u64::from(f.fps) << 32 | 1
                    && t.GetGUID(&MF_MT_SUBTYPE).unwrap() == MFVideoFormat_NV12
            })
            .unwrap();
        reader.SetCurrentMediaType(video, None, &kind).unwrap();
        reader
    }
}

/// Lee una imagen y se la pasa a `look` sin márgenes.
fn next<T>(reader: &IMFSourceReader, look: impl FnOnce(&[u8]) -> T) -> T {
    let video = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
    loop {
        unsafe {
            let (mut flags, mut sample) = (0, None);
            reader.ReadSample(video, 0, None, Some(&mut flags), None, Some(&mut sample)).unwrap();
            assert_eq!(flags & MF_SOURCE_READERF_ERROR.0 as u32, 0);
            let Some(sample) = sample else { continue };
            let buffer = sample.ConvertToContiguousBuffer().unwrap();
            let (mut p, mut n) = (std::ptr::null_mut(), 0);
            buffer.Lock(&mut p, None, Some(&mut n)).unwrap();
            let seen = look(std::slice::from_raw_parts(p, n as usize));
            buffer.Unlock().unwrap();
            return seen;
        }
    }
}

#[test]
fn pictures_go_from_the_app_to_the_reader() {
    // SAFETY: antes de arrancar ningún hilo.
    unsafe {
        std::env::set_var("REFLEX_WEBCAM_LOCAL", "1");
        CoInitializeEx(None, COINIT_MULTITHREADED).ok().unwrap();
        MFStartup(MF_VERSION, MFSTARTUP_FULL).unwrap();
    }
    let sid = sid();
    let is_lid = |f: Format, p: &[u8]| {
        let (mut y, mut uv) = (vec![0; (f.w * f.h) as usize], vec![0; (f.w * f.h / 2) as usize]);
        shared::lid(f.w as usize, f.h as usize, &mut y, &mut uv);
        p == [y, uv].concat()
    };
    for f in FORMATS {
        let source = source(&sid);
        let reader = reader(&source, f);
        // Sin app se ve la tapa, no una imagen en negro ni un error.
        assert!(next(&reader, |p| is_lid(f, p)), "{f:?}: tenía que verse la tapa");

        let stop = Arc::new(AtomicBool::new(false));
        let app = std::thread::spawn({
            let (stop, name) = (stop.clone(), shared::name(&sid));
            move || unsafe {
                let access = FILE_MAP_READ | FILE_MAP_WRITE;
                let handle = OpenFileMappingW(access.0, false, &HSTRING::from(name)).expect("la DLL no ha creado la memoria");
                let memory = Memory::new(MapViewOfFile(handle, access, 0, 0, shared::SIZE).Value.cast());
                let mut due = Instant::now();
                while !stop.load(Relaxed) {
                    assert_eq!(memory.watching(now()), Some(f));
                    memory.write(now(), draw);
                    due += Duration::from_secs(1) / f.fps;
                    std::thread::sleep(due.saturating_duration_since(Instant::now()));
                }
            }
        });
        std::thread::sleep(Duration::from_millis(300));
        next(&reader, |_| ());
        let (start, mut count, mut ages, mut last, mut repeated) = (Instant::now(), 0, Vec::new(), 0, 0);
        while start.elapsed() < Duration::from_secs(3) {
            let time = next(&reader, |p| (0..32).fold(0u32, |t, i| t | u32::from(p[8 * f.w as usize + i * 16 + 8] > 128) << i));
            count += 1;
            repeated += u32::from(time == last);
            last = time;
            ages.push((now() as u32).wrapping_sub(time));
        }
        stop.store(true, Relaxed);
        app.join().unwrap();
        ages.sort_unstable();
        let (rate, middle) = (count as f32 / start.elapsed().as_secs_f32(), ages[ages.len() / 2]);
        println!("{}x{} a {}: {rate:.1} por segundo, {repeated} repetidas, retardo {middle} ms de mediana y {} ms al 95 %", f.w, f.h, f.fps, ages[ages.len() * 95 / 100]);
        assert!(rate > f.fps as f32 * 0.85, "{f:?}: solo {rate:.1} por segundo");
        assert!(middle < 100, "{f:?}: {middle} ms");

        // La app se cierra de golpe: en poco más de un segundo vuelve la tapa.
        let start = Instant::now();
        while !next(&reader, |p| is_lid(f, p)) {
            assert!(start.elapsed() < Duration::from_secs(3), "la última imagen se ha quedado puesta");
        }
        drop(reader);
        let _ = unsafe { source.Shutdown() };
    }
}
