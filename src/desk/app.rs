//! Ventana de Reflex Desk. Provisional hasta la fase 10, que trae la interfaz del
//! diseño: de momento enseña el código y el estado de la conexión con el servidor.

use std::sync::{Arc, Mutex};

use eframe::egui;

use crate::identity::{Identity, format_code};
use crate::signal::{Event, SignalClient};
use crate::store::Store;

enum Link {
    Connecting,
    Ready,
    Offline,
}

pub struct DeskApp {
    identity: Arc<Mutex<Identity>>,
    #[allow(dead_code)] // lo usa la interfaz de la fase 10
    store: Store,
    signal: SignalClient,
    link: Link,
}

impl DeskApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        crate::instance::set_context(&cc.egui_ctx);
        cc.egui_ctx.set_theme(egui::Theme::Light);
        let identity = Arc::new(Mutex::new(Identity::load_or_create().expect("no se pudo crear la identidad de este PC")));
        let ctx = cc.egui_ctx.clone();
        let signal = SignalClient::start(identity.clone(), move || ctx.request_repaint());
        Self { identity, store: Store::load(), signal, link: Link::Connecting }
    }
}

impl eframe::App for DeskApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        if crate::instance::take_show_request() {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Focus);
        }
        while let Ok(ev) = self.signal.events.try_recv() {
            match ev {
                Event::Ready { .. } => self.link = Link::Ready,
                Event::Offline { .. } => self.link = Link::Offline,
                _ => {}
            }
        }
        let code = self.identity.lock().unwrap().code.clone();
        egui::CentralPanel::default().show(ui, |ui| {
            ui.vertical_centered(|ui| {
                ui.add_space(200.0);
                ui.heading("Reflex Desk");
                ui.label(egui::RichText::new(format_code(&code)).size(40.0));
                ui.label(match self.link {
                    Link::Connecting => "Conectando...",
                    Link::Ready => "Listo para recibir",
                    Link::Offline => "Sin conexión, reintentando",
                });
            });
        });
    }
}
