//! Ventana de Reflex Desk. De momento vacía: la interfaz se programa cuando esté
//! terminado su diseño (fase 10 del plan).

use eframe::egui;

pub struct DeskApp;

impl DeskApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        crate::instance::set_context(&cc.egui_ctx);
        cc.egui_ctx.set_theme(egui::Theme::Light);
        Self
    }
}

impl eframe::App for DeskApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        if crate::instance::take_show_request() {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Focus);
        }
        egui::CentralPanel::default().show(ui, |ui| {
            ui.centered_and_justified(|ui| ui.heading("Reflex Desk"));
        });
    }
}
