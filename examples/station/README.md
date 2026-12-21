# Bayline Shelter

This small, original fixture exercises a source asset, a gameplay rule and a graphical check together. It has no dependency on a live game checkout for its design. The integration test uses **read-only, pinned Studio source** and a fresh receiving repository. Running the test does not modify the private game repositories.

- [prop.kithrail.json](prop.kithrail.json) defines the platform, access ramp, roof, paneling, seats and signs. The recipe uses millimeters and linear RGB channels from 0 to 255. Positive Y points up. Yaw is an integer from 0 to 3 measured in quarter turns. Use box, roof, ramp or cylinder shapes.
- [station.rs](station.rs) offers boarding only for a stationary train at the correct stop with open doors, a free place and a passenger within 1,600 mm. It tests invalid arrivals, duplicate boarding and the last vacancy.
- [Preview.gd](Preview.gd) loads the receiving project's actual exported GLB into a graphical Godot scene with an orthographic camera. The preview uses software rendering in a private Linux display.

## How the asset is created

A project can allow `compile_prop` in its tools. Select a source path ending in `prop.kithrail.json` as a readable, writable input and its exact sibling `asset.glb` as a generated path. Keep generated output outside direct model edits. Each recipe is limited to 32 KiB and 96 primitives. No external paths, executable snippets or material extensions are accepted.

The guest builds triangle data. The broker checks shape bounds, normals, colors and the recipe identity before packaging a self-contained GLB. Existing unrecognized artwork cannot be overwritten as generated output. Review independently regenerates the asset in a fresh guest and compares the exact bytes.

## Reproduce the Studio test

From the Kithrail source tree, use the pinned `game.shared` checkout and matching offline Studio dependency registry. Use a signed VM helper and the matching game image. The fixture needs Rust, Git, Godot 4.7.2 standard, Xvfb and Studio's export dependencies. Prepare the [pinned dependency layer](../../docs/operations.md#game-pilot). For the portable exercise add `--studio-registry "$NEW_LAYER"` to the package build. A full Linux worker built with `--pilot "$NEW_LAYER"` already includes these tools. The `--game` flag alone leaves out the offline dependency registry. The portable test checks the sample and the export interface. Native gameplay still needs the x86-64 Linux worker.

Supply the following environment variables.

| Variable | Value |
| --- | --- |
| `KITHRAIL_PILOT` | Parent of the reviewed sibling repositories |
| `KITHRAIL_VM` | Absolute path to the packaged VM helper |
| `KITHRAIL_IMAGE` | Private development image with matching Studio tools and dependencies |
| `KITHRAIL_TEST_CAPTURE` | Optional new PNG path in a private temporary directory |

```sh
cargo test --locked -p kithrail-isolation --test studio studio_roundtrip -- --ignored --nocapture
```

The test exports the source-side changes through Studio, checks the generated manifest, runs the boarding tests in the receiving fixture and inspects rendered pixels. It then alters a generated artifact and requires a second reconstruction to reject it. This fixture does not qualify a playable game change or grant permission to distribute project art.
