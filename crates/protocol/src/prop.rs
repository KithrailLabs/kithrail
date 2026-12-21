//! Closed input language for original, low-poly environment props. There
//! are no file references, script fields, downloads or material plug-ins.
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};

pub const TOOL: &str = "compile_prop";
pub const SOURCE: &str = "prop.kithrail.json";
pub const ASSET: &str = "asset.glb";
pub const MAX_SOURCE: usize = 32 * 1024;
pub const STRIDE: usize = 28;
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Prop {
    pub version: u8,
    pub name: String,
    pub parts: Vec<Part>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Part {
    pub shape: Shape,
    pub center_mm: [i32; 3],
    pub size_mm: [u32; 3],
    /// Linear red, green, blue from 0 to 255.
    pub rgb: [u8; 3],
    /// Clockwise quarter turns about Y as seen from below.
    #[serde(default)]
    pub yaw: u8,
}

#[derive(Copy, Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Shape {
    Box,
    Roof,
    Ramp,
    Cylinder,
}

impl Prop {
    pub fn parse(source: &[u8]) -> Result<Self> {
        ensure!(source.len() <= MAX_SOURCE, "oversized prop description");
        let value: Self = serde_json::from_slice(source)?;
        value.validate()?;
        Ok(value)
    }
    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.version == 1
                && (1..=80).contains(&self.name.trim().len())
                && self
                    .name
                    .chars()
                    .all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | ' ')),
            "invalid prop name or version"
        );
        ensure!(
            (1..=96).contains(&self.parts.len()),
            "expected 1 to 96 prop parts"
        );
        for part in &self.parts {
            ensure!(
                part.yaw <= 3
                    && part.size_mm.iter().all(|n| (2..=100_000).contains(n))
                    && part
                        .center_mm
                        .iter()
                        .all(|n| (-100_000..=100_000).contains(n)),
                "prop dimensions or rotation out of range"
            );
        }
        Ok(())
    }
    pub fn vertex_count(&self) -> usize {
        self.parts.iter().map(Part::vertices).sum()
    }
}
impl Part {
    pub fn vertices(&self) -> usize {
        match self.shape {
            Shape::Box => 36,
            Shape::Roof | Shape::Ramp => 24,
            Shape::Cylinder => 180,
        }
    }
}
