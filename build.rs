use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::SystemTime;

const WATCHED_FILES: &[&str] = &[
    "index.html",
    "package.json",
    "bun.lock",
    "tsconfig.json",
    "vite.config.ts",
    "components.json",
];

const LOCK_STAMP_FILE: &str = ".tumaa-lock-stamp";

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

    let node_modules = web_dir.join("node_modules");
    let stamp_path = node_modules.join(LOCK_STAMP_FILE);
    if needs_bun_install(&web_dir, &node_modules, &stamp_path) {
        run_bun(&web_dir, &["install", "--frozen-lockfile"]);
        if let Err(err) = fs::write(&stamp_path, b"ok") {
            panic!(
                "Failed to write lockfile stamp {}: {err}",
                stamp_path.display()
            );
        }
    }

    run_bun(&web_dir, &["run", "build"]);

    if !dist_index.exists() {
        panic!(
            "Frontend build finished without creating {}.",
            dist_index.display()
        );
    }
}

fn needs_bun_install(web_dir: &Path, node_modules: &Path, stamp_path: &Path) -> bool {
    if !node_modules.is_dir() {
        return true;
    }
    let Some(stamp_mtime) = modified_time(stamp_path) else {
        return true;
    };
    for file in ["package.json", "bun.lock"] {
        let path = web_dir.join(file);
        if let Some(mtime) = modified_time(&path) {
            if mtime > stamp_mtime {
                return true;
            }
        }
    }
    false
}

fn modified_time(path: &Path) -> Option<SystemTime> {
    fs::metadata(path).ok().and_then(|m| m.modified().ok())
}

fn watch_dir_recursive(dir: &Path) {
    println!("cargo:rerun-if-changed={}", dir.display());

    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };

    let mut items: Vec<(PathBuf, fs::FileType)> = entries
        .filter_map(|e| {
            let entry = e.ok()?;
            let ft = entry.file_type().ok()?;
            Some((entry.path(), ft))
        })
        .collect();
    items.sort_by(|a, b| a.0.cmp(&b.0));

    for (path, ft) in items {
        if ft.is_symlink() {
            continue;
        }
        if ft.is_dir() {
            watch_dir_recursive(&path);
        } else {
            println!("cargo:rerun-if-changed={}", path.display());
        }
    }
}

fn run_bun(web_dir: &Path, args: &[&str]) {
    let cmd_desc = format!("bun {}", args.join(" "));
    let output = Command::new("bun")
        .args(args)
        .current_dir(web_dir)
        .output()
        .unwrap_or_else(|err| {
            panic!(
                "Failed to run `{cmd_desc}` in {}: {err}. Install Bun (https://bun.sh) or set TUMAA_SKIP_WEB_BUILD=1 with a prebuilt web/dist/.",
                web_dir.display()
            )
        });

    if !output.status.success() {
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        panic!(
            "`{cmd_desc}` failed with exit status {} in {}.\nstdout:\n{stdout}\nstderr:\n{stderr}\nFix the error above or set TUMAA_SKIP_WEB_BUILD=1 with a prebuilt web/dist/.",
            output.status,
            web_dir.display()
        );
    }
}
