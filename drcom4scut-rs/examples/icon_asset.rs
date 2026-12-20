//! Offline rendering of the approved SVG with the locked resvg/tiny-skia stack.
//! Usage: icon_asset NEW_FILE.ico (refuses to overwrite an existing file).
use std::io::Write;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args_os()
        .nth(1)
        .ok_or("Specify a new ICO output path")?;
    if path == "--probe-resource" {
        return probe_resource();
    }
    let svg = include_bytes!("../resources/app.svg");
    let tree = resvg::usvg::Tree::from_data(svg, &resvg::usvg::Options::default())?;
    let sizes = [16u32, 20, 24, 32, 40, 48, 64, 96, 128, 256];
    let mut images = Vec::new();
    for size in sizes {
        let mut pixmap =
            resvg::tiny_skia::Pixmap::new(size, size).ok_or("Invalid icon dimensions")?;
        resvg::render(
            &tree,
            resvg::tiny_skia::Transform::from_scale(
                size as f32 / tree.size().width(),
                size as f32 / tree.size().height(),
            ),
            &mut pixmap.as_mut(),
        );
        let alpha = pixmap.data().chunks_exact(4).map(|pixel| pixel[3]);
        if alpha.clone().min() != Some(0) || alpha.max() != Some(255) {
            return Err("Icon alpha boundary is invalid".into());
        }
        images.push(pixmap.encode_png()?);
    }
    let mut out = std::fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(path)?;
    out.write_all(&[0, 0, 1, 0, sizes.len() as u8, 0])?;
    let mut offset = 6 + sizes.len() as u32 * 16;
    for (size, png) in sizes.into_iter().zip(&images) {
        let dimension = size as u8;
        out.write_all(&[dimension, dimension, 0, 0, 1, 0, 32, 0])?;
        out.write_all(&(png.len() as u32).to_le_bytes())?;
        out.write_all(&offset.to_le_bytes())?;
        offset += png.len() as u32;
    }
    for image in images {
        out.write_all(&image)?;
    }
    println!("Rendered 10 PNG frames from app.svg (locked resvg, default usvg options, direct per-size rasterization)");
    Ok(())
}

/// The asInvoker example links the same resource object as the uninstaller.
/// No HWND, notification registration or product initialization is created.
fn probe_resource() -> Result<(), Box<dyn std::error::Error>> {
    use drcom4scut_gui::ui::winutil::app_icon;
    let scratch = std::path::PathBuf::from(std::env::args_os().nth(2).ok_or("Specify an isolated output directory")?);
    std::fs::create_dir(&scratch)?;
    // Process-only override; this example never initializes application paths.
    std::env::set_var("LOCALAPPDATA", &scratch);
    let root = scratch.join("drcom4scutGUI");
    let cache = root.join("app.ico");
    for old in [None, Some(vec![0u8; std::fs::metadata(concat!(env!("CARGO_MANIFEST_DIR"), "/resources/app.ico"))?.len() as usize]), Some(b"old icon".to_vec())] {
        if let Some(bytes) = &old {
            std::fs::create_dir_all(&root)?;
            std::fs::write(&cache, bytes)?;
        }
        for size in [16, 20, 24, 32, 40, 48, 64, 96, 128, 256] {
            let icon = app_icon((size, size)).ok_or("Could not load icon resource ID 1")?;
            if !icon.from_resource || icon.size != (size, size) || icon.handle.is_invalid() {
                return Err("Icon loader returned a fallback or the wrong size".into());
            }
        }
        let current = std::fs::read(&cache).ok();
        if current != old || (old.is_none() && root.exists()) { return Err("Legacy cache or data root was touched".into()); }
    }
    println!("PASS: resource ID 1 at ten sizes; absent/cache sentinels unchanged (no shell registration)");
    Ok(())
}
