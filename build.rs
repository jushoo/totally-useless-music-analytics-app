use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const WATCHED_FILES: &[&str] = &[
    "index.html",
    "package.json",
    "bun.lock",
    "tsconfig.json",
    "vite.config.ts",
    "components.json",
];

fn main() {
    let manifest_dir = PathBuf::from(
        env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR must be set by Cargo"),
    );
    let web_dir = manifest_dir.join("web");
    let dist_index = web_dir.join("dist").join("index.html");

    println!("cargo:rerun-if-env-changed=TUMAA_SKIP_WEB_BUILD");

    for file in WATCHED_FILES {
        let path = web_dir.join(file);
        if path.exists() {
            println!("cargo:rerun-if-changed={}", path.display());
        }
    }

    let src_dir = web_dir.join("src");
    if src_dir.is_dir() {
        watch_dir_recursive(&src_dir);
    }

    if env::var("TUMAA_SKIP_WEB_BUILD").as_deref() == Ok("1") {
        if dist_index.exists() {
            return;
        }
        panic!(
            "TUMAA_SKIP_WEB_BUILD=1 was set, but {} is missing. Build the frontend in web/ first.",
            dist_index.display()
        );
    }

    if !web_dir.join("node_modules").exists() {
        run_bun(&web_dir, &["install", "--frozen-lockfile"]);
    }

    run_bun(&web_dir, &["run", "build"]);

    if !dist_index.exists() {
        panic!(
            "Frontend build finished without creating {}.",
            dist_index.display()
        );
    }
}

fn watch_dir_recursive(dir: &Path) {
    println!("cargo:rerun-if-changed={}", dir.display());

    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };

    let mut paths: Vec<PathBuf> = entries.filter_map(|e| e.ok().map(|e| e.path())).collect();
    paths.sort();

    for path in paths {
        if path.is_dir() {
            watch_dir_recursive(&path);
        } else {
            println!("cargo:rerun-if-changed={}", path.display());
        }
    }
}

fn run_bun(web_dir: &Path, args: &[&str]) {
    let cmd_desc = format!("bun {}", args.join(" "));
    let status = Command::new("bun")
        .args(args)
        .current_dir(web_dir)
        .status()
        .unwrap_or_else(|err| {
            panic!(
                "Failed to run `{cmd_desc}` in {}: {err}. Install Bun (https://bun.sh) or set TUMAA_SKIP_WEB_BUILD=1 with a prebuilt web/dist/.",
                web_dir.display()
            )
        });

    if !status.success() {
        panic!(
            "`{cmd_desc}` failed with exit status {status} in {}. Fix the error above or set TUMAA_SKIP_WEB_BUILD=1 with a prebuilt web/dist/.",
            web_dir.display()
        );
    }
}
