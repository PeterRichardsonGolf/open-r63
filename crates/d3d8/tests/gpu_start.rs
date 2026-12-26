//! What a player gets when no graphics device can draw the game, when only a software driver can,
//! and when the device is lost in play. Each case is a process of its own: the Vulkan loader and
//! wgpu read the environment once.

use std::process::Command;

use d3d8::{Renderer, ThreadedRenderer, WgpuRenderer, gpu_in_use, take_gpu_trouble};

const CHILD: &str = "RS3_TEST_GPU_CHILD";

/// Not a test by itself: the child of the tests below.
#[test]
fn child() {
    let Ok(how) = std::env::var(CHILD) else {
        return;
    };
    if how == "again" {
        assert!(WgpuRenderer::new_offscreen(16, 16).is_ok() && gpu_in_use().is_some());
        // SAFETY: the only test that runs in this process, and nothing else reads variables now.
        unsafe { std::env::set_var("RS3_GPU_TEST", "refuse") };
        assert!(WgpuRenderer::new_offscreen(16, 16).is_err());
        println!("<<{:?}>>", gpu_in_use());
        return;
    }
    match WgpuRenderer::new_offscreen(16, 16) {
        Err(e) => {
            let t = take_gpu_trouble().expect("the trouble is kept");
            assert_eq!(e, t.to_string());
            assert!(!t.lost);
            println!("<<{e}>>");
        }
        Ok(r) if how == "threaded" => {
            let mut t = ThreadedRenderer::new(r);
            let end = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                for _ in 0..200 {
                    t.clear(1, 0xFF00_FF00, 1.0, 0);
                    t.present(true);
                }
            }));
            // The renderer is gone: letting go of it must not end the process.
            drop(t);
            println!("<<{} {:?}>>", end.is_err(), take_gpu_trouble());
        }
        Ok(mut r) => {
            r.clear(1, 0xFF00_FF00, 1.0, 0);
            r.present(true);
            let green = r
                .read_back()
                .is_some_and(|i| i.rgba[..4] == [0, 255, 0, 255]);
            println!(
                "<<drawn {green} software {} {:?}>>",
                gpu_in_use().unwrap().software,
                take_gpu_trouble()
            );
        }
    }
}

fn run(how: &str, vars: &[(&str, &str)]) -> String {
    let out = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "child", "--nocapture"])
        .env_remove("WGPU_BACKEND")
        .env_remove("RS3_GPU_TEST")
        .env(CHILD, how)
        .envs(vars.iter().copied())
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    let said = text.split_once("<<").and_then(|(_, t)| t.split_once(">>"));
    let err = String::from_utf8_lossy(&out.stderr);
    said.unwrap_or_else(|| panic!("the child said nothing: {text}\n{err}"))
        .0
        .to_string()
}

fn no_gpu_here() -> bool {
    let skip = std::env::var_os("RS3_SKIP_GPU_TESTS").is_some() || !d3d8::gpu_available();
    if skip {
        eprintln!("skipping: no GPU");
    }
    skip
}

/// OpenGL may work on this machine: it must not stand in for Vulkan.
#[cfg(target_os = "linux")]
#[test]
fn without_a_working_vulkan_driver_the_player_is_told_so() {
    let d = std::env::temp_dir().join(format!("rs3-gpu-start-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    let write = |name: &str, text: &str| {
        std::fs::write(d.join(name), text).unwrap();
        d.join(name).to_str().unwrap().to_string()
    };
    let broken_library = r#"{"file_format_version":"1.0.0","ICD":{"library_path":"/nowhere/libgone.so","api_version":"1.3.0"}}"#;
    let cases = [
        d.join("not-there.json").to_str().unwrap().to_string(),
        write("empty.json", ""),
        write("broken.json", "{ this is no json"),
        write("library-gone.json", broken_library),
    ];
    for file in &cases {
        let said = run("", &[("VK_DRIVER_FILES", file), ("VK_ICD_FILENAMES", file)]);
        assert!(
            said.starts_with("The game cannot start: no working Vulkan driver was found"),
            "{file}: {said}"
        );
        assert!(said.contains("Vulkan package"), "{said}");
        assert!(!said.contains("Parent device"), "{said}");
    }
    std::fs::remove_dir_all(&d).unwrap();
}

#[test]
fn no_adapter_at_all_is_a_missing_driver() {
    let said = run("", &[("RS3_GPU_TEST", "none")]);
    assert!(
        said.starts_with("The game cannot start: no working ")
            && said.ends_with("(no GPU adapter)"),
        "{said}"
    );
}

#[test]
fn an_incomplete_driver_is_named() {
    if no_gpu_here() || gpu_in_use().unwrap().software {
        return;
    }
    let said = run("", &[("RS3_GPU_TEST", "hidden")]);
    assert!(said.contains("is not complete enough"), "{said}");
    assert!(said.contains(&gpu_in_use().unwrap().card), "{said}");
}

/// A device that asks for more than the adapter has: the library's own refusal.
#[test]
fn a_card_that_lacks_something_is_named() {
    if no_gpu_here() {
        return;
    }
    let said = run("", &[("RS3_GPU_TEST", "refuse")]);
    assert!(
        said.contains("lacks something that the game needs"),
        "{said}"
    );
    let used = gpu_in_use().unwrap();
    assert!(
        said.contains(&used.card) && said.contains(&used.driver),
        "{said}"
    );
    assert!(
        said.contains("max_texture_dimension_2d"),
        "the reason is there for a report: {said}"
    );
}

/// The crash report names the adapter in use: not the one of an earlier renderer.
#[test]
fn a_failed_start_leaves_no_card_in_use() {
    if no_gpu_here() {
        return;
    }
    assert_eq!(run("again", &[]), "None");
}

#[test]
fn a_software_driver_draws_and_is_known_as_one() {
    if no_gpu_here() {
        return;
    }
    let said = run("", &[("RS3_GPU_TEST", "software")]);
    assert_eq!(said, "drawn true software true None");
}

/// The real one, where Mesa's is installed.
#[cfg(target_os = "linux")]
#[test]
fn mesas_software_driver_is_used_when_there_is_no_other() {
    let dir = std::path::Path::new("/usr/share/vulkan/icd.d");
    let found = ["lvp_icd.json", "lvp_icd.x86_64.json"]
        .map(|f| dir.join(f))
        .into_iter()
        .find(|f| f.exists());
    let Some(lvp) = found.filter(|_| std::env::var_os("RS3_SKIP_GPU_TESTS").is_none()) else {
        eprintln!("skipping: no lavapipe");
        return;
    };
    let lvp = lvp.to_str().unwrap();
    let said = run("", &[("VK_DRIVER_FILES", lvp), ("VK_ICD_FILENAMES", lvp)]);
    assert_eq!(said, "drawn true software true None");
}

/// Without the check the game ran on behind a picture that no longer changed.
#[test]
fn a_device_lost_in_play_ends_the_run_with_the_reason() {
    if no_gpu_here() {
        return;
    }
    let said = run("threaded", &[("RS3_GPU_TEST", "lost:20")]);
    assert!(said.starts_with("true Some("), "{said}");
    assert!(
        said.contains("stopped responding") && said.contains("lost: true"),
        "{said}"
    );
    assert!(said.contains(&gpu_in_use().unwrap().card), "{said}");
    // And a device that we let go of is not a lost one.
    assert_eq!(run("threaded", &[]), "false None");
}
