#![cfg_attr(windows, windows_subsystem = "windows")]

fn main() {
    match opennow_core::update_apply::launcher::run() {
        Ok(code) => std::process::exit(code),
        Err(error) => {
            show(&error);
            std::process::exit(1);
        }
    }
}

#[cfg(windows)]
fn show(message: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
    let wide = |text: &str| text.encode_utf16().chain([0]).collect::<Vec<u16>>();
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            wide(message).as_ptr(),
            wide("OpenNOW").as_ptr(),
            MB_OK | MB_ICONERROR,
        );
    }
}

#[cfg(not(windows))]
fn show(message: &str) {
    eprintln!("{message}");
}
