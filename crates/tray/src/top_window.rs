//! "Top writers": who wrote the most this week, as bars.
use crate::form::{scaled, Form, Scene, CLOSE, EDGE};
use wearwarden_core::{present::size, sample::AppKey, wear::share_a_year};
use windows_sys::Win32::{
    Foundation::RECT,
    Graphics::Gdi::{CreateSolidBrush, DeleteObject, FillRect, HDC},
};

const WIDTH: i32 = 540;
const LABELS: i32 = 48;
const FIRST: i32 = 72;
const ROW: i32 = 24;
const NAME: i32 = 170;
const SIZE: i32 = 70;
const SHARE: i32 = 80;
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

/// `days` is how many days the totals are over.
pub fn show(top: &[(AppKey, u64)], days: u32) {
    let rows = top.len().max(1) as i32;
    let notes = FIRST + rows * ROW + 10;
    let Some(form) = Form::new("Top writers", WIDTH, notes + 60, None) else {
        return;
    };
    let over = if days == 1 {
        "today".into()
    } else {
        format!("in the last {days} days")
    };
    form.heading(&format!("Most written {over}"), 0, 16);
    let share_at = WIDTH - EDGE - SHARE;
    let size_at = share_at - 10 - SIZE;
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
    } else {
        form.add("STATIC", "Written", RIGHT, 0, size_at, LABELS, SIZE, 18);
        form.add("STATIC", "SSD life/year", RIGHT, 0, share_at, LABELS, SHARE, 18);
    }
    let most = top.iter().map(|(_, bytes)| *bytes).max().unwrap_or(1).max(1);
    let start = EDGE + NAME + 10;
    let room = size_at - 10 - start;
    let mut bars = Vec::new();
    for (i, (app, bytes)) in top.iter().enumerate() {
        let y = FIRST + i as i32 * ROW;
        form.add("STATIC", &app.program, SHORTEN, 0, EDGE, y, NAME, 18);
        form.add("STATIC", &size(*bytes), RIGHT, 0, size_at, y, SIZE, 18);
        let share = share_a_year(bytes / u64::from(days.max(1)));
        form.add("STATIC", &share, RIGHT, 0, share_at, y, SHARE, 18);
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
        "SSD life/year is an estimate: how much of a typical 1 TB drive's rated life this pace would use in \
         a year. Smaller drives wear faster. Writing a lot is not a fault by itself, and what programs \
         write to files is not exactly what the SSD writes.",
        0,
        0,
        EDGE,
        notes,
        WIDTH - 2 * EDGE,
        50,
    );
    form.button("Close", CLOSE);
    form.run(|_| true);
}
