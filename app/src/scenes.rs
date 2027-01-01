//! The built-in moving wallpapers, drawn on the processor. Only the parts that changed are
//! redrawn, which costs less than keeping a graphics driver loaded for them.
use std::sync::atomic::{AtomicBool, Ordering};
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Gdi::*;

/// Set when Windows has wiped the window and all of it must be drawn again.
pub static REDRAW: AtomicBool = AtomicBool::new(false);

type Color = [f32; 3]; // red, green, blue, 0..255

/// What a theme changes about the scenes.
pub struct Palette {
    /// Behind the waves, top and bottom, and the four waves from back to front.
    pub sky: [u32; 2],
    pub waves: [u32; 4],
    /// Behind stars and northern lights, and the colours of the lights.
    pub night: [u32; 2],
    pub glow: [u32; 3],
    /// How much of the glow the stars take on.
    pub tint: f32,
}

/// The colours the scenes were made with.
pub static USUAL: Palette = Palette { sky: [0x0a0c20, 0x1c1640], waves: [0x5c3496, 0xaa408a, 0xd65c5c, 0x264a98], night: [0x000004, 0x0b0b22], glow: [0x1fd6a0, 0x2aa8d8, 0x7b5cd6], tint: 0.0 };

fn color(rgb: u32) -> Color {
    [(rgb >> 16 & 255) as f32, (rgb >> 8 & 255) as f32, (rgb & 255) as f32]
}

fn mix(a: Color, b: Color, t: f32) -> Color {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
}

/// A fixed fine pattern that hides the steps in dark gradients.
const PATTERN: [[f32; 8]; 8] = {
    let mut p = [[0.0; 8]; 8];
    let mut y = 0;
    while y < 8 {
        let mut x = 0;
        while x < 8 {
            let (a, b) = (x ^ y, y);
            let v = (a & 1) << 5 | (b & 1) << 4 | (a >> 1 & 1) << 3 | (b >> 1 & 1) << 2 | (a >> 2 & 1) << 1 | (b >> 2 & 1);
            p[y][x] = (v as f32 + 0.5) / 64.0;
            x += 1;
        }
        y += 1;
    }
    p
};

fn pack(c: Color, x: i32, y: i32) -> u32 {
    let d = PATTERN[y as usize & 7][x as usize & 7];
    ((c[0] + d) as u32) << 16 | ((c[1] + d) as u32) << 8 | (c[2] + d) as u32
}

#[derive(Clone, Copy)]
struct Area {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
}

/// Where finished pixels go.
enum Output {
    Window(HWND, HDC),
    Memory(Vec<u32>, i32),
}

impl Output {
    fn begin(&mut self) {
        if let Output::Window(hwnd, dc) = self {
            *dc = unsafe { GetDC(Some(*hwnd)) };
        }
    }

    fn end(&mut self) {
        if let Output::Window(hwnd, dc) = self {
            unsafe { ReleaseDC(Some(*hwnd), *dc) };
        }
    }

    /// Limits drawing to these areas, so that many small changes can share one big copy.
    fn limit(&mut self, areas: &[Area]) {
        if let Output::Window(_, dc) = self {
            let mut data = vec![0i32; 8 + areas.len() * 4];
            // Header: its size, 1 = rectangles, how many, their size in bytes, and no bounds.
            data[..4].copy_from_slice(&[32, 1, areas.len() as i32, areas.len() as i32 * 16]);
            (data[4], data[5], data[6], data[7]) = (0, 0, i16::MAX as i32, i16::MAX as i32);
            for (a, r) in areas.iter().zip(data[8..].chunks_exact_mut(4)) {
                r.copy_from_slice(&[a.x, a.y, a.x + a.w, a.y + a.h]);
            }
            unsafe {
                let region = ExtCreateRegion(None, data.len() as u32 * 4, data.as_ptr().cast());
                SelectClipRgn(*dc, Some(region));
                let _ = DeleteObject(region.into());
            }
        }
    }

    fn put(&mut self, a: Area, pixels: &[u32]) {
        debug_assert!(pixels.len() >= (a.w * a.h) as usize);
        match self {
            Output::Window(_, dc) => {
                let info = BITMAPINFO {
                    bmiHeader: BITMAPINFOHEADER {
                        biSize: size_of::<BITMAPINFOHEADER>() as u32,
                        biWidth: a.w,
                        biHeight: -a.h,
                        biPlanes: 1,
                        biBitCount: 32,
                        ..Default::default()
                    },
                    ..Default::default()
                };
                unsafe {
                    SetDIBitsToDevice(*dc, a.x, a.y, a.w as u32, a.h as u32, 0, 0, 0, a.h as u32, pixels.as_ptr().cast(), &info, DIB_RGB_COLORS);
                }
            }
            Output::Memory(all, width) => {
                for row in 0..a.h {
                    let to = ((a.y + row) * *width + a.x) as usize;
                    let from = (row * a.w) as usize;
                    all[to..to + a.w as usize].copy_from_slice(&pixels[from..from + a.w as usize]);
                }
            }
        }
    }
}

pub struct Scene {
    output: Output,
    w: i32,
    h: i32,
    time: f32,
    fresh: bool,
    pixels: Vec<u32>,
    kind: Kind,
}

/// A single picture, for choosing a wallpaper.
pub fn still(choice: u32, w: i32, h: i32, palette: &'static Palette) -> Vec<u32> {
    let mut scene = Scene::with(Output::Memory(vec![0; (w * h) as usize], w), choice, w, h, palette);
    scene.frame(9.0);
    match scene.output {
        Output::Memory(pixels, _) => pixels,
        Output::Window(..) => Vec::new(),
    }
}

enum Kind {
    Waves(Waves),
    Aurora(Box<Aurora>),
    Stars(Stars),
}

impl Scene {
    pub fn new(hwnd: HWND, choice: u32, w: i32, h: i32, palette: &'static Palette) -> Scene {
        Scene::with(Output::Window(hwnd, HDC::default()), choice, w, h, palette)
    }

    fn with(output: Output, choice: u32, w: i32, h: i32, palette: &'static Palette) -> Scene {
        let kind = match choice {
            1 => Kind::Waves(Waves::new(w, palette)),
            2 => Kind::Aurora(Box::new(Aurora::new(w, h, palette))),
            _ => Kind::Stars(Stars::new(palette)),
        };
        Scene { output, w, h, time: 0.0, fresh: true, pixels: Vec::new(), kind }
    }

    /// Takes other colours and goes on from the same moment.
    pub fn recolour(&mut self, palette: &'static Palette) {
        match &mut self.kind {
            Kind::Waves(s) => s.palette = palette,
            Kind::Aurora(s) => s.palette = palette,
            Kind::Stars(s) => *s = Stars::new(palette),
        }
        self.fresh = true;
    }

    /// Milliseconds between frames. Aurora drifts so slowly that fewer are enough.
    pub fn interval(&self) -> u32 {
        if matches!(self.kind, Kind::Aurora(_)) { 66 } else { 33 }
    }

    pub fn frame(&mut self, seconds: f32) {
        self.time += seconds;
        let asked = matches!(self.output, Output::Window(..)) && REDRAW.swap(false, Ordering::Relaxed);
        let all = std::mem::take(&mut self.fresh) | asked;
        self.output.begin();
        let (w, h, t) = (self.w, self.h, self.time);
        match &mut self.kind {
            Kind::Waves(s) => s.frame(&mut self.output, &mut self.pixels, w, h, t, all),
            Kind::Aurora(s) => s.frame(&mut self.output, &mut self.pixels, w, h, t, all),
            Kind::Stars(s) => s.frame(&mut self.output, &mut self.pixels, w, h, t, all),
        }
        self.output.end();
    }
}

/// Height of a moving curve, as a part of the screen height.
fn curve(u: f32, base: f32, height: f32, frequency: f32, phase: f32) -> f32 {
    base + height * (u * frequency + phase).sin() + height * 0.35 * (u * frequency * 2.3 - phase * 1.4).sin()
}

const STRIP: i32 = 64;

/// Redraws scattered areas. `fill` paints one area into a strip as wide as the screen.
fn patch(out: &mut Output, pixels: &mut Vec<u32>, w: i32, h: i32, areas: &[Area], mut fill: impl FnMut(&mut [u32], i32, Area)) {
    // Cut areas where they cross from one strip into the next.
    let mut parts: Vec<Area> = Vec::with_capacity(areas.len() * 2);
    for a in areas.iter().filter(|a| a.w > 0 && a.h > 0) {
        let (mut y, end) = (a.y, a.y + a.h);
        while y < end {
            let stop = ((y / STRIP + 1) * STRIP).min(end);
            parts.push(Area { y, h: stop - y, ..*a });
            y = stop;
        }
    }
    if parts.is_empty() {
        return;
    }
    parts.sort_unstable_by_key(|a| (a.y / STRIP, a.y, a.x));
    out.limit(&parts);
    pixels.resize((w * STRIP) as usize, 0);
    for group in parts.chunk_by(|a, b| a.y / STRIP == b.y / STRIP) {
        let top = group[0].y / STRIP * STRIP;
        for a in group {
            fill(pixels, top, *a);
        }
        match out {
            Output::Window(..) => out.put(Area { x: 0, y: top, w, h: STRIP.min(h - top) }, pixels),
            Output::Memory(all, width) => {
                for a in group {
                    for y in a.y..a.y + a.h {
                        let (to, from) = ((y * *width + a.x) as usize, ((y - top) * w + a.x) as usize);
                        all[to..to + a.w as usize].copy_from_slice(&pixels[from..from + a.w as usize]);
                    }
                }
            }
        }
    }
}

/// The whole screen in strips, so no screen-sized buffer is ever needed.
fn strips(w: i32, h: i32) -> impl Iterator<Item = Area> {
    (0..h).step_by(STRIP as usize).map(move |y| Area { x: 0, y, w, h: STRIP.min(h - y) })
}

// ---------- waves ----------

struct Waves {
    /// Height of each curve in every column, as last drawn.
    drawn: [Vec<f32>; 4],
    now: [Vec<f32>; 4],
    palette: &'static Palette,
}

/// How solid each wave is.
const SOLID: [f32; 4] = [0.9, 0.9, 0.9, 0.95];
const PIECE: usize = 64;

impl Waves {
    fn new(w: i32, palette: &'static Palette) -> Waves {
        let empty = || std::array::from_fn(|_| vec![0.0; w as usize]);
        Waves { drawn: empty(), now: empty(), palette }
    }

    /// `top` is the first row of the strip in `pixels`.
    fn fill(&self, pixels: &mut [u32], top: i32, a: Area, w: i32, h: i32) {
        let colors: [(Color, f32); 4] = std::array::from_fn(|k| (color(self.palette.waves[k]), SOLID[k]));
        let sky = self.palette.sky.map(color);
        for y in a.y..a.y + a.h {
            let back = mix(sky[0], sky[1], (y as f32 + 0.5) / h as f32);
            let from = ((y - top) * w + a.x) as usize;
            for (x, p) in (a.x..).zip(&mut pixels[from..from + a.w as usize]) {
                let mut c = back;
                for (k, (wave, strength)) in colors.iter().enumerate() {
                    // How much of this pixel is under the curve.
                    let under = (y as f32 + 1.0 - self.now[k][x as usize]).clamp(0.0, 1.0);
                    if under > 0.0 {
                        c = mix(c, *wave, strength * under);
                    }
                }
                *p = pack(c, x, y);
            }
        }
    }

    fn frame(&mut self, out: &mut Output, pixels: &mut Vec<u32>, w: i32, h: i32, t: f32, all: bool) {
        let shape = [
            (0.46, 0.08, 3.4, t * 0.22),
            (0.59, 0.07, 4.3, 2.2 - t * 0.28),
            (0.71, 0.06, 3.8, 4.1 + t * 0.34),
            (0.83, 0.05, 5.0, 1.3 - t * 0.40),
        ];
        for (line, (base, height, frequency, phase)) in self.now.iter_mut().zip(shape) {
            for (x, y) in line.iter_mut().enumerate() {
                *y = curve((x as f32 + 0.5) / w as f32, base, height, frequency, phase) * h as f32;
            }
        }
        if all {
            let whole: Vec<Area> = strips(w, h).collect();
            patch(out, pixels, w, h, &whole, |p, top, a| self.fill(p, top, a, w, h));
            self.drawn.clone_from(&self.now);
            return;
        }
        // Away from the curves nothing changes, so only the thin bands they moved through are drawn.
        let mut changed = Vec::new();
        for k in 0..4 {
            for from in (0..w as usize).step_by(PIECE) {
                let to = (from + PIECE).min(w as usize);
                let (mut top, mut bottom) = (f32::MAX, f32::MIN);
                for (a, b) in self.drawn[k][from..to].iter().zip(&self.now[k][from..to]) {
                    top = top.min(*a).min(*b);
                    bottom = bottom.max(*a).max(*b);
                }
                let (y, end) = ((top.floor() as i32).clamp(0, h), (bottom.ceil() as i32 + 1).clamp(0, h));
                changed.push(Area { x: from as i32, y, w: (to - from) as i32, h: end - y });
            }
        }
        patch(out, pixels, w, h, &changed, |p, top, a| self.fill(p, top, a, w, h));
        std::mem::swap(&mut self.drawn, &mut self.now);
    }
}

// ---------- starfield ----------

struct Star {
    x: f32,
    y: f32,
    depth: f32,
    color: Color,
    /// Now: place, brightness, and the area it covers.
    at: f32,
    shine: f32,
    area: Area,
}

struct Stars {
    all: Vec<Star>,
    night: [Color; 2],
}

impl Stars {
    fn new(palette: &Palette) -> Stars {
        // A small fixed pseudo-random sequence keeps each star in its lane.
        let mut seed = 0x2545_f491u32;
        let mut random = move || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            (seed % 10_000) as f32 / 10_000.0
        };
        let star = |_| {
            let (x, y, depth) = (random(), random(), random());
            let which = (y * 977.0) as u32 % 5;
            let tint = match which {
                0 => 0xffe2c4,
                1 => 0xbfd4ff,
                _ => 0xeef1ff,
            };
            Star { x, y, depth, color: mix(color(tint), color(palette.glow[which as usize % 3]), palette.tint), at: 0.0, shine: 0.0, area: Area { x: 0, y: 0, w: 0, h: 0 } }
        };
        Stars { all: (0..260).map(star).collect(), night: palette.night.map(color) }
    }

    fn fill(&self, pixels: &mut [u32], top: i32, a: Area, w: i32, h: i32, near: &mut Vec<usize>) {
        near.clear();
        near.extend((0..self.all.len()).filter(|&i| {
            let b = self.all[i].area;
            b.x < a.x + a.w && a.x < b.x + b.w && b.y < a.y + a.h && a.y < b.y + b.h
        }));
        for y in a.y..a.y + a.h {
            let back = mix(self.night[0], self.night[1], (y as f32 + 0.5) / h as f32);
            let from = ((y - top) * w + a.x) as usize;
            for (x, p) in (a.x..).zip(&mut pixels[from..from + a.w as usize]) {
                let mut c = back;
                for &i in near.iter() {
                    let s = &self.all[i];
                    let (dx, dy) = (x as f32 + 0.5 - s.at, y as f32 + 0.5 - s.y * h as f32);
                    let far = (dx * dx + dy * dy).sqrt();
                    if s.depth > 0.93 && far < 9.0 {
                        c = mix(c, s.color, 0.30 * s.shine * (1.0 - far / 9.0));
                    }
                    let inside = (0.6 + s.depth * 1.6 + 0.5 - far).clamp(0.0, 1.0);
                    if inside > 0.0 {
                        c = mix(c, s.color, (0.25 + s.depth * 0.75) * s.shine * inside);
                    }
                }
                *p = pack(c, x, y);
            }
        }
    }

    fn frame(&mut self, out: &mut Output, pixels: &mut Vec<u32>, w: i32, h: i32, t: f32, all: bool) {
        let mut stale = Vec::with_capacity(self.all.len());
        for s in &mut self.all {
            let old = s.area;
            s.at = (s.x + t * (0.004 + s.depth * 0.018)).fract() * w as f32;
            s.shine = 0.75 + 0.25 * (t * 2.0 + s.x * 40.0).sin();
            let reach = if s.depth > 0.93 { 9.0 } else { 0.6 + s.depth * 1.6 + 0.5 };
            let edge = |v: f32, most: i32| (v as i32).clamp(0, most);
            let (left, right) = (edge((s.at - reach).floor(), w), edge((s.at + reach).ceil(), w));
            let (top, bottom) = (edge((s.y * h as f32 - reach).floor(), h), edge((s.y * h as f32 + reach).ceil(), h));
            s.area = Area { x: left, y: top, w: right - left, h: bottom - top };
            if old.w > 0 && (old.x - left).abs() < 24 {
                // Old and new place in one go, so a star never blinks.
                let (x, y) = (old.x.min(left), old.y.min(top));
                stale.push(Area { x, y, w: (old.x + old.w).max(right) - x, h: (old.y + old.h).max(bottom) - y });
            } else {
                stale.extend([old, s.area]);
            }
        }
        let areas: Vec<Area> = if all { strips(w, h).collect() } else { stale };
        let mut near = Vec::new();
        patch(out, pixels, w, h, &areas, |p, top, a| self.fill(p, top, a, w, h, &mut near));
    }
}

// ---------- aurora ----------

/// Worked out at a quarter of the size and enlarged smoothly: everything in it is soft.
const QUARTER: usize = 4;

struct Aurora {
    palette: &'static Palette,
    sw: usize,
    sh: usize,
    /// The small picture, one layer per colour.
    small: [Vec<f32>; 3],
    lines: Vec<f32>,
    /// The dark ground along the bottom never moves, so it is drawn sharp and only once.
    ground: Vec<f32>,
    lowest: i32,
    /// Two neighbouring rows of the small picture at full width.
    above: [Vec<f32>; 3],
    below: [Vec<f32>; 3],
    amount: Vec<f32>,
}

impl Aurora {
    fn new(w: i32, h: i32, palette: &'static Palette) -> Aurora {
        // One extra on each side, so the edges can be smoothed like the rest.
        let (sw, sh) = ((w as usize).div_ceil(QUARTER) + 3, (h as usize).div_ceil(QUARTER) + 2);
        let ground: Vec<f32> = (0..w).map(|x| curve((x as f32 + 0.5) / w as f32, 0.90, 0.035, 5.5, 1.0) * h as f32).collect();
        let lowest = (ground.iter().copied().fold(0.0, f32::max).ceil() as i32 + 1).min(h);
        Aurora {
            palette,
            sw,
            sh,
            small: std::array::from_fn(|_| vec![0.0; sw * sh]),
            lines: vec![0.0; sw],
            ground,
            lowest,
            above: std::array::from_fn(|_| vec![0.0; w as usize + 2 * QUARTER]),
            below: std::array::from_fn(|_| vec![0.0; w as usize + 2 * QUARTER]),
            amount: vec![0.0; sw],
        }
    }

    /// The sky from top to bottom, and the ground.
    fn behind(&self) -> ([Color; 2], Color) {
        if std::ptr::eq(self.palette, &USUAL) {
            return ([color(0x020611), color(0x0b1f2a)], color(0x03080c));
        }
        let night = self.palette.night.map(color);
        (night, mix(night[0], [0.0; 3], 0.5))
    }

    fn paint_small(&mut self, w: i32, h: i32, t: f32) {
        let (sw, sh) = (self.sw, self.sh);
        let q = QUARTER as f32;
        let (w, h) = (w as f32, h as f32);
        // Middle of a small pixel, on the real screen.
        let (back, _) = self.behind();
        let real = |i: usize| (i as f32 - 0.5) * q;
        for y in 0..sh {
            let back = mix(back[0], back[1], (real(y) / h).clamp(0.0, 1.0));
            for (layer, c) in self.small.iter_mut().zip(back) {
                layer[y * sw..(y + 1) * sw].fill(c);
            }
        }
        for ((x, y), light) in [(0.24, 0.40), (0.58, 0.52), (0.82, 0.38)].into_iter().zip(self.palette.glow) {
            let drift = (t * 0.07 + x * 9.0f32).sin() * 0.06;
            let (cx, cy, reach, light) = ((x + drift) * w, y * h, h * 0.42, color(light));
            for row in 0..sh {
                let dy = real(row) - cy;
                if dy.abs() >= reach {
                    continue;
                }
                for (x, s) in self.lines.iter_mut().enumerate() {
                    let dx = (x as f32 - 0.5) * q - cx;
                    *s = 0.22 * (1.0 - (dx * dx + dy * dy).sqrt() / reach).max(0.0);
                }
                for (layer, c) in self.small.iter_mut().zip(light) {
                    for (p, s) in layer[row * sw..(row + 1) * sw].iter_mut().zip(&self.lines) {
                        *p += (c - *p) * s;
                    }
                }
            }
        }
        for (i, light) in self.palette.glow.into_iter().enumerate() {
            let (k, light) = (i as f32, color(light));
            // Six faint curtains of one colour. Their cover is added up first and mixed in once.
            let curtains: [(Vec<f32>, f32, f32); 6] = std::array::from_fn(|l| {
                let l = l as f32;
                let (base, phase) = (0.34 + k * 0.11 + l * 0.022, t * (0.12 + k * 0.05) + k * 2.0 + l * 0.08);
                let line: Vec<f32> = (0..sw).map(|x| curve(real(x) / w, base, 0.09, 2.6 + k * 0.7, phase) * h / q + 1.0).collect();
                let (top, bottom) = line.iter().fold((f32::MAX, f32::MIN), |(a, b), y| (a.min(*y), b.max(*y)));
                (line, top, bottom)
            });
            for row in 0..sh {
                let below = row as f32 + 1.0;
                let whole = curtains.iter().filter(|c| below >= c.2 + 1.0).count() as f32;
                if whole == 0.0 && curtains.iter().all(|c| below <= c.1) {
                    continue;
                }
                self.amount.fill(whole);
                for (line, _, _) in curtains.iter().filter(|c| below > c.1 && below < c.2 + 1.0) {
                    for (a, y) in self.amount.iter_mut().zip(line) {
                        *a += (below - y).max(0.0).min(1.0);
                    }
                }
                // Very close to 1 - 0.965 to the power of the amount.
                self.amount.iter_mut().for_each(|a| *a *= 0.03553 - 0.0005995 * *a);
                for (layer, c) in self.small.iter_mut().zip(light) {
                    for (p, a) in layer[row * sw..(row + 1) * sw].iter_mut().zip(&self.amount) {
                        *p += (c - *p) * a;
                    }
                }
            }
        }
    }

    fn frame(&mut self, out: &mut Output, pixels: &mut Vec<u32>, w: i32, h: i32, t: f32, all: bool) {
        self.paint_small(w, h, t);
        let (_, ground) = self.behind();
        pixels.resize((w * STRIP) as usize, 0);
        let mut ready = None;
        for a in strips(w, if all { h } else { self.lowest }) {
            for row in 0..a.h {
                let y = a.y + row;
                let line = &mut pixels[(row * w) as usize..((row + 1) * w) as usize];
                let place = (y as f32 + 0.5) / QUARTER as f32 + 0.5;
                let (first, down) = (place as usize, place.fract());
                if ready != Some(first) {
                    if ready == Some(first.wrapping_sub(1)) {
                        std::mem::swap(&mut self.above, &mut self.below);
                    } else {
                        (0..3).for_each(|i| enlarge(&mut self.above[i], &self.small[i][first * self.sw..(first + 1) * self.sw]));
                    }
                    (0..3).for_each(|i| enlarge(&mut self.below[i], &self.small[i][(first + 1) * self.sw..(first + 2) * self.sw]));
                    ready = Some(first);
                }
                // The enlarged row starts half a small pixel early.
                let cut = QUARTER / 2..QUARTER / 2 + w as usize;
                let (r0, g0, b0) = (&self.above[0][cut.clone()], &self.above[1][cut.clone()], &self.above[2][cut.clone()]);
                let (r1, g1, b1) = (&self.below[0][cut.clone()], &self.below[1][cut.clone()], &self.below[2][cut]);
                blend(line, [r0, g0, b0], [r1, g1, b1], down, &PATTERN[y as usize & 7]);
                if y as f32 + 1.0 > self.lowest as f32 - 0.1 * h as f32 {
                    for (x, p) in line.iter_mut().enumerate() {
                        let under = (y as f32 + 1.0 - self.ground[x]).clamp(0.0, 1.0);
                        if under > 0.0 {
                            *p = pack(mix(mix([r0[x], g0[x], b0[x]], [r1[x], g1[x], b1[x]], down), ground, under), x as i32, y);
                        }
                    }
                }
            }
            out.put(a, pixels);
        }
    }
}

/// Stretches one row of the small picture to full width.
fn enlarge(wide: &mut [f32], small: &[f32]) {
    for (four, pair) in wide.chunks_exact_mut(QUARTER).zip(small.windows(2)) {
        let step = (pair[1] - pair[0]) * 0.25;
        four[0] = pair[0] + step * 0.5;
        four[1] = pair[0] + step * 1.5;
        four[2] = pair[0] + step * 2.5;
        four[3] = pair[0] + step * 3.5;
    }
}

/// Mixes two rows, adds the pattern, and packs the result. Written so the compiler can do
/// several pixels at once.
fn blend(line: &mut [u32], a: [&[f32]; 3], b: [&[f32]; 3], down: f32, pattern: &[f32; 8]) {
    let n = line.len();
    let ([r0, g0, b0], [r1, g1, b1]) = (a.map(|v| &v[..n]), b.map(|v| &v[..n]));
    let one = |from: f32, to: f32, d: f32| {
        // Always within 0..256: colours are mixes of colours, and the pattern is below 1.
        unsafe { (from + (to - from) * down + d).to_int_unchecked::<i32>() }
    };
    let whole = n / 8 * 8;
    for start in (0..whole).step_by(8) {
        let out = &mut line[start..start + 8];
        let (r0, g0, b0) = (&r0[start..start + 8], &g0[start..start + 8], &b0[start..start + 8]);
        let (r1, g1, b1) = (&r1[start..start + 8], &g1[start..start + 8], &b1[start..start + 8]);
        for i in 0..8 {
            let d = pattern[i];
            out[i] = (one(r0[i], r1[i], d) << 16 | one(g0[i], g1[i], d) << 8 | one(b0[i], b1[i], d)) as u32;
        }
    }
    for x in whole..n {
        let d = pattern[x & 7];
        line[x] = (one(r0[x], r1[x], d) << 16 | one(g0[x], g1[x], d) << 8 | one(b0[x], b1[x], d)) as u32;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: (i32, i32) = (1000, 563);

    fn scene(choice: u32, (w, h): (i32, i32)) -> Scene {
        Scene::with(Output::Memory(vec![0xff00ff; (w * h) as usize], w), choice, w, h, &USUAL)
    }

    fn picture(s: &Scene) -> &[u32] {
        match &s.output {
            Output::Memory(p, _) => p,
            _ => unreachable!(),
        }
    }

    /// Redrawing only the changes must look the same as drawing everything.
    #[test]
    fn partial_frames_match_whole_ones() {
        for choice in 1..=3 {
            let mut s = scene(choice, SIZE);
            for _ in 0..400 {
                s.frame(0.033);
            }
            let partial = picture(&s).to_vec();
            s.fresh = true;
            s.frame(0.0);
            let off = partial.iter().zip(picture(&s)).filter(|(a, b)| a != b).count();
            assert_eq!(off, 0, "scene {choice}");
            assert!(!partial.contains(&0xff00ff), "scene {choice} left a gap");
        }
    }

    /// New colours must reach every pixel, and not make the picture jump.
    #[test]
    fn new_colours_are_complete() {
        for theme in &crate::themes::THEMES {
            let Some(palette) = &theme.scene else { continue };
            for choice in 1..=3 {
                let mut s = scene(choice, (320, 180));
                s.frame(9.0);
                s.recolour(palette);
                s.frame(0.0);
                assert!(picture(&s) == still(choice, 320, 180, palette), "{} {choice}", theme.name);
            }
        }
    }

    #[test]
    fn odd_sizes_are_safe() {
        for size in [(1, 1), (7, 5), (1366, 768), (1081, 1923)] {
            for choice in 1..=3 {
                let mut s = scene(choice, size);
                (0..3).for_each(|_| s.frame(5.0));
            }
        }
    }

    /// Writes pictures and timings: cargo test --release -- --ignored --nocapture scene_pictures
    #[test]
    #[ignore]
    fn scene_pictures() {
        for choice in 1..=3 {
            let mut s = scene(choice, (1920, 1080));
            s.frame(9.0);
            let began = std::time::Instant::now();
            (0..60).for_each(|_| s.frame(0.033));
            println!("scene {choice}: {:.2} ms a frame", began.elapsed().as_secs_f32() * 1000.0 / 60.0);
            let mut out = b"BM".to_vec();
            for v in [54 + 1920 * 1080 * 4u32, 0, 54, 40, 1920, (-1080i32) as u32, 1 | (32 << 16), 0, 0, 0, 0, 0, 0] {
                out.extend(v.to_le_bytes());
            }
            out.extend(picture(&s).iter().flat_map(|p| p.to_le_bytes()));
            std::fs::write(std::env::temp_dir().join(format!("synorama-scene{choice}.bmp")), out).unwrap();
        }
    }
}
