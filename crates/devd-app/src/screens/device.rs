//! The Device pane: a live picture of an Android phone or emulator.
//!
//! The picture comes from `device.screenshot`, a person-only capability that runs
//! `adb` on the machine and stores one PNG. The pane asks for a new one about once
//! a second while it is open, so a person can watch an app on the device without
//! leaving devd. It is a view, not a remote control: the device still belongs to
//! its owner, and only a person can capture it.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use devd_app_core::sync::{Backend, QueryKey, Reply};
use gpui::{
    AnyElement, Bounds, Context, FocusHandle, ImageSource, KeyDownEvent, MouseButton,
    MouseDownEvent, ObjectFit, Pixels, RenderImage, ScrollWheelEvent, canvas, div, img, prelude::*,
    px,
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
    /// The picture's own pixel size, so a point in the pane can be a point on the device.
    pub live_size: (f32, f32),
    /// Where the picture was drawn, measured during prepaint.
    pub bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// Where keys go after the picture is pressed.
    pub focus: Option<FocusHandle>,
    /// When the last wheel gesture was sent, so a fast wheel is a few swipes.
    pub scrolled: Option<Instant>,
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
    if shell.pane.device_ui.focus.is_none() {
        shell.pane.device_ui.focus = Some(cx.focus_handle());
    }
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
            let bounds = shell.pane.device_ui.bounds.clone();
            let clicked = bounds.clone();
            let image_size = shell.pane.device_ui.live_size;
            let tapped = serial.clone();
            let typed = serial.clone();
            let wheeled = serial.clone();
            let wheel_bounds = bounds.clone();
            let focus = shell.pane.device_ui.focus.clone();
            let click_focus = focus.clone();
            let mut picture = div()
                .relative()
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
                .child(
                    canvas(
                        move |b, _, _| bounds.set(Some(b)),
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full(),
                )
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |_this, ev: &MouseDownEvent, window, cx| {
                        if let Some(f) = &click_focus {
                            window.focus(f);
                        }
                        if let Some((x, y)) = device_point(
                            clicked.get(),
                            image_size,
                            ev.position.x,
                            ev.position.y,
                        ) {
                            crate::state::send_call(
                                cx,
                                "device.tap",
                                json!({"serial": tapped.clone(), "x": x, "y": y}),
                            );
                            cx.notify();
                        }
                    }),
                )
                .on_scroll_wheel(cx.listener(move |this, ev: &ScrollWheelEvent, window, cx| {
                    let step = -f64::from(ev.delta.pixel_delta(window.line_height()).y);
                    let due = this
                        .pane
                        .device_ui
                        .scrolled
                        .is_none_or(|last| last.elapsed() > Duration::from_millis(60));
                    if due
                        && let Some((x, y)) = device_point(
                            wheel_bounds.get(),
                            image_size,
                            ev.position.x,
                            ev.position.y,
                        )
                        && let Some((x1, y1, x2, y2)) = scroll_swipe((x, y), image_size, step)
                    {
                        crate::state::send_call(
                            cx,
                            "device.swipe",
                            json!({
                                "serial": wheeled.clone(),
                                "x1": x1, "y1": y1, "x2": x2, "y2": y2,
                                "duration_ms": 110
                            }),
                        );
                        this.pane.device_ui.scrolled = Some(Instant::now());
                        cx.notify();
                    }
                    cx.stop_propagation();
                }))
                .on_key_down(cx.listener(move |_this, ev: &KeyDownEvent, _, cx| {
                    let k = &ev.keystroke;
                    let named = match k.key.as_str() {
                        "enter" => Some("enter"),
                        "tab" => Some("tab"),
                        "backspace" => Some("delete"),
                        "escape" => Some("escape"),
                        "up" => Some("up"),
                        "down" => Some("down"),
                        "left" => Some("left"),
                        "right" => Some("right"),
                        "home" => Some("home"),
                        _ => None,
                    };
                    let call = if k.modifiers.control && k.key == "v" {
                        cx.read_from_clipboard()
                            .and_then(|c| c.text())
                            .map(|words| ("device.text", json!({"serial": typed.clone(), "text": words})))
                    } else if let Some(name) = named {
                        Some(("device.key", json!({"serial": typed.clone(), "key": name})))
                    } else if k.key == "space" {
                        Some(("device.text", json!({"serial": typed.clone(), "text": " "})))
                    } else if !k.modifiers.control && !k.modifiers.alt {
                        k.key_char
                            .as_deref()
                            .filter(|c| !c.is_empty())
                            .map(|c| ("device.text", json!({"serial": typed.clone(), "text": c})))
                    } else {
                        None
                    };
                    if let Some((capability, args)) = call {
                        crate::state::send_call(cx, capability, args);
                        cx.stop_propagation();
                    }
                }));
            if let Some(f) = &focus {
                picture = picture.track_focus(f);
            }
            picture.into_any_element()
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
                    Ok((frame, width, height)) => {
                        if let Some(old) = this.pane.device_ui.frame.replace(frame) {
                            cx.drop_image(old, None);
                        }
                        this.pane.device_ui.live_size = (width, height);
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
fn next_frame(
    backend: &dyn Backend,
    serial: &str,
) -> Result<(Arc<RenderImage>, f32, f32), String> {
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
fn frame_from_png(bytes: &[u8]) -> Result<(Arc<RenderImage>, f32, f32), String> {
    let mut rgba = image::load_from_memory_with_format(bytes, image::ImageFormat::Png)
        .map_err(|e| format!("the screenshot was not a PNG: {e}"))?
        .into_rgba8();
    let (width, height) = (rgba.width() as f32, rgba.height() as f32);
    for pixel in rgba.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    let frame = image::Frame::new(rgba);
    Ok((Arc::new(RenderImage::new([frame])), width, height))
}

/// A point in the pane as a point on the device. The picture is letterboxed, so
/// points in the margins are not taps on the device.
fn device_point(
    bounds: Option<Bounds<Pixels>>,
    image: (f32, f32),
    x: Pixels,
    y: Pixels,
) -> Option<(u32, u32)> {
    let bounds = bounds?;
    let (cw, ch) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
    let (iw, ih) = image;
    if cw <= 0.0 || ch <= 0.0 || iw <= 0.0 || ih <= 0.0 {
        return None;
    }
    let scale = (cw / iw).min(ch / ih);
    let (dw, dh) = (iw * scale, ih * scale);
    let (ox, oy) = ((cw - dw) / 2.0, (ch - dh) / 2.0);
    let px = f32::from(x - bounds.origin.x) - ox;
    let py = f32::from(y - bounds.origin.y) - oy;
    if px < 0.0 || py < 0.0 || px >= dw || py >= dh {
        return None;
    }
    let dx = (px / scale).floor() as u32;
    let dy = (py / scale).floor() as u32;
    Some((dx.min(iw as u32 - 1), dy.min(ih as u32 - 1)))
}

/// A wheel turn as a swipe on the device. The wheel moves the content, so a
/// downward turn swipes the finger upward; the travel is bounded and kept inside
/// the picture.
fn scroll_swipe(
    point: (u32, u32),
    image: (f32, f32),
    step: f64,
) -> Option<(u32, u32, u32, u32)> {
    let (iw, ih) = (image.0 as u32, image.1 as u32);
    if step == 0.0 || iw == 0 || ih == 0 {
        return None;
    }
    let (x, y) = (point.0.min(iw - 1), point.1.min(ih - 1));
    let travel = (step.abs().min(120.0) * 0.8).clamp(40.0, 160.0) as u32;
    let (y1, y2) = if step < 0.0 {
        (y.saturating_add(travel).min(ih - 1), y.saturating_sub(travel))
    } else {
        (y.saturating_sub(travel), y.saturating_add(travel).min(ih - 1))
    };
    (y1 != y2).then_some((x, y1, x, y2))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wheel_turn_is_a_bounded_swipe_and_an_edge_still_moves() {
        let down = scroll_swipe((50, 100), (100.0, 200.0), -10.0).unwrap();
        assert!(down.1 > down.3, "a downward turn moves the finger up: {down:?}");
        let up = scroll_swipe((50, 100), (100.0, 200.0), 10.0).unwrap();
        assert!(up.1 < up.3, "an upward turn moves the finger down: {up:?}");
        // At the top edge the gesture is still a move, not a zero-length swipe.
        let top = scroll_swipe((50, 0), (100.0, 200.0), 10.0).unwrap();
        assert!(top.1 < top.3, "{top:?}");
        assert_eq!(scroll_swipe((50, 100), (100.0, 200.0), 0.0), None);
        assert_eq!(scroll_swipe((50, 100), (0.0, 0.0), 10.0), None);
    }

    #[test]
    fn every_tap_that_lands_stays_inside_the_picture() {
        // A deterministic generator over pane rectangles and picture sizes,
        // including an origin that is not zero: a tap that is reported must be
        // a pixel of the device, never one outside it.
        let mut x: u64 = 0x0bad_c0de_1234_5678;
        let mut next = move || {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x
        };
        for _ in 0..2_000 {
            let cw = 20.0 + (next() % 780) as f32;
            let ch = 20.0 + (next() % 780) as f32;
            let ox = (next() % 201) as f32 - 100.0;
            let oy = (next() % 201) as f32 - 100.0;
            let iw = 1.0 + (next() % 400) as f32;
            let ih = 1.0 + (next() % 400) as f32;
            let bounds = Bounds::new(gpui::point(px(ox), px(oy)), gpui::size(px(cw), px(ch)));
            let image = (iw, ih);

            // The pane's centre is always inside the fitted picture, wherever the
            // picture sits in the pane.
            let centre =
                device_point(Some(bounds), image, px(ox + cw / 2.0), px(oy + ch / 2.0))
                    .unwrap_or_else(|| panic!("the centre of {cw}x{ch} is not a tap on {iw}x{ih}"));
            assert!(centre.0 < iw as u32 && centre.1 < ih as u32, "{centre:?}");
            assert!(
                (centre.0 as i32 - (iw / 2.0) as i32).abs() <= 1
                    && (centre.1 as i32 - (ih / 2.0) as i32).abs() <= 1,
                "the centre maps to {centre:?} of {iw}x{ih}"
            );

            // Any reported point is a real device pixel; the pane's own corners
            // are in the letterbox unless the aspect ratios happen to match.
            for _ in 0..8 {
                let tx = ox + (next() % cw as u64) as f32;
                let ty = oy + (next() % ch as u64) as f32;
                if let Some((dx, dy)) = device_point(Some(bounds), image, px(tx), px(ty)) {
                    assert!(
                        dx < iw as u32 && dy < ih as u32,
                        "a tap at {tx},{ty} mapped outside {iw}x{ih}: {dx},{dy}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_point_in_the_margin_is_not_a_tap_on_the_device() {
        let bounds = Bounds::new(
            gpui::point(px(0.0), px(0.0)),
            gpui::size(px(200.0), px(200.0)),
        );
        // A 100x200 picture is centred with 50px bars on each side.
        assert_eq!(device_point(Some(bounds), (100.0, 200.0), px(100.0), px(100.0)), Some((50, 100)));
        assert_eq!(device_point(Some(bounds), (100.0, 200.0), px(10.0), px(100.0)), None);
        assert_eq!(device_point(Some(bounds), (100.0, 200.0), px(190.0), px(100.0)), None);
        assert_eq!(device_point(None, (100.0, 200.0), px(100.0), px(100.0)), None);
    }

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
