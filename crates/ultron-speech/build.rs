use std::path::{Path, PathBuf};

fn has_model_files(root: &Path) -> bool {
    root.join("c16").join("encoder.int8.onnx").is_file()
        && root.join("c16").join("decoder.onnx").is_file()
        && root.join("c16").join("joiner.int8.onnx").is_file()
        && root.join("vad").join("silero_vad.onnx").is_file()
        && root.join("tokens.txt").is_file()
}

fn main() {
    println!("cargo::rustc-check-cfg=cfg(embed_seda_tiny)");

    let manifest_dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap_or_default());
    let repo_root = manifest_dir
        .parent()
        .and_then(Path::parent)
        .unwrap_or(&manifest_dir);

    let candidates = [
        repo_root
            .join("build")
            .join("models")
            .join("speech")
            .join("seda-tiny"),
        repo_root
            .join(".spike")
            .join("s2-kws")
            .join("models")
            .join("seda-tiny"),
    ];

    for dir in candidates {
        if has_model_files(&dir) {
            println!("cargo::rustc-cfg=embed_seda_tiny");
            println!(
                "cargo::rustc-env=ULTRON_EMBED_SEDA_ENCODER={}",
                dir.join("c16").join("encoder.int8.onnx").display()
            );
            println!(
                "cargo::rustc-env=ULTRON_EMBED_SEDA_DECODER={}",
                dir.join("c16").join("decoder.onnx").display()
            );
            println!(
                "cargo::rustc-env=ULTRON_EMBED_SEDA_JOINER={}",
                dir.join("c16").join("joiner.int8.onnx").display()
            );
            println!(
                "cargo::rustc-env=ULTRON_EMBED_SEDA_VAD={}",
                dir.join("vad").join("silero_vad.onnx").display()
            );
            println!(
                "cargo::rustc-env=ULTRON_EMBED_SEDA_TOKENS={}",
                dir.join("tokens.txt").display()
            );
            println!(
                "cargo::rerun-if-changed={}",
                dir.join("tokens.txt").display()
            );
            return;
        }
    }
}
