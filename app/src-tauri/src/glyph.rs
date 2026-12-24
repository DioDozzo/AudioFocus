// The symbol of an app in one colour, made from its own icon, on Windows: the same way as app_glyph.m on
// macOS. What stands out from the icon's background is opaque, the rest is clear.

/// The side of the icon we start from, in pixels, and the one of the symbol.
pub const SIDE: usize = 256;
const OUT: usize = 64;
const FARTHEST: usize = 442; // the distance from black to white

/// The first and last opaque pixel of a row: the sides of the icon's shape. None if it has none.
fn sides(row: &[u8]) -> Option<(usize, usize)> {
    let opaque = |x: &usize| row[x * 4 + 3] >= 250;
    let (left, right) = ((0..SIDE).find(opaque)?, (0..SIDE).rev().find(opaque)?);
    (right - left > SIDE / 4).then_some((left, right))
}

/// `icon`: SIDE × SIDE pixels, red green blue alpha, already multiplied by the alpha. A square PNG,
/// white on clear, or None if there is nothing in the icon.
pub fn png(icon: &[u8]) -> Option<Vec<u8>> {
    assert_eq!(icon.len(), SIDE * SIDE * 4);
    let shape = fit(&alphas(icon))?;
    let pixels: Vec<u8> = shape.iter().flat_map(|&alpha| [255, 255, 255, (alpha.clamp(0.0, 1.0) * 255.0).round() as u8]).collect();
    let mut file = Vec::new();
    let mut encoder = png::Encoder::new(&mut file, OUT as u32, OUT as u32);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.write_header().ok()?.write_image_data(&pixels).ok()?;
    Some(file)
}

/// Whether the icon is a full square of one colour with a drawing on it, as Windows makes those of the Store.
fn on_square(icon: &[u8]) -> bool {
    const IN: usize = 4;
    let pixel = |x: usize, y: usize| &icon[(y * SIDE + x) * 4..][..4];
    let first = pixel(IN, IN);
    let same = |p: &[u8]| p.iter().zip(first).all(|(a, b)| a.abs_diff(*b) <= 3);
    let far = SIDE - 1 - IN;
    first[3] == 255 && (IN..=far).all(|i| [pixel(i, IN), pixel(i, far), pixel(IN, i), pixel(far, i)].into_iter().all(same))
}

/// How opaque each pixel of the symbol is, 0...1.
fn alphas(icon: &[u8]) -> Vec<f64> {
    // How far each pixel is from the background: the colour near both sides of its row, because many
    // backgrounds fade from top to bottom. Not the very edge: icons have a thin light line there.
    const EDGE: usize = SIDE / 24;
    const SAMPLE: usize = SIDE / 12;
    let row = |y: usize| &icon[y * SIDE * 4..(y + 1) * SIDE * 4];
    let mut distance = vec![0.0f64; SIDE * SIDE];
    let mut count = [0usize; FARTHEST + 1];
    let mut total = 0usize;
    let mut with_sides = (0..SIDE).filter(|&y| sides(row(y)).is_some());
    let top = with_sides.next();
    let bottom = with_sides.next_back();
    if let (Some(top), Some(bottom)) = (top, bottom) {
        for y in top + EDGE..(bottom + 1).saturating_sub(EDGE) {
            let row = row(y);
            let Some((left, right)) = sides(row) else { continue };
            let color = |x: usize, c: usize| f64::from(row[x * 4 + c]);
            let background: [f64; 3] = std::array::from_fn(|c| {
                (EDGE..SAMPLE).map(|d| color(left + d, c) + color(right - d, c)).sum::<f64>() / (2 * (SAMPLE - EDGE)) as f64
            });
            for x in left + EDGE..=right - EDGE {
                if row[x * 4 + 3] < 128 {
                    continue; // a hole in an icon that is only a shape
                }
                let far = (0..3).map(|c| (color(x, c) - background[c]).powi(2)).sum::<f64>().sqrt();
                distance[y * SIDE + x] = far;
                count[(far as usize).min(FARTHEST)] += 1;
                total += 1;
            }
        }
    }
    let on_square = on_square(icon);
    // Opaque from the distance that only the most different 4% reach: the symbol, whatever its colour. The drawing
    // on a square may be tiny: there, half of what differs from the square
    let strongest = if on_square { count[20..].iter().sum::<usize>() as f64 * 0.5 } else { total as f64 * 0.04 };
    let mut strong = FARTHEST;
    let mut seen = 0;
    while strong > 40 {
        seen += count[strong];
        if seen as f64 > strongest {
            break;
        }
        strong -= 1;
    }
    let symbol: Vec<f64> = distance.iter().map(|far| ((far / strong as f64 - 0.3) / 0.5).clamp(0.0, 1.0)).collect();
    let part = if total > 0 { symbol.iter().sum::<f64>() / total as f64 } else { 0.0 };
    if on_square && (0.001..=0.6).contains(&part) {
        // It may be a whole drawing, not a shape of one colour: a white triangle on a dark disc
        let shades = shades(icon, |i| symbol[i] >= 0.5);
        return symbol.iter().zip(shades).map(|(symbol, shade)| symbol * shade).collect();
    }
    if (0.03..=0.6).contains(&part) {
        return symbol;
    }
    // No symbol on a plain background: many icons of Windows are only a shape, others are a photo. The whole
    // icon in shades of one colour: a dark icon isn't lost, and what is light in it still stands out.
    let shades = shades(icon, |i| icon[i * 4 + 3] >= 128);
    icon.chunks_exact(4).zip(shades).map(|(p, shade)| f64::from(p[3]) / 255.0 * shade).collect()
}

/// The icon in shades of one colour, from the darkest part of its drawing to the lightest.
fn shades(icon: &[u8], drawn: impl Fn(usize) -> bool) -> Vec<f64> {
    const FAINTEST: f64 = 0.3;
    let light = |p: &[u8]| (0.3 * f64::from(p[0]) + 0.59 * f64::from(p[1]) + 0.11 * f64::from(p[2])) / f64::from(p[3]).max(1.0);
    let mut lights: Vec<f64> = icon.chunks_exact(4).enumerate().filter(|(i, _)| drawn(*i)).map(|(_, p)| light(p)).collect();
    lights.sort_by(f64::total_cmp);
    let edge = lights.len() / 20;
    let (Some(&darkest), Some(&lightest)) = (lights.get(edge), lights.iter().nth_back(edge)) else { return vec![1.0; SIDE * SIDE] };
    if lightest - darkest < 0.1 {
        return vec![1.0; SIDE * SIDE]; // all of one colour
    }
    let shade = |light: f64| FAINTEST + (1.0 - FAINTEST) * ((light - darkest) / (lightest - darkest)).clamp(0.0, 1.0);
    icon.chunks_exact(4).map(|p| shade(light(p))).collect()
}

/// Every symbol as large as the others: what is in it fills the square. None if it's empty.
fn fit(alpha: &[f64]) -> Option<Vec<f64>> {
    let seen: Vec<(usize, usize)> =
        (0..SIDE * SIDE).filter(|&i| alpha[i] > 60.0 / 255.0).map(|i| (i % SIDE, i / SIDE)).collect();
    let (x0, x1) = (seen.iter().map(|p| p.0).min()?, seen.iter().map(|p| p.0).max()?);
    let (y0, y1) = (seen.iter().map(|p| p.1).min()?, seen.iter().map(|p| p.1).max()?);
    let (w, h) = ((x1 - x0 + 1) as f64, (y1 - y0 + 1) as f64);
    let step = w.max(h) / OUT as f64; // pixels of the icon in one of the symbol
    let (left, top) = (x0 as f64 - (w.max(h) - w) / 2.0, y0 as f64 - (w.max(h) - h) / 2.0);
    let at = |x: f64, y: f64| {
        let inside = x >= x0 as f64 && y >= y0 as f64 && x <= x1 as f64 && y <= y1 as f64;
        if inside { alpha[y as usize * SIDE + x as usize] } else { 0.0 }
    };
    // Between four pixels, so that a small icon doesn't come out in squares
    let smooth = |x: f64, y: f64| {
        let (x, y) = (x - 0.5, y - 0.5);
        let (fx, fy) = (x - x.floor(), y - y.floor());
        let (x, y) = (x.floor(), y.floor());
        (at(x, y) * (1.0 - fx) + at(x + 1.0, y) * fx) * (1.0 - fy) + (at(x, y + 1.0) * (1.0 - fx) + at(x + 1.0, y + 1.0) * fx) * fy
    };
    const SAMPLES: usize = 4;
    let mut out = Vec::with_capacity(OUT * OUT);
    for y in 0..OUT {
        for x in 0..OUT {
            let mut sum = 0.0;
            for i in 0..SAMPLES * SAMPLES {
                let inside = |n: usize| (n as f64 + 0.5) / SAMPLES as f64;
                sum += smooth(left + (x as f64 + inside(i % SAMPLES)) * step, top + (y as f64 + inside(i / SAMPLES)) * step);
            }
            out.push(sum / (SAMPLES * SAMPLES) as f64);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An icon where `color` says what is at x, y.
    fn icon(color: impl Fn(usize, usize) -> [u8; 4]) -> Vec<u8> {
        (0..SIDE * SIDE).flat_map(|i| color(i % SIDE, i / SIDE)).collect()
    }

    fn symbol(icon: &[u8]) -> Vec<f64> {
        fit(&alphas(icon)).unwrap()
    }

    #[test]
    fn the_symbol_stands_out_from_its_background() {
        let bar = |x: usize, y: usize| (100..156).contains(&x) && (60..196).contains(&y);
        let white_on_green = symbol(&icon(|x, y| if bar(x, y) { [255, 255, 255, 255] } else { [30, 200, 90, 255] }));
        assert!(white_on_green[32 * OUT + 32] > 0.95, "the bar");
        assert!(white_on_green[32 * OUT + 2] < 0.05, "the background");
        assert!(white_on_green[32] > 0.5, "it fills the square");
        let black_on_green = symbol(&icon(|x, y| if bar(x, y) { [0, 0, 0, 255] } else { [30, 200, 90, 255] }));
        assert!(black_on_green[32 * OUT + 32] > 0.95, "whatever its colour");
    }

    #[test]
    fn a_dark_shape_without_a_background_is_seen() {
        let dark = symbol(&icon(|x, y| if (100..150).contains(&x) && (90..170).contains(&y) { [20, 20, 20, 255] } else { [0; 4] }));
        assert!(dark[32 * OUT + 32] > 0.8, "{}", dark[32 * OUT + 32]);
        // Two legs with a hole between them: the hole isn't the symbol
        let legs = symbol(&icon(|x, y| if (40..100).contains(&x) || (150..210).contains(&x) || y < 60 { [20, 20, 20, 255] } else { [0; 4] }));
        assert!(legs[50 * OUT + 32] < 0.05 && legs[50 * OUT + 12] > 0.8);
    }

    #[test]
    fn a_light_drawing_on_a_dark_disc_stands_out() {
        // As the Media Player of Windows: a ring in color, a dark disc and a white triangle
        let disc = symbol(&icon(|x, y| {
            let from_middle = (x as f64 - 127.5).hypot(y as f64 - 127.5);
            let triangle = (96..186).contains(&x) && y.abs_diff(128) * 3 < (186 - x) * 2;
            match from_middle {
                _ if triangle => [240, 240, 240, 255],
                d if d < 106.0 => [30, 30, 30, 255],
                d if d < 127.0 => [150, 80, 140, 255],
                _ => [0; 4],
            }
        }));
        let (triangle, dark) = (disc[32 * OUT + 30], disc[52 * OUT + 32]);
        assert!(triangle > 0.9 && (0.2..0.45).contains(&dark), "triangle {triangle}, disc {dark}");
    }

    #[test]
    fn an_app_of_the_store_shows_its_drawing_and_not_its_square() {
        // Windows puts the icon, small, on a square of one colour. The Media Player: a dark disc with a triangle
        let on_square = |radius: f64| {
            symbol(&icon(|x, y| {
                let (dx, dy) = (x as f64 - 127.5, y as f64 - 127.5);
                let triangle = dx > -radius * 0.3 && dy.abs() * 3.0 < (radius * 0.5 - dx) * 2.0;
                match dx.hypot(dy) {
                    d if d > radius => [41, 170, 204, 255],
                    _ if triangle => [240, 240, 240, 255],
                    d if d > radius * 0.85 => [230, 131, 103, 255],
                    _ => [50, 50, 50, 255],
                }
            }))
        };
        for radius in [32.0, 15.0] {
            let disc = on_square(radius);
            let (triangle, dark, corner) = (disc[32 * OUT + 30], disc[49 * OUT + 32], disc[2 * OUT + 2]);
            assert!(triangle > 0.9 && (0.2..0.45).contains(&dark) && corner < 0.05, "{radius}: triangle {triangle}, disc {dark}, corner {corner}");
        }
        let one_colour = symbol(&icon(|x, y| if x.abs_diff(128) < 12 && y.abs_diff(128) < 12 { [255; 4] } else { [30, 215, 96, 255] }));
        assert!(one_colour[32 * OUT + 32] > 0.95);
    }

    #[test]
    fn an_empty_icon_has_no_symbol() {
        assert!(png(&icon(|_, _| [0; 4])).is_none());
        assert!(png(&icon(|x, _| if x < 128 { [255; 4] } else { [255, 0, 0, 255] })).is_some());
    }

    /// Makes the symbol of every icon of a folder (256 × 256 PNG files) to look at them:
    /// `ICONS=folder cargo test makes_the_symbols -- --ignored`
    #[test]
    #[ignore]
    fn makes_the_symbols_of_a_folder() {
        for file in std::fs::read_dir(std::env::var("ICONS").unwrap()).unwrap().flatten() {
            let path = file.path();
            if path.extension().is_none_or(|e| e != "png") || path.to_string_lossy().contains(".symbol") {
                continue;
            }
            let image = tauri::image::Image::from_path(&path).unwrap();
            let pixels: Vec<u8> = image.rgba().chunks_exact(4).flat_map(|p| {
                let by_alpha = |c: u8| (u16::from(c) * u16::from(p[3]) / 255) as u8;
                [by_alpha(p[0]), by_alpha(p[1]), by_alpha(p[2]), p[3]]
            }).collect();
            std::fs::write(path.with_extension("symbol.png"), png(&pixels).unwrap()).unwrap();
        }
    }
}
