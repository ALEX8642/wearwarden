//! The logo as a moving picture: a heartbeat that runs across a band and through the shield.
//! Shapes and colours are those of assets/icon.svg.

use crate::present::TrayState;

type Point = (f32, f32);
type Colour = (f32, f32, f32);

const BAND: Colour = (13.0, 24.0, 48.0);
const SHIELD: Colour = (29.0, 52.0, 97.0);
const EDGE: Colour = (143.0, 168.0, 208.0);
const LINE: Colour = (46.0, 230.0, 168.0);
const SPARK: Colour = (235.0, 255.0, 247.0);
/// The part of each beat in which the head crosses the band; the rest is the glow dying down.
const CROSSING: f32 = 0.75;

#[derive(Clone, Copy)]
struct Pixel {
    ground: Colour,
    /// How much of this pixel is the shield's edge or the line, 0 to 1.
    edge: f32,
    line: f32,
    /// Distance from the line, and how far along it the nearest point is, 0 to 1.
    away: f32,
    along: f32,
}

pub struct Logo {
    pixels: Vec<Pixel>,
    /// How far along the line its highest and lowest points are.
    spikes: (f32, f32),
}

/// Shows the state on the tray icon: an amber dot, or all grey. `rgba` is a square, `side` wide.
pub fn mark(rgba: &mut [u8], side: usize, state: TrayState) {
    let scale = side as f32 / 32.0;
    for (i, p) in rgba.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        match state {
            TrayState::Watching => {}
            TrayState::NotWatching => {
                let light = (p[0] as u32 * 3 + p[1] as u32 * 6 + p[2] as u32) / 10;
                p[..3].fill((90 + light / 2).min(255) as u8);
            }
            TrayState::Alert => {
                let (x, y) = ((i % side) as f32 / scale, (i / side) as f32 / scale);
                let from = ((x - 23.0).powi(2) + (y - 23.0).powi(2)).sqrt();
                // A dark ring keeps the dot apart from the shield.
                if from <= 8.0 {
                    p.copy_from_slice(&[255, 176, 0, 255]);
                } else if from <= 9.5 {
                    p.copy_from_slice(&[13, 24, 48, 255]);
                }
            }
        }
    }
}

fn mix(a: Colour, b: Colour, t: f32) -> Colour {
    let m = |a: f32, b: f32| a + (b - a) * t.clamp(0.0, 1.0);
    (m(a.0, b.0), m(a.1, b.1), m(a.2, b.2))
}

/// Distance from `p` to the segment, and where on it the nearest point is, 0 to 1.
fn to_segment(p: Point, a: Point, b: Point) -> (f32, f32) {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let t = (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
    ((p.0 - a.0 - dx * t).hypot(p.1 - a.1 - dy * t), t)
}

fn shield() -> Vec<Point> {
    let mut outline = vec![(32.0, 2.0), (59.0, 12.0), (59.0, 31.0)];
    for [a, b, c, d] in [
        [(59.0, 31.0), (59.0, 47.0), (47.0, 57.0), (32.0, 62.0)],
        [(32.0, 62.0), (17.0, 57.0), (5.0, 47.0), (5.0, 31.0)],
    ] {
        outline.extend((1..=12).map(|i| {
            let t = i as f32 / 12.0;
            let u = 1.0 - t;
            let at = |a: f32, b: f32, c: f32, d: f32| {
                u * u * u * a + 3.0 * u * u * t * b + 3.0 * u * t * t * c + t * t * t * d
            };
            (at(a.0, b.0, c.0, d.0), at(a.1, b.1, c.1, d.1))
        }));
    }
    outline.push((5.0, 12.0));
    outline
}

impl Logo {
    pub fn new(width: usize, height: usize) -> Self {
        // The 64-unit drawing, centred, with a little room above and below.
        let scale = height as f32 / 72.0;
        let left = 32.0 - width as f32 / scale / 2.0;
        let outline = shield();
        let line = [
            (left - 4.0, 31.0),
            (20.0, 31.0),
            (25.0, 19.0),
            (33.0, 44.0),
            (40.0, 24.0),
            (44.0, 31.0),
            (68.0 - left, 31.0),
        ];
        let mut start = vec![0.0];
        for s in line.windows(2) {
            start.push(start[start.len() - 1] + (s[1].0 - s[0].0).hypot(s[1].1 - s[0].1));
        }
        let length = start[line.len() - 1];
        let pixel = |x: usize, y: usize| {
            let p = (left + (x as f32 + 0.5) / scale, (y as f32 + 0.5) / scale - 4.0);
            let (mut away, mut along) = (f32::MAX, 0.0);
            for (i, s) in line.windows(2).enumerate() {
                let (d, t) = to_segment(p, s[0], s[1]);
                if d < away {
                    (away, along) = (d, (start[i] + t * (start[i + 1] - start[i])) / length);
                }
            }
            let (mut border, mut inside) = (f32::MAX, false);
            for i in 0..outline.len() {
                let (a, b) = (outline[i], outline[(i + 1) % outline.len()]);
                border = border.min(to_segment(p, a, b).0);
                if (a.1 > p.1) != (b.1 > p.1) && p.0 < (b.0 - a.0) * (p.1 - a.1) / (b.1 - a.1) + a.0 {
                    inside = !inside;
                }
            }
            // Coverage of a stroke at this distance, softened over one pixel.
            let stroke = |d: f32, half: f32| ((half - d) * scale + 0.5).clamp(0.0, 1.0);
            Pixel {
                ground: if inside { SHIELD } else { BAND },
                edge: stroke(border, 1.5),
                line: stroke(away, 1.6),
                away,
                along,
            }
        };
        Self {
            pixels: (0..height)
                .flat_map(|y| (0..width).map(move |x| (x, y)))
                .map(|(x, y)| pixel(x, y))
                .collect(),
            spikes: (start[2] / length, start[3] / length),
        }
    }

    /// The picture at `beat`, from 0 to 1 through one heartbeat, or at rest. Each pixel is
    /// 0x00RRGGBB, top row first.
    pub fn frame(&self, beat: Option<f32>) -> Vec<u32> {
        let head = beat.map(|b| b / CROSSING);
        // The shield's edge lights up as each spike goes by.
        let since = |spike: f32| {
            head.map_or(0.0, |h| {
                if h < spike {
                    0.0
                } else {
                    (-(h - spike) * 9.0).exp()
                }
            })
        };
        let pulse = since(self.spikes.0).max(since(self.spikes.1));
        self.pixels
            .iter()
            .map(|p| {
                let mut c = mix(p.ground, mix(EDGE, LINE, pulse), p.edge);
                let lit = head.map_or(1.0, |h| {
                    let behind = h - p.along;
                    if behind < 0.0 {
                        0.25
                    } else {
                        0.25 + 0.75 * (-behind * 3.0).exp()
                    }
                });
                c = mix(c, LINE, p.line * lit);
                if let Some(h) = head {
                    let near = ((p.along - h) * 40.0).abs();
                    let glow = (-(p.away * p.away) / 10.0 - near * near / 3.0).exp();
                    c = mix(c, LINE, glow * 0.7);
                    c = mix(c, SPARK, glow * p.line);
                }
                (c.0 as u32) << 16 | (c.1 as u32) << 8 | c.2 as u32
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: usize = 190;
    const H: usize = 72;

    fn green(c: u32) -> u32 {
        c >> 8 & 0xff
    }
    /// The column of the brightest pixel.
    fn spark(frame: &[u32]) -> usize {
        let best = (0..frame.len()).max_by_key(|i| frame[*i] >> 16 & 0xff);
        best.unwrap() % W
    }

    #[test]
    fn the_tray_icon_changes_with_the_state_and_only_where_it_should() {
        let plain: Vec<u8> = [29, 52, 97, 255].repeat(32 * 32);
        let at = |rgba: &[u8], x: usize, y: usize| rgba[(y * 32 + x) * 4..][..4].to_vec();
        let mut dot = plain.clone();
        mark(&mut dot, 32, TrayState::Watching);
        assert_eq!(dot, plain);
        mark(&mut dot, 32, TrayState::Alert);
        assert_eq!(at(&dot, 24, 24), [255, 176, 0, 255]);
        assert_eq!(at(&dot, 4, 4), [29, 52, 97, 255]);
        let mut grey = plain;
        grey[3] = 0;
        mark(&mut grey, 32, TrayState::NotWatching);
        let p = at(&grey, 16, 16);
        assert!(p[0] == p[1] && p[1] == p[2] && p[3] == 255, "{p:?}");
        assert_eq!(grey[3], 0, "what was see-through stays so");
    }
    #[test]
    fn at_rest_it_is_the_icon_on_a_band() {
        let f = Logo::new(W, H).frame(None);
        assert_eq!(f.len(), W * H);
        assert_eq!(f[0], 0x0d1830, "corner");
        assert_eq!(f[10 * W + W / 2], 0x1d3461, "inside the shield");
        assert!(green(f[35 * W + 2]) > 220, "the line reaches the side");
    }
    #[test]
    fn the_spark_crosses_from_left_to_right() {
        let logo = Logo::new(W, H);
        let at: Vec<usize> = [0.1, 0.3, 0.5, 0.65]
            .map(|b| spark(&logo.frame(Some(b))))
            .to_vec();
        assert!(at.windows(2).all(|w| w[0] < w[1]), "{at:?}");
        assert!(at[0] < W / 4 && at[3] > W * 3 / 4, "{at:?}");
    }
    #[test]
    fn the_shield_lights_up_when_a_spike_goes_by() {
        let logo = Logo::new(W, H);
        let top = 6 * W + W / 2;
        let calm = logo.frame(Some(0.05))[top];
        let struck = logo.frame(Some(logo.spikes.0 * CROSSING + 0.001))[top];
        assert!(green(struck) > green(calm) + 30, "{calm:x} {struck:x}");
    }
}
