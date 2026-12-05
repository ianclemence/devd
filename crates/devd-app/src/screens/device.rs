//! The Device pane: a live picture of an Android phone or emulator.
//!
//! The picture comes from `device.screenshot`, a person-only capability that runs
//! `adb` on the machine and stores one PNG. The pane asks for a new one about once
//! a second while it is open, so a person can watch an app on the device without
//! leaving devd. It is a view, not a remote control: the device still belongs to
//! its owner, and only a person can capture it.

use std::sync::Arc;
use std::time::Duration;

use devd_app_core::sync::{Backend, QueryKey, Reply};
use gpui::{
    AnyElement, Context, ImageSource, ObjectFit, RenderImage, div, img, prelude::*, px,
};
use serde_json::{Value, json};

use crate::shell::Shell;
use crate::state::devd;
use crate::theme::{size, theme};
use crate::ui::{self, Button, ButtonKind};

/// What the Device pane remembers between draws.
#[derive(Default)]
pub struct DeviceUi {
    /// The device whose screen is shown.
    pub serial: Option<String>,
    /// The latest picture.
    pub frame: Option<Arc<RenderImage>>,
    /// Why the last capture failed, when it did.
    pub error: Option<String>,
    /// The loop asking for frames; dropping it stops the loop.
    pub task: Option<gpui::Task<()>>,
    /// Which serial and capture the running loop belongs to, so an old loop
    /// finishing after a device switch cannot stop the new one.
    pub generation: u64,
}

/// The pane's body.
pub fn view(shell: &mut Shell, cx: &mut Context<Shell>) -> AnyElement {
    let t = theme(cx).clone();
    let key = QueryKey::bare("toolchain.devices");
    let snap = devd(cx).sync.watch(&key);
    let devices: Vec<Value> = snap.list("").to_vec();
    let usable: Vec<&Value> = devices
        .iter()
        .filter(|d| d["usable"] == json!(true))
        .collect();

    // Arriving while no device is chosen: take the first one that is ready.
    if shell.pane.device_ui.serial.is_none()
        && let Some(first) = usable.first().and_then(|d| d["serial"].as_str())
    {
        shell.pane.device_ui.serial = Some(first.to_string());
        shell.pane.device_ui.generation = shell.pane.device_ui.generation.wrapping_add(1);
    }
    // The chosen device went away: choose again rather than keep asking for it.
    if let Some(chosen) = &shell.pane.device_ui.serial
        && !usable.iter().any(|d| d["serial"].as_str() == Some(chosen))
    {
        shell.pane.device_ui.serial = usable.first().and_then(|d| d["serial"].as_str()).map(str::to_string);
        shell.pane.device_ui.frame = None;
        shell.pane.device_ui.task = None;
        shell.pane.device_ui.generation = shell.pane.device_ui.generation.wrapping_add(1);
    }

    let mut chooser = div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(6.0))
        .px(px(10.0))
        .py(px(8.0))
        .border_b_1()
        .border_color(t.line);
    for (n, device) in usable.iter().enumerate() {
        let Some(serial) = device["serial"].as_str() else {
            continue;
        };
        let chosen = shell.pane.device_ui.serial.as_deref() == Some(serial);
        let pick = serial.to_string();
        chooser = chooser.child(
            Button::new(ui::nid("device.pick", n), serial.to_string())
            .kind(if chosen {
                ButtonKind::Secondary
            } else {
                ButtonKind::Ghost
            })
            .on_click(cx.listener(move |this, _: &gpui::ClickEvent, _, cx| {
                this.pane.device_ui.serial = Some(pick.clone());
                this.pane.device_ui.frame = None;
                this.pane.device_ui.error = None;
                this.pane.device_ui.task = None;
                this.pane.device_ui.generation = this.pane.device_ui.generation.wrapping_add(1);
                cx.notify();
            })),
        );
    }
    let refresh = Button::new("device.refresh", "Refresh")
        .kind(ButtonKind::Ghost)
        .on_click(cx.listener(move |this, _: &gpui::ClickEvent, _, cx| {
            this.pane.device_ui.task = None;
            this.pane.device_ui.frame = None;
            this.pane.device_ui.error = None;
            this.pane.device_ui.generation = this.pane.device_ui.generation.wrapping_add(1);
            devd(cx).sync.refresh(&QueryKey::bare("toolchain.devices"));
            cx.notify();
        }));
    chooser = chooser.child(div().flex_1()).child(refresh);

    let body: AnyElement = if let Some(serial) = shell.pane.device_ui.serial.clone() {
        keep_live(shell, &serial, cx);
        if let Some(error) = &shell.pane.device_ui.error {
            ui::empty(
                "device",
                "The device did not answer",
                error.clone(),
                cx,
            )
            .into_any_element()
        } else if let Some(frame) = &shell.pane.device_ui.frame {
            div()
                .flex_1()
                .min_h_0()
                .w_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(t.code)
                .child(
                    img(ImageSource::Render(frame.clone()))
                        .object_fit(ObjectFit::Contain)
                        .w_full()
                        .h_full(),
                )
                .into_any_element()
        } else {
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(8.0))
                .child(ui::motion::spinner("device.spinner", t.accent))
                .child(
                    div()
                        .text_size(px(size::TEXT_SM))
                        .text_color(t.muted)
                        .child("Taking the first picture…"),
                )
                .into_any_element()
        }
    } else if snap.is_first_load() {
        div()
            .flex_1()
            .min_h_0()
            .p(px(16.0))
            .child(ui::skeleton("device.sk", 260.0, cx))
            .into_any_element()
    } else {
        ui::empty(
            "device",
            "No device is ready",
            "Connect an Android phone with USB debugging on, or start an emulator. The Tools page can install adb.",
            cx,
        )
        .into_any_element()
    };

    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .child(chooser)
        .child(body)
        .into_any_element()
}

/// Keep asking for a frame while the pane is open and this device is chosen.
fn keep_live(shell: &mut Shell, serial: &str, cx: &mut Context<Shell>) {
    if shell.pane.device_ui.task.is_some() {
        return;
    }
    let conn = devd(cx).conn.clone();
    let chosen = serial.to_string();
    let generation = shell.pane.device_ui.generation;
    shell.pane.device_ui.task = Some(cx.spawn(async move |this, cx| loop {
        let conn = conn.clone();
        let serial = chosen.clone();
        let got = cx
            .background_spawn(async move { next_frame(&*conn, &serial) })
            .await;
        let go_on = this
            .update(cx, |this, cx| {
                if this.pane.device_ui.generation != generation {
                    return false;
                }
                if !this.pane.device || this.pane.device_ui.serial.as_deref() != Some(&chosen) {
                    this.pane.device_ui.task = None;
                    return false;
                }
                match got {
                    Ok(frame) => {
                        if let Some(old) = this.pane.device_ui.frame.replace(frame) {
                            cx.drop_image(old, None);
                        }
                        this.pane.device_ui.error = None;
                    }
                    Err(error) => this.pane.device_ui.error = Some(error),
                }
                cx.notify();
                true
            })
            .unwrap_or(false);
        if !go_on {
            break;
        }
        cx.background_executor()
            .timer(Duration::from_millis(900))
            .await;
    }));
}

/// Ask for one PNG and make it a picture the GPU draws.
fn next_frame(backend: &dyn Backend, serial: &str) -> Result<Arc<RenderImage>, String> {
    let reply = backend
        .invoke("device.screenshot", &json!({ "serial": serial }))
        .map_err(|e| e.message.clone())?;
    let value = match reply {
        Reply::Done(value) => value,
        _ => return Err("the device screenshot was not carried out".into()),
    };
    let path = value["path"]
        .as_str()
        .ok_or_else(|| "the device returned no picture".to_string())?;
    let bytes = std::fs::read(path).map_err(|e| format!("the screenshot could not be read: {e}"))?;
    frame_from_png(&bytes)
}

/// A PNG as the picture the GPU draws. Its pixels are blue-first, as the Browser
/// pane's frames are.
fn frame_from_png(bytes: &[u8]) -> Result<Arc<RenderImage>, String> {
    let mut rgba = image::load_from_memory_with_format(bytes, image::ImageFormat::Png)
        .map_err(|e| format!("the screenshot was not a PNG: {e}"))?
        .into_rgba8();
    for pixel in rgba.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    let frame = image::Frame::new(rgba);
    Ok(Arc::new(RenderImage::new([frame])))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_png_becomes_a_picture_and_junk_is_refused() {
        let mut bytes = std::io::Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(2, 2, image::Rgba([10, 20, 30, 255]))
            .write_to(&mut bytes, image::ImageFormat::Png)
            .unwrap();
        assert!(frame_from_png(&bytes.into_inner()).is_ok());
        assert!(frame_from_png(b"not a png").is_err());
    }
}
