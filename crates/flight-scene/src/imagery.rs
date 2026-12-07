//! Images of tiles made ready for the GPU: their mipmaps, each level half the one above, made
//! with them off the UI thread.

/// The levels under an image, each half the size of the one above, down to one pixel
pub(crate) fn mips(width: u32, height: u32, rgba: &[u8]) -> Vec<(u32, u32, Vec<u8>)> {
    let mut levels: Vec<(u32, u32, Vec<u8>)> = Vec::new();
    let (mut w, mut h) = (width, height);
    while w > 1 || h > 1 {
        let above = levels.last().map_or(rgba, |(_, _, data)| data);
        let level = halve(w, h, above);
        (w, h) = (level.0, level.1);
        levels.push(level);
    }
    levels
}

/// The image at half its size, each pixel the mean of four, in linear light
pub(crate) fn halve(width: u32, height: u32, rgba: &[u8]) -> (u32, u32, Vec<u8>) {
    // From sRGB to linear light, and back from linear light in 4096 steps
    const STEPS: usize = 4096;
    thread_local! {
        static TABLES: (Vec<f32>, Vec<u8>) = (
            (0..256).map(|v| (v as f32 / 255.0).powf(2.2)).collect(),
            (0..STEPS)
                .map(|i| ((i as f32 / (STEPS - 1) as f32).powf(1.0 / 2.2) * 255.0).round() as u8)
                .collect(),
        );
    }
    let (w, h) = ((width / 2).max(1), (height / 2).max(1));
    TABLES.with(|(to_linear, to_srgb)| {
        let mut out = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            let rows = [(y * 2).min(height - 1), (y * 2 + 1).min(height - 1)];
            for x in 0..w {
                let cols = [(x * 2).min(width - 1), (x * 2 + 1).min(width - 1)];
                let at = |c: usize, r: u32, k: usize| rgba[(r * width + c as u32) as usize * 4 + k];
                for k in 0..4 {
                    let mut sum = 0.0;
                    for r in rows {
                        for c in cols {
                            let v = at(c as usize, r, k);
                            sum += if k == 3 {
                                f32::from(v) / 255.0
                            } else {
                                to_linear[v as usize]
                            };
                        }
                    }
                    let mean = sum / 4.0;
                    out.push(if k == 3 {
                        (mean * 255.0).round() as u8
                    } else {
                        to_srgb[(mean * (STEPS - 1) as f32).round() as usize]
                    });
                }
            }
        }
        (w, h, out)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mipmaps_go_down_to_one_pixel() {
        let levels = mips(2048, 1024, &vec![0; 2048 * 1024 * 4]);
        assert_eq!(levels.len(), 11);
        assert_eq!(levels.last().map(|l| (l.0, l.1)), Some((1, 1)));
        assert_eq!(mips(3, 2, &[0; 24]).len(), 1);
        assert!(mips(1, 1, &[0; 4]).is_empty());
        let (w, h, half) = halve(
            2,
            2,
            &[255, 0, 0, 255, 0, 0, 0, 255, 255, 0, 0, 255, 0, 0, 0, 255],
        );
        assert_eq!((w, h), (1, 1));
        // Half the light of red, brighter than half its value
        assert!(half[0] > 128 && half[3] == 255, "{half:?}");
    }
}
