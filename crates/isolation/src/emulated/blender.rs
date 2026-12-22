//! Test-only emulated transport for the same fixed diagnostic as native hosts.
use super::*;

#[tokio::test]
#[ignore = "run scripts/test_game_worker.py --suite blender with an offline Blender image"]
async fn station_roundtrip() -> Result<()> {
    let capture = capture_path("blender")?;
    let mut vm = boot("blender").await?;
    let scene = graphics::render(&mut vm, true).await?;
    println!("Shelter round trip {} {}", scene.triangles, scene.colors);
    println!(
        "Visible shelter colors, roof {}, walls {}",
        scene.roof_pixels, scene.wall_pixels
    );
    println!(
        "Pixels differing by more than 8 per channel, {} of 655360",
        scene.changed_pixels.context("missing comparison")?
    );
    if let Some(path) = capture {
        save_capture(&path, &scene.image)?;
    }
    vm.send(Request::Finish).await?;
    let _ = vm.proc.kill().await;
    completed("blender")
}
