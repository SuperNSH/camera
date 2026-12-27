use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

const SOURCES: &str = "android/src";
const MIN_API: &str = "26";

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed={SOURCES}");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("android") {
        return;
    }
    for name in ["ANDROID_HOME", "ANDROID_SDK_ROOT", "JAVA_HOME"] {
        println!("cargo:rerun-if-env-changed={name}");
    }
    let sdk = sdk();
    let android_jar = newest(&sdk.join("platforms"), "android.jar");
    let d8 = newest(&sdk.join("build-tools"), "lib/d8.jar");
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("cargo sets OUT_DIR"));
    let classes = out.join("classes");
    let _ = fs::remove_dir_all(&classes);
    fs::create_dir_all(&classes).expect("create the class directory");

    run(Command::new(java_tool("javac"))
        .args(["--release", "11", "-encoding", "UTF-8", "-classpath"])
        .arg(&android_jar)
        .arg("-d")
        .arg(&classes)
        .args(files(Path::new(SOURCES), "java")));
    run(Command::new(java_tool("java"))
        .arg("-cp")
        .arg(&d8)
        .args(["com.android.tools.r8.D8", "--release", "--min-api", MIN_API])
        .arg("--lib")
        .arg(&android_jar)
        .arg("--output")
        .arg(&out)
        .args(files(&classes, "class")));
}

fn sdk() -> PathBuf {
    let named = ["ANDROID_HOME", "ANDROID_SDK_ROOT"]
        .iter()
        .find_map(env::var_os)
        .map(PathBuf::from);
    let usual = || {
        if cfg!(windows) {
            env::var_os("LOCALAPPDATA").map(|dir| PathBuf::from(dir).join("Android/Sdk"))
        } else if cfg!(target_os = "macos") {
            env::var_os("HOME").map(|dir| PathBuf::from(dir).join("Library/Android/sdk"))
        } else {
            env::var_os("HOME").map(|dir| PathBuf::from(dir).join("Android/Sdk"))
        }
    };
    named
        .or_else(usual)
        .filter(|path| path.is_dir())
        .expect("nsh-camera needs the Android SDK to compile its Java: set ANDROID_HOME")
}

fn newest(dir: &Path, file: &str) -> PathBuf {
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.join(file).is_file())
        .max_by_key(|path| version(path))
        .unwrap_or_else(|| panic!("no {file} under {}", dir.display()))
        .join(file)
}

fn version(path: &Path) -> Vec<u32> {
    path.file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default()
        .split(|character: char| !character.is_ascii_digit())
        .filter_map(|part| part.parse().ok())
        .collect()
}

fn java_tool(name: &str) -> PathBuf {
    let file = format!("{name}{}", env::consts::EXE_SUFFIX);
    env::var_os("JAVA_HOME")
        .map(|home| PathBuf::from(home).join("bin").join(&file))
        .filter(|path| path.is_file())
        .unwrap_or_else(|| PathBuf::from(file))
}

fn files(dir: &Path, extension: &str) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for entry in fs::read_dir(dir).expect("read the sources").flatten() {
        let path = entry.path();
        if path.is_dir() {
            found.extend(files(&path, extension));
        } else if path.extension().is_some_and(|ext| ext == extension) {
            found.push(path);
        }
    }
    found.sort();
    found
}

fn run(command: &mut Command) {
    let status = command
        .status()
        .unwrap_or_else(|error| panic!("cannot run {command:?}: {error}. Is a JDK installed?"));
    assert!(status.success(), "{command:?} failed with {status}");
}
