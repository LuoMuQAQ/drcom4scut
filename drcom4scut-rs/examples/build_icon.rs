//! Rebuild the seven Windows icon sizes from the same SVG as the title bar.
//! Run with `cargo run --locked --example build_icon` from drcom4scut-rs.
use resvg::{
    tiny_skia::{Pixmap, Transform},
    usvg,
};

const SIZES: [u32; 7] = [256, 128, 64, 48, 32, 24, 16];

fn frame(tree: &usvg::Tree, size: u32) -> Vec<u8> {
    let scale = size as f32 / tree.size().width();
    let mut image = Pixmap::new(size, size).unwrap();
    resvg::render(tree, Transform::from_scale(scale, scale), &mut image.as_mut());
    if size == 256 {
        return image.encode_png().unwrap();
    }

    // Smaller entries use bottom-up BGRA followed by a DWORD-aligned AND mask.
    let mut dib = Vec::new();
    for field in [40, size, size * 2, 0x0020_0001, 0, 0, 0, 0, 0, 0] {
        dib.extend(field.to_le_bytes());
    }
    let stride = size.div_ceil(32) as usize * 4;
    let mut mask = vec![0u8; stride * size as usize];
    for (y, row) in image.pixels().chunks_exact(size as usize).rev().enumerate() {
        for (x, pixel) in row.iter().enumerate() {
            let p = pixel.demultiply();
            dib.extend([p.blue(), p.green(), p.red(), p.alpha()]);
            if p.alpha() == 0 {
                mask[y * stride + x / 8] |= 0x80 >> (x % 8);
            }
        }
    }
    dib.extend(mask);
    dib
}

fn icon() -> Vec<u8> {
    let svg = include_bytes!("../resources/app.svg");
    let tree = usvg::Tree::from_data(svg, &usvg::Options::default()).unwrap();
    assert_eq!((tree.size().width(), tree.size().height()), (256.0, 256.0));
    let mut directory = vec![0, 0, 1, 0, SIZES.len() as u8, 0];
    let mut frames = Vec::new();
    for size in SIZES {
        let data = frame(&tree, size);
        let offset = 6 + SIZES.len() * 16 + frames.len();
        // ICO stores the 256-pixel dimension as zero.
        directory.extend([size as u8, size as u8, 0, 0, 1, 0, 32, 0]);
        directory.extend((data.len() as u32).to_le_bytes());
        directory.extend((offset as u32).to_le_bytes());
        frames.extend(data);
    }
    directory.extend(frames);
    directory
}

fn main() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("resources/app.ico");
    std::fs::write(path, icon()).unwrap();
}

#[test]
fn windows_icon_matches_svg() {
    assert!(icon() == include_bytes!("../resources/app.ico"));
}
