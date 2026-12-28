#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
// Native video playback, with a bounded frame stream for images and fallback.
mod audio;
#[allow(dead_code)]
mod config;
mod desktop_video;
mod display;
mod engine_control;
mod engine_main;
#[cfg(test)]
mod engine_test;
mod frame_clock;
mod memory;
#[allow(dead_code)]
mod mpkg;
#[allow(dead_code)]
mod native;
mod video;

fn main() {
    if let Err(e) = engine_main::start() {
        eprintln!("{e:#}");
        std::process::exit(1);
    }
}
