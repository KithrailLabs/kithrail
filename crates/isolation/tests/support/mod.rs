//! Derive the exact binding crate from a pinned private workspace without
//! expanding the Studio fixture's authorized source paths.
use anyhow::{Context, Result, ensure};
use kithrail_core::{ProjectSpec, Repository};
use kithrail_project::{Roots, Tree};
use serde::Deserialize;

#[derive(Deserialize)]
struct Manifest {
    workspace: Workspace,
}

#[derive(Deserialize)]
struct Workspace {
    members: Vec<String>,
}

pub fn binding_name(manifest: &str) -> Result<String> {
    let mut matches = toml::from_str::<Manifest>(manifest)?
        .workspace
        .members
        .into_iter()
        .filter(|name| name.ends_with("-godot"));
    let name = matches.next().context("missing game binding")?;
    ensure!(
        matches.next().is_none()
            && name.len() <= 128
            && name.starts_with(|ch: char| ch.is_ascii_alphanumeric())
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'),
        "ambiguous or invalid game binding"
    );
    Ok(name)
}

pub async fn binding(repo: &Repository, roots: &Roots) -> Result<String> {
    const PATH: &str = "src/rust/Cargo.toml";
    ensure!(
        repo.name == "game.shared" && kithrail_project::allowed(repo, PATH),
        "game workspace manifest is outside the approved inputs"
    );
    let mut spec = ProjectSpec::observe("Game", "Read the shared workspace manifest");
    let mut source = repo.clone();
    source.inputs = vec![PATH.into()];
    source.writable.clear();
    source.generated.clear();
    spec.repos.push(source);
    let tree = Tree::open(&spec, roots, 64 * 1024).await?;
    let data = tree
        .reader()
        .read("game.shared/src/rust/Cargo.toml")
        .await?;
    binding_name(std::str::from_utf8(&data)?)
}
