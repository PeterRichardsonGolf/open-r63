//! What a bug report says about the computer. Nothing here names it or its user.

use serde_json::Value;

/// The system, its processor and its graphics card.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Computer {
    /// `Fedora Linux 44, kernel 7.1.0`, `Windows 10.0.26100`.
    pub system: String,
    pub processor: String,
    /// As the system names it; the session knows it better.
    pub graphics: Option<String>,
    pub platform: Platform,
}

/// The choices of the form's "Platform".
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Platform {
    Linux,
    SteamDeck,
    Windows,
    #[default]
    Other,
}

impl Platform {
    /// The same words as in the form.
    pub fn in_form(self) -> &'static str {
        match self {
            Self::Linux => "Linux (x86-64 PC)",
            Self::SteamDeck => "Steam Deck",
            Self::Windows => "Windows",
            Self::Other => "Other",
        }
    }
}

impl Computer {
    pub fn here() -> Self {
        let read = |p: &str| std::fs::read_to_string(p).unwrap_or_default().trim().to_string();
        let threads = std::thread::available_parallelism().map_or(0, usize::from);
        let platform = if cfg!(windows) {
            Platform::Windows
        } else if cfg!(not(target_os = "linux")) {
            Platform::Other
        } else if is_deck(&read("/sys/devices/virtual/dmi/id/product_name")) {
            Platform::SteamDeck
        } else {
            Platform::Linux
        };
        let system = if cfg!(windows) {
            format!("Windows {}", crate::devenv::native_marker::windows_build())
        } else {
            let name = of_release(&read("/etc/os-release")).unwrap_or_else(|| std::env::consts::OS.into());
            match read("/proc/sys/kernel/osrelease") {
                kernel if kernel.is_empty() => name,
                kernel => format!("{name}, kernel {kernel}"),
            }
        };
        Self {
            system,
            processor: format!("{}, {threads} threads", processor()),
            graphics: graphics(),
            platform,
        }
    }
}

/// The two that Valve made.
fn is_deck(product: &str) -> bool {
    ["Jupiter", "Galileo"].contains(&product)
}

/// The name in `/etc/os-release`.
fn of_release(text: &str) -> Option<String> {
    let value = |key: &str| text.lines().find_map(|l| l.strip_prefix(key));
    let name = value("PRETTY_NAME=").or_else(|| value("NAME="))?;
    Some(name.trim_matches(['"', '\'']).to_string())
}

/// The name that the processor gives itself.
#[cfg(target_arch = "x86_64")]
fn processor() -> String {
    use std::arch::x86_64::__cpuid;
    const FIRST: u32 = 0x8000_0002;
    let mut words: Vec<u32> = Vec::new();
    #[allow(unused_unsafe)]
    // SAFETY: every x86-64 processor has `cpuid`, and it says how far it can be asked.
    unsafe {
        if __cpuid(0x8000_0000).eax < FIRST + 2 {
            return "x86-64".into();
        }
        for n in FIRST..FIRST + 3 {
            let r = __cpuid(n);
            words.extend([r.eax, r.ebx, r.ecx, r.edx]);
        }
    }
    let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).take_while(|b| *b != 0).collect();
    let name = String::from_utf8_lossy(&bytes);
    name.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(not(target_arch = "x86_64"))]
fn processor() -> String {
    std::env::consts::ARCH.into()
}

/// What stands in the session's `gpu` event and in the crash report's `graphics` line.
pub(super) fn of_session(gpu: &Value) -> Option<String> {
    let text = |key: &str| gpu.get(key).and_then(Value::as_str).filter(|t| !t.is_empty());
    let mut out = text("card")?.to_string();
    for (what, key) in [("driver", "driver"), ("over", "backend")] {
        if let Some(t) = text(key) {
            out += &format!(", {what} {t}");
        }
    }
    if gpu.get("software").and_then(Value::as_bool) == Some(true) {
        out += ", drawn by the processor";
    }
    Some(out)
}

#[cfg(target_os = "linux")]
fn graphics() -> Option<String> {
    let text = |p: std::path::PathBuf| std::fs::read_to_string(p).ok().map(|t| t.trim().to_string());
    let mut cards: Vec<_> = std::fs::read_dir("/sys/class/drm").ok()?.flatten().map(|e| e.file_name()).collect();
    cards.sort();
    let mut out: Vec<String> = Vec::new();
    for card in cards.iter().filter_map(|c| c.to_str()) {
        // `card1`, not its outputs, `card1-DP-1`.
        if !card.strip_prefix("card").is_some_and(|n| n.bytes().all(|b| b.is_ascii_digit())) {
            continue;
        }
        let device = std::path::Path::new("/sys/class/drm").join(card).join("device");
        let (Some(vendor), Some(id)) = (text(device.join("vendor")), text(device.join("device"))) else {
            continue;
        };
        let driver = std::fs::read_link(device.join("driver")).ok();
        let driver = driver.as_ref().and_then(|d| d.file_name()).map(|d| d.to_string_lossy().into_owned());
        out.push(card_text(&vendor, &id, driver.as_deref()));
    }
    let nvidia = text("/proc/driver/nvidia/version".into());
    out.extend(nvidia.and_then(|t| t.lines().next().map(str::to_string)));
    (!out.is_empty()).then(|| out.join("; "))
}

/// A card that is only known by its numbers.
#[cfg(any(target_os = "linux", test))]
fn card_text(vendor: &str, id: &str, driver: Option<&str>) -> String {
    let maker = match vendor {
        "0x1002" => "AMD",
        "0x10de" => "NVIDIA",
        "0x8086" => "Intel",
        v => v,
    };
    format!("{maker} card {id}, kernel driver {}", driver.unwrap_or("none"))
}

/// From the registry, with the program that Windows has for it.
#[cfg(windows)]
fn graphics() -> Option<String> {
    use std::os::windows::process::CommandExt as _;
    const CLASS: &str = r"HKLM\SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}";
    /// No console window comes up.
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let out = std::process::Command::new("reg")
        .args(["query", CLASS, "/s"])
        .stdin(std::process::Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?;
    of_registry(&String::from_utf8_lossy(&out.stdout))
}

#[cfg(not(any(windows, target_os = "linux")))]
fn graphics() -> Option<String> {
    None
}

/// The cards and their drivers in what `reg query` says.
#[cfg(any(windows, test))]
fn of_registry(text: &str) -> Option<String> {
    let mut cards: Vec<(String, String)> = Vec::new();
    let (mut card, mut driver) = (None, None);
    for line in text.lines().chain(["HKEY_END"]) {
        if line.starts_with("HKEY_") {
            if let Some(card) = card.take() {
                cards.push((card, driver.take().unwrap_or_else(|| "unknown".into())));
            }
            driver = None;
        }
        let mut parts = line.trim().splitn(3, "    ");
        if let (Some(name), Some("REG_SZ"), Some(value)) = (parts.next(), parts.next(), parts.next()) {
            match name {
                "DriverDesc" => card = Some(value.trim().to_string()),
                "DriverVersion" => driver = Some(value.trim().to_string()),
                _ => {}
            }
        }
    }
    let cards: Vec<String> = cards.iter().map(|(c, d)| format!("{c}, driver {d}")).collect();
    (!cards.is_empty()).then(|| cards.join("; "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_computer_has_a_system_and_a_processor() {
        let c = Computer::here();
        assert!(!c.system.is_empty() && !c.processor.starts_with(','), "{c:?}");
        assert!(!c.processor.contains('\0'));
        if cfg!(target_os = "linux") {
            assert_ne!(c.platform, Platform::Windows);
        }
    }

    #[test]
    fn the_name_of_a_linux() {
        let text = "NAME=\"Example\"\nVERSION_ID=4\nPRETTY_NAME=\"Example Linux 4\"\n";
        assert_eq!(of_release(text).unwrap(), "Example Linux 4");
        assert_eq!(of_release("NAME=Example").unwrap(), "Example");
        assert_eq!(of_release(""), None);
        assert!(is_deck("Galileo") && !is_deck("Galileo 2"));
    }

    #[test]
    fn a_card_as_the_session_and_as_the_system_name_it() {
        let gpu = serde_json::json!({"card": "Example 5", "driver": "made 1.2", "backend": "Vulkan", "software": false});
        assert_eq!(of_session(&gpu).unwrap(), "Example 5, driver made 1.2, over Vulkan");
        assert_eq!(of_session(&Value::Null), None);
        assert_eq!(card_text("0x1002", "0x73bf", Some("amdgpu")), "AMD card 0x73bf, kernel driver amdgpu");
        let said = "\r\nHKEY_LOCAL_MACHINE\\X\\0000\r\n    DriverDesc    REG_SZ    Example RTX 9\r\n    \
                    InfPath    REG_SZ    a.inf\r\n    DriverVersion    REG_SZ    32.0.1\r\n\r\n\
                    HKEY_LOCAL_MACHINE\\X\\0000\\Sub\r\n    Y    REG_DWORD    0x1\r\n\
                    HKEY_LOCAL_MACHINE\\X\\0001\r\n    DriverDesc    REG_SZ    Other 1\r\n";
        assert_eq!(of_registry(said).unwrap(), "Example RTX 9, driver 32.0.1; Other 1, driver unknown");
        assert_eq!(of_registry("ERROR"), None);
    }
}
