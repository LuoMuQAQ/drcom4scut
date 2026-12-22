//! 构建脚本：嵌入 Windows manifest 和图标资源。

fn main() {
    println!("cargo:rustc-env=TIDELINK_PRODUCT_NAME={}", product_name());
    println!("cargo:rustc-check-cfg=cfg(embed_payload)");
    println!("cargo:rerun-if-env-changed=DRCOM_GUI_EXE");
    println!("cargo:rerun-if-env-changed=DRCOM_UNINSTALL_EXE");
    if let (Ok(gui), Ok(un)) = (
        std::env::var("DRCOM_GUI_EXE"),
        std::env::var("DRCOM_UNINSTALL_EXE"),
    ) {
        if !gui.is_empty() && !un.is_empty() {
            println!("cargo:rerun-if-changed={gui}");
            println!("cargo:rerun-if-changed={un}");
            println!("cargo:rustc-cfg=embed_payload");
            println!("cargo:rustc-env=DRCOM_GUI_EXE={gui}");
            println!("cargo:rustc-env=DRCOM_UNINSTALL_EXE={un}");
        }
    }
    // 仅在 Windows 平台下编译资源
    if std::env::var("CARGO_CFG_TARGET_OS").unwrap() == "windows" {
        // 嵌入 manifest：comctl32 v6 + PerMonitorV2 DPI 感知
        // Only the client starts elevated. Setup must capture the original user
        // before elevating its worker; uninstall already has an explicit runas flow.
        for (binary, level) in [
            ("drcom4scutGUI", "requireAdministrator"),
            ("drcom4scut-Setup", "asInvoker"),
            ("uninstall", "asInvoker"),
        ] {
            embed_manifest(binary, level);
        }

        // 通知 cargo 在 resources 目录变化时重新构建
        println!("cargo:rerun-if-changed=resources/");
    }
}

fn product_name() -> &'static str {
    include_str!("resources/product-name.txt").trim()
}

fn embed_manifest(binary: &str, level: &str) {
    // 生成 manifest 内容
    let manifest = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <assemblyIdentity
    type="win32"
    name="@BINARY@"
    version="@VERSION@"
    processorArchitecture="amd64"/>

  <description>@PRODUCT@</description>

  <!-- 请求管理员权限（用于开机启动计划任务） -->
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3">
    <security>
      <requestedPrivileges>
        <requestedExecutionLevel level="@LEVEL@" uiAccess="false"/>
      </requestedPrivileges>
    </security>
  </trustInfo>

  <!-- 启用 ComCtl32 v6 (视觉样式) -->
  <dependency>
    <dependentAssembly>
      <assemblyIdentity
        type="win32"
        name="Microsoft.Windows.Common-Controls"
        version="6.0.0.0"
        processorArchitecture="amd64"
        publicKeyToken="6595b64144ccf1df"
        language="*"/>
    </dependentAssembly>
  </dependency>

  <!-- DPI 感知：PerMonitorV2 -->
  <application xmlns="urn:schemas-microsoft-com:asm.v3">
    <windowsSettings>
      <dpiAware xmlns="http://schemas.microsoft.com/SMI/2005/WindowsSettings">true</dpiAware>
      <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness>
    </windowsSettings>
  </application>

  <!-- Windows 10+ 兼容性 -->
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1">
    <application>
      <supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/> <!-- Windows 10 -->
      <supportedOS Id="{35138b9a-5d96-4fbd-8e2d-a2440225f93a}"/> <!-- Windows 7 -->
    </application>
  </compatibility>
</assembly>
"#;
    let manifest = manifest
        .replace("@BINARY@", binary)
        .replace("@LEVEL@", level)
        .replace("@PRODUCT@", product_name())
        .replace(
            "@VERSION@",
            &format!("{}.0", std::env::var("CARGO_PKG_VERSION").unwrap()),
        );

    // 写入临时 manifest 文件
    let out_dir = std::env::var("OUT_DIR").unwrap();
    let manifest_path = std::path::Path::new(&out_dir).join(format!("{binary}.manifest"));
    std::fs::write(&manifest_path, manifest).expect("无法写入 manifest");

    embed_resources(binary, &manifest_path);
}

fn find_windows_rc() -> Option<std::path::PathBuf> {
    if let Some(rc) = std::env::var_os("RC") {
        let path = std::path::PathBuf::from(rc);
        if path.is_file() {
            return Some(path);
        }
    }
    if std::process::Command::new("rc.exe")
        .arg("/?")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok()
    {
        return Some(std::path::PathBuf::from("rc.exe"));
    }
    let mut roots = Vec::new();
    if let Some(sdk) = std::env::var_os("WindowsSdkDir") {
        roots.push(std::path::PathBuf::from(sdk));
    }
    if let Some(pf86) = std::env::var_os("ProgramFiles(x86)") {
        roots.push(std::path::PathBuf::from(pf86).join("Windows Kits").join("10"));
    }
    if let Some(pf) = std::env::var_os("ProgramFiles") {
        roots.push(std::path::PathBuf::from(pf).join("Windows Kits").join("10"));
    }
    for root in roots {
        let bin = root.join("bin");
        let mut versions: Vec<_> = std::fs::read_dir(&bin)
            .ok()
            .into_iter()
            .flatten()
            .flatten()
            .filter(|entry| entry.path().is_dir())
            .filter_map(|entry| {
                let name = entry.file_name().into_string().ok()?;
                let parts: Vec<u32> = name
                    .split('.')
                    .map(|p| p.parse().ok())
                    .collect::<Option<_>>()?;
                if parts.len() == 4 {
                    Some((parts, entry.path().join("x64").join("rc.exe")))
                } else {
                    None
                }
            })
            .filter(|(_, rc)| rc.is_file())
            .collect();
        versions.sort_by(|a, b| b.0.cmp(&a.0));
        if let Some((_, rc)) = versions.into_iter().next() {
            return Some(rc);
        }
        let fallback = bin.join("x64").join("rc.exe");
        if fallback.is_file() {
            return Some(fallback);
        }
    }
    None
}

fn embed_resources(binary: &str, manifest_path: &std::path::Path) {
    use std::io::Write;

    let out_dir = std::env::var("OUT_DIR").unwrap();
    let manifest_dir = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    let rc_path = std::path::Path::new(&out_dir).join(format!("{binary}.rc"));
    let version = std::env::var("CARGO_PKG_VERSION").unwrap();
    let version_quad = format!("{version}.0");
    let version_nums = version_quad.replace('.', ",");
    let product = product_name();
    let description = match binary {
        "drcom4scut-Setup" => format!("{product} Setup"),
        "uninstall" => format!("{product} Uninstaller"),
        _ => product.to_owned(),
    };

    // Pure-ASCII .rc so Windows SDK rc.exe is immune to host ANSI code pages.
    let rc_content = format!(
        r#"
// Manifest
1 24 "{}"

// App icon
1 ICON "resources/app.ico"

// License for the embedded eye / eye-off SVG artwork.
102 RCDATA "resources/lucide-LICENSE"

// Full OFL/copyright notice travels with each standalone executable.
103 RCDATA "resources/fonts/NOTICE.txt"

1 VERSIONINFO
FILEVERSION {version_nums}
PRODUCTVERSION {version_nums}
FILEOS 0x40004
FILETYPE 1
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904b0"
    BEGIN
      VALUE "ProductName", "{product}\0"
      VALUE "FileDescription", "{description}\0"
      VALUE "FileVersion", "{version_quad}\0"
      VALUE "ProductVersion", "{version_quad}\0"
      VALUE "OriginalFilename", "{binary}.exe\0"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x0409, 1200
  END
END
"#,
        manifest_path.display().to_string().replace('\\', "\\\\")
    );

    let mut rc_file = std::fs::File::create(&rc_path).expect("无法创建 .rc 文件");
    rc_file
        .write_all(rc_content.as_bytes())
        .expect("无法写入 .rc 文件");

    let gnu = std::env::var("CARGO_CFG_TARGET_ENV").unwrap() == "gnu";
    let ext = if gnu { "o" } else { "res" };
    let obj_path = std::path::Path::new(&out_dir).join(format!("{binary}.{ext}"));
    let status = if gnu {
        std::process::Command::new("windres")
            .current_dir(&manifest_dir)
            .arg(&rc_path)
            .arg(&obj_path)
            .status()
    } else {
        let rc_exe = find_windows_rc()
            .expect("未找到 Windows SDK rc.exe：请安装 Windows 10/11 SDK 或设置 RC 环境变量");
        std::process::Command::new(rc_exe)
            .current_dir(&manifest_dir)
            .arg("/nologo")
            .arg("/c")
            .arg("65001")
            .arg("/fo")
            .arg(&obj_path)
            .arg(&rc_path)
            .status()
    };

    match status {
        Ok(s) if s.success() => {
            println!("cargo:rustc-link-arg-bin={binary}={}", obj_path.display());
            if binary == "uninstall" {
                // The uninstall/setup UI uses comctl32 v6 task dialogs. Give
                // the non-elevated test/measurement targets the same activation
                // context while keeping their asInvoker manifest.
                println!("cargo:rustc-link-arg-examples={}", obj_path.display());
                // Unit tests need the same visual styles/DPI resources, but must
                // remain asInvoker. Only the cfg(test) library links this archive.
                if !gnu {
                    // link.exe accepts .res as a direct linker input. The
                    // GNU resource archive has no symbols for MSVC to pull.
                    std::fs::write(
                        std::path::Path::new(&out_dir).join("test_resources.rs"),
                        format!(
                            r#"#[link(name = {:?}, modifiers = "+verbatim")] extern "C" {{}}"#,
                            obj_path
                        ),
                    )
                    .unwrap();
                    return;
                }
                let archive = std::path::Path::new(&out_dir).join("libtest_resources.a");
                let status = std::process::Command::new("ar")
                    .arg("crs")
                    .arg(&archive)
                    .arg(&obj_path)
                    .status()
                    .expect("无法启动 ar");
                assert!(status.success(), "无法构建单元测试资源");
                println!("cargo:rustc-link-search=native={out_dir}");
            }
        }
        _ => {
            let tool = if gnu { "windres" } else { "rc.exe" };
            panic!("{tool} 调用失败：不能发布缺少权限清单和图标的 {binary}");
        }
    }
}
