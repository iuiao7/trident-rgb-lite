//! Generates `assets/app.ico` (16/32/48/256 32-bit BGRA DIB entries) and
//! `assets/app_icon_64.rgba` (raw 64x64 RGBA for egui viewport icon).

use std::fs::File;
use std::io::Write;
use std::path::Path;

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t.clamp(0.0, 1.0)
}

fn lerp_rgb(c1: [f32; 3], c2: [f32; 3], t: f32) -> [f32; 3] {
    [
        lerp(c1[0], c2[0], t),
        lerp(c1[1], c2[1], t),
        lerp(c1[2], c2[2], t),
    ]
}

fn spectrum(t: f32) -> [f32; 3] {
    let stops = [
        [255.0, 58.0, 108.0],  // Coral Red
        [255.0, 184.0, 48.0],  // Amber Gold
        [45.0, 240.0, 155.0],  // Mint Emerald
        [0.0, 200.0, 255.0],   // Cyan Blue
        [158.0, 92.0, 255.0],  // Electric Violet
    ];
    let scaled = t.clamp(0.0, 1.0) * (stops.len() - 1) as f32;
    let idx = (scaled.floor() as usize).min(stops.len() - 2);
    let frac = scaled - idx as f32;
    lerp_rgb(stops[idx], stops[idx + 1], frac)
}

fn sd_rounded_box(px: f32, py: f32, cx: f32, cy: f32, hx: f32, hy: f32, r: f32) -> f32 {
    let qx = (px - cx).abs() - (hx - r);
    let qy = (py - cy).abs() - (hy - r);
    let out = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
    let inside = qx.max(qy).min(0.0);
    out + inside - r
}

fn blend(dst: [f32; 4], src: [f32; 4]) -> [f32; 4] {
    let sa = src[3];
    let da = dst[3];
    let out_a = sa + da * (1.0 - sa);
    if out_a <= 1e-5 {
        return [0.0; 4];
    }
    [
        (src[0] * sa + dst[0] * da * (1.0 - sa)) / out_a,
        (src[1] * sa + dst[1] * da * (1.0 - sa)) / out_a,
        (src[2] * sa + dst[2] * da * (1.0 - sa)) / out_a,
        out_a,
    ]
}

fn sample_pixel(u: f32, v: f32) -> [f32; 4] {
    // Background rounded badge
    let bg_d = sd_rounded_box(u, v, 0.5, 0.5, 0.45, 0.45, 0.14);
    let mut col = if bg_d < 0.02 {
        let cov = ((-bg_d + 0.01) / 0.02).clamp(0.0, 1.0);
        let base = lerp_rgb([28.0, 33.0, 46.0], [14.0, 17.0, 24.0], v);
        let rim = if bg_d > -0.022 {
            lerp_rgb(base, [76.0, 88.0, 114.0], 0.65)
        } else {
            base
        };
        [rim[0], rim[1], rim[2], cov]
    } else {
        return [0.0; 4];
    };

    // Two DDR5 sticks side by side: x centers at 0.365 and 0.635
    let sticks = [0.365f32, 0.635f32];
    for (s_idx, &cx) in sticks.iter().enumerate() {
        // Subtle ambient glow from top RGB diffuser bar
        let glow_dy = (v - 0.25).abs();
        let glow_dx = (u - cx).abs();
        if glow_dx < 0.18 && glow_dy < 0.18 {
            let dist = ((glow_dx / 0.14).powi(2) + (glow_dy / 0.14).powi(2)).sqrt();
            if dist < 1.0 {
                let g = spectrum(((u - 0.22) / 0.56).clamp(0.0, 1.0));
                let a = (1.0 - dist).powi(2) * 0.34;
                col = blend(col, [g[0], g[1], g[2], a]);
            }
        }

        // Gold contact pins along bottom (y: 0.77..0.82)
        for p in -2i32..=2 {
            let px = cx + p as f32 * 0.038;
            let pin_d = sd_rounded_box(u, v, px, 0.79, 0.011, 0.032, 0.004);
            if pin_d < 0.01 {
                let cov = ((-pin_d + 0.005) / 0.01).clamp(0.0, 1.0);
                col = blend(col, [235.0, 186.0, 74.0, cov]);
            }
        }

        // Metallic heatsink body (y: 0.23..0.77)
        let body_d = sd_rounded_box(u, v, cx, 0.50, 0.095, 0.275, 0.025);
        if body_d < 0.01 {
            let cov = ((-body_d + 0.005) / 0.01).clamp(0.0, 1.0);
            let shade = if (u - cx) < 0.0 {
                lerp_rgb([56.0, 64.0, 82.0], [34.0, 39.0, 52.0], v)
            } else {
                lerp_rgb([42.0, 48.0, 63.0], [26.0, 30.0, 40.0], v)
            };
            // Trident-style diagonal accent notch in center of heatsink
            let notch = ((v - 0.50) - (u - cx) * if s_idx == 0 { 0.8 } else { -0.8 }).abs();
            let final_body = if notch < 0.012 && (v - 0.50).abs() < 0.14 {
                lerp_rgb(shade, [88.0, 98.0, 122.0], 0.55)
            } else {
                shade
            };
            col = blend(col, [final_body[0], final_body[1], final_body[2], cov]);
        }

        // Top RGB light diffuser bar (y: 0.19..0.30)
        let rgb_d = sd_rounded_box(u, v, cx, 0.245, 0.092, 0.056, 0.024);
        if rgb_d < 0.01 {
            let cov = ((-rgb_d + 0.005) / 0.01).clamp(0.0, 1.0);
            let t = ((u - 0.25) / 0.50).clamp(0.0, 1.0);
            let spec = spectrum(t);
            // Bright glossy highlight near top center
            let highlight = (1.0 - ((v - 0.225).abs() / 0.05)).clamp(0.0, 1.0) * 0.35;
            let lit = lerp_rgb(spec, [255.0, 255.0, 255.0], highlight);
            col = blend(col, [lit[0], lit[1], lit[2], cov]);
        }
    }

    col
}

fn render_rgba(size: u32) -> Vec<u8> {
    let ss = 4u32;
    let mut out = vec![0u8; (size * size * 4) as usize];
    for y in 0..size {
        for x in 0..size {
            let mut acc = [0.0f32; 4];
            for sy in 0..ss {
                for sx in 0..ss {
                    let u = (x as f32 + (sx as f32 + 0.5) / ss as f32) / size as f32;
                    let v = (y as f32 + (sy as f32 + 0.5) / ss as f32) / size as f32;
                    let s = sample_pixel(u, v);
                    acc[0] += s[0] * s[3];
                    acc[1] += s[1] * s[3];
                    acc[2] += s[2] * s[3];
                    acc[3] += s[3];
                }
            }
            let n = (ss * ss) as f32;
            let a = (acc[3] / n).clamp(0.0, 1.0);
            let idx = ((y * size + x) * 4) as usize;
            if a > 1e-5 {
                out[idx] = (acc[0] / acc[3]).round().clamp(0.0, 255.0) as u8;
                out[idx + 1] = (acc[1] / acc[3]).round().clamp(0.0, 255.0) as u8;
                out[idx + 2] = (acc[2] / acc[3]).round().clamp(0.0, 255.0) as u8;
                out[idx + 3] = (a * 255.0).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    out
}

fn build_dib_entry(size: u32, rgba: &[u8]) -> Vec<u8> {
    let mut dib = Vec::new();
    // BITMAPINFOHEADER (40 bytes)
    dib.extend_from_slice(&40u32.to_le_bytes()); // biSize
    dib.extend_from_slice(&(size as i32).to_le_bytes()); // biWidth
    dib.extend_from_slice(&((size * 2) as i32).to_le_bytes()); // biHeight (XOR + AND)
    dib.extend_from_slice(&1u16.to_le_bytes()); // biPlanes
    dib.extend_from_slice(&32u16.to_le_bytes()); // biBitCount
    dib.extend_from_slice(&0u32.to_le_bytes()); // biCompression = BI_RGB
    dib.extend_from_slice(&(size * size * 4).to_le_bytes()); // biSizeImage
    dib.extend_from_slice(&0i32.to_le_bytes()); // biXPelsPerMeter
    dib.extend_from_slice(&0i32.to_le_bytes()); // biYPelsPerMeter
    dib.extend_from_slice(&0u32.to_le_bytes()); // biClrUsed
    dib.extend_from_slice(&0u32.to_le_bytes()); // biClrImportant

    // Bottom-up BGRA pixels
    for y in (0..size).rev() {
        for x in 0..size {
            let idx = ((y * size + x) * 4) as usize;
            dib.push(rgba[idx + 2]); // B
            dib.push(rgba[idx + 1]); // G
            dib.push(rgba[idx]);     // R
            dib.push(rgba[idx + 3]); // A
        }
    }

    // Bottom-up 1bpp AND mask (DWORD aligned rows)
    let mask_row_bytes = ((size + 31) / 32) * 4;
    for y in (0..size).rev() {
        let mut row = vec![0u8; mask_row_bytes as usize];
        for x in 0..size {
            let idx = ((y * size + x) * 4) as usize;
            if rgba[idx + 3] == 0 {
                row[(x / 8) as usize] |= 1 << (7 - (x % 8));
            }
        }
        dib.extend_from_slice(&row);
    }

    dib
}

fn write_ico(path: &Path, sizes: &[u32]) {
    let entries: Vec<(u32, Vec<u8>)> = sizes
        .iter()
        .map(|&s| {
            let rgba = render_rgba(s);
            (s, build_dib_entry(s, &rgba))
        })
        .collect();

    let count = entries.len() as u16;
    let mut ico = Vec::new();
    ico.extend_from_slice(&0u16.to_le_bytes()); // Reserved
    ico.extend_from_slice(&1u16.to_le_bytes()); // Type = ICON
    ico.extend_from_slice(&count.to_le_bytes());

    let mut offset = 6 + (entries.len() * 16) as u32;
    for (s, dib) in &entries {
        let wh = if *s >= 256 { 0u8 } else { *s as u8 };
        ico.push(wh); // bWidth
        ico.push(wh); // bHeight
        ico.push(0);  // bColorCount
        ico.push(0);  // bReserved
        ico.extend_from_slice(&1u16.to_le_bytes()); // wPlanes
        ico.extend_from_slice(&32u16.to_le_bytes()); // wBitCount
        ico.extend_from_slice(&(dib.len() as u32).to_le_bytes());
        ico.extend_from_slice(&offset.to_le_bytes());
        offset += dib.len() as u32;
    }

    for (_, dib) in entries {
        ico.extend_from_slice(&dib);
    }

    let mut f = File::create(path).unwrap();
    f.write_all(&ico).unwrap();
}

fn main() {
    write_ico(Path::new("assets/app.ico"), &[16, 32, 48, 256]);
    let rgba64 = render_rgba(64);
    std::fs::write("assets/app_icon_64.rgba", rgba64).unwrap();
    println!("Generated assets/app.ico and assets/app_icon_64.rgba");
}
