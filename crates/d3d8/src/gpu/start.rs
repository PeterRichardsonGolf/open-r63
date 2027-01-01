//! Which graphics device draws the game, and what the player is told when there is none, when it
//! is only a software driver, or when it is lost in play.
//!
//! Every adapter of the allowed backends is tried, the fastest kind first, until one opens. The
//! backends are Vulkan, on Windows also Direct3D 12, and Metal on macOS; `WGPU_BACKEND` names
//! others. OpenGL is not one of them: wgpu's OpenGL draws a surface with several textures wrong
//! (a wall with its light map), and shows nothing in a window without more work.
//!
//! `RS3_GPU_TEST` makes the cases happen on any machine: `none` (no adapter), `hidden` (only a
//! driver that says it is incomplete), `refuse` (every adapter lacks something), `software` (only
//! a software driver; where there is none, the card counts as one), `lost` or `lost:<n>` (the
//! device is lost at present n).

use std::fmt;
use std::sync::{Arc, Mutex, OnceLock};

use wgpu::DeviceType;

/// Why the game has no graphics device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GpuTrouble {
    /// For the player: what is wrong and what to do.
    pub text: String,
    /// For a report: what the graphics library said.
    pub detail: String,
    /// The device was lost in play; otherwise none could be opened.
    pub lost: bool,
}

impl fmt::Display for GpuTrouble {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}\n({})", self.text, self.detail)
    }
}

/// The adapter that draws the game.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GpuInUse {
    pub card: String,
    pub driver: String,
    pub backend: String,
    /// A driver that draws with the processor: the game is slow.
    pub software: bool,
}

static TROUBLE: Mutex<Option<GpuTrouble>> = Mutex::new(None);
static IN_USE: Mutex<Option<GpuInUse>> = Mutex::new(None);

/// The last trouble, once.
pub fn take_gpu_trouble() -> Option<GpuTrouble> {
    TROUBLE.lock().unwrap_or_else(|e| e.into_inner()).take()
}

/// The adapter of the last renderer made; none when the last try to make one failed.
pub fn gpu_in_use() -> Option<GpuInUse> {
    IN_USE.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// What the player is told while a software driver draws the game.
pub fn software_notice() -> String {
    software_text(std::env::consts::OS)
}

fn software_text(os: &str) -> String {
    format!(
        "No working driver for a graphics card was found, so the processor draws the game and it \
         will be slow. {}",
        advice(os)
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cause {
    /// No adapter at all.
    NoDriver,
    /// The driver itself says that it is not a complete one.
    Incomplete,
    /// No adapter can show a picture in the window.
    NoWindow,
    /// An adapter is there, but lacks something that the renderer needs.
    Lacks,
    /// An adapter is there, but its driver fails to start.
    Fails,
    Lost,
}

fn advice(os: &str) -> &'static str {
    match os {
        "windows" => {
            "Install the newest driver from the maker of your graphics card (AMD, Intel or \
             NVIDIA), then restart the computer."
        }
        "macos" => "Install the newest system update, then restart the computer.",
        _ => {
            "Install or update the driver of your graphics card together with its Vulkan package, \
             then restart the computer."
        }
    }
}

/// `card`: its name, with the driver when that is known.
fn text(cause: Cause, card: Option<&str>, os: &str) -> String {
    let card = card.map(|c| format!(" ({c})")).unwrap_or_default();
    let advice = advice(os);
    let needs = match os {
        "windows" => "Vulkan or DirectX 12",
        "macos" => "Metal",
        _ => "Vulkan",
    };
    match cause {
        Cause::NoDriver => format!(
            "The game cannot start: no working {needs} driver was found for your graphics \
             card{card}. {advice} A card that is too old for {needs} cannot run the game."
        ),
        Cause::Incomplete => format!(
            "The game cannot start: the {needs} driver of your graphics card{card} is not complete \
             enough. {advice}"
        ),
        Cause::NoWindow => format!(
            "The game cannot start: the driver of your graphics card{card} cannot show a picture \
             in the game's window. {advice}"
        ),
        Cause::Lacks => format!(
            "The game cannot start: your graphics card{card} or its driver lacks something that \
             the game needs. {advice} If that does not help, the card is too old for the game."
        ),
        Cause::Fails => format!(
            "The game cannot start: the driver of your graphics card{card} does not work. {advice}"
        ),
        Cause::Lost => format!(
            "The game had to stop: your graphics card{card} stopped responding. This can happen \
             when its driver is updated, when the computer wakes from sleep, or when the card \
             gets too hot. Start the game again. If it happens often, install the newest {}.",
            // A Mac gets its drivers with the system.
            if os == "macos" { "system update" } else { "driver" }
        ),
    }
}

/// Keeps the trouble for [`take_gpu_trouble`].
fn trouble(cause: Cause, card: Option<&str>, detail: String) -> GpuTrouble {
    let t = GpuTrouble {
        text: text(cause, card, std::env::consts::OS),
        detail,
        lost: cause == Cause::Lost,
    };
    *TROUBLE.lock().unwrap_or_else(|e| e.into_inner()) = Some(t.clone());
    t
}

/// The window has no surface for any backend.
pub(super) fn no_surface(why: &wgpu::CreateSurfaceError) -> String {
    trouble(Cause::NoWindow, None, format!("window surface: {why}")).to_string()
}

/// The adapter said that it can show a picture in the window, but knows no way to do it.
pub(super) fn no_way_to_present(adapter: &wgpu::Adapter) -> String {
    present_trouble(&adapter.get_info()).to_string()
}

fn present_trouble(info: &wgpu::AdapterInfo) -> GpuTrouble {
    let detail = "the GPU cannot present to this window".into();
    trouble(Cause::NoWindow, Some(&card_and_driver(info)), detail)
}

/// What `RS3_GPU_TEST` asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ask {
    Nothing,
    None,
    Hidden,
    Refuse,
    Software,
    Lost(u64),
}

fn ask(variable: Option<&str>) -> Ask {
    match variable {
        Some("none") => Ask::None,
        Some("hidden") => Ask::Hidden,
        Some("refuse") => Ask::Refuse,
        Some("software") => Ask::Software,
        Some("lost") => Ask::Lost(1),
        Some(v) => v
            .strip_prefix("lost:")
            .and_then(|n| n.parse().ok())
            .map_or(Ask::Nothing, Ask::Lost),
        None => Ask::Nothing,
    }
}

fn asked() -> Ask {
    ask(std::env::var("RS3_GPU_TEST").ok().as_deref())
}

/// The wgpu instance on `backends` (`"none"`: none; empty: ours, or `WGPU_BACKEND`).
pub(super) fn instance(backends: &str) -> wgpu::Instance {
    let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
    desc.backends = wgpu::Backends::PRIMARY;
    let mut desc = desc.with_env();
    match backends {
        "" => {}
        "none" => desc.backends = wgpu::Backends::empty(),
        list => desc.backends = wgpu::Backends::from_comma_list(list),
    }
    wgpu::Instance::new(desc)
}

/// A device that draws, and the word of its loss.
pub(super) struct Opened {
    pub adapter: wgpu::Adapter,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub lost: Lost,
    /// As [`GpuInUse::software`].
    pub software: bool,
}

/// Opens the best adapter that works, and can present to `surface` when there is one.
pub(super) fn open(
    instance: &wgpu::Instance,
    surface: Option<&wgpu::Surface<'_>>,
) -> Result<Opened, GpuTrouble> {
    let ask = asked();
    // A report must not name the adapter of an earlier renderer when this try fails.
    *IN_USE.lock().unwrap_or_else(|e| e.into_inner()) = None;
    let mut all = pollster::block_on(instance.enumerate_adapters(wgpu::Backends::all()));
    if matches!(ask, Ask::None | Ask::Hidden) {
        all.clear();
    }
    if all.is_empty() {
        return Err(nothing_found(ask));
    }
    let cpu = |a: &wgpu::Adapter| a.get_info().device_type == DeviceType::Cpu;
    if ask == Ask::Software && all.iter().any(cpu) {
        all.retain(cpu);
    }
    all.sort_by_key(|a| rank(a.get_info().device_type));
    let first = card_and_driver(&all[0].get_info());
    if let Some(s) = surface {
        // One can say yes and then know no picture format for it.
        all.retain(|a| a.is_surface_supported(s) && s.get_default_config(a, 1, 1).is_some());
    }
    let mut failed: Option<(Cause, String)> = None;
    let mut detail = Vec::new();
    for adapter in all {
        let info = adapter.get_info();
        let mut desc = super::device_descriptor(&adapter);
        if ask == Ask::Refuse {
            desc.required_limits.max_texture_dimension_2d = u32::MAX;
        }
        match pollster::block_on(adapter.request_device(&desc)) {
            Ok((device, queue)) => {
                super::log_gpu_errors(&device);
                let used = in_use(&info, ask == Ask::Software);
                eprintln!(
                    "[d3d8] GPU adapter: {} ({:?}, {:?}), driver {}",
                    info.name, info.backend, info.device_type, used.driver
                );
                if used.software {
                    eprintln!("[d3d8] {}", software_notice());
                }
                let lost = Lost::of(&device, card_and_driver(&info), ask);
                let software = used.software;
                *IN_USE.lock().unwrap_or_else(|e| e.into_inner()) = Some(used);
                return Ok(Opened {
                    adapter,
                    device,
                    queue,
                    lost,
                    software,
                });
            }
            Err(e) => {
                let line = format!("GPU device: {} ({:?}): {e}", info.name, info.backend);
                eprintln!("[d3d8] {line}");
                detail.push(line);
                // Its kind is not public: "Limit ... is better than allowed", "Unsupported features".
                let e = e.to_string();
                let lacks = e.contains("imit") || e.contains("eatures");
                failed.get_or_insert((
                    if lacks { Cause::Lacks } else { Cause::Fails },
                    card_and_driver(&info),
                ));
            }
        }
    }
    Err(match failed {
        Some((cause, card)) => trouble(cause, Some(&card), detail.join("; ")),
        None => trouble(
            Cause::NoWindow,
            Some(&first),
            "no GPU adapter for the window".into(),
        ),
    })
}

/// No adapter: looks whether a driver was hidden because it is incomplete, and for the card's name.
fn nothing_found(ask: Ask) -> GpuTrouble {
    let named = |backends, flags| {
        let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
        (desc.backends, desc.flags) = (backends, flags);
        let i = wgpu::Instance::new(desc);
        let all = pollster::block_on(i.enumerate_adapters(wgpu::Backends::all()));
        best_card(all.iter().map(wgpu::Adapter::get_info))
    };
    let plain = wgpu::InstanceFlags::empty();
    let detail = "no GPU adapter".to_string();
    let hidden = || {
        named(
            wgpu::Backends::PRIMARY,
            wgpu::InstanceFlags::ALLOW_UNDERLYING_NONCOMPLIANT_ADAPTER,
        )
    };
    let shown = || named(wgpu::Backends::PRIMARY, plain);
    if let Some(i) = incomplete(ask, hidden, shown) {
        return trouble(
            Cause::Incomplete,
            Some(&card_and_driver(&i)),
            format!("{detail}: hidden, not conformant"),
        );
    }
    // OpenGL often works where Vulkan does not, and knows the card.
    let card = named(wgpu::Backends::GL, plain).map(|i| card_name(&i.name).to_string());
    trouble(Cause::NoDriver, card.as_deref(), detail)
}

/// The card whose driver was hidden because it is incomplete. `hidden` looks for one among all
/// drivers, `shown` among the complete ones.
fn incomplete(
    ask: Ask,
    hidden: impl FnOnce() -> Option<wgpu::AdapterInfo>,
    shown: impl FnOnce() -> Option<wgpu::AdapterInfo>,
) -> Option<wgpu::AdapterInfo> {
    match ask {
        // The test is about a computer without any driver, whatever this one has.
        Ask::None => None,
        Ask::Hidden => hidden(),
        // Among the complete ones too: it is not hidden, `WGPU_BACKEND` left it out.
        _ => hidden().filter(|_| shown().is_none()),
    }
}

/// The card that [`open`] would try first; a software driver is none.
fn best_card(all: impl Iterator<Item = wgpu::AdapterInfo>) -> Option<wgpu::AdapterInfo> {
    all.filter(|i| i.device_type != DeviceType::Cpu)
        .min_by_key(|i| rank(i.device_type))
}

/// The order in which adapters are tried: wgpu's own for high performance.
fn rank(kind: DeviceType) -> u8 {
    match kind {
        DeviceType::DiscreteGpu => 1,
        DeviceType::IntegratedGpu => 2,
        DeviceType::Other => 3,
        DeviceType::VirtualGpu => 4,
        DeviceType::Cpu => 5,
    }
}

/// OpenGL adds the bus or the driver to the name: `GeForce X/PCIe/SSE2`, `Radeon X (radeonsi, ...)`.
fn card_name(name: &str) -> &str {
    let name = name.split("/PCIe").next().unwrap_or(name);
    name.split(" (").next().unwrap_or(name).trim()
}

fn driver(info: &wgpu::AdapterInfo) -> String {
    let parts = [info.driver.trim(), info.driver_info.trim()];
    let known: Vec<&str> = parts
        .into_iter()
        .filter(|p| !p.is_empty() && *p != "?")
        .collect();
    known.join(" ")
}

fn card_and_driver(info: &wgpu::AdapterInfo) -> String {
    match driver(info).as_str() {
        "" => info.name.clone(),
        d => format!("{}, driver {d}", info.name),
    }
}

fn in_use(info: &wgpu::AdapterInfo, as_software: bool) -> GpuInUse {
    GpuInUse {
        card: info.name.clone(),
        driver: driver(info),
        backend: format!("{:?}", info.backend).to_lowercase(),
        software: as_software || info.device_type == DeviceType::Cpu,
    }
}

/// Whether the device of a renderer is lost. Without this the game would run on behind a picture
/// that no longer changes: wgpu reports a loss only here.
pub(super) struct Lost {
    why: Arc<OnceLock<GpuTrouble>>,
    card: String,
    /// Presents until a test loses the device.
    test: Option<u64>,
}

impl Lost {
    fn of(device: &wgpu::Device, card: String, ask: Ask) -> Self {
        let why = Arc::new(OnceLock::new());
        let (told, name) = (why.clone(), card.clone());
        device.set_device_lost_callback(move |reason, message| {
            // Not when we let go of it ourselves.
            if reason != wgpu::DeviceLostReason::Destroyed {
                let _ = told.set(trouble(
                    Cause::Lost,
                    Some(&name),
                    format!("GPU device lost: {message}"),
                ));
            }
        });
        let test = match ask {
            Ask::Lost(n) => Some(n.max(1)),
            _ => None,
        };
        Self { why, card, test }
    }

    /// After each present. Panics with the reason when the device is gone: the render thread's
    /// panic ends the run.
    pub(super) fn check(&mut self, device: &wgpu::Device) {
        if let Some(n) = &mut self.test {
            *n -= 1;
            if *n == 0 {
                self.test = None;
                device.destroy();
                let _ = self.why.set(trouble(
                    Cause::Lost,
                    Some(&self.card),
                    "GPU device lost: asked by a test".into(),
                ));
            }
        }
        if let Some(t) = self.why.get() {
            panic!("{t}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [Cause; 6] = [
        Cause::NoDriver,
        Cause::Incomplete,
        Cause::NoWindow,
        Cause::Lacks,
        Cause::Fails,
        Cause::Lost,
    ];
    const CARD: &str = "Radeon X, driver radv 1.2";

    #[test]
    fn every_text_says_what_is_wrong_names_the_card_and_what_to_do() {
        for cause in ALL {
            for os in ["linux", "windows", "macos"] {
                let t = text(cause, Some(CARD), os);
                assert!(t.contains(&format!("({CARD})")), "{t}");
                let begins = if cause == Cause::Lost {
                    "The game had to stop: "
                } else {
                    "The game cannot start: "
                };
                assert!(t.starts_with(begins), "{t}");
                assert!(t.contains("nstall"), "{t}");
                assert!(!text(cause, None, os).contains("()"));
                for word in ["wgpu", "adapter", "backend", "Parent device", "  "] {
                    assert!(!t.contains(word), "{word}: {t}");
                }
            }
        }
    }

    #[test]
    fn each_system_gets_its_own_advice() {
        let no_driver = |os| text(Cause::NoDriver, None, os);
        assert!(no_driver("linux").contains("no working Vulkan driver"));
        assert!(no_driver("linux").contains("Vulkan package"));
        assert!(no_driver("windows").contains("Vulkan or DirectX 12 driver"));
        assert!(!no_driver("windows").contains("package"));
        assert!(
            software_text("linux").contains("slow")
                && software_text("linux").contains("Vulkan package")
        );
        assert!(
            software_text("windows").contains("slow")
                && !software_text("windows").contains("Vulkan")
        );
    }

    #[test]
    fn a_card_is_named_without_what_opengl_adds() {
        assert_eq!(
            card_name("NVIDIA GeForce RTX 5060/PCIe/SSE2"),
            "NVIDIA GeForce RTX 5060"
        );
        assert_eq!(
            card_name("AMD Radeon RX 6600 (radeonsi, navi23, LLVM 19)"),
            "AMD Radeon RX 6600"
        );
        assert_eq!(card_name("AMD TURKS"), "AMD TURKS");
    }

    #[test]
    fn a_driver_is_named_only_as_far_as_it_is_known() {
        let info = |driver: &str, more: &str| wgpu::AdapterInfo {
            name: "Card".into(),
            driver: driver.into(),
            driver_info: more.into(),
            ..wgpu::AdapterInfo::new(DeviceType::Cpu, wgpu::Backend::Vulkan)
        };
        assert_eq!(
            card_and_driver(&info("radv", "Mesa 26")),
            "Card, driver radv Mesa 26"
        );
        assert_eq!(card_and_driver(&info("32.0.1", "")), "Card, driver 32.0.1");
        assert_eq!(card_and_driver(&info("?", "?")), "Card");
        assert!(
            in_use(&info("", ""), false).software,
            "a Cpu adapter is a software driver"
        );
    }

    fn card(name: &str, kind: DeviceType) -> wgpu::AdapterInfo {
        wgpu::AdapterInfo {
            name: name.into(),
            ..wgpu::AdapterInfo::new(kind, wgpu::Backend::Vulkan)
        }
    }

    #[test]
    fn the_card_that_is_named_is_the_one_that_would_be_tried_first() {
        let name = |all: &[(&str, DeviceType)]| {
            best_card(all.iter().map(|(n, k)| card(n, *k))).map(|i| i.name)
        };
        let (soft, small) = (
            ("llvmpipe", DeviceType::Cpu),
            ("small", DeviceType::IntegratedGpu),
        );
        let big = ("big", DeviceType::DiscreteGpu);
        assert_eq!(name(&[soft, small, big]).as_deref(), Some("big"));
        assert_eq!(name(&[soft, small]).as_deref(), Some("small"));
        assert_eq!(name(&[soft]), None);
    }

    #[test]
    fn a_driver_is_incomplete_when_only_the_wider_search_finds_it() {
        let one = || Some(card("Card", DeviceType::DiscreteGpu));
        let is = |ask, hidden: bool, shown: bool| {
            incomplete(ask, || one().filter(|_| hidden), || one().filter(|_| shown)).is_some()
        };
        assert!(is(Ask::Nothing, true, false));
        assert!(!is(Ask::Nothing, true, true) && !is(Ask::Nothing, false, false));
        assert!(is(Ask::Hidden, true, true) && is(Ask::Hidden, true, false));
        assert!(!is(Ask::None, true, false), "no driver is asked for");
    }

    /// Without the record the run counts as a crash and not as a failed start.
    #[test]
    fn a_card_that_cannot_present_is_a_failed_start() {
        let t = present_trouble(&card("Radeon X", DeviceType::DiscreteGpu));
        assert!(t.text.starts_with("The game cannot start: ") && t.text.contains("Radeon X"));
        assert_eq!(take_gpu_trouble(), Some(t));
    }

    #[test]
    fn a_mac_is_not_told_to_install_a_driver() {
        for cause in ALL {
            let t = text(cause, None, "macos");
            assert!(t.contains("newest system update") && !t.contains("newest driver"), "{t}");
        }
        assert!(text(Cause::Lost, None, "windows").contains("newest driver"));
    }

    #[test]
    fn the_test_variable() {
        assert_eq!(ask(None), Ask::Nothing);
        assert_eq!(ask(Some("lost")), Ask::Lost(1));
        assert_eq!(ask(Some("lost:30")), Ask::Lost(30));
        assert_eq!(ask(Some("lost:x")), Ask::Nothing);
        assert_eq!(ask(Some("software")), Ask::Software);
    }
}
