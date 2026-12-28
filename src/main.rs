// No console window behind the app on Windows.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod assets;
mod content;
mod core;
mod i18n;
#[cfg(test)]
mod live;
mod mc;
mod net;
mod ui;

fn main() -> iced::Result {
    iced::application(ui::boot, ui::App::update, ui::App::view)
        .title("EasyCube")
        .theme(ui::App::theme)
        .settings(iced::Settings { default_text_size: 14.into(), default_font: iced::Font::with_name("Monocraft"), fonts: vec![include_bytes!("../assets/Monocraft.ttf").as_slice().into()], ..Default::default() })
        .subscription(ui::App::subscription)
        .window_size((980.0, 720.0))
        .exit_on_close_request(false)
        .run()
}
