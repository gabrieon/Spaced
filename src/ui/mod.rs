pub mod app;
pub mod cloud;
pub mod fx;
pub mod home;
pub mod compare;
pub mod integration;
pub mod modals;
pub mod placement;
pub mod shader;
pub mod sunburst;
pub mod treemap;
pub mod bubbles;
pub mod icicle;
pub mod theme;
pub mod view;
pub mod widgets;
pub mod debug;
pub mod dupes;
#[cfg(target_os = "macos")]
pub mod macos;
pub mod ads;
pub mod director;
pub mod cleanup;
pub mod settings;
pub mod titlebar;

/// "Choose a folder" dialog. Android has no system file dialog, so the
/// `picker` feature is off there and these return `None`.
#[cfg(feature = "picker")]
pub fn pick_folder(title: &str) -> Option<std::path::PathBuf> {
    rfd::FileDialog::new().set_title(title).pick_folder()
}

#[cfg(not(feature = "picker"))]
pub fn pick_folder(_title: &str) -> Option<std::path::PathBuf> {
    None
}

#[cfg(feature = "picker")]
pub fn pick_folders(title: &str) -> Option<Vec<std::path::PathBuf>> {
    rfd::FileDialog::new().set_title(title).pick_folders()
}

#[cfg(not(feature = "picker"))]
pub fn pick_folders(_title: &str) -> Option<Vec<std::path::PathBuf>> {
    None
}

#[cfg(feature = "picker")]
pub fn pick_save_file(title: &str, default_name: &str) -> Option<std::path::PathBuf> {
    rfd::FileDialog::new()
        .set_title(title)
        .set_file_name(default_name)
        .add_filter("Markdown", &["md"])
        .save_file()
}

#[cfg(not(feature = "picker"))]
pub fn pick_save_file(_title: &str, _default_name: &str) -> Option<std::path::PathBuf> {
    None
}

#[cfg(feature = "picker")]
pub fn pick_import_file(title: &str) -> Option<std::path::PathBuf> {
    rfd::FileDialog::new()
        .set_title(title)
        .add_filter("Text answer", &["md", "txt"])
        .pick_file()
}

#[cfg(not(feature = "picker"))]
pub fn pick_import_file(_title: &str) -> Option<std::path::PathBuf> {
    None
}
