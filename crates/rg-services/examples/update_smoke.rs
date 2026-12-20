//! Runs the real updater pipeline against a public repository, without installing anything:
//! check the latest release, then (with `--download`) download, verify and stage its exe, and
//! delete the staged file again.
//!
//! ```text
//! cargo run -p rg-services --example update_smoke -- owner/repo ExePrefix- [--download]
//! ```

use rg_services::updater::{CheckMode, UpdateStatus, Updater, UpdaterConfig};
use rg_services::version::Version;
use std::sync::Arc;
use std::time::{Duration, Instant};

fn wait(updater: &Updater) -> UpdateStatus {
    let t = Instant::now();
    while updater.is_busy() {
        std::thread::sleep(Duration::from_millis(50));
    }
    let status = updater.status();
    println!("  … {:.1} s", t.elapsed().as_secs_f32());
    status
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (Some(repo), Some(prefix)) = (args.first(), args.get(1)) else {
        eprintln!("usage: update_smoke <owner/repo> <exe prefix> [--download]");
        std::process::exit(2);
    };
    let config = UpdaterConfig {
        product_name: "UpdateSmoke".into(),
        current_version: Version::new(0, 0, 0),
        default_repo: repo.clone(),
        repo_env_var: "UPDATE_SMOKE_REPO".into(),
        exe_prefix: prefix.clone(),
        asset_kind: rg_services::release::AssetKind::current(),
        self_update: true,
        user_agent: "RustGuitar-update-smoke".into(),
        cache_path: None,
    };
    let mut updater = Updater::new(config, Arc::new(|| {}));
    println!("checking {repo}");
    updater.check(CheckMode::Manual);
    let status = wait(&updater);
    println!("{status:#?}");
    if args.iter().any(|a| a == "--download") && matches!(status, UpdateStatus::Available(_)) {
        println!("downloading");
        updater.download_and_stage();
        let status = wait(&updater);
        println!("{status:#?}");
        let staging = std::env::current_exe().unwrap().with_file_name("UpdateSmoke-update-staging.exe");
        let temp = std::env::temp_dir().join("UpdateSmoke-update-staging.exe");
        for p in [staging, temp] {
            if p.exists() {
                println!("staged {} ({} bytes), removing it", p.display(), std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0));
                let _ = std::fs::remove_file(p);
            }
        }
    }
}
