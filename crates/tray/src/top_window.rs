//! "Top writers": who wrote the most this week, as bars.
use crate::form::{scaled, Form, Scene, CLOSE, EDGE};
use wearwarden_core::{present::size, sample::AppKey};
use windows_sys::Win32::{
    Foundation::RECT,
    Graphics::Gdi::{CreateSolidBrush, DeleteObject, FillRect, HDC},
};

const WIDTH: i32 = 460;
const FIRST: i32 = 52;
const ROW: i32 = 24;
const NAME: i32 = 170;
const SIZE: i32 = 70;
const RIGHT: u32 = 2; // SS_RIGHT
const SHORTEN: u32 = 0x4000; // SS_ENDELLIPSIS

struct Bars(Vec<RECT>);

impl Scene for Bars {
    unsafe fn paint(&self, to: HDC) {
        unsafe {
            let brush = CreateSolidBrush(0x008c_c21f); // the logo's green, darker for a white page
            for bar in &self.0 {
                FillRect(to, bar, brush);
            }
            DeleteObject(brush);
        }
    }
}

pub fn show(top: &[(AppKey, u64)]) {
    let rows = top.len().max(1) as i32;
    let notes = FIRST + rows * ROW + 10;
    let Some(form) = Form::new("Top writers", WIDTH, notes + 44, None) else {
        return;
    };
    form.heading("Most written in the last 7 days", 0, 16);
    if top.is_empty() {
        form.add(
            "STATIC",
            "Nothing recorded yet.",
            0,
            0,
            EDGE,
            FIRST,
            WIDTH - 2 * EDGE,
            20,
        );
    }
    let most = top.iter().map(|(_, bytes)| *bytes).max().unwrap_or(1).max(1);
    let start = EDGE + NAME + 10;
    let room = WIDTH - EDGE - SIZE - 10 - start;
    let mut bars = Vec::new();
    for (i, (app, bytes)) in top.iter().enumerate() {
        let y = FIRST + i as i32 * ROW;
        form.add("STATIC", &app.program, SHORTEN, 0, EDGE, y, NAME, 18);
        form.add(
            "STATIC",
            &size(*bytes),
            RIGHT,
            0,
            WIDTH - EDGE - SIZE,
            y,
            SIZE,
            18,
        );
        let length = (scaled(room) as f64 * *bytes as f64 / most as f64) as i32;
        bars.push(RECT {
            left: scaled(start),
            top: scaled(y + 3),
            right: scaled(start) + length.max(scaled(2)),
            bottom: scaled(y + 14),
        });
    }
    form.scene(Bars(bars));
    form.add(
        "STATIC",
        "Writing a lot is not a fault by itself. Windows counts network and device traffic here \
         too, so this is not exact SSD wear.",
        0,
        0,
        EDGE,
        notes,
        WIDTH - 2 * EDGE,
        34,
    );
    form.button("Close", CLOSE);
    form.run(|_| true);
}
