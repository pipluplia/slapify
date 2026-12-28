//! Turns the SVG paths of iconpaths.rs into points the window can draw. Every icon is worked out once.
use super::iconpaths::ICONS;
use std::cell::RefCell;
use std::collections::HashMap;

/// one line of an icon, on the 24 x 24 grid
pub struct Part {
    pub points: Vec<[f32; 2]>,
    pub closed: bool,
    /// the ends and sharp corners, which get a round dot
    pub round: Vec<usize>,
    /// triangles that fill it (empty: only the line is drawn)
    pub inside: Vec<u32>,
}

/// Calls `draw` with the lines of an icon. Nothing happens for an unknown name.
pub fn with(name: &str, draw: impl FnOnce(&[Part])) {
    thread_local! { static DONE: RefCell<HashMap<&'static str, Vec<Part>>> = RefCell::new(HashMap::new()); }
    let Some((name, lines)) = ICONS.iter().find(|(n, _)| *n == name) else { return };
    DONE.with_borrow_mut(|done| draw(done.entry(name).or_insert_with(|| lines.iter().flat_map(|l| parts(l)).collect())));
}

fn parts(path: &str) -> Vec<Part> {
    let (fill, path) = match path.strip_prefix('+') {
        Some(p) => (true, p),
        None => (false, path),
    };
    flatten(path)
        .into_iter()
        .map(|(mut points, mut closed)| {
            // a line that comes back to its start is closed too, or the two ends would not join up
            if let (false, [first, .., last]) = (closed, &points[..]) {
                if points.len() > 3 && (first[0] - last[0]).hypot(first[1] - last[1]) < 0.02 {
                    points.pop();
                    closed = true;
                }
            }
            let round = corners(&points, closed);
            let inside = if fill { triangles(&points) } else { Vec::new() };
            Part { points, closed, round, inside }
        })
        .collect()
}

/// The numbers and letters of a path. Numbers may touch: "1.5.5-2" is 1.5, 0.5 and -2.
struct Reader<'a> {
    s: &'a [u8],
    i: usize,
}

impl Reader<'_> {
    fn skip(&mut self) {
        while self.i < self.s.len() && matches!(self.s[self.i], b' ' | b',' | b'\n') {
            self.i += 1;
        }
    }

    fn letter(&mut self) -> Option<u8> {
        self.skip();
        let c = *self.s.get(self.i)?;
        c.is_ascii_alphabetic().then(|| {
            self.i += 1;
            c
        })
    }

    fn number(&mut self) -> f32 {
        self.skip();
        let from = self.i;
        let mut dot = false;
        while let Some(&c) = self.s.get(self.i) {
            match c {
                b'-' if self.i == from => {}
                b'.' if !dot => dot = true,
                b'0'..=b'9' => {}
                _ => break,
            }
            self.i += 1;
        }
        std::str::from_utf8(&self.s[from..self.i]).ok().and_then(|n| n.parse().ok()).unwrap_or(0.0)
    }

    /// the two yes/no digits of an arc can be written without anything between them
    fn flag(&mut self) -> bool {
        self.skip();
        self.i += 1;
        self.s.get(self.i - 1) == Some(&b'1')
    }

    fn done(&mut self) -> bool {
        self.skip();
        self.i >= self.s.len()
    }
}

/// The lines of a path as points, and whether each one is closed.
fn flatten(path: &str) -> Vec<(Vec<[f32; 2]>, bool)> {
    let mut r = Reader { s: path.as_bytes(), i: 0 };
    let mut out: Vec<(Vec<[f32; 2]>, bool)> = Vec::new();
    let mut at = [0.0f32; 2];
    let mut cmd = b'M';
    // the second control point of the last curve, which "s" mirrors
    let mut control: Option<[f32; 2]> = None;
    while !r.done() {
        let before = r.i;
        if let Some(c) = r.letter() {
            cmd = c;
        } else if cmd.eq_ignore_ascii_case(&b'm') {
            // more points after a move are lines
            cmd = if cmd == b'm' { b'l' } else { b'L' };
        }
        let from = if cmd.is_ascii_lowercase() { at } else { [0.0; 2] };
        let mut last_control = None;
        let point = |r: &mut Reader| [from[0] + r.number(), from[1] + r.number()];
        match cmd.to_ascii_lowercase() {
            b'm' => {
                at = point(&mut r);
                out.push((vec![at], false));
                control = None;
                continue;
            }
            b'z' => {
                if let Some((p, closed)) = out.last_mut() {
                    *closed = true;
                    at = p[0];
                }
                control = None;
                continue;
            }
            _ => {}
        }
        // drawing goes on after a "z": a new line from there
        if out.last().map_or(true, |l| l.1) {
            out.push((vec![at], false));
        }
        let line = &mut out.last_mut().unwrap().0;
        match cmd.to_ascii_lowercase() {
            b'l' => {
                at = point(&mut r);
                line.push(at);
            }
            b'h' => {
                at[0] = from[0] + r.number();
                line.push(at);
            }
            b'v' => {
                at[1] = from[1] + r.number();
                line.push(at);
            }
            b'c' | b's' | b'q' => {
                let kind = cmd.to_ascii_lowercase();
                let a = if kind == b's' {
                    control.map_or(at, |c| [2.0 * at[0] - c[0], 2.0 * at[1] - c[1]])
                } else {
                    point(&mut r)
                };
                let b = if kind == b'q' { a } else { point(&mut r) };
                let end = point(&mut r);
                // a curve with one control point, written with two
                let (c1, c2) = if kind == b'q' {
                    let part = |p: [f32; 2]| [p[0] + (a[0] - p[0]) * 2.0 / 3.0, p[1] + (a[1] - p[1]) * 2.0 / 3.0];
                    (part(at), part(end))
                } else {
                    (a, b)
                };
                for i in 1..=10 {
                    let t = i as f32 / 10.0;
                    let u = 1.0 - t;
                    line.push([0, 1].map(|k| u * u * u * at[k] + 3.0 * u * u * t * c1[k] + 3.0 * u * t * t * c2[k] + t * t * t * end[k]));
                }
                at = end;
                last_control = Some(c2);
            }
            b'a' => {
                let (rx, ry, turn) = (r.number(), r.number(), r.number());
                let (large, sweep) = (r.flag(), r.flag());
                let end = point(&mut r);
                arc(line, at, end, [rx, ry], turn, large, sweep);
                at = end;
            }
            _ => {}
        }
        control = last_control;
        if r.i == before {
            break; // nothing readable is left
        }
    }
    for (p, closed) in &mut out {
        let near = |a: &[f32; 2], b: &[f32; 2]| (a[0] - b[0]).abs() + (a[1] - b[1]).abs() < 0.03;
        p.dedup_by(|a, b| near(a, b));
        while *closed && p.len() > 1 && near(&p[0], &p[p.len() - 1]) {
            p.pop();
        }
    }
    out
}

/// Part of an ellipse from one point to another, the way SVG describes it.
fn arc(line: &mut Vec<[f32; 2]>, a: [f32; 2], b: [f32; 2], r: [f32; 2], turn: f32, large: bool, sweep: bool) {
    let (sin, cos) = turn.to_radians().sin_cos();
    let (dx, dy) = ((a[0] - b[0]) / 2.0, (a[1] - b[1]) / 2.0);
    let (x, y) = (cos * dx + sin * dy, cos * dy - sin * dx);
    if r[0] == 0.0 || r[1] == 0.0 || (x == 0.0 && y == 0.0) {
        line.push(b);
        return;
    }
    // too small to reach both points: made just large enough
    let reach = (x * x / (r[0] * r[0]) + y * y / (r[1] * r[1])).sqrt().max(1.0);
    let (rx, ry) = (r[0].abs() * reach, r[1].abs() * reach);
    let below = rx * rx * y * y + ry * ry * x * x;
    let f = ((rx * rx * ry * ry - below) / below).max(0.0).sqrt() * if large == sweep { -1.0 } else { 1.0 };
    let (cx, cy) = (f * rx * y / ry, -f * ry * x / rx);
    let (mx, my) = (cos * cx - sin * cy + (a[0] + b[0]) / 2.0, sin * cx + cos * cy + (a[1] + b[1]) / 2.0);
    let from = ((y - cy) / ry).atan2((x - cx) / rx);
    let to = ((-y - cy) / ry).atan2((-x - cx) / rx);
    let full = std::f32::consts::TAU;
    let span = if sweep { (to - from).rem_euclid(full) } else { -(from - to).rem_euclid(full) };
    let steps = ((span.abs() / 0.2).ceil() as usize).max(3);
    for i in 1..steps {
        let (s, c) = (from + span * i as f32 / steps as f32).sin_cos();
        line.push([mx + cos * rx * c - sin * ry * s, my + sin * rx * c + cos * ry * s]);
    }
    line.push(b);
}

/// The ends of a line, and the points where it turns sharply.
fn corners(p: &[[f32; 2]], closed: bool) -> Vec<usize> {
    let n = p.len();
    (0..n)
        .filter(|&i| {
            if n < 3 || (!closed && (i == 0 || i == n - 1)) {
                return true;
            }
            let (a, b, c) = (p[(i + n - 1) % n], p[i], p[(i + 1) % n]);
            let (u, v) = ([b[0] - a[0], b[1] - a[1]], [c[0] - b[0], c[1] - b[1]]);
            let (cross, dot) = (u[0] * v[1] - u[1] * v[0], u[0] * v[0] + u[1] * v[1]);
            cross.atan2(dot).abs() > 0.6
        })
        .collect()
}

/// Cuts a shape into triangles, corner by corner. (The window itself can only fill shapes without dents.)
fn triangles(p: &[[f32; 2]]) -> Vec<u32> {
    let area = |a: [f32; 2], b: [f32; 2], c: [f32; 2]| (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
    let whole: f32 = (0..p.len()).map(|i| (p[i], p[(i + 1) % p.len()])).map(|(a, b)| a[0] * b[1] - b[0] * a[1]).sum();
    let way = whole.signum();
    let mut left: Vec<usize> = (0..p.len()).collect();
    let mut out = Vec::new();
    while left.len() > 2 {
        let n = left.len();
        let ear = (0..n).find(|&i| {
            let [a, b, c] = [left[(i + n - 1) % n], left[i], left[(i + 1) % n]];
            let (pa, pb, pc) = (p[a], p[b], p[c]);
            area(pa, pb, pc) * way > 0.0
                && !left.iter().any(|&q| {
                    q != a && q != b && q != c && area(pa, pb, p[q]) * way > 0.0 && area(pb, pc, p[q]) * way > 0.0 && area(pc, pa, p[q]) * way > 0.0
                })
        });
        // (only points in one straight line are left when there is none)
        let i = ear.unwrap_or(0);
        if ear.is_some() {
            out.extend([left[(i + n - 1) % n], left[i], left[(i + 1) % n]].map(|k| k as u32));
        }
        left.remove(i);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_has_a_shape() {
        for name in crate::ui::ICON_NAMES {
            assert!(ICONS.iter().any(|(n, _)| *n == name), "{name} is missing");
        }
        for (name, _) in ICONS {
            let mut seen = 0;
            with(name, |parts| {
                seen = parts.len();
                for p in parts {
                    assert!(!p.points.is_empty());
                    assert!(p.points.iter().flatten().all(|v| (0.5..=23.5).contains(v)), "{name} leaves its square");
                }
            });
            assert!(seen > 0, "{name} is empty");
        }
    }

    #[test]
    fn reads_paths() {
        assert_eq!(flatten("M1 2h3v-1.5.5l1-1z m5 5 1 1"), vec![(vec![[1.0, 2.0], [4.0, 2.0], [4.0, 0.5], [4.0, 1.0], [5.0, 0.0]], true), (vec![[6.0, 7.0], [7.0, 8.0]], false)]);
        // half a circle around 12, 12
        let half = &flatten("M2 12a10 10 0 0120 0")[0].0;
        assert!(half.iter().all(|p| ((p[0] - 12.0).hypot(p[1] - 12.0) - 10.0).abs() < 0.01 && p[1] <= 12.01));
        assert_eq!(half.last(), Some(&[22.0, 12.0]));
        // the heart ends where it began, without saying so
        with("like", |heart| assert!(heart[0].closed));
        // a point stays a point
        assert_eq!(flatten("M12 8h.01")[0].0.len(), 1);
    }

    #[test]
    fn fills_the_whole_shape() {
        // an arrow head with a dent: 4 corners, area 12
        let p = [[0.0, 0.0], [6.0, 3.0], [0.0, 6.0], [2.0, 3.0]];
        let t = triangles(&p);
        let sum: f32 = t.chunks(3).map(|t| [p[t[0] as usize], p[t[1] as usize], p[t[2] as usize]]).map(|[a, b, c]| ((b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])).abs() / 2.0).sum();
        assert_eq!((t.len(), sum), (6, 12.0));
    }
}
