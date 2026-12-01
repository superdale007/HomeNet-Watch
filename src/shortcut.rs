//! A menu entry so HomeNet Watch can be found like any installed program:
//! Windows Start menu (and so Windows search), the Mac Applications folder
//! (Launchpad and Spotlight), or the Linux app menu. Everything is in the
//! person's own folders, so no administrator rights are needed and in-app
//! updates keep working.

use std::path::PathBuf;

fn exe() -> String {
    std::env::current_exe().map(|p| p.to_string_lossy().to_string()).unwrap_or_default()
}

/// What the menu is called on this system.
pub fn menu_name() -> &'static str {
    if cfg!(windows) {
        "Start menu"
    } else if cfg!(target_os = "macos") {
        "Applications folder"
    } else {
        "app menu"
    }
}

/// Where the entry lives.
pub fn path() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join("Microsoft\\Windows\\Start Menu\\Programs\\HomeNet Watch.lnk"))
    }
    #[cfg(target_os = "macos")]
    {
        std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Applications/HomeNet Watch.app"))
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let base = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))?;
        Some(base.join("applications/homenet-watch.desktop"))
    }
}

pub fn exists() -> bool {
    path().map(|p| p.exists()).unwrap_or(false)
}

/// The app's icon as a square picture of `n` pixels (gold tile, roof and pulse line).
pub fn icon_rgba(n: u32) -> Vec<u8> {
    let s = n as f32 / 32.0;
    let mut px = vec![0u8; (n * n * 4) as usize];
    let gold = [0xE9u8, 0xB6, 0x3B];
    let dark = [0x11u8, 0x19, 0x26];
    let roof = [(6.0f32, 15.0f32), (16.0, 6.0), (26.0, 15.0)];
    let pulse = [(5.0f32, 21.0f32), (11.0, 21.0), (14.0, 16.0), (18.0, 27.0), (21.0, 21.0), (27.0, 21.0)];
    let seg_dist = |p: (f32, f32), a: (f32, f32), b: (f32, f32)| {
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let t = (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
        ((p.0 - a.0 - t * dx).powi(2) + (p.1 - a.1 - t * dy).powi(2)).sqrt()
    };
    // 3x3 samples per pixel for smooth edges
    for y in 0..n {
        for x in 0..n {
            let (mut tile, mut line) = (0.0f32, 0.0f32);
            for sy in 0..3 {
                for sx in 0..3 {
                    let fx = (x as f32 + (sx as f32 + 0.5) / 3.0) / s;
                    let fy = (y as f32 + (sy as f32 + 0.5) / 3.0) / s;
                    let r = 6.0;
                    let (cx, cy) = (fx.clamp(r, 32.0 - r), fy.clamp(r, 32.0 - r));
                    if (fx - cx).powi(2) + (fy - cy).powi(2) <= r * r {
                        tile += 1.0 / 9.0;
                        let d = roof.windows(2).chain(pulse.windows(2)).map(|w| seg_dist((fx, fy), w[0], w[1])).fold(f32::MAX, f32::min);
                        if d <= 1.25 {
                            line += 1.0 / 9.0;
                        }
                    }
                }
            }
            if tile > 0.0 {
                let i = ((y * n + x) * 4) as usize;
                let k = if tile > 0.0 { line / tile } else { 0.0 };
                for c in 0..3 {
                    px[i + c] = (gold[c] as f32 * (1.0 - k) + dark[c] as f32 * k).round() as u8;
                }
                px[i + 3] = (tile * 255.0).round() as u8;
            }
        }
    }
    px
}

/// The icon as a PNG file.
pub fn icon_png(n: u32) -> Vec<u8> {
    let img = image::RgbaImage::from_raw(n, n, icon_rgba(n)).expect("icon size");
    let mut out = std::io::Cursor::new(Vec::new());
    let _ = img.write_to(&mut out, image::ImageFormat::Png);
    out.into_inner()
}

/// A Windows .ico holding one 256-pixel PNG picture.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn icon_ico() -> Vec<u8> {
    let png = icon_png(256);
    let mut v = vec![0, 0, 1, 0, 1, 0]; // icon file, one picture
    v.extend_from_slice(&[0, 0, 0, 0, 1, 0, 32, 0]); // 256x256, 32-bit colour
    v.extend_from_slice(&(png.len() as u32).to_le_bytes());
    v.extend_from_slice(&22u32.to_le_bytes());
    v.extend_from_slice(&png);
    v
}

/// A Mac .icns holding 256 and 512-pixel PNG pictures.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn icon_icns() -> Vec<u8> {
    let mut body = vec![];
    for (kind, n) in [(b"ic08", 256u32), (b"ic09", 512u32)] {
        let png = icon_png(n);
        body.extend_from_slice(kind);
        body.extend_from_slice(&((png.len() + 8) as u32).to_be_bytes());
        body.extend_from_slice(&png);
    }
    let mut v = b"icns".to_vec();
    v.extend_from_slice(&((body.len() + 8) as u32).to_be_bytes());
    v.extend_from_slice(&body);
    v
}

/// Create (or refresh) the menu entry for this copy of the program. Returns where it went.
pub fn add() -> Result<String, String> {
    let p = path().ok_or("Couldn't find your menu folder")?;
    let me = exe();
    if me.is_empty() {
        return Err("Couldn't tell where this program is".into());
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let ico = crate::model::data_dir().join("homenet-watch.ico");
        let _ = std::fs::create_dir_all(crate::model::data_dir());
        std::fs::write(&ico, icon_ico()).map_err(|e| e.to_string())?;
        if let Some(d) = p.parent() {
            std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
        }
        let dir = std::path::Path::new(&me).parent().map(|d| d.to_string_lossy().to_string()).unwrap_or_default();
        // Windows' built-in shortcut maker, through PowerShell (paths passed safely via environment).
        let script = "$s = (New-Object -ComObject WScript.Shell).CreateShortcut($env:HNW_LNK); \
            $s.TargetPath = $env:HNW_EXE; $s.WorkingDirectory = $env:HNW_DIR; $s.IconLocation = $env:HNW_ICO + ',0'; \
            $s.Description = 'Home network monitor by DDID'; $s.Save()";
        let out = std::process::Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", script])
            .env("HNW_LNK", &p)
            .env("HNW_EXE", &me)
            .env("HNW_DIR", &dir)
            .env("HNW_ICO", &ico)
            .creation_flags(0x0800_0000)
            .output()
            .map_err(|e| format!("Couldn't run Windows' shortcut maker: {}", e))?;
        if !p.exists() {
            let err = String::from_utf8_lossy(&out.stderr).lines().find(|l| !l.trim().is_empty()).unwrap_or("unknown reason").trim().to_string();
            return Err(format!("Windows didn't create the shortcut ({})", err));
        }
    }
    #[cfg(target_os = "macos")]
    {
        use std::os::unix::fs::PermissionsExt;
        let contents = p.join("Contents");
        std::fs::create_dir_all(contents.join("MacOS")).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(contents.join("Resources")).map_err(|e| e.to_string())?;
        let plist = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\"><dict>\n<key>CFBundleName</key><string>HomeNet Watch</string>\n<key>CFBundleDisplayName</key><string>HomeNet Watch</string>\n<key>CFBundleIdentifier</key><string>com.daledumbsitdown.homenetwatch.launcher</string>\n<key>CFBundleExecutable</key><string>launch</string>\n<key>CFBundleIconFile</key><string>icon</string>\n<key>CFBundlePackageType</key><string>APPL</string>\n<key>LSUIElement</key><false/>\n</dict></plist>\n";
        std::fs::write(contents.join("Info.plist"), plist).map_err(|e| e.to_string())?;
        let launcher = contents.join("MacOS/launch");
        let quoted = me.replace('\'', "'\\''");
        std::fs::write(&launcher, format!("#!/bin/sh\nexec '{}' \"$@\"\n", quoted)).map_err(|e| e.to_string())?;
        std::fs::set_permissions(&launcher, std::fs::Permissions::from_mode(0o755)).map_err(|e| e.to_string())?;
        std::fs::write(contents.join("Resources/icon.icns"), icon_icns()).map_err(|e| e.to_string())?;
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let icon = crate::model::data_dir().join("homenet-watch.png");
        let _ = std::fs::create_dir_all(crate::model::data_dir());
        std::fs::write(&icon, icon_png(256)).map_err(|e| e.to_string())?;
        if let Some(d) = p.parent() {
            std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
        }
        let entry = format!(
            "[Desktop Entry]\nType=Application\nName=HomeNet Watch\nComment=Home network monitor by DDID\nExec=\"{}\"\nIcon={}\nCategories=Network;Monitor;\nTerminal=false\n",
            me,
            icon.display()
        );
        std::fs::write(&p, entry).map_err(|e| e.to_string())?;
    }
    Ok(p.display().to_string())
}

/// Take the menu entry away (the program itself stays where it is).
pub fn remove() -> Result<(), String> {
    let Some(p) = path() else { return Ok(()) };
    if !p.exists() {
        return Ok(());
    }
    let r = if p.is_dir() { std::fs::remove_dir_all(&p) } else { std::fs::remove_file(&p) };
    r.map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icon_files_are_well_formed() {
        let png = icon_png(64);
        assert_eq!(&png[1..4], b"PNG");
        let ico = icon_ico();
        assert_eq!(&ico[0..4], &[0, 0, 1, 0]);
        assert_eq!(&ico[22..26], &[0x89, b'P', b'N', b'G']);
        let icns = icon_icns();
        assert_eq!(&icns[0..4], b"icns");
        assert_eq!(u32::from_be_bytes([icns[4], icns[5], icns[6], icns[7]]) as usize, icns.len());
        // corners are see-through, the middle of the tile is gold
        let px = icon_rgba(64);
        assert_eq!(px[3], 0);
        let mid = ((10 * 64 + 32) * 4) as usize;
        assert!(px[mid + 3] == 255);
    }
}

#[cfg(test)]
mod live {
    // Makes a real shortcut in a scratch folder: APPDATA=<scratch> cargo test shortcut::live -- --ignored
    #[test]
    #[ignore]
    fn makes_and_removes_the_entry() {
        let p = super::path().unwrap();
        println!("entry: {}", p.display());
        super::add().unwrap();
        assert!(p.exists());
        super::remove().unwrap();
        assert!(!p.exists());
    }
}
