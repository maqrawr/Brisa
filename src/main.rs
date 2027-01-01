#![cfg_attr(not(test), windows_subsystem = "windows")]
#![cfg_attr(not(windows), allow(dead_code))]

mod anim;
mod aura;
mod calc;
mod calendar;
mod config;
mod downloads;
mod gifs;
mod layout;
mod mosaic;
mod pins;
mod modules;
mod seal;
mod search;
mod share;
mod start;
mod themes;
mod timer;
mod tray;
mod update;
mod usage;
mod weather;
#[cfg(windows)]
mod win;

#[cfg(windows)]
fn main() {
    if let Err(e) = win::run() {
        win::fatal(&e);
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("Brisa solo funciona en Windows.");
}
