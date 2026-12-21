//! Resolve the exact Studio server from its pinned Cargo manifest. The
//! project identifier may vary, but never the folder or the kind of tool.
use anyhow::{Result, ensure};
use serde::Deserialize;

#[derive(Deserialize)]
struct Manifest {
    package: Package,
}

#[derive(Deserialize)]
struct Package {
    name: String,
}

pub fn server(manifest: &str) -> Result<String> {
    ensure!(manifest.len() <= 64 * 1024, "oversized Studio manifest");
    let name = toml::from_str::<Manifest>(manifest)?.package.name;
    ensure!(
        name.len() <= 128
            && name.strip_suffix("-studio-mcp").is_some_and(|prefix| {
                prefix.starts_with(|ch: char| ch.is_ascii_alphanumeric())
                    && prefix
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
            }),
        "invalid Studio server package"
    );
    Ok(format!("viewer/.studio-bin/{name}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn server_path_is_confined_to_the_studio_build() -> Result<()> {
        let manifest = |name: &str| format!("[package]\nname = {name:?}\nversion = '1.0.0'\n");
        assert_eq!(
            server(&manifest("sample-game-studio-mcp"))?,
            "viewer/.studio-bin/sample-game-studio-mcp"
        );
        for name in [
            "-studio-mcp",
            "../other-studio-mcp",
            "/tmp/x-studio-mcp",
            "game/other-studio-mcp",
            "echo x-studio-mcp",
            "extra-studio-mcp.sh",
            "game-studio-mcp;extra",
            "unrelated",
        ] {
            assert!(server(&manifest(name)).is_err(), "{name}");
        }
        assert!(server("[dependencies]\nname='demo-studio-mcp'").is_err());
        assert!(server(&manifest(&"x".repeat(65536))).is_err());
        Ok(())
    }
}
