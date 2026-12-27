//! How the window is drawn: by the graphics card, else by the processor. When neither opens a
//! window, a message box says why and how to play without the launcher.

use std::path::Path;

/// Says how to draw: `software`; and, to try the ways out, `fail-gpu` and `fail-all`.
pub const VARIABLE: &str = "OPEN_R63_RENDERER";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Renderer {
    Gpu,
    Processor,
}

impl Renderer {
    /// Slint's name for it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Gpu => "femtovg",
            Self::Processor => "software",
        }
    }
}

/// How this process draws, and whether its window is to fail (the reason).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Attempt {
    pub renderer: Renderer,
    pub fail: Option<&'static str>,
    /// [`VARIABLE`] for the next process, when this one cannot open its window.
    pub next: Option<&'static str>,
}

const ASKED: &str = "it was asked to fail";

/// From the value of [`VARIABLE`]. A window system can be started once in a process, so the next
/// way to draw needs a new one.
pub fn attempt(variable: Option<&str>) -> Attempt {
    let (renderer, fail, next) = match variable {
        Some("software") => (Renderer::Processor, None, None),
        Some("fail-software") => (Renderer::Processor, Some(ASKED), None),
        Some("fail-gpu") => (Renderer::Gpu, Some(ASKED), Some("software")),
        Some("fail-all") => (Renderer::Gpu, Some(ASKED), Some("fail-software")),
        _ => (Renderer::Gpu, None, Some("software")),
    };
    Attempt {
        renderer,
        fail,
        next,
    }
}

/// Why no window opened, for the player: without the place in the window library's source, which is
/// a path on the computer that built it (`os error at <file>:<line>: `).
pub fn reason(why: &str) -> String {
    let Some((before, rest)) = why.split_once("os error at ") else {
        return why.into();
    };
    let mut ends = rest.match_indices(": ").map(|(i, _)| i);
    let end = ends.find(|i| {
        let line = rest[..*i].rsplit_once(':').map_or("", |(_, line)| line);
        !line.is_empty() && line.bytes().all(|b| b.is_ascii_digit())
    });
    end.map_or(why.into(), |i| format!("{before}{}", &rest[i + 2..]))
}

/// What the message box says when no window opens. `profile`: the name of its file, and the one to
/// show.
pub fn no_window(why: &str, rs3: &Path, profile: Option<(&str, &str)>) -> String {
    let rs3 = rs3.display();
    let (profile, start) = match profile {
        Some((file, shown)) if file != crate::facts::VANILLA => (file, format!("Start {shown}")),
        _ => (crate::facts::VANILLA, "Start the game".into()),
    };
    // The library's own words for a system without a desktop, or without the libraries of one.
    let no_desktop = ["xlib", "X server", "DISPLAY"];
    let hint = if no_desktop.iter().any(|w| why.contains(w)) {
        "It needs a desktop (X11 or Wayland) and the libraries that come with one."
    } else {
        "An update of the graphics driver may help."
    };
    let why = why.trim_end_matches('.');
    format!(
        "Open-R63 could not open its window: {why}.\n\n{hint} \
         You can still play. {start} from a terminal with:\n\n\"{rs3}\" play --profile \"{profile}\""
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_processor_comes_after_the_graphics_card_and_then_the_message() {
        let mut steps = Vec::new();
        let mut variable = Some("fail-all");
        loop {
            let a = attempt(variable);
            steps.push((a.renderer, a.fail.is_some()));
            variable = a.next;
            if variable.is_none() {
                break;
            }
        }
        assert_eq!(steps, [(Renderer::Gpu, true), (Renderer::Processor, true)]);
        let after_gpu = attempt(attempt(Some("fail-gpu")).next);
        assert_eq!(
            (after_gpu.renderer, after_gpu.fail),
            (Renderer::Processor, None)
        );
        let usual = attempt(None);
        assert_eq!((usual.renderer, usual.fail), (Renderer::Gpu, None));
        assert_eq!(attempt(usual.next), after_gpu);
    }

    #[test]
    fn the_message_says_why_and_how_to_play() {
        let text = no_window(
            "no display",
            Path::new("/opt/rs3"),
            Some(("Iron Wrath", "Iron Wrath")),
        );
        assert!(text.contains("no display"));
        assert!(text.ends_with("\"/opt/rs3\" play --profile \"Iron Wrath\""));
        assert!(no_window("x", Path::new("rs3"), None).ends_with("\"vanilla\""));
    }

    /// The command needs the name of the file, and the player knows another one.
    #[test]
    fn the_message_says_the_name_that_players_know() {
        let mod_profile = Some(("overhaul", "RvS: Community Edition"));
        let text = no_window("no display", Path::new("rs3"), mod_profile);
        assert!(
            text.contains("Start RvS: Community Edition from a terminal"),
            "{text}"
        );
        assert!(text.ends_with("play --profile \"overhaul\""), "{text}");
    }

    /// The window library names the place in its own source, on the computer that built it.
    #[test]
    fn the_reason_names_no_file_of_the_build() {
        for (said, want) in [
            (
                "Error initializing: os error at /build/lib/x11/mod.rs:788: no X server",
                "Error initializing: no X server",
            ),
            (r"os error at D:\b\mod.rs:12: gone: really", "gone: really"),
            ("os error at sea", "os error at sea"),
            ("no display", "no display"),
        ] {
            assert_eq!(reason(said), want);
        }
    }

    #[test]
    fn a_driver_is_only_named_where_there_is_a_desktop() {
        let text = |why| no_window(why, Path::new("rs3"), None);
        for why in [
            "Failed to load one of xlib's shared libraries",
            "Failed to open connection to X server",
            "neither WAYLAND_DISPLAY nor WAYLAND_SOCKET nor DISPLAY is set.",
        ] {
            assert!(!text(why).contains("driver"), "{why}");
            assert!(text(why).contains("needs a desktop"), "{why}");
        }
        assert!(text("no OpenGL context").contains("graphics driver"));
    }
}
