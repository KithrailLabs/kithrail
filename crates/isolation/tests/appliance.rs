use anyhow::{Context, Result};
use kithrail_core::{Check, ProjectSpec};
use kithrail_isolation::*;
use kithrail_protocol::Reply;
use tokio_util::sync::CancellationToken;

#[cfg(unix)]
#[path = "support/interruption.rs"]
mod interruption;

#[tokio::test]
async fn no_unsafe_fallback() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let config = Config {
        image: dir.path().into(),
        helper: "/nonexistent".into(),
        scratch: dir.path().into(),
        diagnostics: false,
        limits: Limits::default(),
    };
    assert!(
        Session::boot(&config, CancellationToken::new())
            .await
            .is_err()
    );
    assert_eq!(dir.path().read_dir()?.count(), 0);
    Ok(())
}
#[tokio::test]
#[ignore = "requires a signed macOS helper or a provisioned Linux jailer, plus KITHRAIL_IMAGE"]
async fn actual_private_guest() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let marker = dir.path().join("not-for-guests");
    std::fs::write(&marker, b"host")?;
    let config = Config {
        image: std::env::var_os("KITHRAIL_IMAGE")
            .context("KITHRAIL_IMAGE")?
            .into(),
        helper: std::env::var_os("KITHRAIL_VM")
            .context("KITHRAIL_VM")?
            .into(),
        scratch: dir.path().into(),
        diagnostics: false,
        limits: Limits {
            cores: 1,
            memory_mib: 512,
            seconds: 75,
            ..Default::default()
        },
    };
    let mut session = Session::boot(&config, CancellationToken::new()).await?;
    session.seed("source/hello.txt", b"before", false).await?;
    assert!(session.seed("../outside", b"escape", false).await.is_err());
    assert_eq!(session.read("source/hello.txt", 256).await?, b"before");
    let check = Check {
        name: "isolation".into(),
        repo: "source".into(),
        argv: vec![
            "/bin/sh".into(),
            "-ec".into(),
            format!(
                r#"
[ "$(id -u)" = "1000" ]
[ ! -e "{}" ]
[ "$(ls -1 /sys/class/net)" = lo ]
/bin/busybox ip addr show dev lo | grep -q '127.0.0.1/'
[ -z "$(awk 'NR > 1 && $1 != "lo" {{print $1}}' /proc/net/route)" ]
! /bin/busybox ip link set lo down 2>/dev/null
[ -z "$(cat /proc/cmdline)" ]
[ ! -e /Users ]
[ ! -w /bin ]
[ -z "${{HOME_ACCESS_TOKEN:-}}" ]
[ "$(cat hello.txt)" = before ]
printf after > hello.txt
printf 'guest-check-ok'
"#,
                marker.display()
            ),
        ],
        visual: false,
        capture_after_stdout: None,
        expected_stdout: None,
    };
    let mut spec = ProjectSpec::observe("Smoke", "Test");
    assert!(session.check(&spec, &check).await.is_err());
    spec.checks.push(check.clone());
    let result = session.check(&spec, &check).await?;
    assert!(
        matches!(&result,Reply::Check{code:0,stdout,..} if stdout=="guest-check-ok"),
        "{result:?}"
    );
    assert_eq!(session.read("source/hello.txt", 256).await?, b"after");
    session.finish().await?;
    assert_eq!(std::fs::read(marker)?, b"host");
    assert_eq!(dir.path().read_dir()?.count(), 1);
    Ok(())
}

#[tokio::test]
#[ignore = "scripts/check_tools.py supplies a private read-only probe layer"]
async fn actual_tool_layer() -> Result<()> {
    let root = tempfile::tempdir()?;
    let config = Config {
        image: std::env::var_os("KITHRAIL_IMAGE")
            .context("KITHRAIL_IMAGE")?
            .into(),
        helper: std::env::var_os("KITHRAIL_VM")
            .context("KITHRAIL_VM")?
            .into(),
        scratch: root.path().into(),
        diagnostics: false,
        limits: Limits {
            cores: 1,
            memory_mib: 512,
            seconds: 90,
            ..Limits::default()
        },
    };
    let mut spec = ProjectSpec::observe("Tools", "Verify immutable guest tools");
    spec.toolchains.insert("probe".into(), "4".into());
    assert!(!config.compatible(&spec));
    spec.toolchains.insert("probe".into(), "3".into());
    assert!(config.compatible(&spec));
    let check = Check {
        name: "verify".into(),
        repo: "source".into(),
        visual: false,
        capture_after_stdout: None,
        expected_stdout: None,
        argv: vec![
            "sh".into(),
            "-ec".into(),
            r#"[ "$(tool-test)" = 'isolated tool v3' ]
grep -q '/opt/tools ext4 ro,' /proc/mounts
if (printf wrong >/opt/tools/bin/tool-test) 2>/dev/null; then exit 1; fi
tool-test"#
                .into(),
        ],
    };
    spec.checks.push(check.clone());
    let mut vm = Session::boot(&config, CancellationToken::new()).await?;
    vm.seed("source/input", b"example", false).await?;
    let out = vm.check(&spec, &check).await?;
    assert!(
        matches!(&out,Reply::Check{code:0,stdout,..} if stdout=="isolated tool v3"),
        "{out:?}"
    );
    vm.finish().await?;
    assert!(root.path().read_dir()?.next().is_none());
    Ok(())
}

#[tokio::test]
#[ignore = "requires KITHRAIL_IMAGE with the locked Rust, C, Python, Bash and Git layer"]
async fn actual_development_tools() -> Result<()> {
    let root = tempfile::tempdir()?;
    let config = Config {
        image: std::env::var_os("KITHRAIL_IMAGE")
            .context("KITHRAIL_IMAGE")?
            .into(),
        helper: std::env::var_os("KITHRAIL_VM")
            .context("KITHRAIL_VM")?
            .into(),
        scratch: root.path().into(),
        diagnostics: false,
        limits: Limits {
            cores: 2,
            memory_mib: 1024,
            seconds: 180,
            ..Limits::default()
        },
    };
    let mut spec = ProjectSpec::observe("Tools", "Exercise real repository checks");
    spec.toolchains.insert("rust".into(), "1.99.1".into());
    assert!(config.compatible(&spec));
    let check=Check{name:"offline".into(),repo:"src".into(),visual:false,capture_after_stdout:None,expected_stdout:None,argv:vec!["/bin/bash".into(),"-euc".into(),
        concat!("python3 -B - <<'PY'\n",include_str!("../../../scripts/guest-loopback-test.py"),"\nPY\n",r#"git --version
git init --quiet --template= -b main
git add Cargo.toml
git diff --cached --name-only | grep -x Cargo.toml
(
  export PATH=/usr/bin:/bin
  unset LD_LIBRARY_PATH
  git -c user.name=Kithrail -c user.email=guest@example.invalid commit -qm baseline
  # Ordinary guest commands have no Git transports enabled. Exercise the
  # upload/receive helpers only between these two disposable in-guest trees.
  test "${GIT_ALLOW_PROTOCOL-unset}" = ""
  if git clone --quiet --template= --no-local --bare . "$HOME/blocked.git" 2>"$HOME/refusal"; then
    exit 1
  fi
  grep -F "transport 'file' not allowed" "$HOME/refusal"
  GIT_ALLOW_PROTOCOL=file git clone --quiet --template= --no-local --bare . "$HOME/isolated.git"
  GIT_ALLOW_PROTOCOL=file git push --quiet "$HOME/isolated.git" HEAD:refs/heads/candidate
  test "$(git rev-parse HEAD)" = "$(git --git-dir="$HOME/isolated.git" rev-parse refs/heads/candidate)"
)
make --version | head -1
python3 -c 'import sqlite3, json, hashlib, ssl, sys; print(sys.version); assert sys.version_info[:2]==(3,12)'
rustc -V
cargo -V
test "$CARGO_NET_OFFLINE" = true
cc --version | head -1
cat >sum.c <<'C'
#include <stdint.h>
uint32_t sum(uint32_t a, uint32_t b) { return a + b; }
C
cat >check.c <<'C'
#include <stdio.h>
#include <stdint.h>
uint32_t sum(uint32_t, uint32_t);
int main(void) { printf("C archive result %u\n", (unsigned)sum(42, 21)); }
C
cc -std=c11 -Wall -Werror -c sum.c -o sum.o
ar crs libsum.a sum.o
cc -std=c11 -Wall -Werror check.c libsum.a -o check
./check | grep -x "C archive result 63"
cargo test --offline"#).into()]};
    spec.checks.push(check.clone());
    let mut vm = Session::boot(&config, CancellationToken::new()).await?;
    vm.seed(
        "src/Cargo.toml",
        b"[package]\nname=\"checker\"\nversion=\"0.0.1\"\nedition=\"2024\"\n",
        false,
    )
    .await?;
    vm.seed(
        "src/src/lib.rs",
        b"#[test] fn check(){assert_eq!(2+2,4);}\n",
        false,
    )
    .await?;
    let out = vm.check(&spec, &check).await?;
    println!("{out:?}");
    assert!(
        matches!(out,Reply::Check{code:0,stdout,..} if stdout.contains("rustc 1.99.1") && stdout.contains("C archive result 63") && stdout.contains("1 passed"))
    );
    vm.finish().await?;
    assert!(root.path().read_dir()?.next().is_none());
    Ok(())
}

#[tokio::test]
#[ignore = "requires KITHRAIL_IMAGE with offline Git"]
async fn actual_pinned_provenance() -> Result<()> {
    use kithrail_core::Repository;
    use kithrail_project::{Roots, Tree};
    use std::fs;
    let root = tempfile::tempdir()?;
    let repo = root.path().join("project");
    fs::create_dir_all(repo.join("src"))?;
    let git = |args: &[&str]| -> Result<String> {
        let out = std::process::Command::new("/usr/bin/git")
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", root.path())
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .current_dir(&repo)
            .args([
                "-c",
                "core.hooksPath=/dev/null",
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.invalid",
            ])
            .args(args)
            .output()?;
        anyhow::ensure!(out.status.success(), "Git fixture setup failed");
        Ok(String::from_utf8(out.stdout)?.trim().into())
    };
    git(&["init", "-qb", "main"])?;
    fs::write(repo.join("unrelated.txt"), "private data")?;
    // Cross the source layer threshold without increasing the file budget.
    for i in 0..512 {
        fs::write(repo.join(format!("src/placeholder-{i}")), b" ")?;
    }
    fs::write(repo.join("src/file"), "original\n")?;
    git(&["add", "."])?;
    git(&["commit", "-qm", "base"])?;
    git(&[
        "remote",
        "add",
        "origin",
        "https://example.invalid/owner/repo",
    ])?;
    let revision = git(&["rev-parse", "HEAD"])?;
    fs::write(repo.join("src/file"), "dirty host data")?;
    let config = Config {
        image: std::env::var_os("KITHRAIL_IMAGE")
            .context("KITHRAIL_IMAGE")?
            .into(),
        helper: std::env::var_os("KITHRAIL_VM")
            .context("KITHRAIL_VM")?
            .into(),
        scratch: root.path().into(),
        diagnostics: false,
        limits: Limits {
            cores: 1,
            memory_mib: 512,
            seconds: 90,
            ..Limits::default()
        },
    };
    let mut spec = ProjectSpec::observe("Provenance", "Exercise real metadata");
    spec.repos.push(Repository {
        name: "src".into(),
        remote: "test/project".into(),
        revision: revision.clone(),
        branch: "main".into(),
        inputs: vec!["src".into()],
        excluded: vec![],
        generated: vec![],
        writable: vec!["src".into()],
    });
    let check = Check {
        name: "test".into(),
        repo: "src".into(),
        visual: false,
        capture_after_stdout: None,
        expected_stdout: None,
        argv: vec![
            "sh".into(),
            "-ec".into(),
            r#"test "$(git rev-parse --verify HEAD)" = "$1"
test -z "$(git remote)"
test -z "$(git status --porcelain -- src/file)"
test "$(cat src/file)" = original
test ! -f unrelated.txt
if git cat-file -p HEAD:unrelated.txt >/dev/null 2>/dev/null; then exit 1; fi
echo after >src/file
git status --porcelain -- src/file"#
                .into(),
            "check".into(),
            revision,
        ],
    };
    spec.checks.push(check.clone());
    let roots = Roots::from([("src".to_owned(), repo.clone())]);
    assert!(
        Tree::open(&spec, &roots, 1024)
            .await?
            .metadata_pack("src")
            .await
            .is_err()
    );
    spec.git_metadata.insert("src".into());
    let tree = Tree::open(&spec, &roots, 1024).await?;
    let mut vm = Session::for_tree(&config, CancellationToken::new(), &tree).await?;
    vm.materialize(&tree).await?;
    assert_eq!(vm.source_stats(), Some((0, 0)));
    let out = vm.check(&spec, &check).await?;
    assert!(
        matches!(&out,Reply::Check{code:0,stdout,..} if stdout.trim()=="M src/file"),
        "{out:?}"
    );
    vm.finish().await?;
    assert_eq!(
        fs::read_to_string(repo.join("src/file"))?,
        "dirty host data"
    );
    Ok(())
}

#[tokio::test]
#[ignore = "requires KITHRAIL_IMAGE with Xvfb software rendering"]
async fn actual_private_display() -> Result<()> {
    let root = tempfile::tempdir()?;
    let config = Config {
        image: std::env::var_os("KITHRAIL_IMAGE")
            .context("KITHRAIL_IMAGE")?
            .into(),
        helper: std::env::var_os("KITHRAIL_VM")
            .context("KITHRAIL_VM")?
            .into(),
        scratch: root.path().into(),
        diagnostics: false,
        limits: Limits {
            cores: 2,
            memory_mib: 1024,
            seconds: 75,
            ..Limits::default()
        },
    };
    let mut spec = ProjectSpec::observe(
        "Display",
        "Inspect real X11 output in an isolated Linux session",
    );
    spec.toolchains
        .insert("display".into(), "xvfb-software".into());
    assert!(config.compatible(&spec));
    spec.checks.push(Check {
        name: "counterfeit".into(),
        repo: "src".into(),
        visual: true,
        capture_after_stdout: None,
        expected_stdout: None,
        argv: vec![
            "/bin/sh".into(),
            "-c".into(),
            "mkdir -p .kithrail-capture && cp canned.png .kithrail-capture/counterfeit.png".into(),
        ],
    });
    spec.checks.push(Check {
        name: "window".into(),
        repo: "src".into(),
        visual: true,
        capture_after_stdout: None,
        expected_stdout: None,
        argv: vec!["python3".into(), "draw.py".into()],
    });
    for name in ["late-scene", "no-scene"] {
        spec.checks.push(Check {
            name: name.into(),
            repo: "src".into(),
            visual: true,
            capture_after_stdout: Some("Scene ready".into()),
            expected_stdout: None,
            argv: vec!["python3".into(), "draw.py".into(), name.into()],
        });
    }
    assert!(config.compatible(&spec));
    let mut vm = Session::boot(&config, CancellationToken::new()).await?;
    vm.seed("src/canned.png", b"this file is not a real capture", false)
        .await?;
    vm.seed(
        "src/draw.py",
        br#"import ctypes as c, time, os, sys
assert os.environ["LIBGL_ALWAYS_SOFTWARE"]=="1"
x=c.CDLL("libX11.so.6")
x.XOpenDisplay.restype=c.c_void_p
d=c.c_void_p(x.XOpenDisplay(None))
assert d
x.XDefaultRootWindow.restype=c.c_ulong
root=c.c_ulong(x.XDefaultRootWindow(d))
x.XCreateSimpleWindow.restype=c.c_ulong
window=c.c_ulong(x.XCreateSimpleWindow(d,root,20,30,640,360,0,0,0x22bbee))
x.XMapWindow(d,window)
x.XSync(d,0)
# The initial solid background must not count as a rendered window.
if len(sys.argv)==1:
    time.sleep(4)
x.XCreateGC.restype=c.c_void_p
gc=c.c_void_p(x.XCreateGC(d,window,0,None))
assert gc
if len(sys.argv)>1:
    # A responsive, painted splash is eligible for a generic screenshot.
    # Neither a near match nor the exact cue on stderr should trigger it.
    x.XSetForeground(d,gc,0x508022)
    x.XFillRectangle(d,window,gc,250,0,390,360)
    x.XSync(d,0)
    print("Scene ready soon",flush=True)
    print("Scene ready",file=sys.stderr,flush=True)
    time.sleep(5)
    if sys.argv[1]=="no-scene":
        sys.exit(0)
x.XSetForeground(d,gc,0xcc5533)
x.XFillRectangle(d,window,gc,250,0,390,360)
x.XSync(d,0)
if len(sys.argv)>1:
    print("Scene ready",flush=True)
time.sleep(15)
"#,
        false,
    )
    .await?;
    let proof = vm.reports(&spec, "fixture").await?;
    for p in &proof {
        println!("{}: {} {} {}", p.check, p.status, p.stdout, p.stderr);
    }
    assert_eq!(proof.len(), 4);
    assert!(
        proof[0].verify(&spec, "fixture").is_err()
            && proof[0].screenshot.is_none()
            && proof[0].stderr.contains("application exited")
    );
    for report in &proof[1..=2] {
        report.verify(&spec, "fixture")?;
        let png = report.review_png()?;
        let mut reader = png::Decoder::new(std::io::Cursor::new(png)).read_info()?;
        let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut pixels)?;
        assert_eq!((info.width, info.height), (1024, 640));
        let offset = (1024 * 100 + 100) * 3;
        assert_eq!(&pixels[offset..offset + 3], &[0x22, 0xbb, 0xee]);
        let other = (1024 * 100 + 400) * 3;
        assert_eq!(&pixels[other..other + 3], &[0xcc, 0x55, 0x33]);
        assert_eq!(&pixels[..3], &[0, 0, 0]);
    }
    assert!(proof[3].verify(&spec, "fixture").is_err());
    assert!(proof[3].screenshot.is_none());
    assert!(
        proof[3]
            .stderr
            .contains("application exited before the requested capture line")
    );
    assert_eq!(proof[2].version, 3);
    for text in [
        "Scene ready soon\n",
        "Scene ready",
        " Scene ready\n",
        "Scene ready \n",
    ] {
        let mut stale = proof[2].clone();
        stale.stdout = text.into();
        assert!(stale.verify(&spec, "fixture").is_err(), "{text:?}");
    }
    let mut stale = proof[2].clone();
    stale.stdout = "Scene ready\r\n".into();
    stale.verify(&spec, "fixture")?;
    stale.version = 2;
    assert!(stale.verify(&spec, "fixture").is_err());
    stale.version = 3;
    stale.truncated = true;
    assert!(stale.verify(&spec, "fixture").is_err());
    vm.finish().await?;
    assert!(root.path().read_dir()?.next().is_none());
    Ok(())
}

#[tokio::test]
#[ignore = "requires KITHRAIL_IMAGE built with scripts/devkit.py --game"]
async fn godot_renders_a_real_scene_in_an_isolated_guest() -> Result<()> {
    let root = tempfile::tempdir()?;
    let config = Config {
        image: std::env::var_os("KITHRAIL_IMAGE")
            .context("KITHRAIL_IMAGE")?
            .into(),
        helper: std::env::var_os("KITHRAIL_VM")
            .context("KITHRAIL_VM")?
            .into(),
        scratch: root.path().into(),
        diagnostics: std::env::var_os("KITHRAIL_TEST_VM_LOG").is_some(),
        limits: Limits {
            cores: 2,
            memory_mib: 1536,
            seconds: 150,
            ..Limits::default()
        },
    };
    let mut spec =
        ProjectSpec::observe("Game", "Verify the standard renderer and a graphical scene");
    spec.toolchains
        .insert("display".into(), "xvfb-software".into());
    spec.toolchains
        .insert("godot".into(), "4.7.2-standard".into());
    assert!(config.compatible(&spec));
    let mut vm = Session::boot(&config, CancellationToken::new()).await?;
    vm.seed(
        "game/project.godot",
        br#"config_version=5
[application]
config/name="Kithrail smoke"
run/main_scene="res://Main.tscn"
boot_splash/show_image=false
[display]
window/size/viewport_width=640
window/size/viewport_height=400
[rendering]
renderer/rendering_method="gl_compatibility"
"#,
        false,
    )
    .await?;
    vm.seed(
        "game/Main.tscn",
        br#"[gd_scene format=3]

[node name="Station" type="Node2D"]

[node name="Sky" type="ColorRect" parent="."]
offset_right = 640.0
offset_bottom = 400.0
color = Color(0.2, 0.4, 0.8, 1)

[node name="Platform" type="ColorRect" parent="."]
offset_top = 200.0
offset_right = 640.0
offset_bottom = 400.0
color = Color(0.8, 0.4, 0.2, 1)
"#,
        false,
    )
    .await?;
    for (name, visual, cmd) in [
        ("version", false, "godot --version"),
        ("import", false, "godot --headless --path . --import"),
        (
            "render",
            true,
            "godot --path . --rendering-method gl_compatibility --rendering-driver opengl3 --audio-driver Dummy",
        ),
    ] {
        let check = Check {
            name: name.into(),
            repo: "game".into(),
            visual,
            capture_after_stdout: None,
            expected_stdout: None,
            argv: cmd.split_whitespace().map(str::to_owned).collect(),
        };
        spec.checks = vec![check];
        let r = vm.reports(&spec, "scene").await?.pop().unwrap();
        println!("{name} status {} {} {}", r.status, r.stdout, r.stderr);
        r.verify(&spec, "scene")?;
        if name == "version" {
            assert!(r.stdout.starts_with("4.7.2.stable."));
        }
        if visual {
            assert!(
                r.stdout.to_lowercase().contains("llvmpipe"),
                "software rendering missing"
            );
            let png = r.review_png()?;
            let mut reader = png::Decoder::new(std::io::Cursor::new(png)).read_info()?;
            let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
            reader.next_frame(&mut pixels)?;
            for color in [[51, 102, 204], [204, 102, 51]] {
                let count = pixels
                    .as_chunks::<3>()
                    .0
                    .iter()
                    .filter(|p| p.iter().zip(color).all(|(a, b)| a.abs_diff(b) <= 3))
                    .count();
                println!("{color:?} covered {count} pixels");
                assert!(count > 80_000, "screenshots must show the running scene");
            }
        }
    }
    vm.finish().await?;
    assert!(root.path().read_dir()?.next().is_none());
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
#[ignore = "requires the signed helper and KITHRAIL_IMAGE with the source layer"]
async fn actual_copy_on_write_sources() -> Result<()> {
    use kithrail_core::Repository;
    use kithrail_project::{Roots, Tree};
    use std::{fs, os::unix::fs::PermissionsExt};
    let root = tempfile::tempdir()?;
    let repo = root.path().join("project");
    fs::create_dir_all(repo.join("src/data"))?;
    let git = |args: &[&str]| -> Result<String> {
        let out = std::process::Command::new("/usr/bin/git")
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", root.path())
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .current_dir(&repo)
            .args([
                "-c",
                "core.hooksPath=/dev/null",
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.invalid",
            ])
            .args(args)
            .output()?;
        anyhow::ensure!(out.status.success(), "Git fixture setup failed");
        Ok(String::from_utf8(out.stdout)?.trim().into())
    };
    git(&["init", "-qb", "main"])?;
    fs::write(repo.join("private.txt"), "do not disclose")?;
    fs::write(repo.join("src/file"), "original\n")?;
    fs::write(repo.join("src/exec"), "#!/bin/sh\necho executed\n")?;
    fs::set_permissions(repo.join("src/exec"), fs::Permissions::from_mode(0o755))?;
    fs::write(repo.join("src/unneeded"), vec![7u8; 9 * 1048576])?;
    let mut across = vec![b'a'; kithrail_protocol::SOURCE_BLOCK + 39];
    across[kithrail_protocol::SOURCE_BLOCK..].fill(b'b');
    fs::write(repo.join("src/across"), &across)?;
    for i in 0..630 {
        fs::write(repo.join(format!("src/data/stop {i}")), i.to_string())?;
    }
    git(&["add", "."])?;
    git(&["commit", "-qm", "pinned"])?;
    fs::write(repo.join("src/file"), "uncommitted")?;
    let config = Config {
        image: std::env::var_os("KITHRAIL_IMAGE")
            .context("KITHRAIL_IMAGE")?
            .into(),
        helper: std::env::var_os("KITHRAIL_VM")
            .context("KITHRAIL_VM")?
            .into(),
        scratch: root.path().into(),
        diagnostics: std::env::var_os("KITHRAIL_VM_LOG").is_some(),
        limits: Limits {
            cores: 1,
            memory_mib: 512,
            seconds: 90,
            transfer_mib: 2,
            ..Limits::default()
        },
    };
    let mut spec = ProjectSpec::observe("Read on demand", "Private changes");
    spec.repos.push(Repository {
        name: "demo".into(),
        remote: "test/project".into(),
        revision: git(&["rev-parse", "HEAD"])?,
        branch: "main".into(),
        inputs: vec!["src".into()],
        excluded: vec![],
        generated: vec![],
        writable: vec!["src".into()],
    });
    let check = Check {
        name: "test".into(),
        repo: "demo".into(),
        visual: false,
        capture_after_stdout: None,
        expected_stdout: None,
        argv: vec![
            "sh".into(),
            "-ec".into(),
            r#"
set -x
test "$(id -u)" = 1000
test ! -r /run/private/inputs/demo/src/file
test ! -r /run/private/drive/upper/demo/src/file
test ! -e private.txt
test "$(ls src/data | wc -l)" -eq 629
test "$(cat 'src/data/stop 629')" = 629
test "$(src/exec)" = executed
test "$(cat src/file)" = staged
test ! -e 'src/data/stop 1'
printf 'working\n' >> src/file
rm src/exec
printf 'new' > src/created
cat src/file
"#
            .into(),
        ],
    };
    spec.checks.push(check.clone());
    let tree = Tree::open(
        &spec,
        &Roots::from([("demo".into(), repo.clone())]),
        16 * 1048576,
    )
    .await?;
    for _ in 0..2 {
        let mut vm = Session::for_tree(&config, CancellationToken::new(), &tree).await?;
        vm.materialize(&tree).await?;
        assert_eq!(vm.source_stats(), Some((0, 0)));
        let watch = vm.transfer_meter();
        assert_eq!(watch.status().source_bytes, 0);
        assert_eq!(vm.read("demo/src/file", 32).await?, b"original\n");
        assert_eq!(vm.read("demo/src/across", across.len()).await?, across);
        vm.seed("demo/src/file", b"staged\n", false).await?;
        assert_eq!(vm.read("demo/src/data/stop 1", 16).await?, b"1");
        vm.remove("demo/src/data/stop 1").await?;
        let out = vm.check(&spec, &check).await?;
        assert!(
            matches!(&out,Reply::Check{code:0,stdout,..} if stdout=="staged\nworking\n"),
            "{out:?}"
        );
        assert_eq!(vm.read("demo/src/created", 40).await?, b"new");
        let (files, bytes) = vm.source_stats().unwrap();
        let snapshot = watch.status();
        assert_eq!(
            (snapshot.source_files, snapshot.source_bytes),
            (files, bytes)
        );
        assert!(snapshot.used > snapshot.source_bytes);
        assert_eq!(snapshot.limit - snapshot.used, vm.remaining_transfer());
        assert!(snapshot.last_transfer.is_some());
        println!(
            "Immutable source layer fetched {files}/{} files and {bytes}/{} bytes",
            tree.files.len(),
            tree.total
        );
        assert!(files <= 5 && bytes < 1048576);
        vm.finish().await?;
    }
    assert_eq!(fs::read_to_string(repo.join("src/file"))?, "uncommitted");
    assert!(!repo.join("src/created").exists());
    Ok(())
}

#[tokio::test]
#[ignore = "read-only transfer test with both pinned game repositories and a current guest"]
async fn actual_pilot_source_transfer() -> Result<()> {
    use kithrail_project::{Roots, Tree};
    let root = tempfile::tempdir()?;
    let parent = std::path::PathBuf::from(std::env::var("KITHRAIL_PILOT")?).canonicalize()?;
    let pilot: ProjectSpec = kithrail_project::Preset::GamePilot.reviewed_pilot()?;
    let roots: Roots = pilot
        .repos
        .iter()
        .map(|r| (r.name.clone(), parent.join(&r.name)))
        .collect();
    // Exercise the real input manifest only. No build tools, project commands,
    // provenance pack, credentials, checks or writable paths are requested.
    let mut spec = ProjectSpec::observe("Transfer", "Read two pinned instructions");
    spec.repos = pilot.repos;
    for repo in &mut spec.repos {
        repo.writable.clear();
        repo.generated.clear();
    }
    let config = Config {
        image: std::env::var_os("KITHRAIL_IMAGE")
            .context("KITHRAIL_IMAGE")?
            .into(),
        helper: std::env::var_os("KITHRAIL_VM")
            .context("KITHRAIL_VM")?
            .into(),
        scratch: root.path().into(),
        diagnostics: false,
        limits: Limits {
            cores: 1,
            memory_mib: 512,
            seconds: 120,
            transfer_mib: 1,
            ..Limits::default()
        },
    };
    let tree = Tree::open(&spec, &roots, 16 * 1024 * 1048576u64).await?;
    let start = std::time::Instant::now();
    let mut session = Session::for_tree(&config, CancellationToken::new(), &tree).await?;
    session.materialize(&tree).await?;
    assert_eq!(session.source_stats(), Some((0, 0)));
    let mut source = tree.reader();
    for path in ["game.shared/viewer/README.md", "game.godot/AGENTS.md"] {
        let data = source.read(path).await?;
        assert!(!data.is_empty());
        assert_eq!(session.read(path, data.len()).await?, data);
    }
    let (files, bytes) = session.source_stats().unwrap();
    println!(
        "Pinned pilot sources fetched {files}/{} files and {bytes}/{} bytes in {:?}",
        tree.files.len(),
        tree.total,
        start.elapsed()
    );
    assert_eq!(files, 2);
    assert!(bytes < 1048576 && tree.total > 10 * 1024 * 1048576u64);
    session.finish().await?;
    Ok(())
}

fn installed_guest(root: &tempfile::TempDir) -> Result<Config> {
    Ok(Config {
        image: std::env::var_os("KITHRAIL_IMAGE")
            .context("KITHRAIL_IMAGE")?
            .into(),
        helper: std::env::var_os("KITHRAIL_VM")
            .context("KITHRAIL_VM")?
            .into(),
        scratch: root.path().into(),
        diagnostics: false,
        limits: Limits::default(),
    })
}

#[tokio::test]
#[ignore = "requires a signed macOS helper or provisioned Linux jailer and installed guest"]
async fn actual_installation_diagnostic() -> Result<()> {
    let root = tempfile::tempdir()?;
    let config = installed_guest(&root)?;
    let stop = CancellationToken::new();
    stop.cancel();
    assert!(test_guest(config.clone(), stop).await.is_err());
    let report = test_guest(config, CancellationToken::new()).await?;
    println!("Private VM test {report:?}");
    assert_eq!(root.path().read_dir()?.count(), 0);
    assert_eq!((report.memory_mib, report.disk_mib), (512, 128));
    assert!(report.boot_millis.iter().all(|n| *n > 0));
    Ok(())
}

async fn installed_graphics(blender: bool) -> Result<()> {
    let root = tempfile::tempdir()?;
    let config = installed_guest(&root)?;
    let stop = CancellationToken::new();
    stop.cancel();
    assert!(
        test_graphics(config.clone(), blender, true, stop)
            .await
            .is_err()
    );
    assert_eq!(root.path().read_dir()?.count(), 0);
    let mut result = test_graphics(config, blender, true, CancellationToken::new()).await?;
    assert_eq!(root.path().read_dir()?.count(), 0);
    // Reopen the returned image after the guest and its disk have gone.
    let image = kithrail_protocol::unb64(&result.preview.take().context("missing frame")?)?;
    assert_eq!(blake3::hash(&image).to_hex().as_str(), result.png_blake3);
    let frame = png::Decoder::new(std::io::Cursor::new(image)).read_info()?;
    assert_eq!((frame.info().width, frame.info().height), (1024, 640));
    assert_eq!((result.triangles, result.colors), (1380, 9));
    assert!(result.roof_pixels > 10_000 && result.wall_pixels > 6_000);
    assert_eq!(result.changed_pixels.is_some(), blender);
    assert!(result.changed_pixels.is_none_or(|n| n <= 655));
    assert!(result.memory_mib <= 1536 && result.disk_mib <= 256);
    println!("Verified sample scene {result:?}");
    Ok(())
}

#[tokio::test]
#[ignore = "requires a VM helper and a guest with standard Godot and software graphics"]
async fn actual_graphics_diagnostic() -> Result<()> {
    installed_graphics(false).await
}

#[tokio::test]
#[ignore = "requires an x86-64 VM helper and a guest with Blender and Godot"]
async fn actual_blender_diagnostic() -> Result<()> {
    installed_graphics(true).await
}
