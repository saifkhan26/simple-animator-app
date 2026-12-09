//! Pointer / tablet input abstraction.
//!
//! Phase A: mouse only via egui::Response.
//! Phase D: tablet (octotablet / wintab) injects PointerSample with pressure + tilt.

pub mod button_drag;
pub mod clipboard_keys;
pub mod pie;
pub mod msg_hook;
pub mod pen_record;
pub mod pointer;
pub mod screen_pixel;
pub mod shortcuts;
pub mod tablet;
