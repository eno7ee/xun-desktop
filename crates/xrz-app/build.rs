use std::env;
use std::path::PathBuf;

const APP_NAME: &str = "XUN Desktop";
const APP_BINARY: &str = "xrz-app";

fn main() {
    println!("cargo:rustc-check-cfg=cfg(embedded_misans)");
    println!("cargo:rerun-if-env-changed=XRZ_MISANS_PATH");
    if env::var_os("XRZ_MISANS_PATH").is_some() {
        println!("cargo:rustc-cfg=embedded_misans");
    }
    println!("cargo:rerun-if-changed=assets/app-icon.ico");
    println!("cargo:rerun-if-env-changed=CARGO_PKG_VERSION");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let out = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    let icon = manifest.join("assets").join("app-icon.ico");
    let icon = icon.to_string_lossy().replace('\\', "/");
    let version = env::var("CARGO_PKG_VERSION").unwrap_or_default();
    let major = env!("CARGO_PKG_VERSION_MAJOR");
    let minor = env!("CARGO_PKG_VERSION_MINOR");
    let patch = env!("CARGO_PKG_VERSION_PATCH");
    let (binary, build) = if env::var_os("CARGO_FEATURE_EMBEDDED_UI").is_some() {
        println!("cargo:rerun-if-changed=../../nsh.json");
        let config: serde_json::Value =
            serde_json::from_str(include_str!("../../nsh.json")).expect("应用清单");
        let build = u16::try_from(config["build"].as_u64().expect("构建号")).expect("文件版本");
        (APP_NAME, build)
    } else {
        (APP_BINARY, 0)
    };

    let source = format!(
        "#define VOS_NT_WINDOWS32 0x00040004L\n\
         #define VFT_APP 0x00000001L\n\
         \n\
         1 ICON \"{icon}\"\n\
         \n\
         1 VERSIONINFO\n\
         FILEVERSION {major},{minor},{patch},{build}\n\
         PRODUCTVERSION {major},{minor},{patch},0\n\
         FILEOS VOS_NT_WINDOWS32\n\
         FILETYPE VFT_APP\n\
         BEGIN\n\
         BLOCK \"StringFileInfo\"\n\
         BEGIN\n\
         BLOCK \"080404B0\"\n\
         BEGIN\n\
         VALUE \"CompanyName\", \"{APP_NAME}\"\n\
         VALUE \"FileDescription\", \"{APP_NAME}\"\n\
         VALUE \"FileVersion\", \"{version}\"\n\
         VALUE \"InternalName\", \"{binary}\"\n\
         VALUE \"OriginalFilename\", \"{binary}.exe\"\n\
         VALUE \"ProductName\", \"{APP_NAME}\"\n\
         VALUE \"ProductVersion\", \"{version}\"\n\
         END\n\
         END\n\
         BLOCK \"VarFileInfo\"\n\
         BEGIN\n\
         VALUE \"Translation\", 0x0804, 0x04B0\n\
         END\n\
         END\n"
    );
    let generated = out.join("windows.rc");
    std::fs::write(&generated, source).expect("写入生成的 windows.rc");

    let result = embed_resource::compile_for(&generated, [APP_BINARY], embed_resource::NONE);
    if !matches!(result, embed_resource::CompilationResult::Ok) {
        panic!("Windows 资源编译失败，构建不会产出带图标与版本信息的可执行文件：{result}");
    }
}
