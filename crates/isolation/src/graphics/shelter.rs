//! Visual assertions shared by the Studio and offline Blender fixtures.
use anyhow::{Result, ensure};

pub fn pixels(image: &[u8]) -> Result<(Vec<u8>, usize, usize)> {
    let mut reader = png::Decoder::new(std::io::Cursor::new(image)).read_info()?;
    let info = reader.info();
    ensure!(
        (info.width, info.height, info.color_type, info.bit_depth)
            == (1024, 640, png::ColorType::Rgb, png::BitDepth::Eight),
        "expected an RGB 1024 by 640 guest capture"
    );
    let mut pixels = vec![0; 1024 * 640 * 3];
    reader.next_frame(&mut pixels)?;
    let (roof, walls) = check_parts(&pixels)?;
    Ok((pixels, roof, walls))
}

pub(super) fn check_parts(pixels: &[u8]) -> Result<(usize, usize)> {
    ensure!(pixels.len() == 1024 * 640 * 3, "wrong frame size");
    let mut roof = 0;
    let mut walls = 0;
    // The camera in Preview.gd is fixed. Exclude the mint ground, which
    // otherwise dominates the teal count even if the panels are missing.
    for (i, &[r, g, b]) in pixels.as_chunks::<3>().0.iter().enumerate() {
        let (x, y) = (i % 1024, i / 1024);
        roof += usize::from(
            (160..860).contains(&x)
                && (42..275).contains(&y)
                && r > 120
                && r.saturating_sub(b) > 70
                && r > g,
        );
        walls += usize::from(
            (320..810).contains(&x)
                && (190..378).contains(&y)
                && r < 110
                && g.saturating_sub(r) > 40
                && b > r,
        );
    }
    ensure!(roof > 10_000 && walls > 6_000, "missing roof or walls");
    Ok((roof, walls))
}
