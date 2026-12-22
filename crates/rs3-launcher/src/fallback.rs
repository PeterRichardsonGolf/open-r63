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

/// What the message box says when no window opens.
pub fn no_window(why: &str, rs3: &Path, profile: Option<&str>) -> String {
    let rs3 = rs3.display();
    let profile = profile.unwrap_or(crate::facts::VANILLA);
    format!(
        "Open-R63 could not open its window: {why}.\n\nAn update of the graphics driver may help. \
         You can still play. Start the game from a terminal with:\n\n\"{rs3}\" play --profile \"{profile}\""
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
        let text = no_window("no display", Path::new("/opt/rs3"), Some("Iron Wrath"));
        assert!(text.contains("no display"));
        assert!(text.ends_with("\"/opt/rs3\" play --profile \"Iron Wrath\""));
        assert!(no_window("x", Path::new("rs3"), None).ends_with("\"vanilla\""));
    }
}
