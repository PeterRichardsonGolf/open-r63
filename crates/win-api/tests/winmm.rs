//! winmm waveOut over a mock sink: synthetic WAVEFORMATEX and WAVEHDR in guest memory.

mod common;

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use win_api::testing::{scratch, stdcall};
use win_api::{WaveFormat, WaveSink};
use x86_jit::Machine;

const WINMM: &str = "winmm.dll";
const WHDR_DONE: u32 = 1;
const WHDR_PREPARED: u32 = 2;
const WHDR_INQUEUE: u32 = 0x10;

/// format, data, gains, finished
type Voice = (WaveFormat, Vec<u8>, (f32, f32), bool);

#[derive(Default)]
struct Mock {
    next: u32,
    voices: BTreeMap<u32, Voice>,
    stopped: Vec<u32>,
}

struct MockSink(Rc<RefCell<Mock>>);

impl WaveSink for MockSink {
    fn start(&mut self, fmt: WaveFormat, data: &[u8], gains: (f32, f32)) -> u32 {
        let mut m = self.0.borrow_mut();
        m.next += 1;
        let id = m.next;
        m.voices.insert(id, (fmt, data.to_vec(), gains, false));
        id
    }
    fn finished(&mut self, voice: u32) -> bool {
        self.0.borrow().voices.get(&voice).is_none_or(|v| v.3)
    }
    fn position(&mut self, voice: u32) -> u32 {
        self.0.borrow().voices.get(&voice).map_or(0, |v| v.1.len() as u32 / 2)
    }
    fn stop(&mut self, voice: u32) {
        let mut m = self.0.borrow_mut();
        m.voices.remove(&voice);
        m.stopped.push(voice);
    }
    fn set_gains(&mut self, voice: u32, g: (f32, f32)) {
        if let Some(v) = self.0.borrow_mut().voices.get_mut(&voice) {
            v.2 = g;
        }
    }
}

fn setup() -> (common::Dirs, Machine, Rc<RefCell<Mock>>) {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let mock = Rc::new(RefCell::new(Mock::default()));
    win_api::set_wave_sink(&mut m, Box::new(MockSink(mock.clone())));
    (d, m, mock)
}

/// A WAVEFORMATEX: tag, channels, rate, bits.
fn wfx(m: &mut Machine, tag: u16, ch: u16, rate: u32, bits: u16) -> u32 {
    let align = ch * bits / 8;
    let mut b = Vec::new();
    b.extend(tag.to_le_bytes());
    b.extend(ch.to_le_bytes());
    b.extend(rate.to_le_bytes());
    b.extend((rate * u32::from(align)).to_le_bytes());
    b.extend(align.to_le_bytes());
    b.extend(bits.to_le_bytes());
    b.extend(0u16.to_le_bytes());
    scratch(m, &b)
}

/// A WAVEHDR over `data`.
fn hdr(m: &mut Machine, data: &[u8]) -> u32 {
    let d = scratch(m, data);
    let mut b = Vec::new();
    b.extend(d.to_le_bytes());
    b.extend((data.len() as u32).to_le_bytes());
    b.extend([0u8; 24]);
    scratch(m, &b)
}

fn flags(m: &Machine, h: u32) -> u32 {
    m.mem().read_u32(h + 16).unwrap()
}

fn open(m: &mut Machine, fmt: u32, cb: u32, inst: u32, fl: u32) -> (u32, u32) {
    let out = scratch(m, &[0; 4]);
    let r = stdcall(m, WINMM, "waveOutOpen", &[out, u32::MAX, fmt, cb, inst, fl]).unwrap();
    (r, m.mem().read_u32(out).unwrap())
}

fn finish_all(mock: &Rc<RefCell<Mock>>) {
    for v in mock.borrow_mut().voices.values_mut() {
        v.3 = true;
    }
}

#[test]
fn no_sink_means_no_driver() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let f = wfx(&mut m, 1, 1, 22050, 16);
    assert_eq!(open(&mut m, f, 0, 0, 0).0, 6);
    assert_eq!(stdcall(&mut m, WINMM, "waveOutGetNumDevs", &[]).unwrap(), 0);
}

#[test]
fn open_checks_format_and_device() {
    let (_d, mut m, _) = setup();
    assert_eq!(stdcall(&mut m, WINMM, "waveOutGetNumDevs", &[]).unwrap(), 1);
    let f = wfx(&mut m, 1, 1, 22050, 16);
    let (r, h) = open(&mut m, f, 0, 0, 0);
    assert_eq!(r, 0);
    assert_ne!(h, 0);
    // ADPCM, 24-bit, 5.1: bad format.
    for bad in [wfx(&mut m, 2, 1, 22050, 4), wfx(&mut m, 1, 1, 22050, 24), wfx(&mut m, 1, 6, 22050, 16)] {
        assert_eq!(open(&mut m, bad, 0, 0, 0).0, 32);
    }
    // A device id past the one device.
    let out = scratch(&mut m, &[0; 4]);
    assert_eq!(stdcall(&mut m, WINMM, "waveOutOpen", &[out, 3, f, 0, 0, 0]).unwrap(), 2);
    // WAVE_FORMAT_QUERY opens nothing.
    let out = scratch(&mut m, &[0; 4]);
    assert_eq!(stdcall(&mut m, WINMM, "waveOutOpen", &[out, u32::MAX, f, 0, 0, 1]).unwrap(), 0);
    assert_eq!(m.mem().read_u32(out).unwrap(), 0);
    // CALLBACK_THREAD is not supported.
    assert_eq!(open(&mut m, f, 1, 0, 0x2_0000).0, 8);
    let s = win_api::wave_stats(&m);
    assert_eq!((s.opens, s.open_devices), (1, 1));
    assert_eq!(s.refused, 5);
}

#[test]
fn write_plays_then_done_flag_and_stats() {
    let (_d, mut m, mock) = setup();
    let f = wfx(&mut m, 1, 1, 22050, 16);
    let (_, h) = open(&mut m, f, 0, 0, 0);
    let pcm: Vec<u8> = (0..400u16).flat_map(|i| (i * 50).to_le_bytes()).collect();
    let hd = hdr(&mut m, &pcm);
    // Not prepared: refused.
    assert_eq!(stdcall(&mut m, WINMM, "waveOutWrite", &[h, hd, 32]).unwrap(), 34);
    assert_eq!(stdcall(&mut m, WINMM, "waveOutPrepareHeader", &[h, hd, 32]).unwrap(), 0);
    assert_eq!(flags(&m, hd) & WHDR_PREPARED, WHDR_PREPARED);
    assert_eq!(stdcall(&mut m, WINMM, "waveOutWrite", &[h, hd, 32]).unwrap(), 0);
    assert_eq!(flags(&m, hd) & (WHDR_INQUEUE | WHDR_DONE), WHDR_INQUEUE);
    {
        let k = mock.borrow();
        assert_eq!(k.voices.len(), 1);
        let (fmt, data, gains, _) = k.voices.values().next().unwrap();
        assert_eq!(*fmt, WaveFormat { channels: 1, bits: 16, rate: 22050 });
        assert_eq!(data, &pcm);
        assert_eq!(*gains, (1.0, 1.0));
    }
    // Queued and unprepare/close refuse while playing.
    assert_eq!(stdcall(&mut m, WINMM, "waveOutWrite", &[h, hd, 32]).unwrap(), 33);
    assert_eq!(stdcall(&mut m, WINMM, "waveOutUnprepareHeader", &[h, hd, 32]).unwrap(), 33);
    assert_eq!(stdcall(&mut m, WINMM, "waveOutClose", &[h]).unwrap(), 33);
    // The sink finishes it: the next wave call (or the frame's fire_wave) sets DONE.
    finish_all(&mock);
    win_api::fire_wave(&mut m).unwrap();
    assert_eq!(flags(&m, hd) & (WHDR_INQUEUE | WHDR_DONE), WHDR_DONE);
    let s = win_api::wave_stats(&m);
    assert_eq!((s.writes, s.bytes, s.done, s.underruns, s.queued), (1, 800, 1, 1, 0));
    assert_eq!(stdcall(&mut m, WINMM, "waveOutUnprepareHeader", &[h, hd, 32]).unwrap(), 0);
    assert_eq!(flags(&m, hd) & (WHDR_PREPARED | WHDR_DONE), 0);
    assert_eq!(stdcall(&mut m, WINMM, "waveOutClose", &[h]).unwrap(), 0);
    assert_eq!(stdcall(&mut m, WINMM, "waveOutClose", &[h]).unwrap(), 5, "closed handle");
}

#[test]
fn done_is_seen_by_polling_wave_calls_without_fire_wave() {
    let (_d, mut m, mock) = setup();
    let f = wfx(&mut m, 1, 2, 44100, 16);
    let (_, h) = open(&mut m, f, 0, 0, 0);
    let hd = hdr(&mut m, &[0u8; 64]);
    stdcall(&mut m, WINMM, "waveOutPrepareHeader", &[h, hd, 32]).unwrap();
    stdcall(&mut m, WINMM, "waveOutWrite", &[h, hd, 32]).unwrap();
    finish_all(&mock);
    // Any later wave call finishes it (a mod polling WHDR_DONE next to its own writes).
    let mm = scratch(&mut m, &[4, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(stdcall(&mut m, WINMM, "waveOutGetPosition", &[h, mm, 12]).unwrap(), 0);
    assert_eq!(flags(&m, hd) & WHDR_DONE, WHDR_DONE);
    // Position in bytes: the finished buffer.
    assert_eq!(m.mem().read_u32(mm).unwrap(), 4);
    assert_eq!(m.mem().read_u32(mm + 4).unwrap(), 64);
}

#[test]
fn buffers_play_one_after_another() {
    let (_d, mut m, mock) = setup();
    let f = wfx(&mut m, 1, 1, 22050, 16);
    let (_, h) = open(&mut m, f, 0, 0, 0);
    let (a, b) = (hdr(&mut m, &[1u8; 100]), hdr(&mut m, &[2u8; 50]));
    for x in [a, b] {
        stdcall(&mut m, WINMM, "waveOutPrepareHeader", &[h, x, 32]).unwrap();
        stdcall(&mut m, WINMM, "waveOutWrite", &[h, x, 32]).unwrap();
    }
    assert_eq!(mock.borrow().voices.len(), 1, "only the front buffer plays");
    finish_all(&mock);
    win_api::fire_wave(&mut m).unwrap();
    assert_eq!(flags(&m, a) & WHDR_DONE, WHDR_DONE);
    assert_eq!(flags(&m, b) & (WHDR_DONE | WHDR_INQUEUE), WHDR_INQUEUE);
    assert_eq!(mock.borrow().voices.len(), 1, "the second started");
    assert_eq!(mock.borrow().voices.values().next().unwrap().1, vec![2u8; 50]);
    let s = win_api::wave_stats(&m);
    assert_eq!((s.done, s.underruns, s.queued), (1, 0, 1));
}

#[test]
fn reset_returns_queued_buffers_done_and_stops_the_voice() {
    let (_d, mut m, mock) = setup();
    let f = wfx(&mut m, 1, 1, 22050, 8);
    let (_, h) = open(&mut m, f, 0, 0, 0);
    let (a, b) = (hdr(&mut m, &[128u8; 100]), hdr(&mut m, &[128u8; 50]));
    for x in [a, b] {
        stdcall(&mut m, WINMM, "waveOutPrepareHeader", &[h, x, 32]).unwrap();
        stdcall(&mut m, WINMM, "waveOutWrite", &[h, x, 32]).unwrap();
    }
    assert_eq!(stdcall(&mut m, WINMM, "waveOutReset", &[h]).unwrap(), 0);
    for x in [a, b] {
        assert_eq!(flags(&m, x) & (WHDR_DONE | WHDR_INQUEUE), WHDR_DONE);
    }
    assert!(mock.borrow().voices.is_empty());
    assert_eq!(win_api::wave_stats(&m).reset, 2);
    assert_eq!(stdcall(&mut m, WINMM, "waveOutClose", &[h]).unwrap(), 0);
}

#[test]
fn trailing_partial_frame_is_dropped() {
    let (_d, mut m, mock) = setup();
    let f = wfx(&mut m, 1, 2, 22050, 16); // 4-byte frames
    let (_, h) = open(&mut m, f, 0, 0, 0);
    let hd = hdr(&mut m, &[9u8; 11]);
    stdcall(&mut m, WINMM, "waveOutPrepareHeader", &[h, hd, 32]).unwrap();
    stdcall(&mut m, WINMM, "waveOutWrite", &[h, hd, 32]).unwrap();
    assert_eq!(mock.borrow().voices.values().next().unwrap().1.len(), 8);
}

#[test]
fn volume_sets_gains_and_reads_back() {
    let (_d, mut m, mock) = setup();
    let f = wfx(&mut m, 1, 1, 22050, 16);
    let (_, h) = open(&mut m, f, 0, 0, 0);
    let p = scratch(&mut m, &[0; 4]);
    stdcall(&mut m, WINMM, "waveOutGetVolume", &[h, p]).unwrap();
    assert_eq!(m.mem().read_u32(p).unwrap(), 0xFFFF_FFFF);
    assert_eq!(stdcall(&mut m, WINMM, "waveOutSetVolume", &[h, 0x0000_FFFF]).unwrap(), 0);
    let hd = hdr(&mut m, &[0u8; 20]);
    stdcall(&mut m, WINMM, "waveOutPrepareHeader", &[h, hd, 32]).unwrap();
    stdcall(&mut m, WINMM, "waveOutWrite", &[h, hd, 32]).unwrap();
    assert_eq!(mock.borrow().voices.values().next().unwrap().2, (1.0, 0.0));
    stdcall(&mut m, WINMM, "waveOutSetVolume", &[h, 0x8000_8000]).unwrap();
    let g = mock.borrow().voices.values().next().unwrap().2;
    assert!((g.0 - 0.5).abs() < 0.01 && (g.1 - 0.5).abs() < 0.01, "{g:?}");
}

#[test]
fn dev_caps_names_the_device() {
    let (_d, mut m, _) = setup();
    let a = scratch(&mut m, &[0xAA; 52]);
    assert_eq!(stdcall(&mut m, WINMM, "waveOutGetDevCapsA", &[0, a, 52]).unwrap(), 0);
    let mut name = [0u8; 9];
    m.mem().read_bytes(a + 8, &mut name).unwrap();
    assert_eq!(&name, b"RS3 Audio");
    assert_eq!(m.mem().read_u16(a + 44).unwrap(), 2, "wChannels");
    assert_eq!(m.mem().read_u32(a + 40).unwrap() & 0x0000_0FFF, 0xFFF, "dwFormats");
    let w = scratch(&mut m, &[0xAA; 84]);
    assert_eq!(stdcall(&mut m, WINMM, "waveOutGetDevCapsW", &[u32::MAX, w, 84]).unwrap(), 0);
    assert_eq!(m.mem().read_u16(w + 8).unwrap(), u16::from(b'R'));
    assert_eq!(m.mem().read_u16(w + 8 + 64 + 4).unwrap(), 2);
    assert_eq!(stdcall(&mut m, WINMM, "waveOutGetDevCapsA", &[5, a, 52]).unwrap(), 2);
}

fn on_done(m: &mut Machine) -> Result<x86_jit::HostRet, x86_jit::ExecError> {
    // DWORD_PTR dwCallback args: hwo, uMsg, dwInstance, dwParam1, dwParam2.
    let rec: Vec<u32> = (0..5).map(|i| m.arg(i).unwrap()).collect();
    m.ext_mut::<Vec<Vec<u32>>>().unwrap().push(rec);
    Ok(x86_jit::HostRet::RetN(20))
}

#[test]
fn function_callback_gets_open_done_close_from_fire_wave() {
    let (_d, mut m, mock) = setup();
    m.set_ext::<Vec<Vec<u32>>>(Vec::new());
    let cb = m.register_host("test.dll", "WaveProc", on_done);
    let f = wfx(&mut m, 1, 1, 22050, 16);
    let (r, h) = open(&mut m, f, cb, 0x42, 0x3_0000);
    assert_eq!(r, 0);
    let hd = hdr(&mut m, &[0u8; 20]);
    stdcall(&mut m, WINMM, "waveOutPrepareHeader", &[h, hd, 32]).unwrap();
    stdcall(&mut m, WINMM, "waveOutWrite", &[h, hd, 32]).unwrap();
    assert!(m.ext::<Vec<Vec<u32>>>().unwrap().is_empty(), "never inside a wave call");
    finish_all(&mock);
    win_api::fire_wave(&mut m).unwrap();
    stdcall(&mut m, WINMM, "waveOutClose", &[h]).unwrap();
    win_api::fire_wave(&mut m).unwrap();
    let got = m.ext::<Vec<Vec<u32>>>().unwrap().clone();
    assert_eq!(
        got,
        vec![
            vec![h, 0x3BB, 0x42, 0, 0],
            vec![h, 0x3BD, 0x42, hd, 0],
            vec![h, 0x3BC, 0x42, 0, 0],
        ]
    );
}

#[test]
fn event_callback_signals_the_event() {
    let (_d, mut m, mock) = setup();
    let ev = stdcall(&mut m, "kernel32.dll", "CreateEventA", &[0, 1, 0, 0]).unwrap();
    let f = wfx(&mut m, 1, 1, 22050, 16);
    let (_, h) = open(&mut m, f, ev, 0, 0x5_0000);
    // Opening signals it (WOM_OPEN); clear that, then expect DONE to set it again.
    win_api::fire_wave(&mut m).unwrap();
    stdcall(&mut m, "kernel32.dll", "ResetEvent", &[ev]).unwrap();
    let hd = hdr(&mut m, &[0u8; 20]);
    stdcall(&mut m, WINMM, "waveOutPrepareHeader", &[h, hd, 32]).unwrap();
    stdcall(&mut m, WINMM, "waveOutWrite", &[h, hd, 32]).unwrap();
    assert_eq!(stdcall(&mut m, "kernel32.dll", "WaitForSingleObject", &[ev, 0]).unwrap(), 0x102);
    finish_all(&mock);
    win_api::fire_wave(&mut m).unwrap();
    assert_eq!(stdcall(&mut m, "kernel32.dll", "WaitForSingleObject", &[ev, 0]).unwrap(), 0);
}

#[test]
fn pause_and_restart_are_not_supported_but_check_the_handle() {
    let (_d, mut m, _) = setup();
    let f = wfx(&mut m, 1, 1, 22050, 16);
    let (_, h) = open(&mut m, f, 0, 0, 0);
    for name in ["waveOutPause", "waveOutRestart"] {
        assert_eq!(stdcall(&mut m, WINMM, name, &[h]).unwrap(), 8, "{name}");
        assert_eq!(stdcall(&mut m, WINMM, name, &[1]).unwrap(), 5, "{name}");
    }
}
