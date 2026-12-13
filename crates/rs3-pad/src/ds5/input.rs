//! Which input source feeds each DualSense feature: SDL when it exposes the feature, our own
//! hidraw parser when it does not. The probe (`examples/probe.rs --ds5`) fills [`SdlHas`] from
//! what it actually saw, and [`probe_summary`] prints the one line to record.

/// What SDL was seen to deliver on the real pad.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SdlHas {
    pub gyro: bool,
    pub touch: bool,
    pub touch_click: bool,
    pub mute: bool,
}

/// Where one feature's input comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Sdl,
    Hidraw,
}

/// The chosen source per feature.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sources {
    pub gyro: Source,
    pub touch: Source,
    pub touch_click: Source,
    pub mute: Source,
}

impl Sources {
    /// SDL for everything it gives; hidraw for the rest.
    pub fn decide(has: SdlHas) -> Sources {
        let pick = |b: bool| if b { Source::Sdl } else { Source::Hidraw };
        Sources {
            gyro: pick(has.gyro),
            touch: pick(has.touch),
            touch_click: pick(has.touch_click),
            mute: pick(has.mute),
        }
    }

    /// True when any feature needs our own hidraw input parser.
    pub fn needs_hidraw(&self) -> bool {
        [self.gyro, self.touch, self.touch_click, self.mute].contains(&Source::Hidraw)
    }
}

fn yes(b: bool) -> &'static str {
    if b {
        "yes"
    } else {
        "no"
    }
}

/// The one line the probe ends with, to paste into the result doc.
pub fn probe_summary(has: SdlHas, labels: [&str; 4]) -> String {
    let parser = if Sources::decide(has).needs_hidraw() {
        "needed"
    } else {
        "not-needed"
    };
    format!(
        "PROBE ds5 sdl: gyro={} touch={} click={} mute={} labels={} hidraw-parser={}",
        yes(has.gyro),
        yes(has.touch),
        yes(has.touch_click),
        yes(has.mute),
        labels.join(","),
        parser
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sdl_is_used_for_what_it_gives() {
        let all = SdlHas {
            gyro: true,
            touch: true,
            touch_click: true,
            mute: true,
        };
        let s = Sources::decide(all);
        assert!(matches!(
            (s.gyro, s.touch, s.touch_click, s.mute),
            (Source::Sdl, Source::Sdl, Source::Sdl, Source::Sdl)
        ));
        assert!(!s.needs_hidraw());
        let s = Sources::decide(SdlHas {
            touch: false,
            ..all
        });
        assert!(matches!(s.touch, Source::Hidraw) && s.needs_hidraw());
    }

    #[test]
    fn the_probe_summary_is_one_line_to_paste() {
        let has = SdlHas {
            gyro: true,
            touch: false,
            touch_click: true,
            mute: true,
        };
        assert_eq!(
            probe_summary(has, ["CROSS", "CIRCLE", "SQUARE", "TRIANGLE"]),
            "PROBE ds5 sdl: gyro=yes touch=no click=yes mute=yes labels=CROSS,CIRCLE,SQUARE,TRIANGLE hidraw-parser=needed"
        );
    }

    #[test]
    fn nothing_missing_says_not_needed() {
        let all = SdlHas {
            gyro: true,
            touch: true,
            touch_click: true,
            mute: true,
        };
        assert!(probe_summary(all, ["A", "B", "X", "Y"]).ends_with("hidraw-parser=not-needed"));
    }
}
