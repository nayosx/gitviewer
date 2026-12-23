use eframe::egui;

pub(crate) const APP_NAME: &str = "GitViewerRust";
pub(crate) const APP_VERSION: &str = "1.16.20.2026";

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum MainWorkspaceView {
    Changes,
    MergeConflicts,
    BranchGraph,
    TextSearch,
}

pub(crate) fn load_app_icon() -> Option<egui::IconData> {
    eframe::icon_data::from_png_bytes(include_bytes!("../../assets/icon.png")).ok()
}

pub(crate) fn load_splash_icon_texture(ctx: &egui::Context) -> Option<egui::TextureHandle> {
    let icon = load_app_icon()?;
    let color_img = egui::ColorImage::from_rgba_unmultiplied(
        [icon.width as usize, icon.height as usize],
        &icon.rgba,
    );
    Some(ctx.load_texture("app_splash_icon", color_img, egui::TextureOptions::LINEAR))
}
