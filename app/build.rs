use std::{collections::BTreeMap, env, fmt::Write, fs, path::PathBuf};

// Expand the catalog to literals, so static labels stay &'static str and
// format! checks the names and types of parameters at each call site.
fn compile_messages() {
    const PATH: &str = "locales/pt-BR.json";
    println!("cargo:rerun-if-changed={PATH}");
    let catalog: BTreeMap<String, BTreeMap<String, String>> =
        serde_json::from_str(&fs::read_to_string(PATH).expect(PATH))
            .expect("invalid pt-BR catalog");
    let mut code = String::from("macro_rules! tr {\n");
    for (group, messages) in catalog {
        for (key, text) in messages {
            for part in [&group, &key] {
                assert!(
                    part.starts_with(|c: char| c.is_ascii_lowercase())
                        && part
                            .bytes()
                            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_'),
                    "invalid message key {group}.{key}"
                );
            }
            assert!(!text.trim().is_empty(), "empty message {group}.{key}");
            if text.contains('{') {
                writeln!(
                    code,
                    "({group}.{key}, $($args:tt)+) => {{ format!({text:?}, $($args)+) }};"
                )
                .unwrap();
            } else {
                writeln!(code, "({group}.{key}) => {{ {text:?} }};").unwrap();
            }
        }
    }
    code.push_str("}\n");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    fs::write(out.join("messages.rs"), code).unwrap();
}

fn main() {
    compile_messages();
    #[cfg(target_os = "windows")]
    {
        println!("cargo:rerun-if-changed=assets/telinha.ico");
        println!("cargo:rerun-if-changed=assets/telinha-live.ico");
        println!("cargo:rerun-if-changed=assets/windows.rc");
        embed_resource::compile("assets/windows.rc", embed_resource::NONE)
            .manifest_required()
            .expect("ícone Windows da telinha");
    }
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo:rerun-if-changed=src/app_icon_macos.m");
        cc::Build::new()
            .file("src/app_icon_macos.m")
            .flag("-fobjc-arc")
            .compile("telinha_app_icon");
        println!("cargo:rustc-link-lib=framework=AppKit");
        // Load WebRTC's Objective-C categories (notably NSString+StdString).
        // A binary-only link argument avoids rebuilding every dependency.
        println!("cargo:rustc-link-arg=-ObjC");
    }
}
